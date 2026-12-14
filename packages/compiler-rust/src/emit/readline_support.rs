fn native_readline_on(id: f64, args: Vec<NativeValue>) -> NativeValue {
    let name = args.first().cloned().map(native_value_string).unwrap_or_default();
    let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {
        runtime::throw_type_error("The listener argument must be of type function".into());
    }
    let receiver = NativeValue::Readline(id);
    match name.well_formed_utf8() {
        Some("line") => runtime::readline_on_line(id, std::rc::Rc::new(move |line| {
            native_value_call_with_this(callback.clone(), NativeValue::Readline(id), vec![NativeValue::String(line)], "readline line");
        })),
        Some("close") => runtime::readline_on_close(id, Box::new(move || {
            native_value_call_with_this(callback, NativeValue::Readline(id), vec![], "readline close");
        })),
        _ => runtime::throw_error_code("js-rust: unsupported readline event".into(), "JSR1031"),
    }
    receiver
}

fn native_readline_write(stream: NativeValue, text: String) -> bool {
    if text.is_empty() || matches!(stream, NativeValue::Null | NativeValue::Undefined) {
        return true;
    }
    let write = native_value_get(stream.clone(), runtime::string("write"));
    let result = native_value_call_with_this(
        write,
        stream,
        vec![NativeValue::String(runtime::string(&text))],
        "write",
    );
    matches!(result, NativeValue::Boolean(true))
}

fn native_readline_cursor_to(stream: NativeValue, x: f64) -> bool {
    native_readline_write(
        stream,
        format!("\x1b[{}G", runtime::number_to_string(x + 1.0)),
    )
}

fn native_readline_cursor_xy(stream: NativeValue, x: f64, y: f64) -> bool {
    native_readline_write(
        stream,
        format!(
            "\x1b[{};{}H",
            runtime::number_to_string(y + 1.0),
            runtime::number_to_string(x + 1.0)
        ),
    )
}

fn native_readline_move_cursor(stream: NativeValue, x: f64, y: f64) -> bool {
    let mut text = String::new();
    for (amount, backward, forward) in [(x, 'D', 'C'), (y, 'A', 'B')] {
        if amount != 0.0 && !amount.is_nan() {
            let direction = if amount < 0.0 { backward } else { forward };
            text.push_str(&format!(
                "\x1b[{}{direction}",
                runtime::number_to_string(amount.abs())
            ));
        }
    }
    native_readline_write(stream, text)
}

fn native_readline_clear_line(stream: NativeValue, direction: f64) -> bool {
    let code = if direction < 0.0 {
        1
    } else if direction > 0.0 {
        0
    } else {
        2
    };
    native_readline_write(stream, format!("\x1b[{code}K"))
}

fn native_readline_clear_down(stream: NativeValue) -> bool {
    native_readline_write(stream, "\x1b[0J".to_owned())
}

type KeypressInput = std::rc::Rc<dyn Fn(runtime::JsBytes<u8>)>;

#[derive(Default)]
struct NativeKeypress {
    enabled: bool,
    listeners: Vec<NativeValue>,
    input: Option<KeypressInput>,
    pending: Vec<u8>,
    escape_timer: Option<f64>,
}

thread_local! {
    static NATIVE_KEYPRESS: std::cell::RefCell<NativeKeypress> = Default::default();
}

fn native_readline_keypress(stream: NativeValue) {
    if !native_value_eq(&stream, &native_process_stdin_value()) {
        runtime::throw_error_code(
            "js-rust: keypress events require process.stdin".into(),
            "JSR1031",
        );
    }
    NATIVE_KEYPRESS.with(|state| state.borrow_mut().enabled = true);
    native_keypress_update();
}

fn native_stdin_keypress(callback: NativeValue, remove: bool) -> NativeValue {
    if !native_value_is_function(&callback) {
        runtime::throw_type_error("The listener argument must be of type function".into());
    }
    NATIVE_KEYPRESS.with(|state| {
        let mut state = state.borrow_mut();
        if remove {
            if let Some(i) = state
                .listeners
                .iter()
                .rposition(|f| native_value_eq(f, &callback))
            {
                state.listeners.remove(i);
            }
        } else {
            state.listeners.push(callback);
        }
    });
    native_keypress_update();
    native_process_stdin_value()
}

fn native_keypress_update() {
    NATIVE_KEYPRESS.with(|state| {
        let mut state = state.borrow_mut();
        if state.listeners.is_empty() {
            if let Some(input) = state.input.take() {
                runtime::stdin_remove_data(&input);
            }
            if let Some(timer) = state.escape_timer.take() {
                runtime::timer_clear(timer);
            }
            state.pending.clear();
        } else if state.enabled && state.input.is_none() {
            let input: KeypressInput = std::rc::Rc::new(native_keypress_input);
            runtime::stdin_on_data(input.clone(), false);
            state.input = Some(input);
        }
    });
}

fn native_keypress_input(chunk: runtime::JsBytes<u8>) {
    let bytes = NATIVE_KEYPRESS.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(timer) = state.escape_timer.take() {
            runtime::timer_clear(timer);
        }
        let mut bytes = std::mem::take(&mut state.pending);
        bytes.extend(
            (0..runtime::bytes_len_usize(&chunk))
                .map(|i| runtime::bytes_get_usize(&chunk, i) as u8),
        );
        bytes
    });
    let mut offset = 0;
    while offset < bytes.len() {
        let start = offset;
        let escape = bytes[start] == 27;
        if escape {
            offset += 1;
        }
        if escape && matches!(bytes.get(offset), Some(b'[' | b'O')) {
            offset += 1;
            while offset < bytes.len() && matches!(bytes[offset], b'0'..=b'9' | b';') {
                offset += 1;
            }
        }
        let width = match bytes.get(offset) {
            None => 1,
            Some(0xc2..=0xdf) => 2,
            Some(0xe0..=0xef) => 3,
            Some(0xf0..=0xf4) => 4,
            _ => 1,
        };
        if offset + width > bytes.len() {
            NATIVE_KEYPRESS.with(|state| {
                let mut state = state.borrow_mut();
                if state.listeners.is_empty() {
                    return;
                }
                state.pending = bytes[start..].to_vec();
                if state.pending == [27] {
                    state.escape_timer = Some(runtime::timer_set_timeout_handle(
                        Box::new(|| {
                            NATIVE_KEYPRESS.with(|s| {
                                let mut state = s.borrow_mut();
                                state.escape_timer = None;
                                state.pending.clear();
                            });
                            native_keypress_emit("\x1b");
                        }),
                        500.0,
                    ));
                }
            });
            break;
        }
        offset += width;
        native_keypress_emit(&String::from_utf8_lossy(&bytes[start..offset]));
    }
}

fn native_keypress_emit(sequence: &str) {
    let raw = sequence.starts_with('\x1b');
    let tail = sequence.chars().last().unwrap();
    let mut ctrl = false;
    let mut meta = raw;
    let mut shift = false;
    let mut code = None;
    let name = if raw && sequence.len() >= 3 && matches!(sequence.as_bytes()[1], b'[' | b'O') {
        let params = &sequence[2..sequence.len() - tail.len_utf8()];
        let modifiers = params
            .split_once(';')
            .and_then(|(_, n)| n.parse::<u8>().ok())
            .unwrap_or(1)
            .saturating_sub(1);
        ctrl = modifiers & 4 != 0;
        meta = modifiers & 10 != 0;
        shift = modifiers & 1 != 0;
        let number = if tail == '~' {
            params.split(';').next().unwrap_or("")
        } else {
            ""
        };
        code = Some(format!(
            "{}{}{}",
            sequence.as_bytes()[1] as char,
            number,
            tail
        ));
        match (tail, number) {
            ('A', _) => "up",
            ('B', _) => "down",
            ('C', _) => "right",
            ('D', _) => "left",
            ('H', _) | ('~', "1" | "7") => "home",
            ('F', _) | ('~', "4" | "8") => "end",
            ('~', "2") => "insert",
            ('~', "3") => "delete",
            ('~', "5") => "pageup",
            ('~', "6") => "pagedown",
            ('Z', _) => {
                shift = true;
                "tab"
            }
            _ => "undefined",
        }
        .to_owned()
    } else {
        match tail {
            '\x1b' => "escape".into(),
            '\r' => "return".into(),
            '\n' => "enter".into(),
            '\t' => "tab".into(),
            '\x08' | '\x7f' => "backspace".into(),
            ' ' => "space".into(),
            '\x01'..='\x1a' => {
                ctrl = true;
                ((tail as u8 + 96) as char).to_string()
            }
            c if c.is_ascii_alphanumeric() => {
                shift = c.is_ascii_uppercase();
                c.to_ascii_lowercase().to_string()
            }
            _ => String::new(),
        }
    };
    let text = NativeValue::String(runtime::string(sequence));
    let mut entries = vec![
        (runtime::string("sequence"), text.clone()),
        (
            runtime::string("name"),
            if name.is_empty() {
                NativeValue::Undefined
            } else {
                NativeValue::String(runtime::string(&name))
            },
        ),
        (runtime::string("ctrl"), NativeValue::Boolean(ctrl)),
        (runtime::string("meta"), NativeValue::Boolean(meta)),
        (runtime::string("shift"), NativeValue::Boolean(shift)),
    ];
    if let Some(code) = code {
        entries.push((
            runtime::string("code"),
            NativeValue::String(runtime::string(&code)),
        ));
    }
    let key = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }));
    let first = if raw { NativeValue::Undefined } else { text };
    let listeners = NATIVE_KEYPRESS.with(|state| state.borrow().listeners.clone());
    for callback in listeners {
        native_value_call_with_this(
            callback,
            native_process_stdin_value(),
            vec![first.clone(), key.clone()],
            "keypress",
        );
    }
}

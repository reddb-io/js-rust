// The readable side of a Node stream and `pipe`.

/// A function value over Rust code. `values` lists every JavaScript value the
/// code owns, once per copy, so the collector sees its references.
#[derive(Clone)]
struct NodeStreamFunction {
    run: std::rc::Rc<dyn Fn(Vec<NativeValue>) -> NativeValue>,
    values: std::rc::Rc<Vec<NativeValue>>,
    trace: Option<std::rc::Rc<dyn Fn(&mut runtime::Tracer<'_>)>>,
}
impl runtime::HeapValue for NodeStreamFunction {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        // One reference from the list and one from the code.
        for value in self.values.iter() {
            value.trace_native(tracer);
            value.trace_native(tracer);
        }
        if let Some(trace) = &self.trace {
            trace(tracer);
        }
    }
}
fn node_stream_function(
    values: Vec<NativeValue>,
    run: impl Fn(Vec<NativeValue>) -> NativeValue + 'static,
) -> NativeValue {
    node_stream_function_with(values, None, run)
}
/// `trace` reports what the code owns besides `values`.
fn node_stream_traced_function(
    values: Vec<NativeValue>,
    trace: std::rc::Rc<dyn Fn(&mut runtime::Tracer<'_>)>,
    run: impl Fn(Vec<NativeValue>) -> NativeValue + 'static,
) -> NativeValue {
    node_stream_function_with(values, Some(trace), run)
}
/// A function over a cell of the collector.
fn node_stream_cell_function<T: runtime::Trace + runtime::ClearEdges + 'static>(
    cell: &runtime::Gc<T>,
    run: impl Fn(&runtime::Gc<T>, Vec<NativeValue>) -> NativeValue + 'static,
) -> NativeValue {
    let (own, traced) = (cell.clone(), cell.clone());
    let trace = std::rc::Rc::new(move |tracer: &mut runtime::Tracer<'_>| {
        tracer.edge(&traced);
        tracer.edge(&traced);
    });
    node_stream_function_with(Vec::new(), Some(trace), move |args| run(&own, args))
}
fn node_stream_function_with(
    values: Vec<NativeValue>,
    trace: Option<std::rc::Rc<dyn Fn(&mut runtime::Tracer<'_>)>>,
    run: impl Fn(Vec<NativeValue>) -> NativeValue + 'static,
) -> NativeValue {
    let handle = runtime::array_new(Vec::<NativeValue>::new());
    let key = runtime::array_weak_key(&handle);
    runtime::weak_map_set(&key, &key, NodeStreamFunction {
        run: std::rc::Rc::new(run),
        values: std::rc::Rc::new(values),
        trace,
    });
    NativeValue::Bound(runtime::array_new(vec![
        NativeValue::Host("internal/streams", "function"),
        NativeValue::Array(handle),
    ]))
}
fn node_stream_function_call(handle: &NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let NativeValue::Array(handle) = handle else { return NativeValue::Undefined };
    let key = runtime::array_weak_key(handle);
    match runtime::weak_map_get::<NodeStreamFunction>(&key, &key) {
        Some(function) => (function.run)(args),
        None => NativeValue::Undefined,
    }
}
fn node_stream_argument(args: &[NativeValue], index: usize) -> NativeValue {
    args.get(index).cloned().unwrap_or(NativeValue::Undefined)
}
fn node_stream_define(target: &NativeValue, name: &str, value: NativeValue) {
    native_define_ordinary_data_descriptor(target, &runtime::string(name), runtime::DataDescriptor {
        value: Some(value),
        writable: Some(true),
        enumerable: Some(true),
        configurable: Some(true),
    });
}

/// The encoding a StringDecoder keeps.
fn node_stream_decoder(encoding: &NativeValue) -> runtime::JsString {
    let name = native_value_string(encoding.clone());
    if !runtime::buffer_is_encoding(&name) {
        node_stream_unknown_encoding(encoding);
    }
    let name = name.to_utf8_lossy().to_ascii_lowercase();
    runtime::string(match name.as_str() {
        "utf-8" => "utf8",
        "ucs2" | "ucs-2" | "utf-16le" => "utf16le",
        "binary" => "latin1",
        name => name,
    })
}
fn node_readable_decode(readable: &mut NodeReadable, chunk: &NativeValue) -> NativeValue {
    let (Some((encoding, pending)), Some(bytes)) = (&mut readable.decoder, native_value_bytes(chunk)) else {
        return chunk.clone();
    };
    let text = runtime::string_decoder_write(encoding, *pending, &bytes);
    *pending = runtime::string_decoder_next(encoding, *pending, &bytes);
    NativeValue::String(text)
}
fn node_readable_can_push(state: &NodeStreamRef) -> bool {
    node_readable(state, |readable| {
        let side = &readable.side;
        !side.ended && (side.length < side.high_water_mark || side.length == 0.0)
    })
}
/// The chunk of a byte stream, and whether its text still has to be decoded.
/// `Err` is an invalid chunk.
fn node_readable_chunk(
    state: &NodeStreamRef,
    chunk: NativeValue,
    encoding: NativeValue,
) -> Result<(NativeValue, bool), NativeValue> {
    if let NativeValue::String(text) = &chunk {
        let (own, default) = node_readable(state, |readable| {
            (readable.encoding.clone(), readable.side.default_encoding.clone())
        });
        let encoding = if node_stream_truthy(&encoding) { encoding } else { NativeValue::String(default) };
        if native_value_eq(&own, &encoding) {
            return Ok((chunk, false));
        }
        let bytes = runtime::buffer_from_string(text, &native_value_string(encoding));
        return Ok((native_bytes_value(bytes), true));
    }
    if matches!(chunk, NativeValue::Undefined) {
        return Ok((chunk, true));
    }
    match node_stream_buffer(&chunk) {
        Some(chunk) => Ok((chunk, true)),
        None => Err(node_stream_invalid_chunk(&chunk)),
    }
}
fn node_readable_blocked(state: &NodeStreamRef) -> bool {
    node_readable(state, |readable| readable.side.destroyed || readable.side.errored.is_some())
}
fn node_readable_push(stream: &NativeValue, chunk: NativeValue, encoding: NativeValue) -> bool {
    let state = node_stream_receiver(stream, "_readableState");
    if matches!(chunk, NativeValue::Null) {
        node_readable(&state, |readable| readable.reading = false);
        node_readable_eof(stream, &state);
        return false;
    }
    let object_mode = node_readable(&state, |readable| readable.side.object_mode);
    let (mut chunk, decode) = if object_mode {
        (chunk, !node_stream_truthy(&encoding))
    } else {
        match node_readable_chunk(&state, chunk, encoding) {
            Ok(chunk) => chunk,
            Err(error) => {
                node_stream_error_or_destroy(stream, error, false);
                return false;
            }
        }
    };
    if !object_mode && node_stream_chunk_length(false, &chunk) <= 0.0 {
        node_readable(&state, |readable| readable.reading = false);
        node_readable_more(stream, &state);
        return node_readable_can_push(&state);
    }
    if node_readable(&state, |readable| readable.side.ended) {
        let error = node_stream_error("Error", "stream.push() after EOF", "ERR_STREAM_PUSH_AFTER_EOF");
        node_stream_error_or_destroy(stream, error, false);
        return false;
    }
    if node_readable_blocked(&state) {
        return false;
    }
    node_readable(&state, |readable| {
        readable.reading = false;
        if decode {
            chunk = node_readable_decode(readable, &chunk);
        }
    });
    if !object_mode && node_stream_chunk_length(false, &chunk) == 0.0 {
        node_readable_more(stream, &state);
        return node_readable_can_push(&state);
    }
    node_readable_add(stream, &state, chunk, false);
    node_readable_can_push(&state)
}
fn node_readable_unshift(stream: &NativeValue, chunk: NativeValue, encoding: NativeValue) -> bool {
    let state = node_stream_receiver(stream, "_readableState");
    if matches!(chunk, NativeValue::Null) {
        node_readable(&state, |readable| readable.reading = false);
        node_readable_eof(stream, &state);
        return false;
    }
    let mut chunk = chunk;
    if !node_readable(&state, |readable| readable.side.object_mode) {
        chunk = match node_readable_chunk(&state, chunk, encoding) {
            Ok((bytes, true)) => node_readable(&state, |readable| match &readable.decoder {
                Some((encoding, _)) => native_value_bytes(&bytes).map_or(bytes, |bytes| {
                    NativeValue::String(runtime::string_decoder_write(encoding, 0.0, &bytes))
                }),
                None => bytes,
            }),
            Ok((text, false)) => text,
            Err(error) => {
                node_stream_error_or_destroy(stream, error, false);
                return false;
            }
        };
        if node_stream_chunk_length(false, &chunk) <= 0.0 {
            return node_readable_can_push(&state);
        }
    }
    if node_readable(&state, |readable| readable.end_emitted) {
        let error = node_stream_error(
            "Error",
            "stream.unshift() after end event",
            "ERR_STREAM_UNSHIFT_AFTER_END_EVENT",
        );
        node_stream_error_or_destroy(stream, error, false);
    } else if node_readable_blocked(&state) {
        return false;
    } else {
        node_readable_add(stream, &state, chunk, true);
    }
    node_readable_can_push(&state)
}
fn node_readable_add(stream: &NativeValue, state: &NodeStreamRef, chunk: NativeValue, front: bool) {
    let emit = node_readable(state, |readable| {
        let emit = readable.flowing == Some(true)
            && !readable.side.sync
            && readable.data_listening
            && readable.side.length == 0.0;
        if emit {
            readable.await_drain.clear();
            readable.data_emitted = true;
        }
        emit
    });
    if emit {
        node_stream_emit(stream, "data", vec![chunk]);
    } else if node_readable(state, |readable| {
        readable.side.length += node_stream_chunk_length(readable.side.object_mode, &chunk);
        if front {
            readable.buffer.push_front(chunk);
        } else {
            readable.buffer.push_back(chunk);
        }
        readable.need_readable
    }) {
        node_readable_emit_readable(stream, state);
    }
    node_readable_more(stream, state);
}
fn node_readable_eof(stream: &NativeValue, state: &NodeStreamRef) {
    let sync = node_readable(state, |readable| {
        if readable.side.ended {
            return None;
        }
        if let Some((encoding, pending)) = &mut readable.decoder {
            let rest = NativeValue::String(runtime::string_decoder_end(encoding, *pending));
            *pending = 0.0;
            if node_stream_chunk_length(false, &rest) > 0.0 {
                readable.side.length += node_stream_chunk_length(readable.side.object_mode, &rest);
                readable.buffer.push_back(rest);
            }
        }
        readable.side.ended = true;
        if !readable.side.sync {
            readable.need_readable = false;
            readable.emitted_readable = true;
        }
        Some(readable.side.sync)
    });
    match sync {
        Some(true) => node_readable_emit_readable(stream, state),
        Some(false) => node_readable_emit_now(stream, state),
        None => {}
    }
}
fn node_readable_emit_readable(stream: &NativeValue, state: &NodeStreamRef) {
    let schedule = node_readable(state, |readable| {
        readable.need_readable = false;
        !std::mem::replace(&mut readable.emitted_readable, true)
    });
    if schedule {
        let (stream, state) = (stream.clone(), state.clone());
        node_stream_tick(move || node_readable_emit_now(&stream, &state));
    }
}
fn node_readable_emit_now(stream: &NativeValue, state: &NodeStreamRef) {
    let emit = node_readable(state, |readable| {
        !readable.side.destroyed
            && readable.side.errored.is_none()
            && (readable.side.length != 0.0 || readable.side.ended)
    });
    if emit {
        node_stream_emit(stream, "readable", Vec::new());
        node_readable(state, |readable| readable.emitted_readable = false);
    }
    node_readable(state, |readable| {
        readable.need_readable |= readable.flowing != Some(true)
            && !readable.side.ended
            && readable.side.length <= readable.side.high_water_mark;
    });
    node_readable_flow(stream, state);
}
fn node_readable_flow(stream: &NativeValue, state: &NodeStreamRef) {
    while node_readable(state, |readable| readable.flowing == Some(true))
        && !matches!(node_stream_send(stream, "read", Vec::new()), NativeValue::Null)
    {}
}
/// Reads ahead until the buffer is full.
fn node_readable_more(stream: &NativeValue, state: &NodeStreamRef) {
    let schedule = node_readable(state, |readable| {
        let schedule = !readable.reading_more && !readable.reading && readable.side.constructed;
        readable.reading_more |= schedule;
        schedule
    });
    if !schedule {
        return;
    }
    let (stream, state) = (stream.clone(), state.clone());
    node_stream_tick(move || {
        while let Some(length) = node_readable(&state, |readable| {
            let length = readable.side.length;
            (!readable.reading
                && !readable.side.ended
                && (length < readable.side.high_water_mark
                    || (readable.flowing == Some(true) && length == 0.0)))
                .then_some(length)
        }) {
            node_stream_send(&stream, "read", vec![NativeValue::Number(0.0)]);
            if node_readable(&state, |readable| readable.side.length) == length {
                break;
            }
        }
        node_readable(&state, |readable| readable.reading_more = false);
    });
}

fn node_readable_amount(readable: &NodeReadable, size: f64) -> f64 {
    let length = readable.side.length;
    if size <= 0.0 || (length == 0.0 && readable.side.ended) {
        return 0.0;
    }
    if readable.side.object_mode {
        return 1.0;
    }
    if size.is_nan() {
        return match readable.buffer.front() {
            Some(chunk) if readable.flowing == Some(true) && length != 0.0 => {
                node_stream_chunk_length(false, chunk)
            }
            _ => length,
        };
    }
    if size <= length {
        size
    } else if readable.side.ended {
        length
    } else {
        0.0
    }
}
fn node_stream_slice(chunk: &NativeValue, start: f64, end: f64) -> NativeValue {
    match (chunk, native_value_bytes(chunk)) {
        (NativeValue::String(text), _) => NativeValue::String(runtime::string_slice(text, start, end)),
        (_, Some(bytes)) => native_bytes_value(runtime::bytes_slice(&bytes, start, end, true)),
        _ => chunk.clone(),
    }
}
fn node_stream_join(chunks: Vec<NativeValue>, decoded: bool) -> NativeValue {
    if decoded {
        let mut text = runtime::JsStringBuilder::new();
        for chunk in chunks {
            text.push_str(&native_value_string(chunk));
        }
        return NativeValue::String(text.finish());
    }
    if chunks.len() == 1 {
        return chunks.into_iter().next().expect("one chunk");
    }
    let bytes = chunks.iter().filter_map(native_value_bytes).collect();
    native_bytes_value(runtime::buffer_concat(&runtime::array_new(bytes)))
}
/// Takes `size` bytes, characters or objects off the buffer.
fn node_readable_take(readable: &mut NodeReadable, size: f64) -> NativeValue {
    if readable.side.length == 0.0 {
        return NativeValue::Null;
    }
    if readable.side.object_mode {
        return readable.buffer.pop_front().unwrap_or(NativeValue::Undefined);
    }
    let decoded = readable.decoder.is_some();
    if size >= readable.side.length {
        return node_stream_join(std::mem::take(&mut readable.buffer).into(), decoded);
    }
    let mut left = size;
    let mut taken = Vec::new();
    while left > 0.0 {
        let Some(chunk) = readable.buffer.pop_front() else { break };
        let length = node_stream_chunk_length(false, &chunk);
        if left < length {
            readable.buffer.push_front(node_stream_slice(&chunk, left, length));
            taken.push(node_stream_slice(&chunk, 0.0, left));
            break;
        }
        left -= length;
        taken.push(chunk);
    }
    node_stream_join(taken, decoded)
}
fn node_readable_read(stream: &NativeValue, size: NativeValue) -> NativeValue {
    let state = node_stream_receiver(stream, "_readableState");
    let asked = match size {
        NativeValue::Undefined => f64::NAN,
        NativeValue::Number(size) if size.fract() == 0.0 => size,
        size => runtime::number_parse_int(&native_value_string(size), 10.0),
    };
    if asked > 1073741824.0 && node_readable(&state, |readable| asked > readable.side.high_water_mark) {
        runtime::throw_value(node_stream_error(
            "RangeError",
            &format!(
                "The value of \"size\" is out of range. It must be <= 1GiB. Received {}",
                native_value_inspect(NativeValue::Number(asked))
            ),
            "ERR_OUT_OF_RANGE",
        ));
    }
    enum Start {
        End,
        Readable,
        Nothing,
        Read(f64, bool, f64),
    }
    let start = node_readable(&state, |readable| {
        if asked > readable.side.high_water_mark {
            readable.side.high_water_mark = (asked as u64).next_power_of_two() as f64;
        }
        if asked != 0.0 {
            readable.emitted_readable = false;
        }
        let (length, mark, ended) = (readable.side.length, readable.side.high_water_mark, readable.side.ended);
        if asked == 0.0
            && readable.need_readable
            && ((if mark != 0.0 { length >= mark } else { length > 0.0 }) || ended)
        {
            return if length == 0.0 && ended { Start::End } else { Start::Readable };
        }
        let amount = node_readable_amount(readable, asked);
        if amount == 0.0 && ended {
            return if length == 0.0 { Start::End } else { Start::Nothing };
        }
        let wanted = readable.need_readable || length == 0.0 || length - amount < mark;
        let read = wanted
            && !readable.reading
            && !ended
            && !readable.side.destroyed
            && readable.side.errored.is_none()
            && readable.side.constructed;
        if read {
            readable.reading = true;
            readable.side.sync = true;
            readable.need_readable |= length == 0.0;
        }
        Start::Read(amount, read, mark)
    });
    let (mut amount, read, mark) = match start {
        Start::End => {
            node_readable_end(stream, &state);
            return NativeValue::Null;
        }
        Start::Readable => {
            node_readable_emit_readable(stream, &state);
            return NativeValue::Null;
        }
        Start::Nothing => return NativeValue::Null,
        Start::Read(amount, read, mark) => (amount, read, mark),
    };
    if read {
        if let Err(error) = node_stream_caught(|| {
            node_stream_send(stream, "_read", vec![NativeValue::Number(mark)]);
        }) {
            node_stream_error_or_destroy(stream, error, false);
        }
        node_readable(&state, |readable| {
            readable.side.sync = false;
            if !readable.reading {
                amount = node_readable_amount(readable, asked);
            }
        });
    }
    let (chunk, end, emit) = node_readable(&state, |readable| {
        let chunk = if amount > 0.0 { node_readable_take(readable, amount) } else { NativeValue::Null };
        if matches!(chunk, NativeValue::Null) {
            readable.need_readable |= readable.side.length <= readable.side.high_water_mark;
            amount = 0.0;
        } else {
            readable.side.length -= amount;
            readable.await_drain.clear();
        }
        let mut end = false;
        if readable.side.length == 0.0 {
            readable.need_readable |= !readable.side.ended;
            end = asked != amount && readable.side.ended;
        }
        let emit = !matches!(chunk, NativeValue::Null)
            && !readable.side.error_emitted
            && !readable.side.close_emitted;
        readable.data_emitted |= emit;
        (chunk, end, emit)
    });
    if end {
        node_readable_end(stream, &state);
    }
    if emit {
        node_stream_emit(stream, "data", vec![chunk.clone()]);
    }
    chunk
}
fn node_readable_end(stream: &NativeValue, state: &NodeStreamRef) {
    if node_readable(state, |readable| {
        readable.side.ended |= !readable.end_emitted;
        readable.end_emitted
    }) {
        return;
    }
    let (stream, state) = (stream.clone(), state.clone());
    node_stream_tick(move || {
        let end = node_readable(&state, |readable| {
            let end = readable.side.errored.is_none()
                && !readable.side.close_emitted
                && !readable.end_emitted
                && readable.side.length == 0.0;
            readable.end_emitted |= end;
            end
        });
        if !end {
            return;
        }
        node_stream_emit(&stream, "end", Vec::new());
        let writable = |stream: &NativeValue| node_stream_truthy(&node_stream_member(stream, "writable"));
        if writable(&stream)
            && matches!(node_stream_member(&stream, "allowHalfOpen"), NativeValue::Boolean(false))
        {
            node_stream_tick(move || {
                if writable(&stream)
                    && !node_stream_truthy(&node_stream_member(&stream, "writableEnded"))
                    && !node_stream_truthy(&node_stream_member(&stream, "destroyed"))
                {
                    node_stream_send(&stream, "end", Vec::new());
                }
            });
            return;
        }
        let destroy = state.with(|state| {
            state.readable.as_ref().is_some_and(|readable| readable.side.auto_destroy)
                && state.writable.as_ref().is_none_or(|writable| {
                    writable.side.auto_destroy
                        && (writable.finished || writable.side.enabled == Some(false))
                })
        });
        if destroy {
            node_stream_send(&stream, "destroy", Vec::new());
        }
    });
}

fn node_readable_set_encoding(stream: &NativeValue, encoding: &NativeValue) {
    let state = node_stream_receiver(stream, "_readableState");
    let encoding = match encoding {
        NativeValue::Undefined | NativeValue::Null => runtime::string("utf8"),
        encoding => node_stream_decoder(encoding),
    };
    node_readable(&state, |readable| {
        readable.decoder = Some((encoding.clone(), 0.0));
        readable.encoding = NativeValue::String(encoding);
        let chunks = std::mem::take(&mut readable.buffer)
            .iter()
            .map(|chunk| node_readable_decode(readable, chunk))
            .collect();
        let text = node_stream_join(chunks, true);
        readable.side.length = node_stream_chunk_length(false, &text);
        if readable.side.length > 0.0 {
            readable.buffer.push_back(text);
        }
    });
}
fn node_readable_resume(stream: &NativeValue) {
    let state = node_stream_receiver(stream, "_readableState");
    let schedule = node_readable(&state, |readable| {
        let start = readable.flowing != Some(true);
        if start {
            readable.flowing = Some(!readable.readable_listening);
        }
        let schedule = start && !readable.resume_scheduled;
        readable.resume_scheduled |= schedule;
        readable.paused = Some(false);
        schedule
    });
    if !schedule {
        return;
    }
    let stream = stream.clone();
    node_stream_tick(move || {
        let read = |stream: &NativeValue| {
            node_stream_send(stream, "read", vec![NativeValue::Number(0.0)]);
        };
        if node_readable(&state, |readable| !readable.reading) {
            read(&stream);
        }
        node_readable(&state, |readable| readable.resume_scheduled = false);
        node_stream_emit(&stream, "resume", Vec::new());
        node_readable_flow(&stream, &state);
        if node_readable(&state, |readable| readable.flowing == Some(true) && !readable.reading) {
            read(&stream);
        }
    });
}
fn node_readable_pause(stream: &NativeValue) {
    let state = node_stream_receiver(stream, "_readableState");
    if node_readable(&state, |readable| readable.flowing.replace(false)) != Some(false) {
        node_stream_emit(stream, "pause", Vec::new());
    }
    node_readable(&state, |readable| readable.paused = Some(true));
}

// Listeners change the mode of a readable stream.

fn node_stream_listeners(stream: &NativeValue, event: &str) -> f64 {
    match node_stream_send(stream, "listenerCount", vec![node_stream_text(event)]) {
        NativeValue::Number(count) => count,
        _ => 0.0,
    }
}
fn node_stream_listener_added(stream: &NativeValue, event: &runtime::JsString) {
    let Some(state) = node_stream_state(stream) else { return };
    if state.with(|state| state.readable.is_none()) {
        return;
    }
    if event == "data" {
        let readable = node_stream_listeners(stream, "readable") > 0.0;
        if node_readable(&state, |own| {
            own.data_listening = true;
            own.readable_listening |= readable;
            own.flowing != Some(false)
        }) {
            node_stream_send(stream, "resume", Vec::new());
        }
    } else if event == "readable" {
        let next = node_readable(&state, |readable| {
            if readable.end_emitted || readable.readable_listening {
                return None;
            }
            readable.readable_listening = true;
            readable.need_readable = true;
            readable.flowing = Some(false);
            readable.emitted_readable = false;
            Some((readable.side.length != 0.0, readable.reading))
        });
        match next {
            Some((true, _)) => node_readable_emit_readable(stream, &state),
            Some((false, false)) => {
                let stream = stream.clone();
                node_stream_tick(move || {
                    node_stream_send(&stream, "read", vec![NativeValue::Number(0.0)]);
                });
            }
            _ => {}
        }
    }
}
fn node_stream_listener_removed(stream: &NativeValue, event: &runtime::JsString) {
    let Some(state) = node_stream_state(stream) else { return };
    if state.with(|state| state.readable.is_none()) {
        return;
    }
    if event == "readable" {
        node_stream_update_listening(stream, state);
    } else if event == "data" && node_stream_listeners(stream, "data") == 0.0 {
        node_readable(&state, |readable| readable.data_listening = false);
    }
}
fn node_stream_listeners_cleared(stream: &NativeValue, event: Option<&runtime::JsString>) {
    if let Some(state) = node_stream_state(stream)
        && state.with(|state| state.readable.is_some())
        && event.is_none_or(|event| event == "readable")
    {
        node_stream_update_listening(stream, state);
    }
}
fn node_stream_update_listening(stream: &NativeValue, state: NodeStreamRef) {
    let stream = stream.clone();
    node_stream_tick(move || {
        let listening = node_stream_listeners(&stream, "readable") > 0.0;
        let resume = node_readable(&state, |readable| {
            readable.readable_listening = listening;
            if readable.paused == Some(false) && readable.resume_scheduled {
                readable.flowing = Some(true);
            } else if readable.data_listening {
                return true;
            } else if !listening {
                readable.flowing = None;
            }
            false
        });
        if resume {
            node_stream_send(&stream, "resume", Vec::new());
        }
    });
}

// Pipes.

const NODE_PIPE_UNPIPED: usize = 0;
const NODE_PIPE_END: usize = 1;
const NODE_PIPE_RELEASE: usize = 2;
const NODE_PIPE_CLOSE: usize = 3;
const NODE_PIPE_FINISH: usize = 4;
const NODE_PIPE_ERROR: usize = 5;
const NODE_PIPE_DATA: usize = 6;
const NODE_PIPE_DRAIN: usize = 7;

#[derive(Clone)]
struct NodePipe {
    source: NativeValue,
    target: NativeValue,
    listeners: runtime::JsArray<NativeValue>,
    cleaned: std::rc::Rc<std::cell::Cell<bool>>,
}
impl NodePipe {
    fn listener(&self, run: impl Fn(&NodePipe, NativeValue, NativeValue) + 'static) -> NativeValue {
        let pipe = self.clone();
        let values = vec![self.source.clone(), self.target.clone(), NativeValue::Array(self.listeners.clone())];
        node_stream_function(values, move |args| {
            run(&pipe, node_stream_argument(&args, 0), node_stream_argument(&args, 1));
            NativeValue::Undefined
        })
    }
    fn get(&self, index: usize) -> NativeValue {
        runtime::array_get(&self.listeners, index as f64)
    }
    fn send(stream: &NativeValue, method: &str, event: &str, listener: NativeValue) {
        node_stream_send(stream, method, vec![node_stream_text(event), listener]);
    }
    fn release(&self) {
        node_stream_send(&self.source, "unpipe", vec![self.target.clone()]);
    }
    fn drains(&self) -> bool {
        !matches!(self.get(NODE_PIPE_DRAIN), NativeValue::Undefined)
    }
    fn cleanup(&self) {
        for (event, index) in [
            ("close", NODE_PIPE_CLOSE),
            ("finish", NODE_PIPE_FINISH),
            ("drain", NODE_PIPE_DRAIN),
            ("error", NODE_PIPE_ERROR),
            ("unpipe", NODE_PIPE_UNPIPED),
        ] {
            if index != NODE_PIPE_DRAIN || self.drains() {
                Self::send(&self.target, "removeListener", event, self.get(index));
            }
        }
        for (event, index) in [("end", NODE_PIPE_END), ("end", NODE_PIPE_RELEASE), ("data", NODE_PIPE_DATA)] {
            Self::send(&self.source, "removeListener", event, self.get(index));
        }
        self.cleaned.set(true);
        let state = node_stream_receiver(&self.source, "_readableState");
        let waits = node_readable(&state, |readable| readable.multi_await_drain || !readable.await_drain.is_empty());
        let target = node_stream_state(&self.target);
        let drain = target.is_none_or(|state| {
            state.with(|state| state.writable.as_ref().is_none_or(|writable| writable.need_drain))
        });
        if self.drains() && waits && drain {
            self.drained();
        }
    }
    fn pause(&self) {
        if !self.cleaned.get() {
            let state = node_stream_receiver(&self.source, "_readableState");
            node_readable(&state, |readable| {
                let piped = readable.pipes.iter().any(|pipe| native_value_eq(pipe, &self.target));
                if piped && readable.pipes.len() == 1 {
                    readable.await_drain = vec![self.target.clone()];
                    readable.multi_await_drain = false;
                } else if piped && !readable.await_drain.iter().any(|pipe| native_value_eq(pipe, &self.target)) {
                    readable.await_drain.push(self.target.clone());
                }
            });
            node_stream_send(&self.source, "pause", Vec::new());
        }
        if !self.drains() {
            let drain = self.listener(|pipe, _, _| pipe.drained());
            runtime::array_set(&self.listeners, NODE_PIPE_DRAIN as f64, drain.clone());
            Self::send(&self.target, "on", "drain", drain);
        }
    }
    fn drained(&self) {
        let state = node_stream_receiver(&self.source, "_readableState");
        if node_readable(&state, |readable| {
            readable.await_drain.retain(|pipe| !native_value_eq(pipe, &self.target));
            readable.await_drain.is_empty() && readable.data_listening
        }) {
            node_stream_send(&self.source, "resume", Vec::new());
        }
    }
    fn data(&self, chunk: NativeValue) {
        if let Err(error) = node_stream_caught(|| {
            if matches!(node_stream_send(&self.target, "write", vec![chunk]), NativeValue::Boolean(false)) {
                self.pause();
            }
        }) {
            node_stream_send(&self.target, "destroy", vec![error]);
        }
    }
    fn failed(&self, error: NativeValue) {
        self.release();
        Self::send(&self.target, "removeListener", "error", self.get(NODE_PIPE_ERROR));
        if node_stream_listeners(&self.target, "error") != 0.0 {
            return;
        }
        let reported = node_stream_state(&self.target).is_none_or(|state| {
            state.with(|state| match (&state.writable, &state.readable) {
                (Some(writable), _) => writable.side.error_emitted,
                (None, readable) => readable.as_ref().is_none_or(|readable| readable.side.error_emitted),
            })
        });
        if reported {
            node_stream_emit(&self.target, "error", vec![error]);
        } else {
            node_stream_error_or_destroy(&self.target, error, false);
        }
    }
}
fn node_readable_pipe(source: &NativeValue, target: NativeValue, options: &NativeValue) -> NativeValue {
    let state = node_stream_receiver(source, "_readableState");
    let ended = node_readable(&state, |readable| {
        readable.multi_await_drain |= readable.pipes.len() == 1;
        readable.pipes.push(target.clone());
        readable.end_emitted
    });
    let pipe = NodePipe {
        source: source.clone(),
        target: target.clone(),
        listeners: runtime::array_new(Vec::new()),
        cleaned: Default::default(),
    };
    for listener in [
        pipe.listener(|pipe, source, info| {
            let key = || runtime::string("hasUnpiped");
            if native_value_eq(&source, &pipe.source)
                && node_stream_truthy(&info)
                && matches!(native_value_get(info.clone(), key()), NativeValue::Boolean(false))
            {
                native_value_set(info, key(), NativeValue::Boolean(true));
                pipe.cleanup();
            }
        }),
        pipe.listener(|pipe, _, _| {
            node_stream_send(&pipe.target, "end", Vec::new());
        }),
        pipe.listener(|pipe, _, _| pipe.release()),
        pipe.listener(|pipe, _, _| {
            NodePipe::send(&pipe.target, "removeListener", "finish", pipe.get(NODE_PIPE_FINISH));
            pipe.release();
        }),
        pipe.listener(|pipe, _, _| {
            NodePipe::send(&pipe.target, "removeListener", "close", pipe.get(NODE_PIPE_CLOSE));
            pipe.release();
        }),
        pipe.listener(|pipe, error, _| pipe.failed(error)),
        pipe.listener(|pipe, chunk, _| pipe.data(chunk)),
        NativeValue::Undefined,
    ] {
        runtime::array_push(&pipe.listeners, listener);
    }
    let keep = node_stream_truthy(options)
        && matches!(native_value_get(options.clone(), runtime::string("end")), NativeValue::Boolean(false));
    let standard = NATIVE_PROCESS_STREAMS.with(|streams| {
        streams
            .borrow()
            .iter()
            .flatten()
            .any(|stream| native_value_eq(&NativeValue::Object(stream.clone()), &target))
    });
    let end = pipe.get(if keep || standard { NODE_PIPE_RELEASE } else { NODE_PIPE_END });
    if ended {
        node_stream_tick(move || node_stream_call(&end, Vec::new()));
    } else {
        NodePipe::send(source, "once", "end", end);
    }
    NodePipe::send(&target, "on", "unpipe", pipe.get(NODE_PIPE_UNPIPED));
    NodePipe::send(source, "on", "data", pipe.get(NODE_PIPE_DATA));
    let prepend = if node_stream_has(&target, "prependListener") { "prependListener" } else { "on" };
    NodePipe::send(&target, prepend, "error", pipe.get(NODE_PIPE_ERROR));
    NodePipe::send(&target, "once", "close", pipe.get(NODE_PIPE_CLOSE));
    NodePipe::send(&target, "once", "finish", pipe.get(NODE_PIPE_FINISH));
    node_stream_emit(&target, "pipe", vec![source.clone()]);
    if matches!(node_stream_member(&target, "writableNeedDrain"), NativeValue::Boolean(true)) {
        pipe.pause();
    } else if node_readable(&state, |readable| readable.flowing != Some(true)) {
        node_stream_send(source, "resume", Vec::new());
    }
    target
}
fn node_readable_unpipe(source: &NativeValue, target: NativeValue) {
    let state = node_stream_receiver(source, "_readableState");
    let all = !node_stream_truthy(&target);
    let (removed, pause) = node_readable(&state, |readable| {
        if readable.pipes.is_empty() {
            return (Vec::new(), false);
        }
        if all {
            return (std::mem::take(&mut readable.pipes), true);
        }
        match readable.pipes.iter().position(|pipe| native_value_eq(pipe, &target)) {
            Some(index) => (vec![readable.pipes.remove(index)], readable.pipes.is_empty()),
            None => (Vec::new(), false),
        }
    });
    if pause {
        node_stream_send(source, "pause", Vec::new());
    }
    for pipe in removed {
        let info = native_ordinary_object_construct(Vec::new())
            .clone_with([("hasUnpiped", NativeValue::Boolean(false))]);
        node_stream_emit(&pipe, "unpipe", vec![source.clone(), info]);
    }
}

fn node_readable_internal(name: &'static str, stream: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    match name {
        "function" => node_stream_function_call(&stream, args),
        _ => runtime::throw_type_error(format!("js-rust invariant: unknown stream function {name}")),
    }
}

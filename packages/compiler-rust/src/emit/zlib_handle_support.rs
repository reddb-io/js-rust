// Node's internal zlib binding (`zlib.createInflate()._handle`), the options
// of the zlib streams and functions, and `zlib.constants`.
struct NativeZlibState {
    handle: runtime::JsZlibHandle,
    props: runtime::Gc<NativeRecordData>,
    write_state: NativeValue,
    callback: NativeValue,
}

impl runtime::Trace for NativeZlibState {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        tracer.edge(&self.handle);
        tracer.edge(&self.props);
        self.write_state.trace_native(tracer);
        self.callback.trace_native(tracer);
    }
}

impl runtime::ClearEdges for NativeZlibState {
    fn clear_edges(&mut self) {
        self.write_state = NativeValue::Undefined;
        self.callback = NativeValue::Undefined;
    }
}

#[derive(Clone)]
enum NativeZlib {
    HandleClass,
    Handle(runtime::Gc<NativeZlibState>),
    Method(runtime::Gc<NativeZlibState>, u8),
}

impl NativeTrace for NativeZlib {
    fn trace_native(&self, tracer: &mut runtime::Tracer<'_>) {
        match self {
            NativeZlib::Handle(state) | NativeZlib::Method(state, _) => tracer.edge(state),
            NativeZlib::HandleClass => {}
        }
    }
}

const NATIVE_ZLIB_HANDLE_METHODS: [&str; 7] = ["write", "writeSync", "close", "init", "params", "reset", "jsref"];

thread_local! {
    static NATIVE_ZLIB_CONSTANTS_OBJECT: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}

fn native_zlib_constants() -> NativeValue {
    NATIVE_ZLIB_CONSTANTS_OBJECT.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                NativeValue::Object(runtime::Gc::new(NativeMap {
                    null_prototype: false,
                    symbol_properties: None,
                    entries: NATIVE_ZLIB_CONSTANTS
                        .iter()
                        .map(|(name, value)| (runtime::string(name), NativeValue::Number(*value)))
                        .collect(),
                    hash_index: NativeHashIndex::default(),
                }))
            })
            .clone()
    })
}

fn native_zlib_is_function(zlib: &NativeZlib) -> bool {
    !matches!(zlib, NativeZlib::Handle(_))
}

fn native_zlib_same(left: &NativeZlib, right: &NativeZlib) -> bool {
    match (left, right) {
        (NativeZlib::HandleClass, NativeZlib::HandleClass) => true,
        (NativeZlib::Handle(a), NativeZlib::Handle(b)) => a.ptr_eq(b),
        (NativeZlib::Method(a, i), NativeZlib::Method(b, j)) => a.ptr_eq(b) && i == j,
        _ => false,
    }
}

fn native_zlib_new_handle(mode: f64) -> NativeValue {
    let props = runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    });
    NativeValue::Zlib(NativeZlib::Handle(runtime::Gc::new(NativeZlibState {
        handle: runtime::zlib_handle_new(mode),
        props,
        write_state: NativeValue::Undefined,
        callback: NativeValue::Undefined,
    })))
}

/// A handle that is ready to work, as `new Zlib(mode)` and `init` leave it.
fn native_zlib_open_handle(
    settings: runtime::ZlibSettings,
    write_state: NativeValue,
    callback: NativeValue,
) -> NativeValue {
    let handle = native_zlib_new_handle(f64::from(settings.mode));
    if let NativeValue::Zlib(NativeZlib::Handle(state)) = &handle {
        let native = state.with(|data| data.handle.clone());
        runtime::zlib_handle_init(&native, settings);
        state.with_mut(|data| {
            data.write_state = write_state;
            data.callback = callback;
        });
    }
    handle
}

/// The options of the zlib streams and of the one-shot functions.
struct NativeZlibOptions {
    settings: runtime::ZlibSettings,
    chunk_size: f64,
    flush: f64,
    finish_flush: f64,
    max_output: f64,
    info: NativeValue,
    rejects_garbage: bool,
}
fn native_zlib_too_large(most: f64) -> ! {
    runtime::throw_range_error_code(
        format!("Cannot create a Buffer larger than {most} bytes"),
        "ERR_BUFFER_TOO_LARGE",
    )
}
fn native_zlib_out_of_range(name: &str, expected: &str, value: &NativeValue) -> ! {
    runtime::throw_range_error_code(
        format!(
            "The value of \"{name}\" is out of range. It must be {expected}. Received {}",
            native_util_inspect(std::slice::from_ref(value))
        ),
        "ERR_OUT_OF_RANGE",
    )
}
/// `validateFiniteNumber`: `None` for `undefined` and `NaN`.
fn native_zlib_finite(name: &str, value: &NativeValue) -> Option<f64> {
    match value {
        NativeValue::Undefined => None,
        NativeValue::Number(number) if number.is_nan() => None,
        NativeValue::Number(number) if number.is_finite() => Some(*number),
        NativeValue::Number(_) => native_zlib_out_of_range(name, "a finite number", value),
        _ => native_fs_invalid(name, "of type number", value),
    }
}
/// `checkRangesOrGetDefault`.
fn native_zlib_range(name: &str, value: &NativeValue, lower: f64, upper: f64) -> Option<f64> {
    let number = native_zlib_finite(name, value)?;
    if number < lower || number > upper {
        native_zlib_out_of_range(name, &format!(">= {lower} and <= {upper}"), value);
    }
    Some(number)
}
/// Checks the options in the order of Node.
fn native_zlib_options(mode: u8, options: &NativeValue) -> NativeZlibOptions {
    const LARGEST: f64 = 9_007_199_254_740_991.0;
    let mut checked = NativeZlibOptions {
        settings: runtime::ZlibSettings::new(mode),
        chunk_size: 16384.0,
        flush: 0.0,
        finish_flush: 4.0,
        max_output: LARGEST,
        info: NativeValue::Undefined,
        rejects_garbage: false,
    };
    if !native_value_test(options, "truthy") {
        return checked;
    }
    let option = |name: &str| native_value_get(options.clone(), runtime::string(name));
    let range = |name: &str, lower: f64, upper: f64| {
        native_zlib_range(&format!("options.{name}"), &option(name), lower, upper)
    };
    let settings = &mut checked.settings;
    let window = option("windowBits");
    let from_stream = matches!(window, NativeValue::Undefined | NativeValue::Null)
        || matches!(window, NativeValue::Number(0.0));
    if from_stream && matches!(mode, 2 | 4 | 7) {
        settings.window_bits = 0;
    } else {
        let smallest = if mode == 3 { 9.0 } else { 8.0 };
        // Raw deflate has no window of 256 bytes.
        let window = match window {
            NativeValue::Number(8.0) if mode == 5 => Some(9.0),
            window => native_zlib_range("options.windowBits", &window, smallest, 15.0),
        };
        settings.window_bits = window.map_or(15, |bits| bits as i32);
    }
    settings.level = range("level", -1.0, 9.0).map_or(-1, |level| level as i32);
    settings.mem_level = range("memLevel", 1.0, 9.0).map_or(8, |level| level as i32);
    settings.strategy = range("strategy", 0.0, 4.0).map_or(0, |strategy| strategy as i32);
    settings.dictionary = match option("dictionary") {
        NativeValue::Undefined => None,
        dictionary => Some(native_file_handle_bytes(dictionary.clone()).unwrap_or_else(|| {
            native_fs_invalid(
                "options.dictionary",
                "an instance of Buffer, TypedArray, DataView, or ArrayBuffer",
                &dictionary,
            )
        })),
    }
    .filter(|dictionary| runtime::bytes_len(dictionary) > 0.0);
    let chunk_size = option("chunkSize");
    if let Some(size) = native_zlib_finite("options.chunkSize", &chunk_size) {
        if size < 64.0 {
            native_zlib_out_of_range("options.chunkSize", ">= 64", &chunk_size);
        }
        checked.chunk_size = size;
    }
    checked.flush = range("flush", 0.0, 5.0).unwrap_or(0.0);
    checked.finish_flush = range("finishFlush", 0.0, 5.0).unwrap_or(4.0);
    checked.max_output = range("maxOutputLength", 1.0, LARGEST).unwrap_or(LARGEST);
    checked.info = option("info");
    checked.rejects_garbage = matches!(option("rejectGarbageAfterEnd"), NativeValue::Boolean(true));
    checked
}

fn native_zlib_construct(zlib: &NativeZlib, args: Vec<NativeValue>) -> Option<NativeValue> {
    match zlib {
        NativeZlib::HandleClass => {
            let mode = native_compare_number(args.first().unwrap_or(&NativeValue::Undefined));
            Some(native_zlib_new_handle(mode))
        }
        _ => None,
    }
}

fn native_zlib_get(zlib: &NativeZlib, key: &runtime::JsString) -> NativeValue {
    match zlib {
        NativeZlib::HandleClass => match key.well_formed_utf8().unwrap_or("") {
            "name" => NativeValue::String(runtime::string("Zlib")),
            "length" => NativeValue::Number(1.0),
            _ => NativeValue::Undefined,
        },
        NativeZlib::Handle(state) => {
            if let Some(value) = state.with(|data| {
                data.props.with(|props| props.entries.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()))
            }) {
                return value;
            }
            let name = key.well_formed_utf8().unwrap_or("");
            if name == "constructor" {
                return NativeValue::Zlib(NativeZlib::HandleClass);
            }
            match NATIVE_ZLIB_HANDLE_METHODS.iter().position(|method| *method == name) {
                Some(index) => NativeValue::Zlib(NativeZlib::Method(state.clone(), index as u8)),
                None => NativeValue::Undefined,
            }
        }
        NativeZlib::Method(_, index) => match key.well_formed_utf8().unwrap_or("") {
            "name" => NativeValue::String(runtime::string(NATIVE_ZLIB_HANDLE_METHODS[*index as usize])),
            _ => NativeValue::Undefined,
        },
    }
}

fn native_zlib_set(zlib: &NativeZlib, key: &runtime::JsString, value: &NativeValue) -> bool {
    let NativeZlib::Handle(state) = zlib else {
        return false;
    };
    let props = state.with(|data| data.props.clone());
    native_record_set(&props, key.clone(), value.clone());
    true
}

fn native_zlib_own_keys(zlib: &NativeZlib) -> Vec<runtime::JsString> {
    match zlib {
        NativeZlib::Handle(state) => state.with(|data| data.props.with(|props| props.entries.iter().map(|(name, _)| name.clone()).collect())),
        _ => Vec::new(),
    }
}

/// What a step of the codec ended with: the space it left goes to the state
/// that JavaScript reads, an error to `onerror`.
fn native_zlib_written(
    state: &runtime::Gc<NativeZlibState>,
    outcome: Result<(f64, f64), runtime::ZlibFailure>,
) -> bool {
    match outcome {
        Ok((output, input)) => {
            let write_state = state.with(|data| data.write_state.clone());
            native_value_set(write_state.clone(), runtime::string("0"), NativeValue::Number(output));
            native_value_set(write_state, runtime::string("1"), NativeValue::Number(input));
            true
        }
        Err(failure) => {
            let handle = NativeZlib::Handle(state.clone());
            let report = native_zlib_get(&handle, &runtime::string("onerror"));
            if native_value_is_function(&report) {
                let args = vec![
                    NativeValue::String(runtime::JsString::from(failure.message)),
                    NativeValue::Number(failure.errno),
                    NativeValue::String(runtime::string(failure.code)),
                ];
                native_value_call_with_this(report, NativeValue::Zlib(handle), args, "zlib onerror");
            }
            false
        }
    }
}

fn native_zlib_call(zlib: NativeZlib, args: Vec<NativeValue>) -> NativeValue {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let number = |index: usize| native_compare_number(&arg(index));
    let (state, index) = match zlib {
        NativeZlib::Method(state, index) => (state, index),
        NativeZlib::HandleClass => {
            runtime::throw_type_error("Class constructor Zlib cannot be invoked without 'new'".into())
        }
        NativeZlib::Handle(_) => runtime::throw_type_error("value is not a function".into()),
    };
    let handle = state.with(|data| data.handle.clone());
    match NATIVE_ZLIB_HANDLE_METHODS[index as usize] {
        "init" => {
            // init(windowBits, level, memLevel, strategy, writeState,
            //      processCallback, dictionary)
            let whole = |index: usize| number(index) as i32;
            let settings = runtime::ZlibSettings {
                window_bits: whole(0),
                level: whole(1),
                mem_level: whole(2),
                strategy: whole(3),
                dictionary: native_value_bytes(&arg(6)).filter(|bytes| runtime::bytes_len(bytes) > 0.0),
                // The handle keeps the mode it was created with.
                ..runtime::ZlibSettings::new(0)
            };
            runtime::zlib_handle_init(&handle, settings);
            state.with_mut(|data| {
                data.write_state = arg(4);
                data.callback = arg(5);
            });
        }
        name @ ("write" | "writeSync") => {
            // write(flush, in, in_off, in_len, out, out_off, out_len)
            let input = native_value_bytes(&arg(1)).unwrap_or_else(|| runtime::bytes_empty());
            let Some(output) = native_value_bytes(&arg(4)) else {
                runtime::throw_type_error("zlib handle output must be a Buffer".into());
            };
            let outcome = runtime::zlib_handle_write_sync(
                &handle, number(0), &input, number(2), number(3), &output, number(5), number(6),
            );
            if name == "writeSync" {
                native_zlib_written(&state, outcome);
                return NativeValue::Undefined;
            }
            runtime::async_work(|| (), move |_| {
                if native_zlib_written(&state, outcome) {
                    let callback = state.with(|data| data.callback.clone());
                    let handle = NativeValue::Zlib(NativeZlib::Handle(state));
                    native_value_call_with_this(callback, handle, Vec::new(), "zlib callback");
                }
            });
        }
        "params" => {
            if let Err(failure) = runtime::zlib_handle_params(&handle, number(0), number(1)) {
                native_zlib_written(&state, Err(failure));
            }
        }
        "close" => runtime::zlib_handle_close(&handle),
        "reset" => runtime::zlib_handle_reset(&handle),
        _ => {}
    }
    NativeValue::Undefined
}

// The brotli and zstd codecs are not ported (explicit refusals).
fn native_zlib_brotli_compress_refused(_options: NativeValue) -> NativeValue {
    runtime::throw_error_code("js-rust: zlib.createBrotliCompress streams are not ported".to_owned(), "JSR1031")
}

fn native_zlib_brotli_decompress_refused(_options: NativeValue) -> NativeValue {
    runtime::throw_error_code("js-rust: zlib.createBrotliDecompress streams are not ported".to_owned(), "JSR1031")
}

fn native_zlib_zstd_compress_refused(_options: NativeValue) -> NativeValue {
    runtime::throw_error_code("js-rust: zlib.createZstdCompress streams are not ported".to_owned(), "JSR1031")
}

fn native_zlib_zstd_decompress_refused(_options: NativeValue) -> NativeValue {
    runtime::throw_error_code("js-rust: zlib.createZstdDecompress streams are not ported".to_owned(), "JSR1031")
}

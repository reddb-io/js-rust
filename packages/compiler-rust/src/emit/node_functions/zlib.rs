fn native_zlib_input(value: &NativeValue, name: &str) -> runtime::JsBytes<u8> {
    match value {
        NativeValue::String(text) => runtime::buffer_from_string(text, &runtime::string("utf8")),
        value => native_file_handle_bytes(value.clone()).unwrap_or_else(|| {
            native_fs_invalid(
                name,
                "of type string or an instance of Buffer, TypedArray, DataView, or ArrayBuffer",
                value,
            )
        }),
    }
}

/// The codecs in the order of the modes of the native binding, from 1.
const NATIVE_ZLIB_CODECS: [(&str, &str); 7] = [
    ("deflate", "Deflate"),
    ("inflate", "Inflate"),
    ("gzip", "Gzip"),
    ("gunzip", "Gunzip"),
    ("deflateRaw", "DeflateRaw"),
    ("inflateRaw", "InflateRaw"),
    ("unzip", "Unzip"),
];

fn native_node_zlib_call(name: &str, _: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if name == "crc32" {
        let input = native_zlib_input(args.first().unwrap_or(&NativeValue::Undefined), "data");
        let start = match args.get(1) {
            None | Some(NativeValue::Undefined) => 0.0,
            Some(NativeValue::Number(value)) => *value,
            Some(value) => native_fs_invalid("value", "of type number", value),
        };
        return NativeValue::Number(runtime::zlib_crc32(&input, start));
    }
    if let Some(created) = name.strip_prefix("create")
        && let Some((_, class)) = NATIVE_ZLIB_CODECS.iter().find(|(_, class)| *class == created)
    {
        return native_zlib_stream(*class, args);
    }
    let operation = name.strip_suffix("Sync").unwrap_or(name);
    let Some(mode) = NATIVE_ZLIB_CODECS.iter().position(|(own, _)| *own == operation) else {
        native_host_unported("zlib", name);
    };
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let (mut options, mut callback) = (argument(1), argument(2));
    if operation == name && native_value_is_function(&options) {
        callback = std::mem::replace(&mut options, NativeValue::Undefined);
    }
    let options = native_zlib_options(mode as u8 + 1, &options);
    if native_value_test(&options.info, "truthy") {
        native_host_unported("zlib", &format!("{name} with the option info"));
    }
    if operation == name && !native_value_is_function(&callback) {
        native_fs_invalid("callback", "of type function", &callback);
    }
    let input = native_zlib_input(&argument(0), "buffer");
    let run = move || {
        let NativeZlibOptions { settings, finish_flush, max_output, .. } = options;
        match runtime::zlib_process(settings, &input, finish_flush as i32, max_output) {
            Ok(output) => native_bytes_value(output),
            Err(failure) => runtime::throw_error_code(failure.message, failure.code),
        }
    };
    if operation != name {
        return run();
    }
    runtime::async_work(run, move |outcome| {
        let args = match outcome {
            Ok(bytes) => vec![NativeValue::Null, bytes],
            Err(caught) => vec![native_caught(caught)],
        };
        native_value_call(callback, args, "zlib callback");
    });
    NativeValue::Undefined
}

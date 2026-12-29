// Node-style descriptor operations reached through erased JavaScript calls
// (`fs.open/read/write/close/fsync/mkdir` with a completion callback, and
// `fs.writeSync` with a string or buffer). A failure of a callback form is the
// error argument of its callback, which the event loop calls.
fn native_fs_number(value: Option<&NativeValue>, name: &str) -> f64 {
    match value {
        Some(NativeValue::Number(number)) => *number,
        _ => runtime::throw_type_error(format!("The \"{name}\" argument must be of type number")),
    }
}
fn native_fs_path(value: Option<&NativeValue>) -> runtime::JsString {
    match value {
        Some(NativeValue::String(path)) => path.clone(),
        _ => runtime::throw_type_error("The \"path\" argument must be of type string".into()),
    }
}
/// `fs.write(fd, buffer[, offset[, length[, position]]])`, with an options
/// object for the last three, or `fs.write(fd, string[, position[, encoding]])`.
fn native_fs_write_value(fd: f64, args: &[NativeValue]) -> f64 {
    let number = |value: Option<&NativeValue>| match value {
        Some(NativeValue::Number(number)) => Some(*number),
        _ => None,
    };
    let data = args.get(1).unwrap_or(&NativeValue::Undefined);
    if let NativeValue::String(text) = data {
        let encoding = match args.get(3) {
            Some(NativeValue::String(encoding)) => encoding.clone(),
            _ => runtime::string("utf8"),
        };
        let bytes = runtime::buffer_from_string(text, &encoding);
        let position = number(args.get(2)).unwrap_or(f64::NAN);
        return runtime::fs_write_sync(fd, &bytes, 0.0, runtime::bytes_len(&bytes), position);
    }
    let Some(bytes) = native_file_handle_bytes(data.clone()) else {
        native_fs_invalid(
            "buffer",
            "of type string or an instance of Buffer, TypedArray, or DataView",
            data,
        );
    };
    let (offset, length, position) = native_fs_window(&args[2..]);
    let offset = offset.unwrap_or(0.0);
    let length = length.unwrap_or_else(|| runtime::bytes_len(&bytes) - offset);
    runtime::fs_write_sync(fd, &bytes, offset, length, position.unwrap_or(f64::NAN))
}
/// The offset, length and position after a buffer, or an options object.
fn native_fs_window(args: &[NativeValue]) -> (Option<f64>, Option<f64>, Option<f64>) {
    let number = |value: NativeValue| match value {
        NativeValue::Number(number) => Some(number),
        NativeValue::BigInt(number) => native_value_string(NativeValue::BigInt(number)).to_utf8_lossy().parse().ok(),
        _ => None,
    };
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let first = argument(0);
    if native_promise_primitive(&first) || native_value_is_function(&first) {
        return (number(first), number(argument(1)), number(argument(2)));
    }
    let option = |name: &str| number(native_value_get(first.clone(), runtime::string(name)));
    (option("offset"), option("length"), option("position"))
}
/// `fs.read(fd[, buffer][, offset[, length[, position]]])`, where an options
/// object can stand for everything after `fd` or after the buffer.
fn native_fs_read_value(args: &[NativeValue]) -> Vec<NativeValue> {
    let fd = native_fs_number(args.first(), "fd");
    let second = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    let given = native_file_handle_bytes(second.clone());
    let (buffer, window) = if given.is_some() {
        (second, &args[2..])
    } else if native_promise_primitive(&second) {
        if !matches!(second, NativeValue::Undefined | NativeValue::Null) {
            native_fs_invalid("buffer", "an instance of Buffer, TypedArray, or DataView", &second);
        }
        (NativeValue::Undefined, &args[..0])
    } else {
        (native_value_get(second, runtime::string("buffer")), &args[1..])
    };
    let buffer = if matches!(buffer, NativeValue::Undefined) {
        native_bytes_value(runtime::buffer_alloc(16384.0))
    } else {
        buffer
    };
    let Some(bytes) = native_file_handle_bytes(buffer.clone()) else {
        native_fs_invalid("buffer", "an instance of Buffer, TypedArray, or DataView", &buffer);
    };
    let (offset, length, position) = native_fs_window(window);
    let offset = offset.unwrap_or(0.0);
    let length = length.unwrap_or_else(|| runtime::bytes_len(&bytes) - offset);
    let count = runtime::fs_read_sync(fd, &bytes, offset, length, position.unwrap_or(-1.0));
    vec![NativeValue::Number(count), buffer]
}
fn native_fs_sync_call(operation: &str, args: Vec<NativeValue>) -> NativeValue {
    match operation {
        "writeSync" => {
            let fd = native_fs_number(args.first(), "fd");
            NativeValue::Number(native_fs_write_value(fd, &args))
        }
        "fsyncSync" => {
            runtime::fs_fsync(native_fs_number(args.first(), "fd"));
            NativeValue::Undefined
        }
        _ => unreachable!("registered fs descriptor operation"),
    }
}
fn native_fs_operation(operation: &str, args: &[NativeValue]) -> Vec<NativeValue> {
    match operation {
        "close" => {
            runtime::fs_close(native_fs_number(args.first(), "fd"));
            vec![]
        }
        "fsync" => {
            runtime::fs_fsync(native_fs_number(args.first(), "fd"));
            vec![]
        }
        "open" => {
            let path = native_fs_path(args.first());
            let mode = native_fs_mode(args.get(2).unwrap_or(&NativeValue::Undefined), 438.0);
            let flags = match args.get(1) {
                Some(NativeValue::String(flags)) => flags.clone(),
                Some(NativeValue::Number(flags)) => {
                    return vec![NativeValue::Number(runtime::fs_open_numeric(&path, *flags, mode))];
                }
                _ => runtime::string("r"),
            };
            vec![NativeValue::Number(runtime::fs_open_mode(&path, &flags, mode))]
        }
        "write" => {
            let fd = native_fs_number(args.first(), "fd");
            let data = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            vec![NativeValue::Number(native_fs_write_value(fd, args)), data]
        }
        "writev" => {
            let fd = native_fs_number(args.first(), "fd");
            let buffers = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            // Read both specialized Buffer[] and erased arrays through the
            // same view. The callback receives the original array below.
            let views = native_array_to_dynamic(&buffers).and_then(|views| {
                runtime::array_values(&views)
                    .into_iter()
                    .map(native_file_handle_bytes)
                    .collect::<Option<Vec<_>>>()
            });
            let Some(views) = views else {
                native_fs_invalid("buffers", "an instance of ArrayBufferView[]", &buffers);
            };
            let whole = runtime::buffer_concat(&runtime::array_new(views));
            let position = native_fs_window(&[NativeValue::Undefined, NativeValue::Undefined, args.get(2).cloned().unwrap_or(NativeValue::Undefined)]).2;
            let length = runtime::bytes_len(&whole);
            let written = if length == 0.0 {
                0.0
            } else {
                runtime::fs_write_sync(fd, &whole, 0.0, length, position.unwrap_or(f64::NAN))
            };
            vec![NativeValue::Number(written), buffers]
        }
        "read" => native_fs_read_value(args),
        "stat" | "lstat" => {
            let path = native_fs_path(args.first());
            let stats = if operation == "stat" {
                runtime::fs_stat_sync(&path)
            } else {
                runtime::fs_lstat_sync(&path)
            };
            vec![native_box_stats_value(stats)]
        }
        "mkdir" => {
            let path = native_fs_path(args.first());
            let recursive = match args.get(1) {
                Some(options @ (NativeValue::Object(_) | NativeValue::Record(..))) => matches!(
                    native_value_get(options.clone(), runtime::string("recursive")),
                    NativeValue::Boolean(true)
                ),
                _ => false,
            };
            if recursive {
                runtime::fs_mkdir_recursive(&path);
            } else {
                runtime::fs_mkdir(&path);
            }
            vec![]
        }
        "readFile" => {
            // `readFile(path[, options], cb)` (ssh2's Cygwin agent socket):
            // a Buffer, or a string for an encoding option.
            let path = native_fs_path(args.first());
            let options = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            let (encoding, flag) = match &options {
                NativeValue::Undefined | NativeValue::Null => (NativeValue::Undefined, NativeValue::Undefined),
                NativeValue::String(_) => (options.clone(), NativeValue::Undefined),
                _ => (
                    native_value_get(options.clone(), runtime::string("encoding")),
                    native_value_get(options.clone(), runtime::string("flag")),
                ),
            };
            if !matches!(&flag, NativeValue::Undefined)
                && !matches!(&flag, NativeValue::String(flag) if flag == "r")
            {
                runtime::throw_error_code(
                    "js-rust: fs.readFile with a non-'r' flag is not ported".into(),
                    "JSR1031",
                );
            }
            match encoding {
                NativeValue::String(encoding) => {
                    vec![NativeValue::String(runtime::fs_read_file_encoded(&path, &encoding))]
                }
                NativeValue::Undefined | NativeValue::Null => {
                    let bytes = runtime::fs_read_file_bytes(&path);
                    vec![native_bytes_value(runtime::buffer_from_bytes(&bytes))]
                }
                _ => runtime::throw_error_code(
                    "js-rust: fs.readFile with a non-string encoding option is not ported".into(),
                    "JSR1031",
                ),
            }
        }
        _ => native_fs_value_operation(operation, args),
    }
}
fn native_fs_node_call(operation: &'static str, mut args: Vec<NativeValue>) -> NativeValue {
    let callback = args.pop().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {
        runtime::throw_type_error("The \"cb\" argument must be of type function".into());
    }
    runtime::async_work(
        move || native_fs_operation(operation, &args),
        move |outcome| {
            let args = match outcome {
                Ok(results) => std::iter::once(NativeValue::Null).chain(results).collect(),
                Err(caught) => vec![native_caught(caught)],
            };
            native_value_call(callback, args, "callback");
        },
    );
    NativeValue::Undefined
}
fn native_fs_callback_open(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("open", runtime::array_values(args))
}
fn native_fs_callback_write(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("write", runtime::array_values(args))
}
fn native_fs_callback_close(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("close", runtime::array_values(args))
}
fn native_fs_callback_fsync(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("fsync", runtime::array_values(args))
}
fn native_fs_callback_mkdir(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("mkdir", runtime::array_values(args))
}
#[allow(dead_code)]
fn native_fs_callback_stat(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("stat", runtime::array_values(args))
}
#[allow(dead_code)]
fn native_fs_callback_lstat(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("lstat", runtime::array_values(args))
}
#[allow(dead_code)]
fn native_fs_callback_read_file(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_node_call("readFile", runtime::array_values(args))
}
fn native_fs_dynamic_write_sync(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_sync_call("writeSync", runtime::array_values(args))
}
fn native_fs_dynamic_fsync_sync(args: &runtime::JsArray<NativeValue>) -> NativeValue {
    native_fs_sync_call("fsyncSync", runtime::array_values(args))
}

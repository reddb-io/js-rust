// `fs.ReadStream` and `fs.WriteStream`, after lib/internal/fs/streams.js of
// Node 24. The public fields are ordinary properties of the stream.

/// What a file stream of Node keeps under symbols.
struct NodeFile {
    /// `options.fs`; the native operations otherwise.
    operations: Option<NativeValue>,
    busy: bool,
    /// The error and callback of a close that waits for a running operation.
    closing: Option<(NativeValue, NativeValue)>,
}
impl NodeFile {
    fn values(&self) -> impl Iterator<Item = &NativeValue> {
        let closing = self.closing.iter().flat_map(|(error, callback)| [error, callback]);
        self.operations.iter().chain(closing)
    }
}
fn node_file<R>(stream: &NativeValue, read: impl FnOnce(&mut NodeFile) -> R) -> Option<R> {
    node_stream_state(stream)?.with_mut(|state| state.file.as_mut().map(read))
}
fn node_file_number(stream: &NativeValue, name: &str) -> Option<f64> {
    match node_stream_member(stream, name) {
        NativeValue::Number(value) => Some(value),
        _ => None,
    }
}
fn node_file_set(stream: &NativeValue, name: &str, value: NativeValue) {
    native_value_set(stream.clone(), runtime::string(name), value);
}

/// `validateInteger(value, name, 0)`.
fn node_file_offset(name: &str, value: &NativeValue) -> f64 {
    let NativeValue::Number(offset) = value else {
        native_fs_invalid(name, "of type number", value);
    };
    let expected = if offset.fract() != 0.0 || !offset.is_finite() {
        "an integer"
    } else if !(0.0..=9_007_199_254_740_991.0).contains(offset) {
        ">= 0 && <= 9007199254740991"
    } else {
        return *offset;
    };
    node_file_out_of_range(name, expected, value)
}
fn node_file_out_of_range(name: &str, expected: &str, value: &NativeValue) -> ! {
    runtime::throw_range_error_code(
        format!(
            "The value of \"{name}\" is out of range. It must be {expected}. Received {}",
            native_util_inspect(std::slice::from_ref(value))
        ),
        "ERR_OUT_OF_RANGE",
    )
}

fn native_file_stream_construct(kind: NodeStreamKind, stream: &NativeValue, args: &[NativeValue]) {
    let given = node_stream_argument(args, 1);
    // `copyObject(getOptions(options))`.
    let options = native_ordinary_object_construct(Vec::new());
    match &given {
        NativeValue::Undefined | NativeValue::Null => {}
        given if native_value_is_function(given) => {}
        NativeValue::String(_) => {
            native_fs_encoding(Some(&given));
            native_value_set(options.clone(), runtime::string("encoding"), given.clone());
        }
        given if native_promise_primitive(given) => {
            native_fs_invalid("options", "one of type string or object", given)
        }
        given => {
            if let NativeValue::Array(keys) = native_for_in_keys(given.clone()) {
                for key in runtime::array_values(&keys) {
                    let key = native_value_string(key);
                    let value = native_value_get(given.clone(), key.clone());
                    native_value_set(options.clone(), key, value);
                }
            }
            if node_stream_truthy(&native_value_get(options.clone(), runtime::string("encoding"))) {
                native_fs_encoding(Some(&options));
            }
        }
    }
    let option = |name: &str| native_value_get(options.clone(), runtime::string(name));
    let configure = |name: &str, value: NativeValue| {
        native_value_set(options.clone(), runtime::string(name), value);
    };
    let absent = |value: &NativeValue| matches!(value, NativeValue::Undefined | NativeValue::Null);
    let reads = kind == NodeStreamKind::ReadStream;
    if !reads {
        configure("decodeStrings", NativeValue::Boolean(true));
    } else if matches!(option("highWaterMark"), NativeValue::Undefined) {
        configure("highWaterMark", NativeValue::Number(65536.0));
    }
    let operations = Some(option("fs")).filter(node_stream_truthy);
    let require = |name: &str| {
        let Some(operations) = &operations else { return };
        let function = native_value_get(operations.clone(), runtime::string(name));
        if !native_value_is_function(&function) {
            native_fs_invalid(&format!("options.fs.{name}"), "of type function", &function);
        }
    };
    match option("fd") {
        fd if absent(&fd) => {
            node_file_set(stream, "fd", NativeValue::Null);
            require("open");
            let path = match node_stream_argument(args, 0) {
                NativeValue::Url(url) => NativeValue::String(runtime::url_file_url_to_path(&url)),
                path => path,
            };
            let or = |value: NativeValue, default: NativeValue| {
                if matches!(value, NativeValue::Undefined) { default } else { value }
            };
            node_file_set(stream, "path", path.clone());
            node_file_set(stream, "flags", or(option("flags"), node_stream_text(if reads { "r" } else { "w" })));
            node_file_set(stream, "mode", or(option("mode"), NativeValue::Number(438.0)));
            native_fs_text(Some(&path), "path");
        }
        NativeValue::Number(fd) => {
            let fd = node_file_offset("fd", &NativeValue::Number(fd));
            if fd > 2_147_483_647.0 {
                node_file_out_of_range("fd", ">= 0 && <= 2147483647", &NativeValue::Number(fd));
            }
            node_file_set(stream, "fd", NativeValue::Number(fd));
        }
        fd if native_promise_primitive(&fd) || native_value_is_function(&fd) => {
            native_fs_invalid("options.fd", "of type number or an instance of FileHandle", &fd)
        }
        _ => node_stream_unported("a file stream over a FileHandle"),
    }
    let closes = match option("autoClose") {
        NativeValue::Undefined => NativeValue::Boolean(true),
        closes => closes,
    };
    configure("autoDestroy", closes.clone());
    if reads {
        require("read");
    } else {
        let has = |name: &str| {
            let given = operations.as_ref().map(|own| native_value_get(own.clone(), runtime::string(name)));
            given.as_ref().is_none_or(node_stream_truthy)
        };
        let (write, writev) = (has("write"), has("writev"));
        if !write && !writev {
            require("write");
        }
        for (name, present, hook) in [("write", write, "_write"), ("writev", writev, "_writev")] {
            if present {
                require(name);
            } else {
                node_file_set(stream, hook, NativeValue::Null);
            }
        }
    }
    if node_stream_truthy(&closes) {
        require("close");
    }
    if !reads {
        let flush = match option("flush") {
            flush if absent(&flush) => NativeValue::Boolean(false),
            flush @ NativeValue::Boolean(_) => {
                require("fsync");
                flush
            }
            flush => native_fs_invalid("options.flush", "of type boolean", &flush),
        };
        node_file_set(stream, "flush", flush);
    }
    let start = option("start");
    node_file_set(stream, "start", start.clone());
    let end = option("end");
    if reads {
        node_file_set(stream, "end", end.clone());
    }
    node_file_set(stream, "pos", NativeValue::Undefined);
    node_file_set(stream, if reads { "bytesRead" } else { "bytesWritten" }, NativeValue::Number(0.0));
    let start = (!matches!(start, NativeValue::Undefined)).then(|| node_file_offset("start", &start));
    if let Some(start) = start {
        node_file_set(stream, "pos", NativeValue::Number(start));
    }
    if reads {
        match end {
            NativeValue::Undefined => node_file_set(stream, "end", NativeValue::Number(f64::INFINITY)),
            NativeValue::Number(end) if end == f64::INFINITY => {}
            end => {
                let end = node_file_offset("end", &end);
                if let Some(start) = start.filter(|start| *start > end) {
                    let expected = format!("<= \"end\" (here: {end})");
                    node_file_out_of_range("start", &expected, &NativeValue::Number(start));
                }
            }
        }
    }
    node_stream_construct(kind, stream, options.clone());
    if let Some(state) = node_stream_state(stream) {
        state.with_mut(|state| state.file = Some(NodeFile { operations, busy: false, closing: None }));
    }
    let encoding = option("encoding");
    if !reads && node_stream_truthy(&encoding) {
        node_stream_send(stream, "setDefaultEncoding", vec![encoding]);
    }
}

/// Starts a file operation and calls back as the `fs` function does.
fn node_file_operation(
    stream: &NativeValue,
    name: &'static str,
    mut args: Vec<NativeValue>,
    values: Vec<NativeValue>,
    done: impl Fn(&NativeValue, NativeValue, NativeValue) + 'static,
) {
    let mut held = values;
    held.push(stream.clone());
    let own = stream.clone();
    args.push(node_stream_function(held, move |args| {
        done(&own, node_stream_argument(&args, 0), node_stream_argument(&args, 1));
        NativeValue::Undefined
    }));
    match node_file(stream, |file| file.operations.clone()).flatten() {
        Some(operations) => {
            node_stream_send(&operations, name, args);
        }
        None => {
            native_fs_node_call(name, args);
        }
    }
}
fn node_file_open(stream: &NativeValue, callback: NativeValue) {
    if node_file_number(stream, "fd").is_some() {
        node_stream_call(&callback, Vec::new());
        return;
    }
    let open = node_stream_member(stream, "open");
    if !matches!(open, NativeValue::Host("ReadStream.prototype" | "WriteStream.prototype", "open")) {
        // A program that replaced `open` reports through the events it emits.
        let emit = node_stream_member(stream, "emit");
        let (own, original) = (stream.clone(), emit.clone());
        let held = vec![stream.clone(), emit, callback.clone()];
        let watching = node_stream_function(held, move |args| {
            let event = node_stream_argument(&args, 0);
            let is = |name: &str| matches!(&event, NativeValue::String(event) if event == name);
            if is("open") {
                node_file_set(&own, "emit", original.clone());
                node_stream_call(&callback, Vec::new());
            } else if is("error") {
                node_file_set(&own, "emit", original.clone());
                node_stream_call(&callback, vec![node_stream_argument(&args, 1)]);
                return NativeValue::Undefined;
            }
            native_value_call_with_this(original.clone(), own.clone(), args, "emit")
        });
        node_file_set(stream, "emit", watching);
        node_stream_send(stream, "open", Vec::new());
        return;
    }
    let args = ["path", "flags", "mode"].map(|name| node_stream_member(stream, name));
    let ready = callback.clone();
    node_file_operation(stream, "open", args.into(), vec![callback], move |stream, error, fd| {
        if node_stream_truthy(&error) {
            node_stream_call(&ready, vec![error]);
            return;
        }
        node_file_set(stream, "fd", fd.clone());
        node_stream_call(&ready, Vec::new());
        node_stream_emit(stream, "open", vec![fd]);
        node_stream_emit(stream, "ready", Vec::new());
    });
}
fn node_file_busy(stream: &NativeValue, busy: bool) {
    node_file(stream, |file| file.busy = busy);
}
/// An operation ended: a close that waited for it can run.
fn node_file_idle(stream: &NativeValue, error: NativeValue) {
    if let Some((known, callback)) = node_file(stream, |file| file.closing.take()).flatten() {
        node_file_close(stream, if node_stream_truthy(&known) { known } else { error }, callback);
    }
}
fn node_file_destroy(stream: &NativeValue, error: NativeValue, callback: NativeValue) {
    let waits = node_file(stream, |file| {
        if file.busy {
            file.closing = Some((error.clone(), callback.clone()));
        }
        file.busy
    });
    if waits != Some(true) {
        node_file_close(stream, error, callback);
    }
}
fn node_file_close(stream: &NativeValue, error: NativeValue, callback: NativeValue) {
    let fd = node_stream_member(stream, "fd");
    if !node_stream_truthy(&fd) {
        node_stream_call(&callback, vec![error]);
        return;
    }
    let close = |stream: &NativeValue, fd: NativeValue, error: NativeValue, callback: NativeValue| {
        let held = vec![error.clone(), callback.clone()];
        node_file_operation(stream, "close", vec![fd], held, move |_, failed, _| {
            let error = if node_stream_truthy(&failed) { failed } else { error.clone() };
            node_stream_call(&callback, vec![error]);
        });
        node_file_set(stream, "fd", NativeValue::Null);
    };
    if node_stream_truthy(&node_stream_member(stream, "flush")) {
        let held = vec![error.clone(), callback.clone()];
        node_file_operation(stream, "fsync", vec![fd.clone()], held, move |stream, failed, _| {
            let error = if node_stream_truthy(&error) { error.clone() } else { failed };
            close(stream, fd.clone(), error, callback.clone());
        });
        return;
    }
    close(stream, fd, error, callback);
}

fn node_file_read(stream: &NativeValue, size: NativeValue) {
    let NativeValue::Number(size) = size else { return };
    let position = node_file_number(stream, "pos");
    let from = position.or_else(|| node_file_number(stream, "bytesRead")).unwrap_or(0.0);
    let end = node_file_number(stream, "end").unwrap_or(f64::INFINITY);
    let size = size.min(end - from + 1.0);
    if size <= 0.0 {
        node_stream_send(stream, "push", vec![NativeValue::Null]);
        return;
    }
    let buffer = native_bytes_value(runtime::buffer_alloc(size));
    node_file_busy(stream, true);
    let args = vec![
        node_stream_member(stream, "fd"),
        buffer.clone(),
        NativeValue::Number(0.0),
        NativeValue::Number(size),
        position.map_or(NativeValue::Undefined, NativeValue::Number),
    ];
    node_file_operation(stream, "read", args, vec![buffer.clone()], move |stream, error, count| {
        node_file_busy(stream, false);
        if node_stream_truthy(&node_stream_member(stream, "destroyed")) {
            node_file_idle(stream, error);
            return;
        }
        if node_stream_truthy(&error) {
            node_stream_error_or_destroy(stream, error, false);
            return;
        }
        let count = match count {
            NativeValue::Number(count) if count > 0.0 => count,
            _ => {
                node_stream_send(stream, "push", vec![NativeValue::Null]);
                return;
            }
        };
        for name in ["pos", "bytesRead"] {
            if let Some(value) = node_file_number(stream, name) {
                node_file_set(stream, name, NativeValue::Number(value + count));
            }
        }
        // A short read does not keep the whole buffer alive.
        let chunk = match native_value_bytes(&buffer) {
            Some(bytes) if count != size => {
                native_bytes_value(runtime::buffer_from_bytes(&runtime::bytes_slice(&bytes, 0.0, count, true)))
            }
            _ => buffer.clone(),
        };
        node_stream_send(stream, "push", vec![chunk]);
    });
}

/// `writeAll` and `writevAll`: writes until every byte went out.
fn node_file_write_all(
    stream: &NativeValue,
    vector: bool,
    data: NativeValue,
    size: f64,
    position: Option<f64>,
    done: NativeValue,
    retries: u32,
) {
    let mut args = vec![node_stream_member(stream, "fd"), data.clone()];
    if !vector {
        args.extend([NativeValue::Number(0.0), NativeValue::Number(size)]);
    }
    args.push(position.map_or(NativeValue::Undefined, NativeValue::Number));
    let name = if vector { "writev" } else { "write" };
    let held = vec![data.clone(), done.clone()];
    node_file_operation(stream, name, args, held, move |stream, error, count| {
        let retry = node_stream_truthy(&error)
            && matches!(native_value_get(error.clone(), runtime::string("code")), NativeValue::String(code) if code == "EAGAIN");
        let (error, count) = match count {
            _ if retry => (NativeValue::Null, 0.0),
            NativeValue::Number(count) => (error, count),
            _ => (error, 0.0),
        };
        let failed = node_stream_truthy(&error);
        if failed || node_stream_truthy(&node_stream_member(stream, "destroyed")) {
            let error = if failed {
                error
            } else {
                let message = format!("Cannot call {name} after a stream was destroyed");
                node_stream_error("Error", &message, "ERR_STREAM_DESTROYED")
            };
            node_file_written(stream, &done, error);
            return;
        }
        if let Some(written) = node_file_number(stream, "bytesWritten") {
            node_file_set(stream, "bytesWritten", NativeValue::Number(written + count));
        }
        let retries = if count > 0.0 { 0 } else { retries + 1 };
        let left = size - count;
        if retries > 5 {
            let message = format!("A system error occurred: {name} failed");
            node_file_written(stream, &done, node_stream_error("Error", &message, "ERR_SYSTEM_ERROR"));
        } else if left > 0.0 {
            let whole = match &data {
                NativeValue::Array(chunks) => node_stream_join(runtime::array_values(chunks), false),
                data => data.clone(),
            };
            let rest = node_stream_slice(&whole, count, size);
            let rest = if vector { node_stream_array(vec![rest]) } else { rest };
            let position = position.map(|position| position + count);
            node_file_write_all(stream, vector, rest, left, position, done.clone(), retries);
        } else {
            node_file_written(stream, &done, NativeValue::Undefined);
        }
    });
}
fn node_file_written(stream: &NativeValue, done: &NativeValue, error: NativeValue) {
    node_file_busy(stream, false);
    let destroyed = node_stream_truthy(&node_stream_member(stream, "destroyed"));
    node_stream_call(done, vec![error.clone()]);
    if destroyed {
        node_file_idle(stream, error);
    }
}
fn node_file_write(stream: &NativeValue, data: NativeValue, vector: bool, callback: NativeValue) {
    let chunks = match &data {
        NativeValue::Array(writes) if vector => runtime::array_values(writes)
            .into_iter()
            .map(|write| native_value_get(write, runtime::string("chunk")))
            .collect(),
        data => vec![data.clone()],
    };
    let size = chunks.iter().map(|chunk| node_stream_chunk_length(false, chunk)).sum::<f64>();
    let data = if vector { node_stream_array(chunks) } else { data };
    let position = node_file_number(stream, "pos");
    node_file_busy(stream, true);
    node_file_write_all(stream, vector, data, size, position, callback, 0);
    if let Some(position) = position {
        node_file_set(stream, "pos", NativeValue::Number(position + size));
    }
}

fn node_file_stream_call(
    owner: &'static str,
    name: &'static str,
    stream: &NativeValue,
    args: &[NativeValue],
) -> NativeValue {
    let argument = |index: usize| node_stream_argument(args, index);
    let reads = owner == "ReadStream.prototype";
    match name {
        // Deprecated and without effect.
        "open" => {}
        "_construct" => node_file_open(stream, argument(0)),
        "_read" => node_file_read(stream, argument(0)),
        "_write" => node_file_write(stream, argument(0), false, argument(2)),
        "_writev" => node_file_write(stream, argument(0), true, argument(1)),
        "_destroy" => node_file_destroy(stream, argument(0), argument(1)),
        "destroySoon" => return node_stream_send(stream, "end", args.to_vec()),
        "close" if reads => {
            if native_value_is_function(&argument(0)) {
                native_node_stream_finished(stream, &NativeValue::Undefined, argument(0));
            }
            node_stream_send(stream, "destroy", Vec::new());
        }
        "close" => {
            let callback = argument(0);
            if node_stream_truthy(&callback) {
                if node_stream_truthy(&node_stream_member(stream, "closed")) {
                    node_stream_tick(move || node_stream_call(&callback, Vec::new()));
                    return NativeValue::Undefined;
                }
                node_stream_send(stream, "on", vec![node_stream_text("close"), callback]);
            }
            if !node_stream_truthy(&node_stream_member(stream, "autoClose")) {
                let destroy = node_stream_member(stream, "destroy");
                node_stream_send(stream, "on", vec![node_stream_text("finish"), destroy]);
            }
            node_stream_send(stream, "end", Vec::new());
        }
        _ => node_stream_unported(&format!("{owner}.{name}")),
    }
    NativeValue::Undefined
}
/// `autoClose` and `pending`.
fn node_file_get(state: &NodeStreamRef, stream: &NativeValue, name: &str) -> NativeValue {
    if name == "pending" {
        return NativeValue::Boolean(matches!(node_stream_member(stream, "fd"), NativeValue::Null));
    }
    NativeValue::Boolean(node_stream_any(state, |side| side.auto_destroy))
}

/// `fs.createReadStream` and `fs.createWriteStream`.
fn native_file_stream(kind: &'static str, args: Vec<NativeValue>) -> NativeValue {
    node_stream_new(kind, args)
}

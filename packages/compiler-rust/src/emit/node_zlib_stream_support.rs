// The streams of `zlib`, after lib/zlib.js of Node 24. The native binding is
// their `_handle`, and what Node keeps in underscored fields are ordinary
// properties: packages that compress synchronously work on them.

/// What Node keeps under symbols, and on the handle while it works.
struct NodeZlib {
    chunk: NativeValue,
    callback: NativeValue,
    error: NativeValue,
    flush: f64,
    offset: f64,
    input_space: f64,
    output_space: f64,
}
impl NodeZlib {
    fn values(&self) -> impl Iterator<Item = &NativeValue> {
        [&self.chunk, &self.callback, &self.error].into_iter()
    }
}
fn node_zlib<R>(stream: &NativeValue, read: impl FnOnce(&mut NodeZlib) -> R) -> R {
    node_stream_state(stream)
        .and_then(|state| state.with_mut(|state| state.zlib.as_mut().map(read)))
        .unwrap_or_else(|| runtime::throw_type_error("Illegal invocation".into()))
}
fn node_zlib_field(stream: &NativeValue, name: &str) -> f64 {
    node_file_number(stream, name).unwrap_or(0.0)
}
fn node_zlib_length(chunk: &NativeValue) -> f64 {
    native_value_bytes(chunk).map_or(0.0, |bytes| runtime::bytes_len(&bytes))
}

impl NodeStreamKind {
    /// The mode of the native binding.
    fn codec(self) -> Option<u8> {
        Some(match self {
            Self::Deflate => 1,
            Self::Inflate => 2,
            Self::Gzip => 3,
            Self::Gunzip => 4,
            Self::DeflateRaw => 5,
            Self::InflateRaw => 6,
            Self::Unzip => 7,
            _ => return None,
        })
    }
}

fn native_zlib_stream_construct(kind: NodeStreamKind, stream: &NativeValue, args: &[NativeValue]) {
    let Some(mode) = kind.codec() else {
        node_stream_unported("the base class of the zlib streams");
    };
    let given = node_stream_argument(args, 0);
    let options = native_zlib_options(mode, &given);
    let write_state = node_stream_array(vec![NativeValue::Number(0.0), NativeValue::Number(0.0)]);
    node_file_set(stream, "_writeState", write_state.clone());
    let own = stream.clone();
    let processed = node_stream_function(vec![stream.clone()], move |_| {
        node_zlib_processed(&own);
        NativeValue::Undefined
    });
    let settings = options.settings;
    let (level, strategy) = (settings.level, settings.strategy);
    let handle = native_zlib_open_handle(settings, write_state, processed);

    let base = native_ordinary_object_construct(Vec::new());
    node_file_set(&base, "autoDestroy", NativeValue::Boolean(true));
    if node_stream_truthy(&given) {
        for key in native_value_own_keys(&given) {
            let value = native_value_get(given.clone(), key.clone());
            native_value_set(base.clone(), key, value);
        }
        node_file_set(&base, "encoding", NativeValue::Null);
        for name in ["objectMode", "writableObjectMode"] {
            node_file_set(&base, name, NativeValue::Boolean(false));
        }
    }
    node_stream_construct(kind, stream, base);
    if let Some(state) = node_stream_state(stream) {
        state.with_mut(|state| {
            state.zlib = Some(NodeZlib {
                chunk: NativeValue::Null,
                callback: NativeValue::Undefined,
                error: NativeValue::Null,
                flush: 0.0,
                offset: 0.0,
                input_space: 0.0,
                output_space: 0.0,
            });
        });
    }
    let own = stream.clone();
    let failed = node_stream_function(vec![stream.clone()], move |args| {
        // There is no way to recover from an error of the codec.
        let error = node_stream_error(
            "Error",
            &native_value_string(node_stream_argument(&args, 0)).to_utf8_lossy(),
            &native_value_string(node_stream_argument(&args, 2)).to_utf8_lossy(),
        );
        node_stream_send(&own, "destroy", vec![error.clone()]);
        node_zlib(&own, |zlib| zlib.error = error);
        NativeValue::Undefined
    });
    node_file_set(&handle, "onerror", failed);
    let number = NativeValue::Number;
    let fields = [
        ("bytesWritten", number(0.0)),
        ("_handle", handle),
        ("_outBuffer", node_zlib_buffer(options.chunk_size)),
        ("_outOffset", number(0.0)),
        ("_chunkSize", number(options.chunk_size)),
        ("_defaultFlushFlag", number(options.flush)),
        ("_finishFlushFlag", number(options.finish_flush)),
        ("_defaultFullFlushFlag", number(3.0)),
        ("_info", options.info),
        ("_maxOutputLength", number(options.max_output)),
        ("_rejectGarbageAfterEnd", NativeValue::Boolean(options.rejects_garbage)),
        ("_level", number(f64::from(level))),
        ("_strategy", number(f64::from(strategy))),
        ("_mode", number(f64::from(mode))),
    ];
    for (name, value) in fields {
        node_file_set(stream, name, value);
    }
}
fn node_zlib_buffer(size: f64) -> NativeValue {
    native_bytes_value(runtime::buffer_alloc(size))
}

/// Hands what is left of the chunk to the codec.
fn node_zlib_write(stream: &NativeValue, output_space: f64) {
    let handle = node_stream_member(stream, "_handle");
    if !node_stream_truthy(&handle) {
        return;
    }
    let (flush, chunk, offset, input_space) = node_zlib(stream, |zlib| {
        (zlib.flush, zlib.chunk.clone(), zlib.offset, zlib.input_space)
    });
    node_stream_send(&handle, "write", vec![
        NativeValue::Number(flush),
        chunk,
        NativeValue::Number(offset),
        NativeValue::Number(input_space),
        node_stream_member(stream, "_outBuffer"),
        node_stream_member(stream, "_outOffset"),
        NativeValue::Number(output_space),
    ]);
}
fn node_zlib_process(stream: &NativeValue, chunk: NativeValue, flush: f64, callback: NativeValue) {
    if !node_stream_truthy(&node_stream_member(stream, "_handle")) {
        node_stream_tick(move || node_stream_call(&callback, Vec::new()));
        return;
    }
    let output_space = node_zlib_field(stream, "_chunkSize") - node_zlib_field(stream, "_outOffset");
    node_zlib(stream, |zlib| {
        zlib.input_space = node_zlib_length(&chunk);
        zlib.chunk = chunk;
        zlib.callback = callback;
        zlib.output_space = output_space;
        zlib.offset = 0.0;
        zlib.flush = flush;
    });
    node_zlib_write(stream, output_space);
}
/// `processCallback`: the codec consumed input and produced output.
fn node_zlib_processed(stream: &NativeValue) {
    let destroyed = || node_stream_truthy(&node_stream_member(stream, "destroyed"));
    let finish = || {
        let callback = node_zlib(stream, |zlib| {
            zlib.chunk = NativeValue::Null;
            std::mem::replace(&mut zlib.callback, NativeValue::Undefined)
        });
        node_stream_call(&callback, Vec::new());
    };
    if destroyed() {
        return finish();
    }
    let state = node_stream_member(stream, "_writeState");
    let (output_left, input_left) = (node_zlib_field(&state, "0"), node_zlib_field(&state, "1"));
    let (consumed, have) = node_zlib(stream, |zlib| {
        (zlib.input_space - input_left, zlib.output_space - output_left)
    });
    let total = node_zlib_field(stream, "bytesWritten") + consumed;
    node_file_set(stream, "bytesWritten", NativeValue::Number(total));
    let chunk_size = node_zlib_field(stream, "_chunkSize");
    let mut full = false;
    if have > 0.0 {
        let offset = node_zlib_field(stream, "_outOffset");
        let output = node_stream_slice(&node_stream_member(stream, "_outBuffer"), offset, offset + have);
        node_file_set(stream, "_outOffset", NativeValue::Number(offset + have));
        full = !node_stream_truthy(&node_stream_send(stream, "push", vec![output]));
    }
    if destroyed() {
        return finish();
    }
    if output_left == 0.0 || node_zlib_field(stream, "_outOffset") >= chunk_size {
        node_zlib(stream, |zlib| zlib.output_space = chunk_size);
        node_file_set(stream, "_outOffset", NativeValue::Number(0.0));
        node_file_set(stream, "_outBuffer", node_zlib_buffer(chunk_size));
    }
    if output_left == 0.0 {
        // The codec has more to write.
        node_zlib(stream, |zlib| {
            zlib.offset += consumed;
            zlib.input_space = input_left;
        });
        if !full {
            return node_zlib_write(stream, chunk_size);
        }
        // It goes on when the reader asks for more.
        let original = node_stream_member(stream, "_read");
        let (own, held) = (stream.clone(), vec![stream.clone(), original.clone()]);
        let read = node_stream_function(held, move |args| {
            node_file_set(&own, "_read", original.clone());
            node_zlib_write(&own, chunk_size);
            node_stream_send(&own, "_read", args)
        });
        node_file_set(stream, "_read", read);
        return;
    }
    if input_left > 0.0 {
        // The compressed stream ended before its input did.
        if node_stream_truthy(&node_stream_member(stream, "_rejectGarbageAfterEnd")) {
            let error = node_stream_error(
                "TypeError",
                "Trailing junk found after the end of the compressed stream",
                "ERR_TRAILING_JUNK_AFTER_STREAM_END",
            );
            node_stream_send(stream, "destroy", vec![error.clone()]);
            let callback = node_zlib(stream, |zlib| zlib.callback.clone());
            return node_stream_call(&callback, vec![error]);
        }
        node_stream_send(stream, "push", vec![NativeValue::Null]);
    }
    finish();
}
/// `processChunkSync`: the output of one chunk, after which the stream closes.
fn node_zlib_process_now(stream: &NativeValue, chunk: NativeValue, flush: f64) -> NativeValue {
    let handle = node_stream_member(stream, "_handle");
    let state = node_stream_member(stream, "_writeState");
    let chunk_size = node_zlib_field(stream, "_chunkSize");
    let mut buffer = node_stream_member(stream, "_outBuffer");
    let mut offset = node_zlib_field(stream, "_outOffset");
    let mut output_space = chunk_size - offset;
    let mut input_space = node_zlib_length(&chunk);
    let (mut start, mut total) = (0.0, 0.0);
    let mut produced = Vec::new();
    let nop = NativeValue::Host("internal/streams", "nop");
    node_stream_send(stream, "on", vec![node_stream_text("error"), nop]);
    loop {
        let numbers = [start, input_space].map(NativeValue::Number);
        let mut args = vec![NativeValue::Number(flush), chunk.clone()];
        args.extend(numbers);
        args.push(buffer.clone());
        args.extend([offset, output_space].map(NativeValue::Number));
        node_stream_send(&handle, "writeSync", args);
        let error = node_zlib(stream, |zlib| zlib.error.clone());
        if node_stream_truthy(&error) {
            runtime::throw_value(error);
        }
        let (output_left, input_left) = (node_zlib_field(&state, "0"), node_zlib_field(&state, "1"));
        start += input_space - input_left;
        let have = output_space - output_left;
        if have > 0.0 {
            produced.push(node_stream_slice(&buffer, offset, offset + have));
            offset += have;
            total += have;
            let most = node_zlib_field(stream, "_maxOutputLength");
            if total > most {
                node_zlib_close(stream);
                native_zlib_too_large(most);
            }
        }
        if output_left == 0.0 || offset >= chunk_size {
            output_space = chunk_size;
            offset = 0.0;
            buffer = node_zlib_buffer(chunk_size);
        }
        if output_left != 0.0 {
            break;
        }
        input_space = input_left;
    }
    node_file_set(stream, "bytesWritten", NativeValue::Number(start));
    node_zlib_close(stream);
    match produced.len() {
        0 => node_zlib_buffer(0.0),
        1 => produced.remove(0),
        _ => node_stream_join(produced, false),
    }
}
fn node_zlib_close(stream: &NativeValue) {
    let handle = node_stream_member(stream, "_handle");
    if node_stream_truthy(&handle) {
        node_stream_send(&handle, "close", Vec::new());
    }
    node_file_set(stream, "_handle", NativeValue::Null);
}
fn node_zlib_open(stream: &NativeValue) -> NativeValue {
    let handle = node_stream_member(stream, "_handle");
    if !node_stream_truthy(&handle) {
        let message = "zlib binding closed\nThis is caused by either a bug in Node.js or incorrect usage of Node.js internals.\nPlease open an issue with this stack trace at https://github.com/nodejs/node/issues\n";
        runtime::throw_value(node_stream_error("Error", message, "ERR_INTERNAL_ASSERTION"));
    }
    handle
}

/// The flush flags, from the weakest to the strongest.
const NODE_ZLIB_FLUSHES: [f64; 6] = [0.0, 5.0, 1.0, 2.0, 3.0, 4.0];
thread_local! {
    /// Empty chunks that ask for a flush, in that order.
    static NODE_ZLIB_FLUSH_CHUNKS: std::cell::RefCell<Vec<NativeValue>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn node_zlib_flush_chunks() -> Vec<NativeValue> {
    NODE_ZLIB_FLUSH_CHUNKS.with(|chunks| {
        let mut chunks = chunks.borrow_mut();
        if chunks.is_empty() {
            chunks.extend(NODE_ZLIB_FLUSHES.map(|_| node_zlib_buffer(0.0)));
        }
        chunks.clone()
    })
}
fn node_zlib_clear_flush_chunks() {
    NODE_ZLIB_FLUSH_CHUNKS.with(|chunks| chunks.borrow_mut().clear());
}
fn node_zlib_transform(stream: &NativeValue, chunk: NativeValue, callback: NativeValue) {
    let strength = |flag: f64| NODE_ZLIB_FLUSHES.iter().position(|own| *own == flag);
    let size = node_zlib_length(&chunk);
    let mut flush = node_zlib_field(stream, "_defaultFlushFlag");
    if size == 0.0
        && let Some(index) = node_zlib_flush_chunks().iter().position(|own| native_value_eq(own, &chunk))
    {
        flush = NODE_ZLIB_FLUSHES[index];
    }
    // The last chunk also finishes the stream.
    if node_stream_truthy(&node_stream_member(stream, "writableEnded"))
        && node_file_number(stream, "writableLength") == Some(size)
    {
        let finish = node_zlib_field(stream, "_finishFlushFlag");
        if strength(flush) <= strength(finish) {
            flush = finish;
        }
    }
    node_zlib_process(stream, chunk, flush, callback);
}
fn node_zlib_flush(stream: &NativeValue, mut kind: NativeValue, mut callback: NativeValue) {
    if native_value_is_function(&kind)
        || matches!(kind, NativeValue::Undefined) && !node_stream_truthy(&callback)
    {
        callback = std::mem::replace(&mut kind, node_stream_member(stream, "_defaultFullFlushFlag"));
    }
    if node_stream_truthy(&node_stream_member(stream, "writableFinished")) {
        if node_stream_truthy(&callback) {
            node_stream_tick(move || node_stream_call(&callback, Vec::new()));
        }
    } else if node_stream_truthy(&node_stream_member(stream, "writableEnded")) {
        if node_stream_truthy(&callback) {
            node_stream_send(stream, "once", vec![node_stream_text("end"), callback]);
        }
    } else {
        let index = match kind {
            NativeValue::Number(kind) => NODE_ZLIB_FLUSHES.iter().position(|own| *own == kind),
            _ => None,
        };
        let chunk = index.map_or(NativeValue::Undefined, |index| node_zlib_flush_chunks()[index].clone());
        node_stream_send(stream, "write", vec![chunk, node_stream_text(""), callback]);
    }
}
fn node_zlib_params(stream: &NativeValue, level: NativeValue, strategy: NativeValue, callback: NativeValue) {
    native_zlib_range("level", &level, -1.0, 9.0);
    native_zlib_range("strategy", &strategy, 0.0, 4.0);
    let known = |name: &str, value: &NativeValue| native_value_eq(&node_stream_member(stream, name), value);
    if known("_level", &level) && known("_strategy", &strategy) {
        node_stream_tick(move || node_stream_call(&callback, Vec::new()));
        return;
    }
    let own = stream.clone();
    let held = vec![stream.clone(), level.clone(), strategy.clone(), callback.clone()];
    let flushed = node_stream_function(held, move |_| {
        node_stream_send(&node_zlib_open(&own), "params", vec![level.clone(), strategy.clone()]);
        if !node_stream_truthy(&node_stream_member(&own, "destroyed")) {
            node_file_set(&own, "_level", level.clone());
            node_file_set(&own, "_strategy", strategy.clone());
            if node_stream_truthy(&callback) {
                node_stream_call(&callback, Vec::new());
            }
        }
        NativeValue::Undefined
    });
    node_stream_send(stream, "flush", vec![NativeValue::Number(2.0), flushed]);
}

fn node_zlib_stream_call(name: &'static str, stream: &NativeValue, args: &[NativeValue]) -> NativeValue {
    let argument = |index: usize| node_stream_argument(args, index);
    match name {
        "reset" => return node_stream_send(&node_zlib_open(stream), "reset", Vec::new()),
        "_flush" => {
            node_stream_send(stream, "_transform", vec![node_zlib_buffer(0.0), node_stream_text(""), argument(0)]);
        }
        "_final" => node_stream_call(&argument(0), Vec::new()),
        "_transform" => node_zlib_transform(stream, argument(0), argument(2)),
        "_destroy" => {
            node_zlib_close(stream);
            node_stream_call(&argument(1), vec![argument(0)]);
        }
        "flush" => node_zlib_flush(stream, argument(0), argument(1)),
        "params" => node_zlib_params(stream, argument(0), argument(1), argument(2)),
        "close" => {
            if node_stream_truthy(&argument(0)) {
                native_node_stream_finished(stream, &NativeValue::Undefined, argument(0));
            }
            node_stream_send(stream, "destroy", Vec::new());
        }
        "_processChunk" => {
            let NativeValue::Number(flush) = argument(1) else {
                native_fs_invalid("flushFlag", "of type number", &argument(1));
            };
            if !native_value_is_function(&argument(2)) {
                return node_zlib_process_now(stream, argument(0), flush);
            }
            node_zlib_process(stream, argument(0), flush, argument(2));
        }
        _ => node_stream_unported(&format!("Zlib.prototype.{name}")),
    }
    NativeValue::Undefined
}

/// `zlib.createGzip` and the other functions that create a stream.
fn native_zlib_stream(kind: &'static str, args: Vec<NativeValue>) -> NativeValue {
    node_stream_new(kind, args)
}

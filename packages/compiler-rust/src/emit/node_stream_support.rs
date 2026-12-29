// The state of a Node stream, after lib/internal/streams of Node 24. An
// instance of a stream class carries it; an object that a constructor function
// initialized with `Writable.call(this)` finds it in a weak registry.

#[derive(Clone, Copy, PartialEq)]
enum NodeStreamKind {
    Readable,
    Writable,
    Duplex,
    Transform,
    PassThrough,
    ReadStream,
    WriteStream,
    /// What the streams of `zlib` inherit from.
    Zlib,
    Deflate,
    Inflate,
    Gzip,
    Gunzip,
    DeflateRaw,
    InflateRaw,
    Unzip,
}
impl NodeStreamKind {
    fn reads(self) -> bool {
        !matches!(self, Self::Writable | Self::WriteStream)
    }
    fn writes(self) -> bool {
        !matches!(self, Self::Readable | Self::ReadStream)
    }
    fn transforms(self) -> bool {
        !matches!(
            self,
            Self::Readable | Self::Writable | Self::Duplex | Self::ReadStream | Self::WriteStream
        )
    }
}

/// What the readable and the writable side have in common.
struct NodeStreamSide {
    object_mode: bool,
    auto_destroy: bool,
    emit_close: bool,
    destroyed: bool,
    closed: bool,
    close_emitted: bool,
    error_emitted: bool,
    constructed: bool,
    sync: bool,
    ended: bool,
    /// `readable: false` or `writable: false` of a Duplex.
    enabled: Option<bool>,
    errored: Option<NativeValue>,
    high_water_mark: f64,
    length: f64,
    default_encoding: runtime::JsString,
}

struct NodeStreamWrite {
    chunk: NativeValue,
    encoding: NativeValue,
    callback: Option<NativeValue>,
    length: f64,
}

struct NodeWritable {
    side: NodeStreamSide,
    final_called: bool,
    need_drain: bool,
    ending: bool,
    finished: bool,
    decode_strings: bool,
    writing: bool,
    buffer_processing: bool,
    prefinished: bool,
    expects_callback: bool,
    after_write_pending: bool,
    buffering: bool,
    all_buffers: bool,
    corked: f64,
    write_length: f64,
    pending_callbacks: f64,
    write_callback: Option<NativeValue>,
    after_write: Option<(std::rc::Rc<std::cell::Cell<f64>>, NativeValue)>,
    buffered: std::collections::VecDeque<NodeStreamWrite>,
    finish_callbacks: Vec<NativeValue>,
}

struct NodeReadable {
    side: NodeStreamSide,
    end_emitted: bool,
    reading: bool,
    need_readable: bool,
    emitted_readable: bool,
    readable_listening: bool,
    data_listening: bool,
    resume_scheduled: bool,
    multi_await_drain: bool,
    reading_more: bool,
    data_emitted: bool,
    flowing: Option<bool>,
    paused: Option<bool>,
    decoder: Option<(runtime::JsString, f64)>,
    encoding: NativeValue,
    buffer: std::collections::VecDeque<NativeValue>,
    pipes: Vec<NativeValue>,
    await_drain: Vec<NativeValue>,
}

struct NodeStream {
    kind: NodeStreamKind,
    readable: Option<NodeReadable>,
    writable: Option<NodeWritable>,
    allow_half_open: bool,
    destroy_called: bool,
    construct_called: bool,
    deferred_destroy: Vec<(NativeValue, NativeValue)>,
    transform_callback: Option<NativeValue>,
    views: [Option<NativeValue>; 2],
    file: Option<NodeFile>,
    zlib: Option<NodeZlib>,
}
type NodeStreamRef = runtime::Gc<NodeStream>;

#[derive(Clone)]
struct NodeStreamLink(NodeStreamRef);
impl runtime::HeapValue for NodeStreamLink {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        tracer.edge(&self.0);
    }
}

impl NodeStreamSide {
    fn values(&self) -> impl Iterator<Item = &NativeValue> {
        self.errored.iter()
    }
}
impl runtime::Trace for NodeStream {
    fn trace(&self, tracer: &mut runtime::Tracer<'_>) {
        let mut visit = |value: &NativeValue| value.trace_native(tracer);
        if let Some(readable) = &self.readable {
            readable.side.values().for_each(&mut visit);
            readable.buffer.iter().for_each(&mut visit);
            readable.pipes.iter().for_each(&mut visit);
            readable.await_drain.iter().for_each(&mut visit);
            visit(&readable.encoding);
        }
        if let Some(writable) = &self.writable {
            writable.side.values().for_each(&mut visit);
            writable.write_callback.iter().for_each(&mut visit);
            writable.after_write.iter().for_each(|(_, callback)| visit(callback));
            writable.finish_callbacks.iter().for_each(&mut visit);
            for write in &writable.buffered {
                visit(&write.chunk);
                visit(&write.encoding);
                write.callback.iter().for_each(&mut visit);
            }
        }
        for (error, callback) in &self.deferred_destroy {
            visit(error);
            visit(callback);
        }
        self.transform_callback.iter().for_each(&mut visit);
        self.views.iter().flatten().for_each(&mut visit);
        self.file.iter().flat_map(NodeFile::values).for_each(&mut visit);
        self.zlib.iter().flat_map(NodeZlib::values).for_each(&mut visit);
    }
}
impl runtime::ClearEdges for NodeStream {
    fn clear_edges(&mut self) {
        self.readable = None;
        self.writable = None;
        self.deferred_destroy.clear();
        self.transform_callback = None;
        self.views = [None, None];
        self.file = None;
        self.zlib = None;
    }
}

fn node_stream_state(value: &NativeValue) -> Option<NodeStreamRef> {
    match value {
        NativeValue::Instance(object) => object.with(|object| object.stream.clone()),
        NativeValue::Object(object) | NativeValue::Record(_, object) => {
            let key = runtime::WeakKey::new(object);
            runtime::weak_map_get::<NodeStreamLink>(&key, &key).map(|link| link.0)
        }
        _ => None,
    }
}
fn node_stream_attach(stream: &NativeValue, state: NodeStreamRef) {
    match stream {
        NativeValue::Instance(object) => object.with_mut(|object| object.stream = Some(state)),
        NativeValue::Object(object) | NativeValue::Record(_, object) => {
            let key = runtime::WeakKey::new(object);
            runtime::weak_map_set(&key, &key, NodeStreamLink(state));
        }
        _ => runtime::throw_type_error("a stream constructor requires an object".into()),
    }
}
/// The state of a receiver that a stream method requires.
fn node_stream_receiver(stream: &NativeValue, side: &str) -> NodeStreamRef {
    let state = node_stream_state(stream);
    let fits = state.as_ref().is_some_and(|state| {
        state.with(|state| if side == "_readableState" { state.readable.is_some() } else { state.writable.is_some() })
    });
    match state {
        Some(state) if fits => state,
        _ => runtime::throw_type_error(format!(
            "Cannot read properties of undefined (reading '{side}')"
        )),
    }
}
fn node_writable<R>(state: &NodeStreamRef, read: impl FnOnce(&mut NodeWritable) -> R) -> R {
    state.with_mut(|state| read(state.writable.as_mut().expect("the writable side of a stream")))
}
fn node_readable<R>(state: &NodeStreamRef, read: impl FnOnce(&mut NodeReadable) -> R) -> R {
    state.with_mut(|state| read(state.readable.as_mut().expect("the readable side of a stream")))
}
/// Runs over the sides a stream has, the writable one first.
fn node_stream_sides(state: &NodeStreamRef, mut visit: impl FnMut(&mut NodeStreamSide)) {
    state.with_mut(|state| {
        if let Some(writable) = &mut state.writable {
            visit(&mut writable.side);
        }
        if let Some(readable) = &mut state.readable {
            visit(&mut readable.side);
        }
    });
}
fn node_stream_any(state: &NodeStreamRef, test: impl Fn(&NodeStreamSide) -> bool) -> bool {
    state.with(|state| {
        state.writable.as_ref().is_some_and(|writable| test(&writable.side))
            || state.readable.as_ref().is_some_and(|readable| test(&readable.side))
    })
}

fn node_stream_truthy(value: &NativeValue) -> bool {
    native_value_test(value, "truthy")
}
fn node_stream_text(text: &str) -> NativeValue {
    NativeValue::String(runtime::string(text))
}
fn node_stream_error(name: &str, message: &str, code: &str) -> NativeValue {
    native_caught(runtime::caught_value(runtime::error_new_code(name, runtime::string(message), code)))
}
fn node_stream_unported(what: &str) -> ! {
    runtime::throw_error_code(format!("js-rust: {what} is not ported"), "JSR1031")
}
fn node_stream_tick(task: impl FnOnce() + 'static) {
    runtime::process_next_tick(Box::new(task));
}
/// A callback for user code: an internal function with its receiver and first
/// arguments bound.
fn node_stream_callback(name: &'static str, stream: &NativeValue, bound: Vec<NativeValue>) -> NativeValue {
    let mut parts = vec![NativeValue::Host("internal/streams", name), stream.clone()];
    parts.extend(bound);
    NativeValue::Bound(runtime::array_new(parts))
}
fn node_stream_send(stream: &NativeValue, method: &str, args: Vec<NativeValue>) -> NativeValue {
    let function = native_value_method(stream.clone(), method);
    native_value_invoke(stream.clone(), function, method, args, method)
}
fn node_stream_emit(stream: &NativeValue, event: &str, mut args: Vec<NativeValue>) -> NativeValue {
    args.insert(0, node_stream_text(event));
    node_stream_send(stream, "emit", args)
}
fn node_stream_member(stream: &NativeValue, name: &str) -> NativeValue {
    native_value_get(stream.clone(), runtime::string(name))
}
fn node_stream_has(stream: &NativeValue, name: &str) -> bool {
    native_value_is_function(&node_stream_member(stream, name))
}
fn node_stream_call(callback: &NativeValue, args: Vec<NativeValue>) {
    native_value_call(callback.clone(), args, "callback");
}
fn node_stream_caught(run: impl FnOnce()) -> Result<(), NativeValue> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .map_err(|payload| native_caught(runtime::caught_from_panic(payload)))
}

// Construction.

fn node_stream_encoding(value: &NativeValue) -> Option<runtime::JsString> {
    match value {
        NativeValue::String(name) if native_buffer_is_encoding(value.clone()) => Some(name.clone()),
        _ => None,
    }
}
fn node_stream_unknown_encoding(value: &NativeValue) -> ! {
    runtime::throw_type_error_code(
        format!("Unknown encoding: {}", native_value_string(value.clone())),
        "ERR_UNKNOWN_ENCODING",
    )
}
thread_local! {
    static NODE_STREAM_WATER_MARKS: std::cell::Cell<[f64; 2]> = const { std::cell::Cell::new([65536.0, 16.0]) };
}
/// The default for byte or object streams, which `mark` replaces.
fn native_stream_high_water_mark(object_mode: bool, mark: Option<f64>) -> f64 {
    let mut marks = NODE_STREAM_WATER_MARKS.get();
    if let Some(mark) = mark {
        marks[usize::from(object_mode)] = mark;
        NODE_STREAM_WATER_MARKS.set(marks);
    }
    marks[usize::from(object_mode)]
}
fn node_stream_water_mark(
    option: &dyn Fn(&str) -> NativeValue,
    key: &str,
    duplex: bool,
    object_mode: bool,
) -> f64 {
    let nullish = |value: &NativeValue| matches!(value, NativeValue::Undefined | NativeValue::Null);
    let mut mark = option("highWaterMark");
    if nullish(&mark) && duplex {
        mark = option(key);
    }
    if nullish(&mark) {
        return native_stream_high_water_mark(object_mode, None);
    }
    match mark {
        NativeValue::Number(mark) if mark >= 0.0 && mark.fract() == 0.0 => mark,
        mark => {
            let name = if duplex { key } else { "highWaterMark" };
            runtime::throw_type_error_code(
                format!("The property 'options.{name}' is invalid. Received {}", native_value_inspect(mark)),
                "ERR_INVALID_ARG_VALUE",
            )
        }
    }
}
fn node_stream_side(option: &dyn Fn(&str) -> NativeValue, duplex: bool, mode: &str, mark: &str) -> NodeStreamSide {
    let is_false = |name: &str| matches!(option(name), NativeValue::Boolean(false));
    let object_mode = node_stream_truthy(&option("objectMode"))
        || (duplex && node_stream_truthy(&option(mode)));
    let high_water_mark = node_stream_water_mark(option, mark, duplex, object_mode);
    let default_encoding = match option("defaultEncoding") {
        NativeValue::Undefined | NativeValue::Null => runtime::string("utf8"),
        value => match node_stream_encoding(&value) {
            Some(name) if name == "utf-8" => runtime::string("utf8"),
            Some(name) => name,
            None => node_stream_unknown_encoding(&value),
        },
    };
    NodeStreamSide {
        object_mode,
        auto_destroy: !is_false("autoDestroy"),
        emit_close: !is_false("emitClose"),
        destroyed: false,
        closed: false,
        close_emitted: false,
        error_emitted: false,
        constructed: true,
        sync: true,
        ended: false,
        enabled: None,
        errored: None,
        high_water_mark,
        length: 0.0,
        default_encoding,
    }
}

fn node_stream_events(kind: &str) -> &'static [&'static str] {
    match kind {
        "Readable" | "ReadStream" => &["close", "error", "data", "end", "readable"],
        "Writable" | "WriteStream" => &["close", "error", "prefinish", "finish", "drain"],
        _ => &["close", "error", "prefinish", "finish", "drain", "data", "end", "readable"],
    }
}
fn node_stream_construct(kind: NodeStreamKind, stream: &NativeValue, options: NativeValue) {
    let given = node_stream_truthy(&options);
    let read = |name: &str| {
        if given {
            native_value_get(options.clone(), runtime::string(name))
        } else {
            NativeValue::Undefined
        }
    };
    // A Transform with no readable buffer does not buffer on the other side.
    let unbuffered = kind.transforms()
        && given
        && node_stream_water_mark(&read, "readableHighWaterMark", true, false) == 0.0;
    let option = |name: &str| match name {
        "highWaterMark" if unbuffered => NativeValue::Null,
        "readableHighWaterMark" if unbuffered => NativeValue::Number(0.0),
        "writableHighWaterMark" if unbuffered => match read(name) {
            value if node_stream_truthy(&value) => value,
            _ => NativeValue::Number(0.0),
        },
        _ => read(name),
    };
    let duplex = kind.reads() && kind.writes();
    let mut readable = kind.reads().then(|| NodeReadable {
        side: node_stream_side(&option, duplex, "readableObjectMode", "readableHighWaterMark"),
        end_emitted: false,
        reading: false,
        need_readable: false,
        emitted_readable: false,
        readable_listening: false,
        data_listening: false,
        resume_scheduled: false,
        multi_await_drain: false,
        reading_more: false,
        data_emitted: false,
        flowing: None,
        paused: None,
        decoder: None,
        encoding: NativeValue::Null,
        buffer: std::collections::VecDeque::new(),
        pipes: Vec::new(),
        await_drain: Vec::new(),
    });
    if let Some(readable) = &mut readable {
        let encoding = option("encoding");
        if node_stream_truthy(&encoding) {
            readable.decoder = Some((node_stream_decoder(&encoding), 0.0));
            readable.encoding = encoding;
        }
    }
    let mut writable = kind.writes().then(|| NodeWritable {
        side: node_stream_side(&option, duplex, "writableObjectMode", "writableHighWaterMark"),
        final_called: false,
        need_drain: false,
        ending: false,
        finished: false,
        decode_strings: !matches!(option("decodeStrings"), NativeValue::Boolean(false)),
        writing: false,
        buffer_processing: false,
        prefinished: false,
        expects_callback: false,
        after_write_pending: false,
        buffering: false,
        all_buffers: true,
        corked: 0.0,
        write_length: 0.0,
        pending_callbacks: 0.0,
        write_callback: None,
        after_write: None,
        buffered: std::collections::VecDeque::new(),
        finish_callbacks: Vec::new(),
    });
    if duplex {
        if let (Some(readable), NativeValue::Boolean(false)) = (&mut readable, option("readable")) {
            readable.side.enabled = Some(false);
            readable.side.ended = true;
            readable.end_emitted = true;
        }
        if let (Some(writable), NativeValue::Boolean(false)) = (&mut writable, option("writable")) {
            writable.side.enabled = Some(false);
            writable.ending = true;
            writable.side.ended = true;
            writable.finished = true;
        }
    }
    let state = runtime::Gc::new(NodeStream {
        kind,
        readable,
        writable,
        allow_half_open: !matches!(option("allowHalfOpen"), NativeValue::Boolean(false)),
        destroy_called: false,
        construct_called: false,
        deferred_destroy: Vec::new(),
        transform_callback: None,
        views: [None, None],
        file: None,
        zlib: None,
    });
    node_stream_attach(stream, state.clone());
    if let NativeValue::Object(object) | NativeValue::Record(_, object) = stream {
        let key = runtime::WeakKey::new(object);
        if runtime::weak_map_get::<NativeObjectEmitter>(&key, &key).is_none() {
            let events = node_stream_events(match kind {
                NodeStreamKind::Readable | NodeStreamKind::ReadStream => "Readable",
                NodeStreamKind::Writable | NodeStreamKind::WriteStream => "Writable",
                _ => "Duplex",
            });
            runtime::weak_map_set(&key, &key, NativeObjectEmitter(runtime::emitter_new_shaped(events)));
        }
    }
    let assign = |option_name: &str, member: &str| {
        let function = option(option_name);
        if native_value_is_function(&function) {
            native_define_ordinary_data_descriptor(stream, &runtime::string(member), runtime::DataDescriptor {
                value: Some(function),
                writable: Some(true),
                enumerable: Some(true),
                configurable: Some(true),
            });
        }
    };
    if given {
        if kind.reads() {
            assign("read", "_read");
        }
        if kind.writes() {
            assign("write", "_write");
            assign("writev", "_writev");
            assign("final", "_final");
        }
        assign("destroy", "_destroy");
        assign("construct", "_construct");
        let signal = option("signal");
        if node_stream_truthy(&signal) {
            node_stream_add_abort_signal(&signal, stream);
        }
    }
    if node_stream_has(stream, "_construct") {
        node_stream_sides(&state, |side| side.constructed = false);
        let stream = stream.clone();
        node_stream_tick(move || {
            let ready = node_stream_callback("onConstruct", &stream, Vec::new());
            if let Err(error) = node_stream_caught(|| {
                node_stream_send(&stream, "_construct", vec![ready.clone()]);
            }) {
                node_stream_call(&ready, vec![error]);
            }
        });
    }
    if kind.transforms() {
        // The base class already did what the first `_read` waits for.
        node_readable(&state, |readable| readable.side.sync = false);
        if given {
            assign("transform", "_transform");
            assign("flush", "_flush");
        }
        node_stream_send(stream, "on", vec![
            node_stream_text("prefinish"),
            NativeValue::Host("internal/streams", "transformPrefinish"),
        ]);
    }
}
fn node_stream_constructed(stream: &NativeValue, error: NativeValue) {
    let Some(state) = node_stream_state(stream) else { return };
    if state.with(|state| state.construct_called) {
        let error = if matches!(error, NativeValue::Undefined | NativeValue::Null) {
            node_stream_error("Error", "Callback called multiple times", "ERR_MULTIPLE_CALLBACK")
        } else {
            error
        };
        return node_stream_error_or_destroy(stream, error, false);
    }
    state.with_mut(|state| state.construct_called = true);
    node_stream_sides(&state, |side| side.constructed = true);
    if node_stream_any(&state, |side| side.destroyed) {
        for (reason, callback) in state.with_mut(|state| std::mem::take(&mut state.deferred_destroy)) {
            node_stream_run_destroy(stream, node_stream_aggregate(error.clone(), reason), callback);
        }
    } else if node_stream_truthy(&error) {
        node_stream_error_or_destroy(stream, error, true);
    } else {
        if state.with(|state| state.readable.as_ref().is_some_and(|readable| readable.need_readable)) {
            node_readable_more(stream, &state);
        }
        if state.with(|state| state.writable.is_some()) {
            if node_writable(&state, |writable| !writable.writing) {
                node_writable_clear_buffer(stream, &state);
            }
            if node_writable(&state, |writable| writable.ending) {
                node_writable_finish_maybe(stream, &state, false);
            }
        }
    }
}
fn node_stream_abort_error(reason: NativeValue) -> NativeValue {
    let error = node_stream_error("AbortError", "The operation was aborted", "ABORT_ERR");
    if !matches!(reason, NativeValue::Undefined) {
        native_define_ordinary_data_descriptor(&error, &runtime::string("cause"), runtime::DataDescriptor {
            value: Some(reason),
            writable: Some(true),
            enumerable: Some(false),
            configurable: Some(true),
        });
    }
    error
}
fn node_stream_add_abort_signal(signal: &NativeValue, stream: &NativeValue) {
    let NativeValue::AbortSignal(signal) = signal else {
        runtime::throw_type_error_code(
            format!(
                "The \"signal\" argument must be an instance of AbortSignal. Received {}",
                native_util_inherits_received(signal)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    };
    let abort = {
        let (stream, signal) = (stream.clone(), signal.downgrade());
        move || {
            let reason = signal
                .upgrade()
                .and_then(|signal| runtime::abort_signal_reason(&signal))
                .unwrap_or(NativeValue::Undefined);
            node_stream_send(&stream, "destroy", vec![node_stream_abort_error(reason)]);
        }
    };
    if runtime::abort_signal_aborted(signal) {
        return abort();
    }
    let traced = stream.clone();
    let token = std::rc::Rc::new(());
    runtime::abort_signal_add_listener(
        signal,
        std::rc::Rc::as_ptr(&token) as usize,
        std::rc::Rc::new(move |_| {
            let _identity = &token;
            abort();
        }),
        std::rc::Rc::new(move |tracer| traced.trace_native(tracer)),
    );
}

// Destruction.

/// Both errors of a stream that failed twice.
fn node_stream_aggregate(inner: NativeValue, outer: NativeValue) -> NativeValue {
    if !node_stream_truthy(&inner) {
        return outer;
    }
    if !node_stream_truthy(&outer) || native_value_eq(&inner, &outer) {
        return inner;
    }
    let errors = native_value_get(outer.clone(), runtime::string("errors"));
    if native_value_is_array(&errors) {
        node_stream_send(&errors, "push", vec![inner]);
        return outer;
    }
    let message = native_value_get(outer.clone(), runtime::string("message"));
    let error = node_stream_error("AggregateError", &native_value_string(message).to_utf8_lossy(), "");
    for (key, value) in [
        ("errors", NativeValue::Array(runtime::array_new(vec![outer.clone(), inner]))),
        ("code", native_value_get(outer, runtime::string("code"))),
    ] {
        native_define_ordinary_data_descriptor(&error, &runtime::string(key), runtime::DataDescriptor {
            value: Some(value),
            writable: Some(true),
            enumerable: Some(key == "code"),
            configurable: Some(true),
        });
    }
    error
}
fn node_stream_record_error(state: &NodeStreamRef, error: &NativeValue) {
    if node_stream_truthy(error) {
        node_stream_sides(state, |side| {
            side.errored.get_or_insert_with(|| error.clone());
        });
    }
}
fn node_stream_destroy(stream: &NativeValue, error: NativeValue, callback: NativeValue) {
    let Some(state) = node_stream_state(stream) else {
        node_stream_receiver(stream, "_writableState");
        return;
    };
    let pending = state.with(|state| {
        state.writable.as_ref().is_some_and(|writable| {
            !writable.side.destroyed && (writable.buffering || !writable.finish_callbacks.is_empty())
        })
    });
    if pending {
        let state = state.clone();
        node_stream_tick(move || node_writable_error_buffer(&state));
    }
    if node_stream_any(&state, |side| side.destroyed) {
        if native_value_is_function(&callback) {
            node_stream_call(&callback, Vec::new());
        }
        return;
    }
    node_stream_record_error(&state, &error);
    node_stream_sides(&state, |side| side.destroyed = true);
    let constructed = state.with(|state| match (&state.writable, &state.readable) {
        (Some(writable), _) => writable.side.constructed,
        (None, Some(readable)) => readable.side.constructed,
        (None, None) => true,
    });
    if constructed {
        node_stream_run_destroy(stream, error, callback);
    } else {
        state.with_mut(|state| state.deferred_destroy.push((error, callback)));
    }
}
fn node_stream_run_destroy(stream: &NativeValue, error: NativeValue, callback: NativeValue) {
    if let Some(state) = node_stream_state(stream) {
        state.with_mut(|state| state.destroy_called = false);
    }
    let done = node_stream_callback("onDestroy", stream, vec![callback]);
    let reason = if node_stream_truthy(&error) { error } else { NativeValue::Null };
    if let Err(error) = node_stream_caught(|| {
        node_stream_send(stream, "_destroy", vec![reason, done.clone()]);
    }) {
        node_stream_call(&done, vec![error]);
    }
}
fn node_stream_destroy_done(stream: &NativeValue, callback: NativeValue, error: NativeValue) {
    let Some(state) = node_stream_state(stream) else { return };
    if state.with_mut(|state| std::mem::replace(&mut state.destroy_called, true)) {
        return;
    }
    node_stream_record_error(&state, &error);
    node_stream_sides(&state, |side| side.closed = true);
    if native_value_is_function(&callback) {
        node_stream_call(&callback, vec![error.clone()]);
    }
    let stream = stream.clone();
    node_stream_tick(move || {
        if node_stream_truthy(&error) {
            node_stream_emit_error(&stream, &state, error);
        }
        node_stream_sides(&state, |side| side.close_emitted = true);
        if node_stream_any(&state, |side| side.emit_close) {
            node_stream_emit(&stream, "close", Vec::new());
        }
    });
}
fn node_stream_emit_error(stream: &NativeValue, state: &NodeStreamRef, error: NativeValue) {
    if node_stream_any(state, |side| side.error_emitted) {
        return;
    }
    node_stream_sides(state, |side| side.error_emitted = true);
    node_stream_emit(stream, "error", vec![error]);
}
fn node_stream_undestroy(state: &NodeStreamRef) {
    node_stream_sides(state, |side| {
        side.constructed = true;
        side.closed = false;
        side.close_emitted = false;
        side.destroyed = false;
        side.errored = None;
        side.error_emitted = false;
        side.ended = side.enabled == Some(false);
    });
    state.with_mut(|state| {
        if let Some(readable) = &mut state.readable {
            readable.reading = false;
            readable.end_emitted = readable.side.ended;
        }
        if let Some(writable) = &mut state.writable {
            writable.final_called = false;
            writable.prefinished = false;
            writable.ending = writable.side.ended;
            writable.finished = writable.side.ended;
        }
    });
}
fn node_stream_error_or_destroy(stream: &NativeValue, error: NativeValue, sync: bool) {
    let Some(state) = node_stream_state(stream) else {
        node_stream_emit(stream, "error", vec![error]);
        return;
    };
    if node_stream_any(&state, |side| side.destroyed) {
        return;
    }
    if node_stream_any(&state, |side| side.auto_destroy) {
        node_stream_send(stream, "destroy", vec![error]);
    } else if node_stream_truthy(&error) {
        node_stream_record_error(&state, &error);
        if sync {
            let stream = stream.clone();
            node_stream_tick(move || node_stream_emit_error(&stream, &state, error));
        } else {
            node_stream_emit_error(stream, &state, error);
        }
    }
}

// The writable side.

fn node_stream_chunk_length(state_object_mode: bool, chunk: &NativeValue) -> f64 {
    if state_object_mode {
        return 1.0;
    }
    match chunk {
        NativeValue::String(text) => runtime::string_len(text),
        chunk => native_value_bytes(chunk).map_or(0.0, |bytes| runtime::bytes_len(&bytes)),
    }
}
/// A chunk of bytes as the Buffer Node hands on, or `None` for another value.
fn node_stream_buffer(chunk: &NativeValue) -> Option<NativeValue> {
    if let Some(bytes) = native_value_bytes(chunk) {
        if runtime::bytes_is_buffer(&bytes) {
            return Some(chunk.clone());
        }
        return Some(native_bytes_value(runtime::buffer_from_u8_window_view(&bytes)));
    }
    native_value_view_bytes(chunk)
        .map(|bytes| native_bytes_value(runtime::buffer_from_u8_window_view(&bytes)))
}
fn node_stream_invalid_chunk(chunk: &NativeValue) -> NativeValue {
    node_stream_error(
        "TypeError",
        &format!(
            "The \"chunk\" argument must be of type string or an instance of Buffer, TypedArray, or DataView. Received {}",
            native_util_inherits_received(chunk)
        ),
        "ERR_INVALID_ARG_TYPE",
    )
}

/// `Ok` is the answer of `write`, `Err` the error it reported.
fn node_writable_write(
    stream: &NativeValue,
    chunk: NativeValue,
    encoding: NativeValue,
    callback: NativeValue,
) -> Result<bool, NativeValue> {
    let state = node_stream_receiver(stream, "_writableState");
    let callback = native_value_is_function(&callback).then_some(callback);
    if matches!(chunk, NativeValue::Null) {
        runtime::throw_type_error_code("May not write null values to stream".into(), "ERR_STREAM_NULL_VALUES");
    }
    let (object_mode, decode, default_encoding) = node_writable(&state, |writable| {
        (writable.side.object_mode, writable.decode_strings, writable.side.default_encoding.clone())
    });
    let (mut chunk, mut encoding) = (chunk, encoding);
    if !object_mode {
        if !node_stream_truthy(&encoding) {
            encoding = NativeValue::String(default_encoding);
        } else if !matches!(&encoding, NativeValue::String(name) if name == "buffer")
            && node_stream_encoding(&encoding).is_none()
        {
            node_stream_unknown_encoding(&encoding);
        }
        if let NativeValue::String(text) = &chunk {
            if decode {
                let NativeValue::String(name) = &encoding else { unreachable!("validated encoding") };
                chunk = native_bytes_value(runtime::buffer_from_string(text, name));
                encoding = node_stream_text("buffer");
            }
        } else if let Some(buffer) = node_stream_buffer(&chunk) {
            chunk = buffer;
            encoding = node_stream_text("buffer");
        } else {
            runtime::throw_value(node_stream_invalid_chunk(&chunk));
        }
    }
    let error = node_writable(&state, |writable| {
        if writable.ending {
            Some(("write after end", "ERR_STREAM_WRITE_AFTER_END"))
        } else if writable.side.destroyed {
            Some(("Cannot call write after a stream was destroyed", "ERR_STREAM_DESTROYED"))
        } else {
            None
        }
    });
    if let Some((message, code)) = error {
        let error = node_stream_error("Error", message, code);
        if let Some(callback) = callback {
            let error = error.clone();
            node_stream_tick(move || node_stream_call(&callback, vec![error]));
        }
        node_stream_error_or_destroy(stream, error.clone(), true);
        return Err(error);
    }
    let length = node_stream_chunk_length(object_mode, &chunk);
    let direct = node_writable(&state, |writable| {
        writable.pending_callbacks += 1.0;
        writable.side.length += length;
        if writable.writing || writable.side.errored.is_some() || writable.corked > 0.0 || !writable.side.constructed {
            writable.buffering = true;
            writable.all_buffers &= matches!(&encoding, NativeValue::String(name) if name == "buffer");
            writable.buffered.push_back(NodeStreamWrite {
                chunk: chunk.clone(),
                encoding: encoding.clone(),
                callback: callback.clone(),
                length,
            });
            false
        } else {
            writable.write_length = length;
            if callback.is_some() {
                writable.write_callback = callback;
            }
            writable.writing = true;
            writable.side.sync = true;
            writable.expects_callback = true;
            true
        }
    });
    if direct {
        node_stream_send(stream, "_write", vec![chunk, encoding, node_stream_callback("onwrite", stream, Vec::new())]);
        node_writable(&state, |writable| writable.side.sync = false);
    }
    Ok(node_writable(&state, |writable| {
        let more = writable.side.length < writable.side.high_water_mark || writable.side.length == 0.0;
        if !more {
            writable.need_drain = true;
        }
        more && !writable.side.destroyed && writable.side.errored.is_none()
    }))
}
fn node_writable_do_write(
    stream: &NativeValue,
    state: &NodeStreamRef,
    length: f64,
    callback: Option<NativeValue>,
    method: &str,
    mut args: Vec<NativeValue>,
) {
    let destroyed = node_writable(state, |writable| {
        writable.write_length = length;
        if callback.is_some() {
            writable.write_callback = callback;
        }
        writable.writing = true;
        writable.side.sync = true;
        writable.expects_callback = true;
        writable.side.destroyed
    });
    if destroyed {
        node_writable_written(stream, node_stream_error(
            "Error",
            "Cannot call write after a stream was destroyed",
            "ERR_STREAM_DESTROYED",
        ));
    } else {
        args.push(node_stream_callback("onwrite", stream, Vec::new()));
        node_stream_send(stream, method, args);
    }
    node_writable(state, |writable| writable.side.sync = false);
}
fn node_writable_written(stream: &NativeValue, error: NativeValue) {
    let state = node_stream_receiver(stream, "_writableState");
    if !node_writable(&state, |writable| writable.expects_callback) {
        return node_stream_error_or_destroy(
            stream,
            node_stream_error("Error", "Callback called multiple times", "ERR_MULTIPLE_CALLBACK"),
            false,
        );
    }
    let (sync, callback) = node_writable(&state, |writable| {
        writable.writing = false;
        writable.expects_callback = false;
        writable.side.length -= writable.write_length;
        writable.write_length = 0.0;
        (writable.side.sync, writable.write_callback.take())
    });
    if node_stream_truthy(&error) {
        node_stream_record_error(&state, &error);
        let stream = stream.clone();
        let fail = move || {
            node_writable(&state, |writable| writable.pending_callbacks -= 1.0);
            if let Some(callback) = callback {
                node_stream_call(&callback, vec![error.clone()]);
            }
            node_writable_error_buffer(&state);
            node_stream_error_or_destroy(&stream, error, false);
        };
        if sync {
            node_stream_tick(fail);
        } else {
            fail();
        }
        return;
    }
    if node_writable(&state, |writable| writable.buffering) {
        node_writable_clear_buffer(stream, &state);
    }
    if !sync {
        return node_writable_after_write(stream, &state, 1.0, callback);
    }
    let Some(callback) = callback else {
        let tick = node_writable(&state, |writable| {
            let needed = (writable.need_drain && writable.side.length == 0.0) || writable.side.object_mode;
            let tick = !writable.after_write_pending && needed;
            if tick {
                writable.after_write_pending = true;
            } else {
                writable.pending_callbacks -= 1.0;
            }
            tick
        });
        if tick {
            let stream = stream.clone();
            node_stream_tick(move || node_writable_after_write(&stream, &state, 1.0, None));
        } else if node_writable(&state, |writable| writable.ending) {
            node_writable_finish_maybe(stream, &state, true);
        }
        return;
    };
    let repeated = node_writable(&state, |writable| {
        writable.after_write.as_ref().is_some_and(|(count, pending)| {
            let same = native_value_eq(pending, &callback);
            if same {
                count.set(count.get() + 1.0);
            }
            same
        })
    });
    if !repeated {
        let count = std::rc::Rc::new(std::cell::Cell::new(1.0));
        node_writable(&state, |writable| {
            writable.after_write = Some((count.clone(), callback.clone()));
            writable.after_write_pending = true;
        });
        let stream = stream.clone();
        node_stream_tick(move || {
            node_writable(&state, |writable| writable.after_write = None);
            node_writable_after_write(&stream, &state, count.get(), Some(callback));
        });
    }
}
fn node_writable_after_write(stream: &NativeValue, state: &NodeStreamRef, count: f64, callback: Option<NativeValue>) {
    let drain = node_writable(state, |writable| {
        writable.after_write_pending = false;
        let drain = writable.need_drain
            && !writable.ending
            && !writable.side.destroyed
            && writable.side.length == 0.0;
        writable.need_drain &= !drain;
        drain
    });
    if drain {
        node_stream_emit(stream, "drain", Vec::new());
    }
    for _ in 0..count as usize {
        node_writable(state, |writable| writable.pending_callbacks -= 1.0);
        if let Some(callback) = &callback {
            node_stream_call(callback, vec![NativeValue::Null]);
        }
    }
    if node_writable(state, |writable| writable.side.destroyed) {
        node_writable_error_buffer(state);
    }
    if node_writable(state, |writable| writable.ending) {
        node_writable_finish_maybe(stream, state, true);
    }
}
/// Fails the writes that a stream did not get to.
fn node_writable_error_buffer(state: &NodeStreamRef) {
    if node_writable(state, |writable| writable.writing) {
        return;
    }
    let reason = |action: &str| {
        node_writable(state, |writable| writable.side.errored.clone()).unwrap_or_else(|| {
            node_stream_error(
                "Error",
                &format!("Cannot call {action} after a stream was destroyed"),
                "ERR_STREAM_DESTROYED",
            )
        })
    };
    while let Some(write) = node_writable(state, |writable| {
        let write = writable.buffered.pop_front();
        if let Some(write) = &write {
            writable.side.length -= write.length;
        }
        write
    }) {
        if let Some(callback) = write.callback {
            node_stream_call(&callback, vec![reason("write")]);
        }
    }
    let callbacks = node_writable(state, |writable| std::mem::take(&mut writable.finish_callbacks));
    if !callbacks.is_empty() {
        let error = reason("end");
        for callback in callbacks {
            node_stream_call(&callback, vec![error.clone()]);
        }
    }
    node_writable_reset_buffer(state);
}
fn node_writable_reset_buffer(state: &NodeStreamRef) {
    node_writable(state, |writable| {
        writable.buffered.clear();
        writable.buffering = false;
        writable.all_buffers = true;
    });
}
fn node_writable_clear_buffer(stream: &NativeValue, state: &NodeStreamRef) {
    let (ready, count) = node_writable(state, |writable| {
        (
            writable.buffering
                && writable.side.constructed
                && !writable.side.destroyed
                && !writable.buffer_processing
                && writable.corked == 0.0,
            writable.buffered.len(),
        )
    });
    if !ready || count == 0 {
        return;
    }
    node_writable(state, |writable| writable.buffer_processing = true);
    if count > 1 && node_stream_truthy(&node_stream_member(stream, "_writev")) {
        let (writes, length, all_buffers) = node_writable(state, |writable| {
            writable.pending_callbacks -= (count - 1) as f64;
            (std::mem::take(&mut writable.buffered), writable.side.length, writable.all_buffers)
        });
        let callbacks = writes.iter().any(|write| write.callback.is_some()).then(|| {
            let callbacks = writes
                .iter()
                .map(|write| write.callback.clone().unwrap_or(NativeValue::Undefined))
                .collect();
            node_stream_callback("writevDone", stream, vec![NativeValue::Array(runtime::array_new(callbacks))])
        });
        let chunks = NativeValue::Array(runtime::array_new(
            writes
                .into_iter()
                .map(|write| {
                    native_ordinary_object_construct(Vec::new()).clone_with([
                        ("chunk", write.chunk),
                        ("encoding", write.encoding),
                        ("callback", write.callback.unwrap_or(NativeValue::Host("internal/streams", "nop"))),
                    ])
                })
                .collect(),
        ));
        native_value_set(chunks.clone(), runtime::string("allBuffers"), NativeValue::Boolean(all_buffers));
        node_writable_do_write(stream, state, length, callbacks, "_writev", vec![chunks]);
        node_writable_reset_buffer(state);
    } else {
        while let Some(write) = node_writable(state, |writable| {
            if writable.writing { None } else { writable.buffered.pop_front() }
        }) {
            node_writable_do_write(
                stream,
                state,
                write.length,
                write.callback,
                "_write",
                vec![write.chunk, write.encoding],
            );
        }
        if node_writable(state, |writable| writable.buffered.is_empty()) {
            node_writable_reset_buffer(state);
        }
    }
    node_writable(state, |writable| writable.buffer_processing = false);
}
trait NodeStreamObject {
    fn clone_with<const N: usize>(self, entries: [(&'static str, NativeValue); N]) -> NativeValue;
}
impl NodeStreamObject for NativeValue {
    fn clone_with<const N: usize>(self, entries: [(&'static str, NativeValue); N]) -> NativeValue {
        for (key, value) in entries {
            native_value_set(self.clone(), runtime::string(key), value);
        }
        self
    }
}

fn node_writable_end(stream: &NativeValue, chunk: NativeValue, encoding: NativeValue, callback: NativeValue) {
    let state = node_stream_receiver(stream, "_writableState");
    let (mut chunk, mut encoding, mut callback) = (chunk, encoding, callback);
    if native_value_is_function(&chunk) {
        callback = std::mem::replace(&mut chunk, NativeValue::Null);
        encoding = NativeValue::Null;
    } else if native_value_is_function(&encoding) {
        callback = std::mem::replace(&mut encoding, NativeValue::Null);
    }
    let mut error = None;
    if !matches!(chunk, NativeValue::Undefined | NativeValue::Null) {
        error = node_writable_write(stream, chunk, encoding, NativeValue::Undefined).err();
    }
    if node_writable(&state, |writable| {
        let corked = writable.corked > 0.0;
        if corked {
            writable.corked = 1.0;
        }
        corked
    }) {
        node_stream_send(stream, "uncork", Vec::new());
    }
    if error.is_none() {
        let (start, finished, destroyed) = node_writable(&state, |writable| {
            let start = !writable.ending && writable.side.errored.is_none();
            writable.ending |= start;
            (start, writable.finished, writable.side.destroyed)
        });
        if start {
            node_writable_finish_maybe(stream, &state, true);
            node_writable(&state, |writable| writable.side.ended = true);
        } else if finished {
            error = Some(node_stream_error(
                "Error",
                "Cannot call end after a stream was finished",
                "ERR_STREAM_ALREADY_FINISHED",
            ));
        } else if destroyed {
            error = Some(node_stream_error(
                "Error",
                "Cannot call end after a stream was destroyed",
                "ERR_STREAM_DESTROYED",
            ));
        }
    }
    if native_value_is_function(&callback) {
        let answer = match error {
            Some(error) => Some(error),
            None => node_writable(&state, |writable| match &writable.side.errored {
                Some(error) => Some(error.clone()),
                None if writable.finished => Some(NativeValue::Null),
                None => {
                    writable.finish_callbacks.push(callback.clone());
                    None
                }
            }),
        };
        if let Some(answer) = answer {
            node_stream_tick(move || node_stream_call(&callback, vec![answer]));
        }
    }
}
fn node_writable_needs_finish(state: &NodeStreamRef) -> bool {
    node_writable(state, |writable| {
        writable.ending
            && writable.side.constructed
            && !writable.side.destroyed
            && !writable.finished
            && !writable.writing
            && !writable.side.error_emitted
            && !writable.side.close_emitted
            && writable.side.errored.is_none()
            && !writable.buffering
            && writable.side.length == 0.0
    })
}
fn node_writable_finish_maybe(stream: &NativeValue, state: &NodeStreamRef, sync: bool) {
    if !node_writable_needs_finish(state) {
        return;
    }
    let (called, destroyed) = node_writable(state, |writable| {
        (writable.prefinished || writable.final_called, writable.side.destroyed)
    });
    if !called {
        if !destroyed && node_stream_has(stream, "_final") {
            node_writable(state, |writable| {
                writable.final_called = true;
                writable.side.sync = true;
                writable.pending_callbacks += 1.0;
            });
            let done = node_stream_callback("onFinal", stream, Vec::new());
            if let Err(error) = node_stream_caught(|| {
                node_stream_send(stream, "_final", vec![done]);
            }) {
                node_writable_final_done(stream, error);
            }
            node_writable(state, |writable| writable.side.sync = false);
        } else {
            node_writable(state, |writable| {
                writable.final_called = true;
                writable.prefinished = true;
            });
            node_stream_emit(stream, "prefinish", Vec::new());
        }
    }
    if node_writable(state, |writable| writable.pending_callbacks) != 0.0 {
        return;
    }
    if sync {
        node_writable(state, |writable| writable.pending_callbacks += 1.0);
        let (stream, state) = (stream.clone(), state.clone());
        node_stream_tick(move || {
            if node_writable_needs_finish(&state) {
                node_writable_finish(&stream, &state);
            } else {
                node_writable(&state, |writable| writable.pending_callbacks -= 1.0);
            }
        });
    } else if node_writable_needs_finish(state) {
        node_writable(state, |writable| writable.pending_callbacks += 1.0);
        node_writable_finish(stream, state);
    }
}
fn node_writable_final_done(stream: &NativeValue, error: NativeValue) {
    let state = node_stream_receiver(stream, "_writableState");
    if node_writable(&state, |writable| writable.prefinished) {
        let error = if matches!(error, NativeValue::Undefined | NativeValue::Null) {
            node_stream_error("Error", "Callback called multiple times", "ERR_MULTIPLE_CALLBACK")
        } else {
            error
        };
        return node_stream_error_or_destroy(stream, error, false);
    }
    node_writable(&state, |writable| writable.pending_callbacks -= 1.0);
    if node_stream_truthy(&error) {
        for callback in node_writable(&state, |writable| std::mem::take(&mut writable.finish_callbacks)) {
            node_stream_call(&callback, vec![error.clone()]);
        }
        let sync = node_writable(&state, |writable| writable.side.sync);
        node_stream_error_or_destroy(stream, error, sync);
    } else if node_writable_needs_finish(&state) {
        node_writable(&state, |writable| writable.prefinished = true);
        node_stream_emit(stream, "prefinish", Vec::new());
        node_writable(&state, |writable| writable.pending_callbacks += 1.0);
        let stream = stream.clone();
        node_stream_tick(move || node_writable_finish(&stream, &state));
    }
}
fn node_writable_finish(stream: &NativeValue, state: &NodeStreamRef) {
    let callbacks = node_writable(state, |writable| {
        writable.pending_callbacks -= 1.0;
        writable.finished = true;
        std::mem::take(&mut writable.finish_callbacks)
    });
    for callback in callbacks {
        node_stream_call(&callback, vec![NativeValue::Null]);
    }
    node_stream_emit(stream, "finish", Vec::new());
    let destroy = state.with(|state| {
        state.writable.as_ref().is_some_and(|writable| writable.side.auto_destroy)
            && state.readable.as_ref().is_none_or(|readable| {
                readable.side.auto_destroy
                    && (readable.end_emitted || readable.side.enabled == Some(false))
            })
    });
    if destroy {
        node_stream_send(stream, "destroy", Vec::new());
    }
}
fn node_writable_uncork(stream: &NativeValue) {
    let state = node_stream_receiver(stream, "_writableState");
    let flush = node_writable(&state, |writable| {
        let corked = writable.corked > 0.0;
        if corked {
            writable.corked -= 1.0;
        }
        corked && !writable.writing
    });
    if flush {
        node_writable_clear_buffer(stream, &state);
    }
}

// Transforms.

fn node_transform_write(stream: &NativeValue, chunk: NativeValue, encoding: NativeValue, callback: NativeValue) {
    let state = node_stream_receiver(stream, "_readableState");
    let length = node_readable(&state, |readable| readable.side.length);
    let done = node_stream_callback("transformDone", stream, vec![callback, NativeValue::Number(length)]);
    node_stream_send(stream, "_transform", vec![chunk, encoding, done]);
}
fn node_transform_done(stream: &NativeValue, callback: NativeValue, length: f64, error: NativeValue, value: NativeValue) {
    if node_stream_truthy(&error) {
        return node_stream_call(&callback, vec![error]);
    }
    if !matches!(value, NativeValue::Undefined | NativeValue::Null) {
        node_stream_send(stream, "push", vec![value]);
    }
    let state = node_stream_receiver(stream, "_readableState");
    let (ended, current, mark) = node_readable(&state, |readable| {
        (readable.side.ended, readable.side.length, readable.side.high_water_mark)
    });
    if ended {
        node_stream_tick(move || node_stream_call(&callback, Vec::new()));
    } else if node_writable(&state, |writable| writable.side.ended) || length == current || current < mark {
        node_stream_call(&callback, Vec::new());
    } else {
        state.with_mut(|state| state.transform_callback = Some(callback));
    }
}
fn node_transform_final(stream: &NativeValue, callback: Option<NativeValue>) {
    let destroyed = node_stream_truthy(&node_stream_member(stream, "destroyed"));
    if !destroyed && node_stream_has(stream, "_flush") {
        let done = node_stream_callback("flushDone", stream, vec![callback.unwrap_or(NativeValue::Undefined)]);
        node_stream_send(stream, "_flush", vec![done]);
    } else {
        node_stream_send(stream, "push", vec![NativeValue::Null]);
        if let Some(callback) = callback {
            node_stream_call(&callback, Vec::new());
        }
    }
}
fn node_transform_flushed(stream: &NativeValue, callback: NativeValue, error: NativeValue, data: NativeValue) {
    let callback = native_value_is_function(&callback).then_some(callback);
    if node_stream_truthy(&error) {
        match callback {
            Some(callback) => node_stream_call(&callback, vec![error]),
            None => {
                node_stream_send(stream, "destroy", vec![error]);
            }
        }
        return;
    }
    if !matches!(data, NativeValue::Undefined | NativeValue::Null) {
        node_stream_send(stream, "push", vec![data]);
    }
    node_stream_send(stream, "push", vec![NativeValue::Null]);
    if let Some(callback) = callback {
        node_stream_call(&callback, Vec::new());
    }
}

/// A callback that stream code handed to user code.
fn node_stream_internal(name: &'static str, stream: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let mut args = args.into_iter();
    let mut next = || args.next().unwrap_or(NativeValue::Undefined);
    match name {
        "nop" => {}
        "onwrite" => node_writable_written(&stream, next()),
        "writevDone" => {
            let (callbacks, error) = (next(), next());
            if let NativeValue::Array(callbacks) = callbacks {
                for callback in runtime::array_values(&callbacks) {
                    if native_value_is_function(&callback) {
                        node_stream_call(&callback, vec![error.clone()]);
                    }
                }
            }
        }
        "onFinal" => node_writable_final_done(&stream, next()),
        "onDestroy" => {
            let (callback, error) = (next(), next());
            node_stream_destroy_done(&stream, callback, error);
        }
        "onConstruct" => {
            let error = next();
            node_stream_tick(move || node_stream_constructed(&stream, error));
        }
        "transformDone" => {
            let (callback, length, error, value) = (next(), next(), next(), next());
            let NativeValue::Number(length) = length else { unreachable!("bound length") };
            node_transform_done(&stream, callback, length, error, value);
        }
        "flushDone" => {
            let (callback, error, data) = (next(), next(), next());
            node_transform_flushed(&stream, callback, error, data);
        }
        "transformPrefinish" => {
            let own = node_stream_member(&stream, "_final");
            if !matches!(own, NativeValue::Host("Transform.prototype", _)) {
                node_transform_final(&stream, None);
            }
        }
        _ => return node_readable_internal(name, stream, args.collect()),
    }
    NativeValue::Undefined
}

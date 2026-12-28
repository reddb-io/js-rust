// What a program reads from a Node stream: the methods and accessors of each
// stream prototype, `_readableState` and `_writableState`, async iteration,
// `Readable.from` and `stream.finished`.

/// A prototype: its methods, its accessors and whether each has a setter.
struct NodeStreamPrototype {
    owner: &'static str,
    getter: &'static str,
    setter: &'static str,
    parent: Option<usize>,
    methods: &'static [&'static str],
    accessors: &'static [(&'static str, bool)],
}
const NODE_STREAM_PROTOTYPES: [NodeStreamPrototype; NODE_STREAM_KINDS.len()] = [
    NodeStreamPrototype {
        owner: "Readable.prototype",
        getter: "get Readable.prototype",
        setter: "set Readable.prototype",
        parent: None,
        methods: &[
            "destroy", "_undestroy", "_destroy", "push", "unshift", "isPaused", "setEncoding", "read",
            "_read", "pipe", "unpipe", "resume", "pause", "wrap", "iterator", "compose", "map",
            "asIndexedPairs", "filter", "forEach", "toArray", "some", "find", "every", "flatMap", "drop",
            "take", "reduce",
        ],
        accessors: &[
            ("readable", true), ("readableDidRead", false), ("readableAborted", false),
            ("readableHighWaterMark", false), ("readableBuffer", false), ("readableFlowing", true),
            ("readableLength", false), ("readableObjectMode", false), ("readableEncoding", false),
            ("errored", false), ("closed", false), ("destroyed", true), ("readableEnded", false),
        ],
    },
    NodeStreamPrototype {
        owner: "Writable.prototype",
        getter: "get Writable.prototype",
        setter: "set Writable.prototype",
        parent: None,
        methods: &[
            "pipe", "write", "cork", "uncork", "setDefaultEncoding", "_write", "end", "destroy",
            "_undestroy", "_destroy",
        ],
        accessors: &[
            ("closed", false), ("destroyed", true), ("writable", true), ("writableFinished", false),
            ("writableObjectMode", false), ("writableBuffer", false), ("writableEnded", false),
            ("writableNeedDrain", false), ("writableHighWaterMark", false), ("writableCorked", false),
            ("writableLength", false), ("errored", false), ("writableAborted", false),
        ],
    },
    NodeStreamPrototype {
        owner: "Duplex.prototype",
        getter: "get Duplex.prototype",
        setter: "set Duplex.prototype",
        parent: Some(0),
        methods: &["write", "cork", "uncork", "setDefaultEncoding", "_write", "end", "destroy"],
        accessors: &[
            ("writable", true), ("writableHighWaterMark", false), ("writableObjectMode", false),
            ("writableBuffer", false), ("writableLength", false), ("writableFinished", false),
            ("writableCorked", false), ("writableEnded", false), ("writableNeedDrain", false),
            ("destroyed", true), ("allowHalfOpen", true),
        ],
    },
    NodeStreamPrototype {
        owner: "Transform.prototype",
        getter: "get Transform.prototype",
        setter: "set Transform.prototype",
        parent: Some(2),
        methods: &["_final", "_transform", "_write", "_read"],
        accessors: &[],
    },
    NodeStreamPrototype {
        owner: "PassThrough.prototype",
        getter: "get PassThrough.prototype",
        setter: "set PassThrough.prototype",
        parent: Some(3),
        methods: &["_transform"],
        accessors: &[],
    },
    NodeStreamPrototype {
        owner: "ReadStream.prototype",
        getter: "get ReadStream.prototype",
        setter: "set ReadStream.prototype",
        parent: Some(0),
        methods: &["open", "_construct", "_read", "_destroy", "close"],
        accessors: &[("autoClose", true), ("pending", false)],
    },
    NodeStreamPrototype {
        owner: "WriteStream.prototype",
        getter: "get WriteStream.prototype",
        setter: "set WriteStream.prototype",
        parent: Some(1),
        methods: &["open", "_construct", "_write", "_writev", "_destroy", "close", "destroySoon"],
        accessors: &[("autoClose", true), ("pending", false)],
    },
    NodeStreamPrototype {
        owner: "Zlib.prototype",
        getter: "get Zlib.prototype",
        setter: "set Zlib.prototype",
        parent: Some(3),
        methods: &[
            "reset", "_flush", "_final", "flush", "close", "_destroy", "_transform", "_processChunk", "params",
        ],
        accessors: &[("_closed", false)],
    },
    NodeStreamPrototype { owner: "Deflate.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
    NodeStreamPrototype { owner: "Inflate.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
    NodeStreamPrototype { owner: "Gzip.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
    NodeStreamPrototype { owner: "Gunzip.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
    NodeStreamPrototype { owner: "DeflateRaw.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
    NodeStreamPrototype { owner: "InflateRaw.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
    NodeStreamPrototype { owner: "Unzip.prototype", ..NODE_ZLIB_CLASS_PROTOTYPE },
];
/// A stream class of `zlib` inherits all members.
const NODE_ZLIB_CLASS_PROTOTYPE: NodeStreamPrototype =
    NodeStreamPrototype { owner: "", getter: "", setter: "", parent: Some(7), methods: &[], accessors: &[] };
const NODE_STREAM_KINDS: [(NodeStreamKind, &str); 15] = [
    (NodeStreamKind::Readable, "Readable"),
    (NodeStreamKind::Writable, "Writable"),
    (NodeStreamKind::Duplex, "Duplex"),
    (NodeStreamKind::Transform, "Transform"),
    (NodeStreamKind::PassThrough, "PassThrough"),
    (NodeStreamKind::ReadStream, "ReadStream"),
    (NodeStreamKind::WriteStream, "WriteStream"),
    (NodeStreamKind::Zlib, "Zlib"),
    (NodeStreamKind::Deflate, "Deflate"),
    (NodeStreamKind::Inflate, "Inflate"),
    (NodeStreamKind::Gzip, "Gzip"),
    (NodeStreamKind::Gunzip, "Gunzip"),
    (NodeStreamKind::DeflateRaw, "DeflateRaw"),
    (NodeStreamKind::InflateRaw, "InflateRaw"),
    (NodeStreamKind::Unzip, "Unzip"),
];
fn node_stream_kind_index(kind: NodeStreamKind) -> usize {
    NODE_STREAM_KINDS.iter().position(|(own, _)| *own == kind).expect("a listed stream kind")
}

enum NodeStreamMember {
    Method(NativeValue),
    Accessor(NativeValue, NativeValue),
}
/// The member that `name` finds on a stream prototype or one it inherits from.
fn node_stream_inherited(kind: usize, name: &str) -> Option<NodeStreamMember> {
    let mut current = Some(kind);
    while let Some(index) = current {
        let prototype = &NODE_STREAM_PROTOTYPES[index];
        if let Some(name) = prototype.methods.iter().find(|method| **method == name) {
            return Some(NodeStreamMember::Method(node_stream_method_value(index, name)));
        }
        if let Some((name, writes)) = prototype.accessors.iter().find(|(own, _)| *own == name) {
            return Some(NodeStreamMember::Accessor(
                NativeValue::Host(prototype.getter, name),
                if *writes { NativeValue::Host(prototype.setter, name) } else { NativeValue::Undefined },
            ));
        }
        if name == "_writev" && matches!(index, 1 | 2) {
            return Some(NodeStreamMember::Method(NativeValue::Null));
        }
        current = prototype.parent;
    }
    None
}
/// A Duplex shares the functions of Writable.
fn node_stream_method_value(index: usize, name: &'static str) -> NativeValue {
    NativeValue::Host(NODE_STREAM_PROTOTYPES[if index == 2 { 1 } else { index }].owner, name)
}

thread_local! {
    static NODE_STREAM_PROTOTYPE_VALUES: std::cell::RefCell<[Option<NativeValue>; NODE_STREAM_KINDS.len()]> =
        const { std::cell::RefCell::new([const { None }; NODE_STREAM_KINDS.len()]) };
}
fn native_clear_stream_prototypes() {
    NODE_STREAM_PROTOTYPE_VALUES.with(|slots| *slots.borrow_mut() = [const { None }; NODE_STREAM_KINDS.len()]);
    node_zlib_clear_flush_chunks();
}
/// Whether a value is the prototype of a stream class.
fn native_is_stream_prototype(value: &NativeValue) -> bool {
    NODE_STREAM_KINDS.iter().any(|(_, name)| {
        native_stream_prototype(name).is_some_and(|prototype| native_value_eq(&prototype, value))
    })
}
/// `stream.Readable.prototype` and the others, for reflection and for objects
/// that a constructor function links to them.
fn native_stream_prototype(name: &str) -> Option<NativeValue> {
    let index = NODE_STREAM_KINDS.iter().position(|(_, own)| *own == name)?;
    if let Some(value) = NODE_STREAM_PROTOTYPE_VALUES.with(|slots| slots.borrow()[index].clone()) {
        return Some(value);
    }
    let value = native_ordinary_object_construct(Vec::new());
    let NativeValue::Object(object) = &value else { unreachable!("a new object") };
    let prototype = &NODE_STREAM_PROTOTYPES[index];
    let parent = match prototype.parent {
        Some(parent) => native_stream_prototype(NODE_STREAM_KINDS[parent].1)?,
        None => NativeValue::Object(native_event_emitter_prototype_store()),
    };
    native_set_instance_prototype(object, parent);
    for name in prototype.methods {
        native_value_set(value.clone(), runtime::string(name), node_stream_method_value(index, name));
    }
    if matches!(index, 1 | 2) {
        native_value_set(value.clone(), runtime::string("_writev"), NativeValue::Null);
    }
    for (name, writes) in prototype.accessors {
        native_define_ordinary_accessor(
            value.clone(),
            node_stream_text(name),
            NativeValue::Host(prototype.getter, name),
            if *writes { NativeValue::Host(prototype.setter, name) } else { NativeValue::Undefined },
            NativeValue::Boolean(false),
            NativeValue::Boolean(false),
        );
    }
    if index == 0 {
        native_value_symbol_set(
            value.clone(),
            runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator),
            NativeValue::Host("Readable.prototype", "[Symbol.asyncIterator]"),
        );
    }
    NODE_STREAM_PROTOTYPE_VALUES.with(|slots| slots.borrow_mut()[index] = Some(value.clone()));
    Some(value)
}

/// A property that a stream inherits from the native stream classes.
fn native_stream_property(stream: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    let state = node_stream_state(stream)?;
    let name = key.well_formed_utf8()?;
    match name {
        "_readableState" => return node_stream_view(&state, 0),
        "_writableState" => return node_stream_view(&state, 1),
        _ => {}
    }
    let kind = node_stream_kind_index(state.with(|state| state.kind));
    match node_stream_inherited(kind, name)? {
        NodeStreamMember::Method(function) => Some(function),
        NodeStreamMember::Accessor(..) => Some(node_stream_accessor(&state, stream, name)),
    }
}
/// The value of an accessor of any stream class.
fn node_stream_accessor(state: &NodeStreamRef, stream: &NativeValue, name: &str) -> NativeValue {
    match name {
        "autoClose" | "pending" => node_file_get(state, stream, name),
        "_closed" => NativeValue::Boolean(!node_stream_truthy(&node_stream_member(stream, "_handle"))),
        _ => node_stream_get(state, name),
    }
}
/// Whether an assignment reached an accessor of the native stream classes.
fn native_stream_property_set(stream: &NativeValue, key: &runtime::JsString, value: &NativeValue) -> bool {
    let (Some(state), Some(name)) = (node_stream_state(stream), key.well_formed_utf8()) else {
        return false;
    };
    let kind = node_stream_kind_index(state.with(|state| state.kind));
    let Some(NodeStreamMember::Accessor(_, setter)) = node_stream_inherited(kind, name) else {
        return false;
    };
    if matches!(setter, NativeValue::Undefined) {
        runtime::throw_type_error(format!(
            "Cannot set property {name} of #<{}> which has only a getter",
            NODE_STREAM_KINDS[kind].1
        ));
    }
    node_stream_set(&state, name, value);
    true
}
/// `Readable.from`, which every class that reads inherits.
fn native_stream_static(class: &str, key: &runtime::JsString) -> Option<NativeValue> {
    let name = key.well_formed_utf8()?;
    Some(match (class, name) {
        ("Readable", "from") => NativeValue::Host("Readable", "from"),
        ("Duplex", "from") => NativeValue::Host("Duplex", "from"),
        ("Readable", "fromWeb") => NativeValue::Host("Readable", "fromWeb"),
        ("Readable", "toWeb") => NativeValue::Host("Readable", "toWeb"),
        ("Readable", "wrap") => NativeValue::Host("Readable", "wrap"),
        ("Writable", "fromWeb") => NativeValue::Host("Writable", "fromWeb"),
        ("Writable", "toWeb") => NativeValue::Host("Writable", "toWeb"),
        ("Duplex", "fromWeb") => NativeValue::Host("Duplex", "fromWeb"),
        ("Duplex", "toWeb") => NativeValue::Host("Duplex", "toWeb"),
        _ => return None,
    })
}
/// `stream.isReadable` and the other queries.
fn native_stream_query(name: &str, stream: &NativeValue) -> NativeValue {
    let Some(state) = node_stream_state(stream) else {
        return match name {
            "isDisturbed" | "isErrored" => NativeValue::Boolean(false),
            _ => NativeValue::Null,
        };
    };
    let member = |name: &str| node_stream_truthy(&node_stream_member(stream, name));
    let destroyed = || {
        member("destroyed")
            || state.with(|state| match (&state.writable, &state.readable) {
                (Some(writable), _) => writable.side.destroyed,
                (None, readable) => readable.as_ref().is_some_and(|readable| readable.side.destroyed),
            })
    };
    match name {
        "isDisturbed" => NativeValue::Boolean(member("readableDidRead") || member("readableAborted")),
        "isErrored" => NativeValue::Boolean(state.with(|state| match (&state.readable, &state.writable) {
            (Some(readable), _) => readable.side.error_emitted,
            (None, writable) => writable.as_ref().is_some_and(|writable| writable.side.error_emitted),
        })),
        "isDestroyed" => NativeValue::Boolean(destroyed()),
        side => {
            let sides = NodeStreamSides::of(&state);
            let property = if side == "isReadable" { "readable" } else { "writable" };
            if !matches!(node_stream_member(stream, property), NativeValue::Boolean(_)) {
                return NativeValue::Null;
            }
            NativeValue::Boolean(
                !destroyed()
                    && if side == "isReadable" { sides.readable_now(stream) } else { sides.writable_now(stream) },
            )
        }
    }
}
fn native_stream_symbol(stream: &NativeValue, key: &runtime::JsSymbol) -> Option<NativeValue> {
    let iterator = runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator);
    (runtime::symbol_ptr_eq(key, &iterator)
        && node_stream_state(stream)?.with(|state| state.readable.is_some()))
    .then_some(NativeValue::Host("Readable.prototype", "[Symbol.asyncIterator]"))
}
fn native_stream_is_writable(object: &NativeInstance) -> bool {
    object.stream.as_ref().is_some_and(|state| state.with(|state| state.writable.is_some()))
}
fn native_node_stream_construct(stream: &NativeValue, kind: &str, args: Vec<NativeValue>) {
    let kind = NODE_STREAM_KINDS.iter().find(|(_, name)| *name == kind).expect("a stream class").0;
    if matches!(kind, NodeStreamKind::ReadStream | NodeStreamKind::WriteStream) {
        native_file_stream_construct(kind, stream, &args);
        return;
    }
    if kind == NodeStreamKind::Zlib || kind.codec().is_some() {
        native_zlib_stream_construct(kind, stream, &args);
        return;
    }
    node_stream_construct(kind, stream, node_stream_argument(&args, 0));
}
/// A stream class called without `new`: it initializes an object that inherits
/// from its prototype and otherwise creates a stream.
fn native_node_stream_initialize(kind: &'static str, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if matches!(receiver, NativeValue::Object(_) | NativeValue::Record(..)) {
        let prototype = native_stream_prototype(kind).expect("a stream class");
        let mut current = native_stream_object_prototype(&receiver);
        while let Some(value) = current {
            if native_value_eq(&value, &prototype) {
                native_node_stream_construct(&receiver, kind, args);
                return NativeValue::Undefined;
            }
            current = native_stream_object_prototype(&value);
        }
    }
    node_stream_new(kind, args)
}
fn native_stream_object_prototype(value: &NativeValue) -> Option<NativeValue> {
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = value else { return None };
    native_instance_prototype(object)
}
fn node_stream_optional_flag(value: Option<bool>) -> NativeValue {
    value.map_or(NativeValue::Null, NativeValue::Boolean)
}
fn node_stream_array(values: Vec<NativeValue>) -> NativeValue {
    NativeValue::Array(runtime::array_new(values))
}
fn node_stream_get(state: &NodeStreamRef, name: &str) -> NativeValue {
    state.with(|state| {
        let duplex = state.readable.is_some() && state.writable.is_some();
        let first = state.readable.as_ref().map(|readable| &readable.side);
        let side = first.or(state.writable.as_ref().map(|writable| &writable.side)).expect("a stream side");
        match name {
            "destroyed" if duplex => {
                return NativeValue::Boolean(
                    side.destroyed && state.writable.as_ref().is_some_and(|writable| writable.side.destroyed),
                );
            }
            "destroyed" => return NativeValue::Boolean(side.destroyed),
            "closed" => return NativeValue::Boolean(side.closed),
            "errored" => return side.errored.clone().unwrap_or(NativeValue::Null),
            "allowHalfOpen" => return NativeValue::Boolean(state.allow_half_open),
            _ => {}
        }
        if let Some(readable) = &state.readable {
            let side = &readable.side;
            match name {
                "readable" => {
                    return NativeValue::Boolean(
                        side.enabled != Some(false)
                            && !side.destroyed
                            && !side.error_emitted
                            && !readable.end_emitted,
                    );
                }
                "readableDidRead" => return NativeValue::Boolean(readable.data_emitted),
                "readableAborted" => {
                    return NativeValue::Boolean(
                        side.enabled != Some(false)
                            && (side.destroyed || side.errored.is_some())
                            && !readable.end_emitted,
                    );
                }
                "readableHighWaterMark" => return NativeValue::Number(side.high_water_mark),
                "readableBuffer" => return node_stream_array(readable.buffer.iter().cloned().collect()),
                "readableFlowing" => return node_stream_optional_flag(readable.flowing),
                "readableLength" => return NativeValue::Number(side.length),
                "readableObjectMode" => return NativeValue::Boolean(side.object_mode),
                "readableEncoding" => return readable.encoding.clone(),
                "readableEnded" => return NativeValue::Boolean(readable.end_emitted),
                _ => {}
            }
        }
        let Some(writable) = &state.writable else { return NativeValue::Undefined };
        let side = &writable.side;
        match name {
            "writable" => NativeValue::Boolean(
                side.enabled != Some(false)
                    && !writable.ending
                    && !side.ended
                    && !side.destroyed
                    && side.errored.is_none(),
            ),
            "writableFinished" => NativeValue::Boolean(writable.finished),
            "writableObjectMode" => NativeValue::Boolean(side.object_mode),
            "writableBuffer" => node_stream_buffered(writable),
            "writableEnded" => NativeValue::Boolean(writable.ending),
            "writableNeedDrain" => {
                NativeValue::Boolean(writable.need_drain && !writable.ending && !side.destroyed)
            }
            "writableHighWaterMark" => NativeValue::Number(side.high_water_mark),
            "writableCorked" => NativeValue::Number(writable.corked),
            "writableLength" => NativeValue::Number(side.length),
            "writableAborted" => NativeValue::Boolean(
                side.enabled != Some(false)
                    && (side.destroyed || side.errored.is_some())
                    && !writable.finished,
            ),
            _ => NativeValue::Undefined,
        }
    })
}
fn node_stream_buffered(writable: &NodeWritable) -> NativeValue {
    node_stream_array(
        writable
            .buffered
            .iter()
            .map(|write| {
                native_ordinary_object_construct(Vec::new()).clone_with([
                    ("chunk", write.chunk.clone()),
                    ("encoding", write.encoding.clone()),
                    (
                        "callback",
                        write.callback.clone().unwrap_or(NativeValue::Host("internal/streams", "nop")),
                    ),
                ])
            })
            .collect(),
    )
}
fn node_stream_set(state: &NodeStreamRef, name: &str, value: &NativeValue) {
    let flag = node_stream_truthy(value);
    match name {
        "destroyed" => node_stream_sides(state, |side| side.destroyed = flag),
        "readable" => node_readable(state, |readable| readable.side.enabled = Some(flag)),
        "writable" => node_writable(state, |writable| writable.side.enabled = Some(flag)),
        "readableFlowing" => node_readable(state, |readable| {
            readable.flowing = (!matches!(value, NativeValue::Undefined | NativeValue::Null)).then_some(flag);
        }),
        "autoClose" => {
            let closes = node_stream_truthy(value);
            node_stream_sides(state, |side| side.auto_destroy = closes);
        }
        "allowHalfOpen" => {
            let half = !matches!(value, NativeValue::Boolean(false));
            state.with_mut(|state| state.allow_half_open = half);
        }
        _ => node_stream_unported(&format!("assigning {name} of a stream")),
    }
}

// `_readableState` and `_writableState`: objects whose accessors read the
// state of their stream.

#[derive(Clone)]
struct NodeStreamView(NodeStreamRef);
impl runtime::HeapValue for NodeStreamView {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        tracer.edge(&self.0);
    }
}
const NODE_READABLE_STATE: &[&str] = &[
    "highWaterMark", "buffer", "length", "pipes", "awaitDrainWriters", "objectMode", "ended", "endEmitted",
    "reading", "constructed", "sync", "needReadable", "emittedReadable", "readableListening",
    "resumeScheduled", "errorEmitted", "emitClose", "autoDestroy", "destroyed", "closed", "closeEmitted",
    "multiAwaitDrain", "readingMore", "dataEmitted", "errored", "defaultEncoding", "decoder", "encoding",
    "flowing", "pipesCount", "paused", "readable",
];
const NODE_WRITABLE_STATE: &[&str] = &[
    "highWaterMark", "length", "corked", "writelen", "pendingcb", "objectMode", "finalCalled", "needDrain",
    "ending", "ended", "finished", "destroyed", "decodeStrings", "writing", "sync", "bufferProcessing",
    "constructed", "prefinished", "errorEmitted", "emitClose", "autoDestroy", "closed", "closeEmitted",
    "allBuffers", "errored", "writable", "defaultEncoding", "buffered", "bufferedRequestCount",
];
fn node_stream_view(state: &NodeStreamRef, side: usize) -> Option<NativeValue> {
    let (present, known) = state.with(|state| {
        (
            if side == 0 { state.readable.is_some() } else { state.writable.is_some() },
            state.views[side].clone(),
        )
    });
    if !present || known.is_some() {
        return known;
    }
    let (names, getter, setter) = if side == 0 {
        (NODE_READABLE_STATE, "get ReadableState", "set ReadableState")
    } else {
        (NODE_WRITABLE_STATE, "get WritableState", "set WritableState")
    };
    let view = native_ordinary_object_construct(Vec::new());
    for name in names {
        native_define_ordinary_accessor(
            view.clone(),
            node_stream_text(name),
            NativeValue::Host(getter, name),
            NativeValue::Host(setter, name),
            NativeValue::Boolean(matches!(*name, "highWaterMark" | "length" | "corked" | "buffer" | "pipes" | "writelen" | "pendingcb")),
            NativeValue::Boolean(true),
        );
    }
    if side == 1 {
        native_define_ordinary_data_descriptor(&view, &runtime::string("getBuffer"), runtime::DataDescriptor {
            value: Some(NativeValue::Host("WritableState", "getBuffer")),
            writable: Some(true),
            enumerable: Some(false),
            configurable: Some(true),
        });
    }
    if let NativeValue::Object(object) = &view {
        let key = runtime::WeakKey::new(object);
        runtime::weak_map_set(&key, &key, NodeStreamView(state.clone()));
    }
    state.with_mut(|state| state.views[side] = Some(view.clone()));
    Some(view)
}
fn node_stream_viewed(view: &NativeValue) -> NodeStreamRef {
    if let NativeValue::Object(object) = view {
        let key = runtime::WeakKey::new(object);
        if let Some(NodeStreamView(state)) = runtime::weak_map_get::<NodeStreamView>(&key, &key) {
            return state;
        }
    }
    runtime::throw_type_error("Illegal invocation".into())
}
fn node_side_flag<'a>(side: &'a mut NodeStreamSide, name: &str) -> Option<&'a mut bool> {
    Some(match name {
        "objectMode" => &mut side.object_mode,
        "ended" => &mut side.ended,
        "constructed" => &mut side.constructed,
        "sync" => &mut side.sync,
        "errorEmitted" => &mut side.error_emitted,
        "emitClose" => &mut side.emit_close,
        "autoDestroy" => &mut side.auto_destroy,
        "destroyed" => &mut side.destroyed,
        "closed" => &mut side.closed,
        "closeEmitted" => &mut side.close_emitted,
        _ => return None,
    })
}
fn node_readable_flag<'a>(readable: &'a mut NodeReadable, name: &str) -> Option<&'a mut bool> {
    Some(match name {
        "endEmitted" => &mut readable.end_emitted,
        "reading" => &mut readable.reading,
        "needReadable" => &mut readable.need_readable,
        "emittedReadable" => &mut readable.emitted_readable,
        "readableListening" => &mut readable.readable_listening,
        "resumeScheduled" => &mut readable.resume_scheduled,
        "multiAwaitDrain" => &mut readable.multi_await_drain,
        "readingMore" => &mut readable.reading_more,
        "dataEmitted" => &mut readable.data_emitted,
        name => return node_side_flag(&mut readable.side, name),
    })
}
fn node_writable_flag<'a>(writable: &'a mut NodeWritable, name: &str) -> Option<&'a mut bool> {
    Some(match name {
        "finalCalled" => &mut writable.final_called,
        "needDrain" => &mut writable.need_drain,
        "ending" => &mut writable.ending,
        "finished" => &mut writable.finished,
        "decodeStrings" => &mut writable.decode_strings,
        "writing" => &mut writable.writing,
        "bufferProcessing" => &mut writable.buffer_processing,
        "prefinished" => &mut writable.prefinished,
        "allBuffers" => &mut writable.all_buffers,
        name => return node_side_flag(&mut writable.side, name),
    })
}
fn node_side_get(side: &NodeStreamSide, name: &str) -> NativeValue {
    match name {
        "highWaterMark" => NativeValue::Number(side.high_water_mark),
        "length" => NativeValue::Number(side.length),
        "errored" => side.errored.clone().unwrap_or(NativeValue::Null),
        "defaultEncoding" => NativeValue::String(side.default_encoding.clone()),
        "readable" | "writable" => side.enabled.map_or(NativeValue::Undefined, NativeValue::Boolean),
        _ => NativeValue::Undefined,
    }
}
fn node_readable_state_get(state: &NodeStreamRef, name: &str) -> NativeValue {
    node_readable(state, |readable| {
        if let Some(flag) = node_readable_flag(readable, name) {
            return NativeValue::Boolean(*flag);
        }
        match name {
            "buffer" => node_stream_array(readable.buffer.iter().cloned().collect()),
            "pipes" => node_stream_array(readable.pipes.clone()),
            "pipesCount" => NativeValue::Number(readable.pipes.len() as f64),
            "awaitDrainWriters" => match readable.await_drain.as_slice() {
                [] => NativeValue::Null,
                [writer] if !readable.multi_await_drain => writer.clone(),
                writers => node_stream_array(writers.to_vec()),
            },
            "flowing" => node_stream_optional_flag(readable.flowing),
            "paused" => NativeValue::Boolean(readable.paused == Some(true)),
            "encoding" => readable.encoding.clone(),
            "decoder" => match &readable.decoder {
                Some((encoding, _)) => native_ordinary_object_construct(Vec::new())
                    .clone_with([("encoding", NativeValue::String(encoding.clone()))]),
                None => NativeValue::Null,
            },
            name => node_side_get(&readable.side, name),
        }
    })
}
fn node_writable_state_get(state: &NodeStreamRef, name: &str) -> NativeValue {
    node_writable(state, |writable| {
        if let Some(flag) = node_writable_flag(writable, name) {
            return NativeValue::Boolean(*flag);
        }
        match name {
            "corked" => NativeValue::Number(writable.corked),
            "writelen" => NativeValue::Number(writable.write_length),
            "pendingcb" => NativeValue::Number(writable.pending_callbacks),
            "buffered" | "getBuffer" => node_stream_buffered(writable),
            "bufferedRequestCount" => NativeValue::Number(writable.buffered.len() as f64),
            name => node_side_get(&writable.side, name),
        }
    })
}
fn node_stream_state_set(state: &NodeStreamRef, readable: bool, name: &str, value: NativeValue) {
    let truthy = node_stream_truthy(&value);
    let present = !matches!(value, NativeValue::Undefined | NativeValue::Null);
    let done = if readable {
        node_readable(state, |readable| {
            if let Some(flag) = node_readable_flag(readable, name) {
                *flag = truthy;
                return true;
            }
            match name {
                "flowing" => readable.flowing = present.then_some(truthy),
                "paused" => readable.paused = Some(truthy),
                "encoding" => readable.encoding = value.clone(),
                _ => return node_side_set(&mut readable.side, name, &value),
            }
            true
        })
    } else {
        node_writable(state, |writable| {
            if let Some(flag) = node_writable_flag(writable, name) {
                *flag = truthy;
                return true;
            }
            match (name, &value) {
                ("corked", NativeValue::Number(count)) => writable.corked = *count,
                ("pendingcb", NativeValue::Number(count)) => writable.pending_callbacks = *count,
                _ => return node_side_set(&mut writable.side, name, &value),
            }
            true
        })
    };
    if !done {
        node_stream_unported(&format!("assigning {name} of a stream state"));
    }
}
fn node_side_set(side: &mut NodeStreamSide, name: &str, value: &NativeValue) -> bool {
    match (name, value) {
        ("highWaterMark", NativeValue::Number(mark)) => side.high_water_mark = *mark,
        ("length", NativeValue::Number(length)) => side.length = *length,
        ("errored", NativeValue::Null | NativeValue::Undefined) => side.errored = None,
        ("errored", value) => side.errored = Some(value.clone()),
        ("defaultEncoding", NativeValue::String(name)) => side.default_encoding = name.clone(),
        ("readable" | "writable", value) => side.enabled = Some(native_value_test(value, "truthy")),
        _ => return false,
    }
    true
}

fn native_stream_host_call(
    owner: &'static str,
    name: &'static str,
    stream: NativeValue,
    args: Vec<NativeValue>,
) -> NativeValue {
    match owner {
        "internal/streams" => return node_stream_internal(name, stream, args),
        "get ReadableState" => return node_readable_state_get(&node_stream_viewed(&stream), name),
        "get WritableState" | "WritableState" => {
            return node_writable_state_get(&node_stream_viewed(&stream), name);
        }
        "set ReadableState" | "set WritableState" => {
            let value = node_stream_argument(&args, 0);
            node_stream_state_set(&node_stream_viewed(&stream), owner == "set ReadableState", name, value);
            return NativeValue::Undefined;
        }
        "Readable" if name == "from" => return native_node_readable_from(node_stream_argument(&args, 0), node_stream_argument(&args, 1)),
        "Readable" | "Writable" | "Duplex" => return native_host_unported(owner, name),
        "Readable async iterator" => return node_stream_iterator_call(name, &stream, node_stream_argument(&args, 0)),
        _ => {}
    }
    if owner.starts_with("get ") {
        return match node_stream_state(&stream) {
            Some(state) => node_stream_accessor(&state, &stream, name),
            None if name.ends_with("Encoding") || name == "errored" => NativeValue::Null,
            None if matches!(name, "readableLength" | "writableLength" | "readableHighWaterMark" | "writableHighWaterMark") => {
                NativeValue::Undefined
            }
            None => NativeValue::Boolean(false),
        };
    }
    if owner.starts_with("set ") {
        if let Some(state) = node_stream_state(&stream) {
            node_stream_set(&state, name, &node_stream_argument(&args, 0));
        }
        return NativeValue::Undefined;
    }
    let argument = |index: usize| node_stream_argument(&args, index);
    let unimplemented = |name: &str| -> ! {
        runtime::throw_value(node_stream_error(
            "Error",
            &format!("The {name}() method is not implemented"),
            "ERR_METHOD_NOT_IMPLEMENTED",
        ))
    };
    if matches!(owner, "ReadStream.prototype" | "WriteStream.prototype") {
        return node_file_stream_call(owner, name, &stream, &args);
    }
    if owner == "Zlib.prototype" {
        return node_zlib_stream_call(name, &stream, &args);
    }
    match (owner, name) {
        (_, "destroy") => node_stream_destroy(&stream, argument(0), argument(1)),
        (_, "_undestroy") => {
            if let Some(state) = node_stream_state(&stream) {
                node_stream_undestroy(&state);
            }
            return NativeValue::Undefined;
        }
        (_, "_destroy") => {
            node_stream_call(&argument(1), vec![argument(0)]);
            return NativeValue::Undefined;
        }
        ("Readable.prototype", "push") => {
            return NativeValue::Boolean(node_readable_push(&stream, argument(0), argument(1)));
        }
        ("Readable.prototype", "unshift") => {
            return NativeValue::Boolean(node_readable_unshift(&stream, argument(0), argument(1)));
        }
        ("Readable.prototype", "isPaused") => {
            let state = node_stream_receiver(&stream, "_readableState");
            return NativeValue::Boolean(node_readable(&state, |readable| {
                readable.paused == Some(true) || readable.flowing == Some(false)
            }));
        }
        ("Readable.prototype", "setEncoding") => node_readable_set_encoding(&stream, &argument(0)),
        ("Readable.prototype", "read") => return node_readable_read(&stream, argument(0)),
        ("Readable.prototype", "pipe") => return node_readable_pipe(&stream, argument(0), &argument(1)),
        ("Readable.prototype", "unpipe") => node_readable_unpipe(&stream, argument(0)),
        ("Readable.prototype", "resume") => node_readable_resume(&stream),
        ("Readable.prototype", "pause") => node_readable_pause(&stream),
        ("Readable.prototype", "[Symbol.asyncIterator]" | "iterator") => {
            return node_stream_iterator(&stream, &argument(0));
        }
        ("Readable.prototype" | "Writable.prototype", "_read" | "_write")
        | ("Transform.prototype", "_transform") => {
            let batch = node_stream_member(&stream, "_writev");
            if name == "_write" && node_stream_truthy(&batch) {
                let write = native_ordinary_object_construct(Vec::new())
                    .clone_with([("chunk", argument(0)), ("encoding", argument(1))]);
                node_stream_send(&stream, "_writev", vec![node_stream_array(vec![write]), argument(2)]);
                return NativeValue::Undefined;
            }
            unimplemented(name)
        }
        ("Writable.prototype", "pipe") => {
            let error = node_stream_error("Error", "Cannot pipe, not readable", "ERR_STREAM_CANNOT_PIPE");
            node_stream_error_or_destroy(&stream, error, false);
            return NativeValue::Undefined;
        }
        ("Writable.prototype", "write") => {
            let (chunk, mut encoding, mut callback) = (argument(0), argument(1), argument(2));
            if !matches!(chunk, NativeValue::Undefined | NativeValue::Null) && native_value_is_function(&encoding) {
                callback = std::mem::replace(&mut encoding, NativeValue::Null);
            }
            let written = node_writable_write(&stream, chunk, encoding, callback);
            return NativeValue::Boolean(matches!(written, Ok(true)));
        }
        ("Writable.prototype", "cork") => {
            let state = node_stream_receiver(&stream, "_writableState");
            node_writable(&state, |writable| writable.corked += 1.0);
            return NativeValue::Undefined;
        }
        ("Writable.prototype", "uncork") => {
            node_writable_uncork(&stream);
            return NativeValue::Undefined;
        }
        ("Writable.prototype", "setDefaultEncoding") => {
            let state = node_stream_receiver(&stream, "_writableState");
            let encoding = match argument(0) {
                NativeValue::String(name) => {
                    NativeValue::String(runtime::string(&name.to_utf8_lossy().to_ascii_lowercase()))
                }
                encoding => encoding,
            };
            let Some(encoding) = node_stream_encoding(&encoding) else {
                node_stream_unknown_encoding(&encoding);
            };
            node_writable(&state, |writable| writable.side.default_encoding = encoding);
        }
        ("Writable.prototype", "end") => node_writable_end(&stream, argument(0), argument(1), argument(2)),
        ("Transform.prototype", "_final") => {
            node_transform_final(&stream, Some(argument(0)).filter(native_value_is_function));
            return NativeValue::Undefined;
        }
        ("Transform.prototype", "_write") => {
            node_transform_write(&stream, argument(0), argument(1), argument(2));
            return NativeValue::Undefined;
        }
        ("Transform.prototype", "_read") => {
            let callback = node_stream_state(&stream)
                .and_then(|state| state.with_mut(|state| state.transform_callback.take()));
            if let Some(callback) = callback {
                node_stream_call(&callback, Vec::new());
            }
            return NativeValue::Undefined;
        }
        ("PassThrough.prototype", "_transform") => {
            node_stream_call(&argument(2), vec![NativeValue::Null, argument(0)]);
            return NativeValue::Undefined;
        }
        _ => node_stream_unported(&format!("{owner}.{name}")),
    }
    stream
}

// Async iteration.

type NodeStreamGenerator = runtime::JsAsyncGenerator<NativeValue, NativeValue, NativeValue>;
type NodeStreamBody = runtime::AsyncGeneratorBody<NativeValue, NativeValue>;
type NodeStreamBodyStep = runtime::GeneratorStep<runtime::AsyncGeneratorYield<NativeValue>, NativeValue>;

#[derive(Clone)]
struct NodeStreamIterator(NodeStreamGenerator);
impl runtime::HeapValue for NodeStreamIterator {}

#[derive(Default)]
struct NodeStreamIteration {
    /// Nothing, an end without an error, or an error.
    ended: Option<Option<NativeValue>>,
    waiting: Option<runtime::JsPromise<NativeValue>>,
}
#[derive(Clone)]
struct NodeStreamCursor {
    stream: NativeValue,
    keep: bool,
    iteration: std::rc::Rc<std::cell::RefCell<NodeStreamIteration>>,
    /// The `readable` listener and the function that stops watching the end.
    hooks: std::rc::Rc<std::cell::RefCell<Vec<NativeValue>>>,
}
fn node_stream_iterator(stream: &NativeValue, options: &NativeValue) -> NativeValue {
    let keep = node_stream_truthy(options)
        && matches!(
            native_value_get(options.clone(), runtime::string("destroyOnReturn")),
            NativeValue::Boolean(false)
        );
    let cursor = NodeStreamCursor {
        stream: stream.clone(),
        keep,
        iteration: Default::default(),
        hooks: Default::default(),
    };
    let generator = runtime::async_generator_new(move |generator: NodeStreamBody, _| {
        cursor.start();
        cursor.step(generator)
    });
    let iterator = native_ordinary_object_construct(Vec::new());
    let NativeValue::Object(object) = &iterator else { unreachable!("a new object") };
    let key = runtime::WeakKey::new(object);
    runtime::weak_map_set(&key, &key, NodeStreamIterator(generator));
    for name in ["next", "return", "throw"] {
        native_define_ordinary_data_descriptor(&iterator, &runtime::string(name), runtime::DataDescriptor {
            value: Some(NativeValue::Host("Readable async iterator", name)),
            writable: Some(true),
            enumerable: Some(false),
            configurable: Some(true),
        });
    }
    native_value_symbol_set(
        iterator.clone(),
        runtime::symbol_well_known(runtime::WellKnownSymbol::AsyncIterator),
        NativeValue::IteratorIdentity,
    );
    node_stream_define(&iterator, "stream", stream.clone());
    iterator
}
fn node_stream_iterator_call(name: &str, iterator: &NativeValue, value: NativeValue) -> NativeValue {
    let generator = match iterator {
        NativeValue::Object(object) => {
            let key = runtime::WeakKey::new(object);
            runtime::weak_map_get::<NodeStreamIterator>(&key, &key)
        }
        _ => None,
    };
    let Some(NodeStreamIterator(generator)) = generator else {
        runtime::throw_type_error(format!("{name} method called on incompatible receiver"));
    };
    let convert = |step| match step {
        runtime::AsyncGeneratorStep::Yielded(value) => native_iterator_result(value, false),
        runtime::AsyncGeneratorStep::Returned(value) => {
            native_iterator_result(value.unwrap_or(NativeValue::Undefined), true)
        }
    };
    NativeValue::Promise(match name {
        "next" => runtime::async_generator_next(&generator, value, convert),
        "return" => runtime::async_generator_return_awaited(
            &generator,
            move || native_promise_resolved(value),
            |value: NativeValue| value,
            convert,
        ),
        _ => runtime::async_generator_throw(&generator, runtime::caught_value(value), convert),
    })
}
impl NodeStreamCursor {
    fn wake(iteration: &std::rc::Rc<std::cell::RefCell<NodeStreamIteration>>) {
        let waiting = iteration.borrow_mut().waiting.take();
        if let Some(promise) = waiting {
            runtime::promise_fulfill(&promise, NativeValue::Undefined);
        }
    }
    fn start(&self) {
        let iteration = self.iteration.clone();
        let next = node_stream_function(Vec::new(), move |_| {
            Self::wake(&iteration);
            NativeValue::Undefined
        });
        node_stream_send(&self.stream, "on", vec![node_stream_text("readable"), next.clone()]);
        let iteration = self.iteration.clone();
        let ended = node_stream_function(Vec::new(), move |args| {
            let error = Some(node_stream_argument(&args, 0)).filter(node_stream_truthy);
            {
                let mut iteration = iteration.borrow_mut();
                let known = iteration.ended.take().flatten();
                iteration.ended = Some(match (known, error) {
                    (Some(known), Some(error)) => Some(node_stream_aggregate(known, error)),
                    (_, error) => error,
                });
            }
            Self::wake(&iteration);
            NativeValue::Undefined
        });
        let options = native_ordinary_object_construct(Vec::new())
            .clone_with([("writable", NativeValue::Boolean(false))]);
        let stop = native_node_stream_finished(&self.stream, &options, ended);
        *self.hooks.borrow_mut() = vec![next, stop];
    }
    fn step(self, generator: NodeStreamBody) -> NodeStreamBodyStep {
        let mut chunk = NativeValue::Null;
        if !node_stream_truthy(&node_stream_member(&self.stream, "destroyed")) {
            match node_stream_read(&self.stream) {
                Ok(value) => chunk = value,
                Err(error) => self.fail(error),
            }
        }
        if !matches!(chunk, NativeValue::Null) {
            self.suspend(&generator);
            return runtime::GeneratorStep::Yielded(if native_promise_primitive(&chunk) || node_stream_buffer(&chunk).is_some() {
                runtime::AsyncGeneratorYield::Value(chunk)
            } else {
                return node_stream_yield(self, generator, chunk);
            });
        }
        let ended = self.iteration.borrow().ended.clone();
        match ended {
            Some(Some(error)) => self.fail(error),
            Some(None) => {
                self.finish();
                runtime::GeneratorStep::Returned(None)
            }
            None => {
                let promise = runtime::promise_new::<NativeValue>();
                self.iteration.borrow_mut().waiting = Some(promise.clone());
                self.suspend(&generator);
                runtime::GeneratorStep::Yielded(runtime::async_generator_await(promise))
            }
        }
    }
    fn suspend(&self, generator: &NodeStreamBody) {
        let cursor = self.clone();
        runtime::generator_suspend(generator, move |generator, command| match command {
            runtime::GeneratorCommand::Next(_) => cursor.step(generator),
            runtime::GeneratorCommand::Return(value) => {
                cursor.finish();
                runtime::GeneratorStep::Returned(value)
            }
            runtime::GeneratorCommand::Throw(reason) => cursor.fail(native_caught(reason)),
        });
    }
    fn fail(&self, error: NativeValue) -> ! {
        let known = self.iteration.borrow_mut().ended.take().flatten();
        let error = match known {
            Some(known) => node_stream_aggregate(known, error),
            None => error,
        };
        self.iteration.borrow_mut().ended = Some(Some(error.clone()));
        self.finish();
        runtime::throw_value(error)
    }
    fn finish(&self) {
        let (failed, open) = {
            let iteration = self.iteration.borrow();
            (matches!(iteration.ended, Some(Some(_))), iteration.ended.is_none())
        };
        let destroys = node_stream_state(&self.stream).is_none_or(|state| {
            state.with(|state| state.readable.as_ref().is_some_and(|readable| readable.side.auto_destroy))
        });
        let hooks = std::mem::take(&mut *self.hooks.borrow_mut());
        if (failed || !self.keep) && (open || destroys) {
            node_stream_destroyer(&self.stream, NativeValue::Null);
        } else if let [next, stop] = hooks.as_slice() {
            node_stream_send(&self.stream, "off", vec![node_stream_text("readable"), next.clone()]);
            node_stream_call(stop, Vec::new());
        }
    }
}
fn node_stream_read(stream: &NativeValue) -> Result<NativeValue, NativeValue> {
    let mut chunk = NativeValue::Null;
    node_stream_caught(|| chunk = node_stream_send(stream, "read", Vec::new()))?;
    Ok(chunk)
}
/// `yield` of an object awaits it first, which matters for a thenable.
fn node_stream_yield(cursor: NodeStreamCursor, generator: NodeStreamBody, chunk: NativeValue) -> NodeStreamBodyStep {
    let promise = native_promise_resolved(chunk);
    runtime::generator_suspend(&generator, move |generator, command| match command {
        runtime::GeneratorCommand::Next(value) => {
            cursor.suspend(&generator);
            let value = runtime::async_generator_input::<NativeValue>(value);
            runtime::GeneratorStep::Yielded(runtime::AsyncGeneratorYield::Settled(value))
        }
        runtime::GeneratorCommand::Return(value) => {
            cursor.finish();
            runtime::GeneratorStep::Returned(value)
        }
        runtime::GeneratorCommand::Throw(reason) => cursor.fail(native_caught(reason)),
    });
    runtime::GeneratorStep::Yielded(runtime::async_generator_await(promise))
}

/// Ends a stream that its user is done with.
fn node_stream_destroyer(stream: &NativeValue, error: NativeValue) {
    let Some(state) = node_stream_state(stream) else {
        if node_stream_has(stream, "destroy") {
            node_stream_send(stream, "destroy", vec![error]);
        }
        return;
    };
    if node_stream_any(&state, |side| side.destroyed) {
        return;
    }
    let error = if node_stream_truthy(&error)
        || !(NodeStreamSides::of(&state).readable_now(stream) || NodeStreamSides::of(&state).writable_now(stream))
    {
        error
    } else {
        node_stream_abort_error(NativeValue::Undefined)
    };
    node_stream_send(stream, "destroy", vec![error]);
}

// `stream.finished`.

/// Node's `isReadableNodeStream` and related questions.
#[derive(Clone, Copy)]
struct NodeStreamSides {
    readable: bool,
    writable: bool,
    readable_finished: bool,
    writable_finished: bool,
    end_emitted: bool,
    write_ended: bool,
}
impl NodeStreamSides {
    fn of(state: &NodeStreamRef) -> Self {
        state.with(|state| {
            let (readable, writable) = (state.readable.as_ref(), state.writable.as_ref());
            let failed = |side: &NodeStreamSide| side.errored.is_some();
            Self {
                readable: readable.is_some_and(|own| writable.is_none() || own.side.enabled != Some(false)),
                writable: writable.is_some_and(|own| readable.is_none() || own.side.enabled != Some(false)),
                readable_finished: readable.is_some_and(|own| {
                    !failed(&own.side) && (own.end_emitted || (own.side.ended && own.side.length == 0.0))
                }),
                writable_finished: writable.is_some_and(|own| {
                    own.finished || (!failed(&own.side) && own.side.ended && own.side.length == 0.0)
                }),
                end_emitted: readable.is_some_and(|own| !failed(&own.side) && own.end_emitted),
                write_ended: writable.is_some_and(|own| own.ending || (!failed(&own.side) && own.side.ended)),
            }
        })
    }
    fn readable_now(self, stream: &NativeValue) -> bool {
        self.readable && !self.end_emitted && node_stream_truthy(&node_stream_member(stream, "readable"))
    }
    fn writable_now(self, stream: &NativeValue) -> bool {
        self.writable && !self.write_ended && node_stream_truthy(&node_stream_member(stream, "writable"))
    }
}
#[derive(Clone)]
struct NodeStreamEnd {
    stream: NativeValue,
    callback: NativeValue,
    readable: bool,
    writable: bool,
    /// Reading done, writing done, waits for `close`, reported.
    flags: std::rc::Rc<[std::cell::Cell<bool>; 4]>,
}
impl NodeStreamEnd {
    fn flag(&self, index: usize) -> bool {
        self.flags[index].get()
    }
    fn report(&self, error: Option<NativeValue>) {
        if !self.flags[3].replace(true) {
            let args = error.into_iter().collect();
            native_value_call_with_this(self.callback.clone(), self.stream.clone(), args, "callback");
        }
    }
    fn listener(&self, run: impl Fn(&NodeStreamEnd, NativeValue) + 'static) -> NativeValue {
        let end = self.clone();
        node_stream_function(vec![self.stream.clone(), self.callback.clone()], move |args| {
            run(&end, node_stream_argument(&args, 0));
            NativeValue::Undefined
        })
    }
    fn state(&self) -> NodeStreamRef {
        node_stream_state(&self.stream).expect("a watched stream")
    }
    fn side_done(&self, reading: bool) {
        self.flags[usize::from(!reading)].set(true);
        if node_stream_truthy(&node_stream_member(&self.stream, "destroyed")) {
            self.flags[2].set(false);
        }
        let (name, wanted) = if reading { ("writable", self.writable) } else { ("readable", self.readable) };
        if self.flag(2) && (wanted || !node_stream_truthy(&node_stream_member(&self.stream, name))) {
            return;
        }
        if !wanted || self.flag(usize::from(reading)) {
            self.report(None);
        }
    }
    fn closed(&self, check: bool) {
        let state = self.state();
        let errored = state.with(|state| {
            let writable = state.writable.as_ref().and_then(|writable| writable.side.errored.clone());
            writable.or_else(|| state.readable.as_ref().and_then(|readable| readable.side.errored.clone()))
        });
        if errored.is_some() {
            return self.report(errored);
        }
        let sides = NodeStreamSides::of(&state);
        let early = (self.readable && !self.flag(0) && sides.readable && !sides.readable_finished)
            || (self.writable && !self.flag(1) && !sides.writable_finished);
        self.report((check && early).then(|| {
            node_stream_error("Error", "Premature close", "ERR_STREAM_PREMATURE_CLOSE")
        }));
    }
}
/// Calls back when a stream has ended, failed or closed early, and answers the
/// function that stops watching.
fn native_node_stream_finished(stream: &NativeValue, options: &NativeValue, callback: NativeValue) -> NativeValue {
    let state = node_stream_receiver_any(stream);
    let option = |name: &str| {
        if node_stream_truthy(options) {
            native_value_get(options.clone(), runtime::string(name))
        } else {
            NativeValue::Undefined
        }
    };
    let sides = NodeStreamSides::of(&state);
    let wanted = |name: &str, own: bool| match option(name) {
        NativeValue::Undefined | NativeValue::Null => own,
        value => node_stream_truthy(&value),
    };
    let (readable, writable) = (wanted("readable", sides.readable), wanted("writable", sides.writable));
    let (waits, closed, error_emitted, pending) = state.with(|state| {
        let side = state.writable.as_ref().map_or_else(
            || &state.readable.as_ref().expect("a stream side").side,
            |writable| &writable.side,
        );
        let first = state.readable.as_ref().map_or(side, |readable| &readable.side);
        (
            side.auto_destroy && side.emit_close && !side.closed,
            first.closed,
            side.error_emitted || first.error_emitted,
            state.writable.as_ref().is_some_and(|writable| writable.pending_callbacks != 0.0),
        )
    });
    let waits = waits && sides.readable == readable && sides.writable == writable;
    let end = NodeStreamEnd {
        stream: stream.clone(),
        callback,
        readable,
        writable,
        flags: std::rc::Rc::new([
            std::cell::Cell::new(sides.readable_finished),
            std::cell::Cell::new(sides.writable_finished),
            std::cell::Cell::new(waits),
            std::cell::Cell::new(false),
        ]),
    };
    let mut listeners = vec![
        ("end", end.listener(|end, _| end.side_done(true))),
        ("finish", end.listener(|end, _| end.side_done(false))),
        ("error", end.listener(|end, error| end.report(Some(error)))),
        ("close", end.listener(|end, _| end.closed(true))),
    ];
    if matches!(option("error"), NativeValue::Boolean(false)) {
        listeners.remove(2);
    }
    for (event, listener) in &listeners {
        NodePipe::send(stream, "on", event, listener.clone());
    }
    let readable_now = sides.readable_now(stream);
    let writable_now = sides.writable_now(stream);
    let check = if closed {
        Some(true)
    } else if error_emitted {
        (!waits).then_some(false)
    } else {
        let written = !readable && (!waits || readable_now) && (sides.writable_finished || !writable_now) && !pending;
        let read = !writable && (!waits || writable_now) && (sides.readable_finished || !readable_now);
        (written || read).then_some(false)
    };
    if let Some(check) = check {
        let end = end.clone();
        node_stream_tick(move || end.closed(check));
    }
    let mut values = vec![stream.clone()];
    values.extend(listeners.iter().map(|(_, listener)| listener.clone()));
    let flags = end.flags.clone();
    let cleanup = {
        let stream = stream.clone();
        node_stream_function(values, move |_| {
            flags[3].set(true);
            for (event, listener) in &listeners {
                NodePipe::send(&stream, "removeListener", event, listener.clone());
            }
            NativeValue::Undefined
        })
    };
    if let NativeValue::AbortSignal(signal) = option("signal")
        && !closed
    {
        let (own, stop, source) = (end.clone(), cleanup.clone(), signal.downgrade());
        let abort = move || {
            if !own.flag(3) {
                node_stream_call(&stop, Vec::new());
                let reason = source
                    .upgrade()
                    .and_then(|signal| runtime::abort_signal_reason(&signal))
                    .unwrap_or(NativeValue::Undefined);
                own.flags[3].set(false);
                own.report(Some(node_stream_abort_error(reason)));
            }
        };
        if runtime::abort_signal_aborted(&signal) {
            node_stream_tick(abort);
        } else {
            let identity = std::rc::Rc::as_ptr(&end.flags) as *const () as usize;
            let traced = vec![end.stream.clone(), end.callback.clone(), cleanup.clone()];
            runtime::abort_signal_add_listener(
                &signal,
                identity,
                std::rc::Rc::new(move |_| abort()),
                std::rc::Rc::new(move |tracer| {
                    for value in &traced {
                        value.trace_native(tracer);
                        value.trace_native(tracer);
                    }
                }),
            );
        }
    }
    cleanup
}
fn node_stream_receiver_any(stream: &NativeValue) -> NodeStreamRef {
    node_stream_state(stream).unwrap_or_else(|| {
        runtime::throw_error_code(
            "js-rust: stream.finished is ported for native Node streams and WHATWG ReadableStreams only".into(),
            "JSR1031",
        )
    })
}
fn native_value_has_writable_state(value: &NativeValue) -> bool {
    node_stream_state(value).is_some_and(|state| state.with(|state| state.writable.is_some()))
}
fn native_value_has_stream_state(value: &NativeValue) -> bool {
    node_stream_state(value).is_some()
}

// `Readable.from`.

#[derive(Clone)]
struct NodeStreamSource {
    stream: NativeValue,
    iterator: NativeValue,
    asynchronous: bool,
    /// Whether a pull is running, and whether the iterator answers promises.
    flags: std::rc::Rc<[std::cell::Cell<bool>; 2]>,
}
/// Runs a step of an async function: the outcome of an `await` goes on to
/// `then`, an exception before it goes there at once.
fn node_stream_await(
    run: impl FnOnce() -> NativeValue,
    then: impl FnOnce(Result<NativeValue, NativeValue>) + 'static,
) {
    let mut value = NativeValue::Undefined;
    match node_stream_caught(|| value = NativeValue::Promise(native_promise_resolved(run()))) {
        Ok(()) => {
            let NativeValue::Promise(promise) = value else { unreachable!("a promise") };
            runtime::promise_then(&promise, Box::new(move |outcome| then(outcome.map_err(native_caught))));
        }
        Err(error) => then(Err(error)),
    }
}
fn node_stream_thenable(value: &NativeValue) -> bool {
    node_stream_truthy(value)
        && !native_promise_primitive(value)
        && native_value_is_function(&native_value_get(value.clone(), runtime::string("then")))
}
impl NodeStreamSource {
    fn pull(&self) {
        if self.flags[0].replace(true) {
            return;
        }
        if self.asynchronous { self.next_async() } else { self.next() }
    }
    fn result(&self, result: NativeValue) -> Option<NativeValue> {
        let (value, done) = native_iterator_step(result);
        if done {
            node_stream_send(&self.stream, "push", vec![NativeValue::Null]);
            return None;
        }
        Some(value)
    }
    /// Whether the stream takes more after this value.
    fn push(&self, value: NativeValue) -> bool {
        if matches!(value, NativeValue::Null) {
            self.flags[0].set(false);
            runtime::throw_type_error_code(
                "May not write null values to stream".into(),
                "ERR_STREAM_NULL_VALUES",
            );
        }
        let more = node_stream_truthy(&node_stream_send(&self.stream, "push", vec![value]));
        if !more {
            self.flags[0].set(false);
        }
        more
    }
    fn step(&self) -> NativeValue {
        node_stream_send(&self.iterator, "next", Vec::new())
    }
    fn guard(&self, run: impl FnOnce()) {
        if let Err(error) = node_stream_caught(run) {
            node_stream_send(&self.stream, "destroy", vec![error]);
        }
    }
    fn next(&self) {
        self.guard(|| loop {
            let Some(value) = self.result(self.step()) else { return };
            if node_stream_thenable(&value) {
                self.flags[1].set(true);
                return self.after(value);
            }
            if !self.push(value) {
                return;
            }
        });
    }
    /// Awaits a value of a synchronous iterator and goes on.
    fn after(&self, value: NativeValue) {
        let source = self.clone();
        node_stream_await(move || value, move |outcome| {
            source.guard(|| {
                let value = outcome.unwrap_or_else(|error| runtime::throw_value(error));
                if source.push(value) {
                    source.next();
                }
            });
        });
    }
    fn next_async(&self) {
        let (own, source) = (self.clone(), self.clone());
        node_stream_await(move || own.step(), move |outcome| {
            source.guard(|| {
                let result = outcome.unwrap_or_else(|error| runtime::throw_value(error));
                if let Some(value) = source.result(result)
                    && source.push(value)
                {
                    source.next_async();
                }
            });
        });
    }
    /// Lets the iterator clean up, then finishes `_destroy`.
    fn close(&self, error: NativeValue, callback: NativeValue) {
        let settled = runtime::promise_new::<NativeValue>();
        {
            let error = error.clone();
            runtime::promise_then(&settled, Box::new(move |outcome| {
                let reason = match outcome {
                    Ok(_) => error,
                    Err(reason) => match native_caught(reason) {
                        reason if node_stream_truthy(&reason) => reason,
                        _ => error,
                    },
                };
                node_stream_tick(move || node_stream_call(&callback, vec![reason]));
            }));
        }
        let failed = !matches!(error, NativeValue::Undefined | NativeValue::Null);
        if failed && node_stream_has(&self.iterator, "throw") {
            let (iterator, source) = (self.iterator.clone(), self.clone());
            node_stream_await(move || node_stream_send(&iterator, "throw", vec![error]), move |outcome| {
                source.closed(outcome, settled, true);
            });
        } else {
            self.close_return(settled);
        }
    }
    fn close_return(&self, settled: runtime::JsPromise<NativeValue>) {
        if !node_stream_has(&self.iterator, "return") {
            runtime::promise_fulfill(&settled, NativeValue::Undefined);
            return;
        }
        let (iterator, source) = (self.iterator.clone(), self.clone());
        node_stream_await(move || node_stream_send(&iterator, "return", Vec::new()), move |outcome| {
            source.closed(outcome, settled, false);
        });
    }
    /// Awaits the value of the iterator's answer; one that is not done after
    /// `throw` still gets `return`.
    fn closed(&self, outcome: Result<NativeValue, NativeValue>, settled: runtime::JsPromise<NativeValue>, again: bool) {
        let reject = |settled: &runtime::JsPromise<NativeValue>, error| {
            runtime::promise_reject(settled, runtime::caught_value(error));
        };
        let result = match outcome {
            Ok(result) => result,
            Err(error) => return reject(&settled, error),
        };
        let mut step = None;
        if let Err(error) = node_stream_caught(|| step = Some(native_iterator_step(result))) {
            return reject(&settled, error);
        }
        let (value, done) = step.expect("an iterator result");
        let source = self.clone();
        node_stream_await(move || value, move |outcome| match outcome {
            Err(error) => reject(&settled, error),
            Ok(_) if again && !done => source.close_return(settled),
            Ok(_) => {
                runtime::promise_fulfill(&settled, NativeValue::Undefined);
            }
        });
    }
}
fn native_node_readable_from(iterable: NativeValue, options: NativeValue) -> NativeValue {
    let settings = native_ordinary_object_construct(Vec::new())
        .clone_with([("objectMode", NativeValue::Boolean(true))]);
    let extend = |settings: NativeValue| {
        if node_stream_truthy(&options) {
            native_object_assign_copy(settings.clone(), options.clone());
        }
        settings
    };
    let whole = matches!(iterable, NativeValue::String(_))
        || native_value_bytes(&iterable).is_some_and(|bytes| runtime::bytes_is_buffer(&bytes));
    if whole {
        let stream = node_stream_new("Readable", vec![extend(settings)]);
        let owner = stream.clone();
        let read = node_stream_function(vec![iterable.clone(), stream.clone()], move |_| {
            node_stream_send(&owner, "push", vec![iterable.clone()]);
            node_stream_send(&owner, "push", vec![NativeValue::Null]);
            NativeValue::Undefined
        });
        node_stream_define(&stream, "_read", read);
        return stream;
    }
    let mut iterator = None;
    if !matches!(iterable, NativeValue::Undefined | NativeValue::Null) && !native_value_is_number(&iterable) {
        for (symbol, asynchronous) in [
            (runtime::WellKnownSymbol::AsyncIterator, true),
            (runtime::WellKnownSymbol::Iterator, false),
        ] {
            let method = native_value_symbol_get(iterable.clone(), runtime::symbol_well_known(symbol));
            if node_stream_truthy(&method) {
                let own = native_value_call_with_this(method, iterable.clone(), Vec::new(), "iterator");
                iterator = Some((own, asynchronous));
                break;
            }
        }
    }
    let Some((iterator, asynchronous)) = iterator else {
        runtime::throw_type_error_code(
            format!(
                "The \"iterable\" argument must be an instance of Iterable. Received {}",
                native_util_inherits_received(&iterable)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    };
    let settings = extend(settings.clone_with([("highWaterMark", NativeValue::Number(1.0))]));
    let stream = node_stream_new("Readable", vec![settings]);
    let source = NodeStreamSource {
        stream: stream.clone(),
        iterator: iterator.clone(),
        asynchronous,
        flags: Default::default(),
    };
    let values = vec![stream.clone(), iterator];
    let own = source.clone();
    node_stream_define(&stream, "_read", node_stream_function(values.clone(), move |_| {
        own.pull();
        NativeValue::Undefined
    }));
    node_stream_define(&stream, "_destroy", node_stream_function(values, move |args| {
        source.close(node_stream_argument(&args, 0), node_stream_argument(&args, 1));
        NativeValue::Undefined
    }));
    stream
}
fn native_value_is_number(value: &NativeValue) -> bool {
    matches!(value, NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_))
}

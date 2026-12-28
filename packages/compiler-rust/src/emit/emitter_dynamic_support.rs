// Dynamic EventEmitter dispatch: an erased receiver (`this` inside a mixin
// copied onto an EventEmitter subclass prototype, or an untyped parameter)
// still reaches the instance's native emitter registry.
fn native_emitter_owner(recv: &NativeValue) -> Option<runtime::Gc<NativeInstance>> {
    match recv {
        NativeValue::Instance(object) if object.with(|object| object.emitter.is_some()) => {
            Some(object.clone())
        }
        _ => None,
    }
}
fn native_weak_map_owner(recv: &NativeValue) -> Option<runtime::Gc<NativeInstance>> {
    match recv {
        NativeValue::Instance(object) if native_class_is_weak_map(object.with(|object| object.class)) => {
            Some(object.clone())
        }
        _ => None,
    }
}
fn native_weak_map_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> {
    let receiver = native_weak_map_owner(recv)?;
    if !matches!(method, "get" | "set" | "has" | "delete") {
        return None;
    }
    let owner = runtime::WeakKey::new(&receiver);
    let key = args.first().and_then(native_value_weak_key);
    Some(match method {
        "get" => key
            .as_ref()
            .and_then(|key| runtime::weak_map_get::<NativeValue>(&owner, key))
            .unwrap_or(NativeValue::Undefined),
        "has" => NativeValue::Boolean(
            key.as_ref()
                .is_some_and(|key| runtime::weak_map_has::<NativeValue>(&owner, key)),
        ),
        "delete" => NativeValue::Boolean(
            key.as_ref()
                .is_some_and(|key| runtime::weak_map_delete::<NativeValue>(&owner, key)),
        ),
        _ => {
            let value = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            match key {
                Some(key) => runtime::weak_map_set(&owner, &key, value),
                None => runtime::throw_type_error("Invalid value used as weak map key".into()),
            }
            recv.clone()
        }
    })
}
fn native_weak_set_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> {
    let table = native_weak_set_table(recv)?;
    match method {
        "add" => {
            let key = args.first().cloned().unwrap_or(NativeValue::Undefined);
            if native_value_weak_key(&key).is_none() {
                runtime::throw_type_error("Invalid value used in weak set".into());
            }
            native_weak_map_invoke(&table, "set", &[key, NativeValue::Boolean(true)])?;
            Some(recv.clone())
        }
        "has" | "delete" => native_weak_map_invoke(&table, method, args),
        _ => None,
    }
}
fn native_emitter_method(recv: &NativeValue, method: &str) -> bool {
    if native_weak_set_table(recv).is_some() {
        return matches!(method, "add" | "has" | "delete");
    }
    if native_weak_map_owner(recv).is_some() {
        return matches!(method, "get" | "set" | "has" | "delete");
    }
    native_emitter_owner(recv)
        .is_some_and(|owner| !native_class_has_method(owner.with(|object| object.class), method))
        && NATIVE_EMITTER_METHODS.contains(&method)
}
fn native_emitter_key(value: &NativeValue) -> runtime::EmitterKey {
    match value {
        NativeValue::Symbol(symbol) => runtime::EmitterKey::Symbol(symbol.clone()),
        other => runtime::EmitterKey::String(native_value_string(other.clone())),
    }
}

fn native_emitter_key_value(key: &runtime::EmitterKey) -> NativeValue {
    match key {
        runtime::EmitterKey::String(name) => NativeValue::String(name.clone()),
        runtime::EmitterKey::Symbol(symbol) => NativeValue::Symbol(symbol.clone()),
    }
}

fn native_emitter_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> {
    native_emitter_invoke_impl(recv, method, args, false)
}
fn native_emitter_invoke_impl(recv: &NativeValue, method: &str, args: &[NativeValue], borrowed: bool) -> Option<NativeValue> {
    if let Some(value) = native_process_listener(recv, method, args) {
        return Some(value);
    }
    if let Some(value) = native_weak_set_invoke(recv, method, args) {
        return Some(value);
    }
    if let Some(value) = native_weak_map_invoke(recv, method, args) {
        return Some(value);
    }
    let emitter = if let Some(owner) = native_emitter_owner(recv) {
        if !native_emitter_method(recv, method) {
            return None;
        }
        owner.with(|object| object.emitter.clone().expect("checked EventEmitter owner"))
    } else if let Some(object) = native_ordinary_emitter_object(recv).or_else(|| {
        // A method installed by copying a descriptor uses its invocation
        // receiver. Such objects need not inherit from EventEmitter.
        if !borrowed { return None; }
        match recv {
            NativeValue::Object(object) | NativeValue::Record(_, object) => Some(object.clone()),
            _ => native_function_properties(recv),
        }
    }) {
        let create = matches!(
            method,
            "on" | "addListener" | "once" | "prependListener" | "prependOnceListener" | "setMaxListeners"
        );
        // No registry yet: nothing is listening, so `emit`, `off` and
        // `listenerCount` see an empty one without creating own state.
        native_ordinary_emitter_registry(&object, create).unwrap_or_else(runtime::emitter_new::<NativeValue>)
    } else {
        return None;
    };
    let event = || native_emitter_key(args.first().unwrap_or(&NativeValue::Undefined));
    let list = |values: Vec<NativeValue>| NativeValue::Array(runtime::array_new(values));
    Some(match method {
        "on" | "addListener" | "once" | "prependListener" | "prependOnceListener" => {
            let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            let once = matches!(method, "once" | "prependOnceListener");
            let prepend = matches!(method, "prependListener" | "prependOnceListener");
            native_emitter_add(recv, &emitter, event(), callback, once, prepend);
            recv.clone()
        }
        "off" | "removeListener" => {
            let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            native_emitter_off(recv, &emitter, event(), callback);
            recv.clone()
        }
        "removeAllListeners" => {
            let every = matches!(args.first(), None | Some(NativeValue::Undefined));
            let event = event();
            runtime::emitter_remove_all(&emitter, &event, every);
            if every {
                node_stream_listeners_cleared(recv, None);
            } else if let runtime::EmitterKey::String(name) = &event {
                node_stream_listeners_cleared(recv, Some(name));
            }
            recv.clone()
        }
        "listenerCount" => NativeValue::Number(runtime::emitter_listener_count(&emitter, &event())),
        "listeners" => list(
            runtime::emitter_snapshot(&emitter, &event()).into_iter().map(|listener| listener.callback).collect(),
        ),
        "rawListeners" => list(
            runtime::emitter_snapshot(&emitter, &event())
                .into_iter()
                .map(|listener| {
                    if listener.once {
                        runtime::throw_error_code(
                            "js-rust: EventEmitter.prototype.rawListeners of a once listener is not ported".into(),
                            "JSR1031",
                        );
                    }
                    listener.callback
                })
                .collect(),
        ),
        "eventNames" => {
            list(runtime::emitter_event_keys(&emitter).iter().map(native_emitter_key_value).collect())
        }
        "getMaxListeners" => NativeValue::Number(runtime::emitter_get_max(&emitter)),
        "setMaxListeners" => {
            match args.first() {
                Some(NativeValue::Number(limit)) => runtime::emitter_set_max(&emitter, *limit),
                other => runtime::throw_type_error_code(
                    format!(
                        "The \"setMaxListeners\" argument must be of type number. Received {}",
                        native_util_inherits_received(other.unwrap_or(&NativeValue::Undefined))
                    ),
                    "ERR_INVALID_ARG_TYPE",
                ),
            }
            recv.clone()
        }
        _ => NativeValue::Boolean(native_emitter_emit(
            recv,
            &emitter,
            event(),
            args.iter().skip(1).cloned().collect(),
        )),
    })
}

fn native_emitter_listener(callback: &NativeValue) {
    if !native_value_is_function(callback) {
        runtime::throw_type_error_code(
            format!(
                "The \"listener\" argument must be of type function. Received {}",
                native_util_inherits_received(callback)
            ),
            "ERR_INVALID_ARG_TYPE",
        );
    }
}
fn native_emitter_add(
    recv: &NativeValue,
    emitter: &runtime::JsEventEmitter<NativeValue>,
    event: runtime::EmitterKey,
    callback: NativeValue,
    once: bool,
    prepend: bool,
) {
    native_emitter_listener(&callback);
    let observed = runtime::string("newListener");
    if runtime::emitter_listener_count(emitter, &observed) > 0.0 {
        native_emitter_emit(recv, emitter, observed.into(), vec![native_emitter_key_value(&event), callback.clone()]);
    }
    runtime::emitter_on(emitter, event.clone(), callback, 0, once, prepend);
    if let runtime::EmitterKey::String(name) = &event { node_stream_listener_added(recv, name); }
}
fn native_emitter_off(
    recv: &NativeValue,
    emitter: &runtime::JsEventEmitter<NativeValue>,
    event: runtime::EmitterKey,
    callback: NativeValue,
) {
    native_emitter_listener(&callback);
    let removed = runtime::emitter_off_matching(emitter, &event, |stored| native_value_eq(stored, &callback));
    if removed {
        native_emitter_removed(recv, emitter, &event, callback);
    }
    if let runtime::EmitterKey::String(name) = &event { node_stream_listener_removed(recv, name); }
}
fn native_emitter_removed(
    recv: &NativeValue,
    emitter: &runtime::JsEventEmitter<NativeValue>,
    event: &runtime::EmitterKey,
    callback: NativeValue,
) {
    let observed = runtime::string("removeListener");
    if runtime::emitter_listener_count(emitter, &observed) > 0.0 {
        native_emitter_emit(recv, emitter, observed.into(), vec![native_emitter_key_value(event), callback]);
    }
}
fn native_emitter_emit(
    recv: &NativeValue,
    emitter: &runtime::JsEventEmitter<NativeValue>,
    event: runtime::EmitterKey,
    payloads: Vec<NativeValue>,
) -> bool {
    let error = matches!(&event, runtime::EmitterKey::String(name) if name == "error");
    if error {
        let monitor = runtime::EmitterKey::Symbol(native_error_monitor());
        if runtime::emitter_listener_count(emitter, &monitor) > 0.0 {
            native_emitter_emit(recv, emitter, monitor, payloads.clone());
        }
    }
    let listeners = runtime::emitter_snapshot(emitter, &event);
    if listeners.is_empty() {
        if error {
            native_emitter_unhandled(payloads.into_iter().next().unwrap_or(NativeValue::Undefined));
        }
        return false;
    }
    for listener in listeners {
        if !runtime::emitter_listener_should_invoke(&listener) {
            continue;
        }
        if listener.once {
            runtime::emitter_remove_registration(emitter, &event, listener.registration);
            native_emitter_removed(recv, emitter, &event, listener.callback.clone());
            if let runtime::EmitterKey::String(name) = &event { node_stream_listener_removed(recv, name); }
        }
        native_value_call_with_this(listener.callback, recv.clone(), payloads.clone(), "EventEmitter listener");
    }
    true
}
fn native_emitter_unhandled(payload: NativeValue) -> ! {
    if native_value_is_error(&payload) {
        runtime::throw_value(payload);
    }
    let error = runtime::error_new_code(
        "Error",
        runtime::string(&format!("Unhandled error. ({})", native_value_inspect(payload.clone()))),
        "ERR_UNHANDLED_ERROR",
    );
    let error = native_caught(runtime::caught_value(error));
    native_value_set(error.clone(), runtime::string("context"), payload);
    runtime::throw_value(error)
}
/// `EventEmitter.call(this)`: the object gets listeners of its own.
fn native_event_emitter_call(receiver: NativeValue) -> NativeValue {
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = &receiver else {
        runtime::throw_error_code(
            "js-rust: calling EventEmitter without an object to initialize is not ported".into(),
            "JSR1031",
        );
    };
    let key = runtime::WeakKey::new(object);
    if runtime::weak_map_get::<NativeObjectEmitter>(&key, &key).is_none() {
        runtime::weak_map_set(&key, &key, NativeObjectEmitter(runtime::emitter_new::<NativeValue>()));
    }
    NativeValue::Undefined
}

const NATIVE_EMITTER_METHODS: [&str; 15] = [
    "on",
    "addListener",
    "once",
    "prependListener",
    "prependOnceListener",
    "off",
    "removeListener",
    "emit",
    "listenerCount",
    "setMaxListeners",
    "getMaxListeners",
    "removeAllListeners",
    "listeners",
    "rawListeners",
    "eventNames",
];
fn native_emitter_method_name(index: u8) -> &'static str {
    NATIVE_EMITTER_METHODS[index as usize]
}
/// `this.emit` read as a value on an EventEmitter instance: a callable bound
/// to the instance's native emitter (so `.bind`, `.call` and storing work).
fn native_emitter_property(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    if key == "prototype"
        && native_value_class(value).is_some_and(native_class_is_event_emitter)
    {
        return Some(NativeValue::Object(native_event_emitter_prototype_store()));
    }
    if let Some(name) = key.well_formed_utf8()
        && let Some(method) = native_ordinary_emitter_property(value, name)
    {
        return Some(method);
    }
    let owner = native_emitter_owner(value)?;
    let name = key.well_formed_utf8()?;
    if native_class_has_method(owner.with(|object| object.class), name) {
        return None;
    }
    let index = NATIVE_EMITTER_METHODS.iter().position(|method| *method == name)?;
    Some(NativeValue::EmitterMethod(Box::new(value.clone()), index as u8))
}

// Ordinary objects that inherit `EventEmitter.prototype` without running the
// constructor (pino: `Object.setPrototypeOf(prototype, EventEmitter.prototype)`
// then `Object.create(prototype)`). Node keeps listeners in `this._events`,
// created by the first `on` and otherwise inherited through the prototype
// chain; the registry below follows the same lookup.
thread_local! {
    static NATIVE_EVENT_EMITTER_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeRecordData>>> =
        const { std::cell::RefCell::new(None) };
}
#[derive(Clone)]
struct NativeObjectEmitter(runtime::JsEventEmitter<NativeValue>);
impl runtime::HeapValue for NativeObjectEmitter {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        tracer.edge(&self.0);
    }
}
// The cached stream namespace owns a distinct prototype. Its parent
// supplies the existing EventEmitter surface to util.inherits subclasses.
fn native_legacy_stream_prototype() -> NativeValue {
    let value = native_ordinary_object_construct(Vec::new());
    let NativeValue::Object(object) = &value else { unreachable!() };
    native_set_instance_prototype(object, NativeValue::Object(native_event_emitter_prototype_store()));
    value
}

fn native_legacy_stream_init(receiver: NativeValue) -> NativeValue {
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = &receiver else {
        runtime::throw_type_error("Stream.call requires an ordinary receiver".into())
    };
    let id = runtime::WeakKey::new(object);
    if runtime::weak_map_get::<NativeObjectEmitter>(&id, &id).is_none() {
        let events = NativeValue::Object(runtime::Gc::new(NativeMap {
            null_prototype: true,
            symbol_properties: None,
            entries: Vec::new(),
            hash_index: NativeHashIndex::default(),
        }));
        native_value_set(receiver.clone(), runtime::string("_events"), events);
        native_value_set(receiver.clone(), runtime::string("_eventsCount"), NativeValue::Number(0.0));
        native_value_set(receiver.clone(), runtime::string("_maxListeners"), NativeValue::Undefined);
        runtime::weak_map_set(&id, &id, NativeObjectEmitter(runtime::emitter_new::<NativeValue>()));
    }
    NativeValue::Undefined
}

fn native_event_emitter_prototype_store() -> runtime::Gc<NativeRecordData> {
    NATIVE_EVENT_EMITTER_PROTOTYPE.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                runtime::Gc::new(NativeRecordData {
                    null_prototype: false,
                    symbol_properties: None,
                    // Reflectable own data properties. Avoid capturing the
                    // shared prototype as the owner of a borrowed listener.
                    entries: NATIVE_EMITTER_METHODS.iter().enumerate().map(|(index, name)| (
                            runtime::string(name),
                            NativeValue::EmitterMethod(Box::new(NativeValue::Undefined), index as u8)
                        )).collect(),
                    hash_index: NativeHashIndex::default(),
                })
            })
            .clone()
    })
}
fn native_has_emitter_methods(object: &runtime::Gc<NativeRecordData>) -> bool {
    if NATIVE_PROCESS.with(|slot| slot.borrow().as_ref().is_some_and(|p| p.ptr_eq(object))) {
        return true;
    }
    native_is_event_emitter_prototype(object)
}
fn native_is_event_emitter_prototype(object: &runtime::Gc<NativeRecordData>) -> bool {
    NATIVE_EVENT_EMITTER_PROTOTYPE.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|prototype| prototype.ptr_eq(object))
    })
}
/// The process singleton and objects inheriting from EventEmitter.prototype.
fn native_ordinary_emitter_object(value: &NativeValue) -> Option<runtime::Gc<NativeRecordData>> {
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = value else {
        return None;
    };
    let mut current = object.clone();
    loop {
        if native_has_emitter_methods(&current) {
            return Some(object.clone());
        }
        match native_instance_prototype(&current) {
            Some(NativeValue::Object(next) | NativeValue::Record(_, next)) => current = next,
            _ => return None,
        }
    }
}
/// `on`/`emit`/... read from such an object, unless an own or nearer
/// prototype property shadows the inherited method.
fn native_ordinary_emitter_property(value: &NativeValue, name: &str) -> Option<NativeValue> {
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = value else {
        return None;
    };
    // Reject unrelated keys before inspecting the receiver or its prototypes.
    let index = NATIVE_EMITTER_METHODS.iter().position(|method| *method == name)?;
    let key = runtime::string(name);
    let mut current = object.clone();
    loop {
        if native_has_emitter_methods(&current) {
            return Some(NativeValue::EmitterMethod(Box::new(value.clone()), index as u8));
        }
        let level = NativeValue::Object(current.clone());
        if current.with(|data| native_property_index(data, &key).is_some())
            || native_getter_lookup(&level, &key).is_some()
        {
            return None;
        }
        match native_instance_prototype(&current) {
            Some(NativeValue::Object(next) | NativeValue::Record(_, next)) => current = next,
            _ => return None,
        }
    }
}
fn native_ordinary_emitter_registry(
    object: &runtime::Gc<NativeRecordData>,
    create: bool,
) -> Option<runtime::JsEventEmitter<NativeValue>> {
    let mut current = object.clone();
    loop {
        let key = runtime::WeakKey::new(&current);
        if let Some(NativeObjectEmitter(emitter)) = runtime::weak_map_get::<NativeObjectEmitter>(&key, &key) {
            return Some(emitter);
        }
        match native_instance_prototype(&current) {
            Some(NativeValue::Object(next) | NativeValue::Record(_, next)) => current = next,
            _ => break,
        }
    }
    if !create {
        return None;
    }
    let emitter = runtime::emitter_new::<NativeValue>();
    let key = runtime::WeakKey::new(object);
    runtime::weak_map_set(&key, &key, NativeObjectEmitter(emitter.clone()));
    Some(emitter)
}

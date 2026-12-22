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
    let key = match args.first().cloned().unwrap_or(NativeValue::Undefined) {
        NativeValue::Record(_, value) => Some(runtime::WeakKey::new(&value)),
        NativeValue::Object(value) => Some(runtime::WeakKey::new(&value)),
        NativeValue::Instance(value) => Some(runtime::WeakKey::new(&value)),
        value if native_value_is_function(&value) => {
            native_function_properties(&value).map(|store| runtime::WeakKey::new(&store))
        }
        NativeValue::Undefined
        | NativeValue::Null
        | NativeValue::Number(_)
        | NativeValue::Boolean(_)
        | NativeValue::String(_) => None,
        _ => runtime::throw_type_error("js-rust: WeakMap key representation is not ported".into()),
    };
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
            if matches!(key, NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_) | NativeValue::String(_) | NativeValue::Boolean(_)) {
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
        && matches!(
            method,
            "on" | "addListener"
                | "once"
                | "prependListener"
                | "prependOnceListener"
                | "off"
                | "removeListener"
                | "emit"
                | "listenerCount"
        )
}
fn native_emitter_invoke(recv: &NativeValue, method: &str, args: &[NativeValue]) -> Option<NativeValue> {
    native_emitter_invoke_impl(recv, method, args, false)
}
fn native_emitter_invoke_impl(recv: &NativeValue, method: &str, args: &[NativeValue], borrowed: bool) -> Option<NativeValue> {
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
        if NATIVE_EMITTER_UNPORTED.contains(&method) {
            runtime::throw_error_code(
                format!("js-rust: EventEmitter.prototype.{method} on an ordinary object is not ported"),
                "JSR1031",
            );
        }
        let create = matches!(
            method,
            "on" | "addListener" | "once" | "prependListener" | "prependOnceListener"
        );
        // No registry yet: nothing is listening, so `emit`, `off` and
        // `listenerCount` see an empty one without creating own state.
        native_ordinary_emitter_registry(&object, create).unwrap_or_else(runtime::emitter_new::<NativeValue>)
    } else {
        return None;
    };
    let event = match args.first() {
        Some(NativeValue::String(event)) => event.clone(),
        Some(other) => native_value_string(other.clone()),
        None => runtime::string("undefined"),
    };
    match method {
        "on" | "addListener" | "once" | "prependListener" | "prependOnceListener" => {
            let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            if !native_value_is_function(&callback) {
                runtime::throw_type_error("The listener argument must be of type function".into());
            }
            let once = matches!(method, "once" | "prependOnceListener");
            let prepend = matches!(method, "prependListener" | "prependOnceListener");
            runtime::emitter_on(&emitter, event, callback, 0, once, prepend);
            Some(recv.clone())
        }
        "off" | "removeListener" => {
            let callback = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            runtime::emitter_off_matching(&emitter, &event, |stored| native_value_eq(stored, &callback));
            Some(recv.clone())
        }
        "listenerCount" => Some(NativeValue::Number(
            runtime::emitter_snapshot(&emitter, &event).len() as f64,
        )),
        _ => {
            let payloads = args.iter().skip(1).cloned().collect::<Vec<_>>();
            let listeners = runtime::emitter_snapshot(&emitter, &event);
            let handled = !listeners.is_empty();
            if !handled && event == "error" {
                if let Some(payload) = payloads.first() {
                    if matches!(payload, NativeValue::Instance(object) if object.with(|object| object.error.is_some())) {
                        runtime::throw_value(payload.clone());
                    }
                }
                runtime::throw_error("Unhandled error.".into());
            }
            for listener in listeners {
                if !runtime::emitter_listener_should_invoke(&listener) {
                    continue;
                }
                if listener.once {
                    runtime::emitter_remove_registration(&emitter, &event, listener.registration);
                }
                native_value_call_with_this(listener.callback, recv.clone(), payloads.clone(), "EventEmitter listener");
            }
            Some(NativeValue::Boolean(handled))
        }
    }
}

const NATIVE_EMITTER_METHODS: [&str; 9] = [
    "on",
    "addListener",
    "once",
    "prependListener",
    "prependOnceListener",
    "off",
    "removeListener",
    "emit",
    "listenerCount",
];
fn native_emitter_method_name(index: u8) -> &'static str {
    let index = index as usize;
    if index < NATIVE_EMITTER_METHODS.len() {
        NATIVE_EMITTER_METHODS[index]
    } else {
        NATIVE_EMITTER_UNPORTED[index - NATIVE_EMITTER_METHODS.len()]
    }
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
const NATIVE_EMITTER_UNPORTED: [&str; 6] = [
    "setMaxListeners",
    "getMaxListeners",
    "removeAllListeners",
    "listeners",
    "rawListeners",
    "eventNames",
];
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
                    entries: NATIVE_EMITTER_METHODS.iter().chain(NATIVE_EMITTER_UNPORTED.iter())
                        .enumerate().map(|(index, name)| (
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
    let index = NATIVE_EMITTER_METHODS
        .iter()
        .chain(NATIVE_EMITTER_UNPORTED.iter())
        .position(|method| *method == name)?;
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

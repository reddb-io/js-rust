// Accessor metadata is an ephemeron of the existing property store: it keeps
// getter closures alive while the owner is alive, including through cycles,
// without replacing the original object or function identity.
#[derive(Clone, Default)]
struct NativeGetters {
    properties: runtime::OrdinaryPropertyTable<NativeValue>,
    frozen: bool,
}
thread_local! { static NATIVE_HAS_GETTERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
impl runtime::HeapValue for NativeGetters {
    fn trace_value(&self, tracer: &mut runtime::Tracer<'_>) {
        self.properties
            .trace_values(|value| value.trace_native(tracer));
    }
}
fn native_getter_store(value: &NativeValue) -> Option<runtime::Gc<NativeRecordData>> {
    match value {
        NativeValue::Object(object) | NativeValue::Record(_, object) => Some(object.clone()),
        _ => native_function_properties(value),
    }
}
fn native_getter_registry(store: &runtime::Gc<NativeRecordData>) -> NativeGetters {
    let key = runtime::WeakKey::new(store);
    runtime::weak_map_get::<NativeGetters>(&key, &key).unwrap_or_default()
}
fn native_getter_registry_key(value: &NativeValue) -> Option<runtime::WeakKey> {
    if let NativeValue::Object(store) | NativeValue::Record(_, store) = value {
        return Some(runtime::WeakKey::new(store));
    }
    native_function_properties(value)
        .map(|store| runtime::WeakKey::new(&store))
        .or_else(|| native_instance_accessor_key(value))
        .or_else(|| native_array_weak_key(value))
}
fn native_object_frozen(value: &NativeValue) -> bool {
    native_getter_registry_key(value).is_some_and(|key| {
        runtime::weak_map_project::<NativeGetters, _>(&key, &key, |registry| registry.frozen)
            .unwrap_or(false)
    })
}
fn native_is_frozen_value(value: NativeValue) -> bool {
    match &value {
        NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_)
        | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_)
        | NativeValue::Symbol(_) => true,
        NativeValue::Object(_) | NativeValue::Record(_, _) => native_object_frozen(&value),
        _ if native_value_array_is_frozen(&value).is_some() => {
            native_value_array_is_frozen(&value).unwrap_or(false)
        }
        _ if native_function_properties(&value).is_some() => native_object_frozen(&value),
        // Class instances cannot be frozen, sealed or made non-extensible
        // natively (those operations throw JSR1031), so they never are.
        _ if native_value_is_instance(&value) => false,
        _ => runtime::throw_error_code(
            "js-rust JSR1031: Object.isFrozen requires native object integrity semantics".into(),
            "JSR1031",
        ),
    }
}
fn native_frozen_string_write_blocked(value: &NativeValue, key: &runtime::JsString) -> bool {
    match native_getter_lookup(value, key) {
        Some(runtime::OrdinaryProperty::Accessor(property)) => matches!(property.set, NativeValue::Undefined),
        Some(runtime::OrdinaryProperty::Data(property)) => !property.writable,
        None => native_object_frozen(value),
    }
}
fn native_freeze_value(value: NativeValue) -> NativeValue {
    let store = match &value {
        NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_)
        | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::String(_)
        | NativeValue::Symbol(_) => return value,
        NativeValue::Array(array) => {
            runtime::array_freeze(array);
            return value;
        }
        NativeValue::Object(store) | NativeValue::Record(_, store) => store.clone(),
        // Freezing closes the properties of a collection, never its entries.
        _ if matches!(native_builtin_tag(&value), Some("Map" | "Set")) => return value,
        _ if let Some(store) = native_function_properties(&value) => store,
        _ => runtime::throw_error_code(
            "js-rust JSR1031: Object.freeze requires native object integrity semantics".into(),
            "JSR1031",
        ),
    };
    let weak = runtime::WeakKey::new(&store);
    let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).unwrap_or_default();
    let entries = store.with(|data| data.entries.clone());
    for (key, field) in entries {
        let key = runtime::PropertyKey::String(key);
        if registry.properties.get(&key).is_none() {
            let descriptor = runtime::OrdinaryDescriptor {
                value: Some(field), writable: Some(true), enumerable: Some(true),
                configurable: Some(true), get: None, set: None,
            };
            registry.properties.define(key, &descriptor, true, NativeValue::Undefined, native_value_eq)
                .expect("existing native record property");
        }
    }
    for key in registry.properties.own_keys(false) {
        let is_data = matches!(registry.properties.get(&key), Some(runtime::OrdinaryProperty::Data(_)));
        let descriptor = runtime::OrdinaryDescriptor {
            writable: is_data.then_some(false), configurable: Some(false), ..Default::default()
        };
        registry.properties.define(key, &descriptor, true, NativeValue::Undefined, native_value_eq)
            .expect("freezing an existing native property");
    }
    store.with_mut(|data| {
        if let Some(table) = data.symbol_properties.as_mut() {
            for key in table.own_keys(false) {
                let descriptor = runtime::DataDescriptor {
                    value: None, writable: Some(false), enumerable: None, configurable: Some(false),
                };
                table.define(key, &descriptor, true, NativeValue::Undefined, native_value_eq)
                    .expect("freezing an existing native symbol property");
            }
        }
    });
    registry.frozen = true;
    runtime::weak_map_set(&weak, &weak, registry);
    NATIVE_HAS_GETTERS.with(|flag| flag.set(true));
    value
}
fn native_getter_lookup(
    value: &NativeValue,
    key: &runtime::JsString,
) -> Option<runtime::OrdinaryProperty<NativeValue>> {
    if !NATIVE_HAS_GETTERS.with(|flag| flag.get()) {
        return None;
    }
    if let NativeValue::Object(store) | NativeValue::Record(_, store) = value
        && !store.was_weak_key()
    {
        return None;
    }
    if native_array_was_weak_key(value) == Some(false) {
        return None;
    }
    let weak = native_getter_registry_key(value)?;
    runtime::weak_map_project::<NativeGetters, _>(&weak, &weak, |registry| {
        registry.properties.get(&runtime::PropertyKey::String(key.clone())).cloned()
    })?
}
fn native_getter_read(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    if key == "locked" {
        if let NativeValue::WebBytesStream(stream) = value {
            return Some(NativeValue::Boolean(runtime::web_stream_locked(stream)));
        }
        if let NativeValue::WebTextStream(stream) = value {
            return Some(NativeValue::Boolean(runtime::web_stream_locked(stream)));
        }
    }
    if key == "desiredSize"
        && let NativeValue::WebBytesController(stream) = value
    {
        return Some(match runtime::web_stream_desired_size(stream) {
            Some(size) => NativeValue::Number(size),
            None => NativeValue::Null,
        });
    }
    if let NativeValue::DebugLog(_, enabled) = value {
        return (key == "enabled").then_some(NativeValue::Boolean(*enabled));
    }
    if let NativeValue::AbortSignal(signal) = value {
        return native_abort_signal_property(signal, key);
    }
    if matches!(value, NativeValue::AbortSignalConstructor) {
        return Some(match key.well_formed_utf8().unwrap_or("") {
            "timeout" => NativeValue::AbortSignalStatic(0),
            "any" => NativeValue::AbortSignalStatic(1),
            "abort" => NativeValue::AbortSignalStatic(2),
            _ => return None,
        });
    }
    native_getter_read_with_receiver(value, key, value)
}
fn native_getter_read_with_receiver(
    value: &NativeValue,
    key: &runtime::JsString,
    receiver: &NativeValue,
) -> Option<NativeValue> {
    match native_getter_lookup(value, key)? {
        runtime::OrdinaryProperty::Accessor(property) => {
            if matches!(property.get, NativeValue::Undefined) {
                Some(NativeValue::Undefined)
            } else {
                Some(native_value_call_with_this(
                    property.get,
                    receiver.clone(),
                    vec![],
                    "getter",
                ))
            }
        }
        runtime::OrdinaryProperty::Data(property) => Some(property.value),
    }
}
fn native_getter_write(value: &NativeValue, key: &runtime::JsString, field: NativeValue) -> bool {
    native_getter_write_with_receiver(value, key, field, value)
}
fn native_getter_write_with_receiver(
    value: &NativeValue,
    key: &runtime::JsString,
    field: NativeValue,
    receiver: &NativeValue,
) -> bool {
    match native_getter_lookup(value, key) {
        Some(runtime::OrdinaryProperty::Accessor(property)) => {
            if matches!(property.set, NativeValue::Undefined) {
                runtime::throw_type_error(format!("Cannot set property {} which has only a getter", key));
            }
            native_value_call_with_this(property.set, receiver.clone(), vec![field], "setter");
            true
        }
        Some(runtime::OrdinaryProperty::Data(property)) => {
            if !property.writable {
                runtime::throw_type_error(format!("Cannot assign to read only property '{}'", key));
            }
            let weak = native_getter_registry_key(value).expect("descriptor owner");
            let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).expect("descriptor registry");
            let descriptor = runtime::OrdinaryDescriptor {
                value: Some(field),
                ..Default::default()
            };
            registry.properties.define(
                runtime::PropertyKey::String(key.clone()),
                &descriptor,
                true,
                NativeValue::Undefined,
                native_value_eq,
            ).expect("writable data property");
            runtime::weak_map_set(&weak, &weak, registry);
            true
        }
        None if native_object_frozen(value) => {
            runtime::throw_type_error(format!("Cannot add property {}, object is not extensible", key));
        }
        None => false,
    }
}
fn native_getter_delete(value: &NativeValue, key: &runtime::JsString) -> bool {
    if !NATIVE_HAS_GETTERS.with(|flag| flag.get()) {
        return true;
    }
    let Some(weak) = native_getter_registry_key(value) else {
        return true;
    };
    let Some(mut registry) = runtime::weak_map_get::<NativeGetters>(&weak, &weak) else {
        return true;
    };
    let result = registry
        .properties
        .delete(&runtime::PropertyKey::String(key.clone()));
    if result {
        if registry.properties.own_keys(false).is_empty() && !registry.frozen {
            runtime::weak_map_delete::<NativeGetters>(&weak, &weak);
        } else {
            runtime::weak_map_set(&weak, &weak, registry);
        }
    }
    result
}
fn native_getter_own_keys(value: &NativeValue) -> Vec<runtime::JsString> {
    let Some(key) = native_getter_registry_key(value) else { return Vec::new() };
    runtime::weak_map_project::<NativeGetters, _>(&key, &key, |registry| registry.properties.own_keys(false))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|key| match key {
            runtime::PropertyKey::String(key) => Some(key),
            runtime::PropertyKey::Symbol(_) => None,
        })
        .collect()
}
fn native_getter_enumerable(value: &NativeValue, key: &runtime::JsString) -> bool {
    match native_getter_lookup(value, key) {
        Some(runtime::OrdinaryProperty::Accessor(property)) => property.enumerable,
        Some(runtime::OrdinaryProperty::Data(property)) => property.enumerable,
        None => !native_error_hides(value, key),
    }
}
fn native_getter_has_any(value: &NativeValue) -> bool {
    if !NATIVE_HAS_GETTERS.with(|flag| flag.get()) {
        return false;
    }
    native_getter_registry_key(value).is_some_and(|key| {
        runtime::weak_map_project::<NativeGetters, _>(&key, &key, |registry| {
            !registry.properties.own_keys(false).is_empty()
        }).unwrap_or(false)
    })
}
fn native_own_property_descriptor(target: NativeValue, key: NativeValue) -> NativeValue {
    if matches!(target, NativeValue::Null | NativeValue::Undefined) {
        runtime::throw_type_error("Cannot convert undefined or null to object".into());
    }
    let key = match key {
        value @ (NativeValue::Undefined | NativeValue::Null | NativeValue::Number(_)
            | NativeValue::Boolean(_) | NativeValue::BigInt(_)) => NativeValue::String(native_value_string(value)),
        other => other,
    };
    // Descriptor reflection is also a first read of an ordinary function's
    // lazy prototype. Consult the shared property store for any replacement.
    let ordinary_prototype = if let NativeValue::String(name) = &key
        && name == "prototype"
        && let NativeValue::Callable(function) = &target
        && function.with(native_callable_target_index).and_then(native_function_metadata)
            .is_some_and(|(_, _, ordinary)| ordinary)
        && native_getter_lookup(&target, name).is_none()
    {
        let _ = native_callable_get(function.clone(), name.clone());
        true
    } else {
        false
    };
    let property = match key {
        NativeValue::String(key) => native_getter_lookup(&target, &key)
        .or_else(|| native_array_own_descriptor(&target, &key)).or_else(|| {
            native_getter_store(&target).and_then(|store| {
                store.with(|data| {
                    data.entries
                        .iter()
                        .find(|(name, _)| name == &key)
                        .map(|(_, value)| {
                            runtime::OrdinaryProperty::Data(runtime::DataProperty {
                                value: value.clone(),
                                writable: true,
                                enumerable: !ordinary_prototype,
                                configurable: !ordinary_prototype,
                            })
                        })
                })
            })
        })
        .or_else(|| {
            native_function_intrinsic(&target, &key).map(|value| {
                runtime::OrdinaryProperty::Data(runtime::DataProperty {
                    value,
                    writable: false,
                    enumerable: false,
                    configurable: true,
                })
            })
        }),
        // A symbol-keyed accessor (`get [Symbol.toStringTag]`) is reported as
        // an accessor descriptor before any data slot.
        NativeValue::Symbol(key) => match &target {
            NativeValue::Object(object) | NativeValue::Record(_, object) => {
                native_symbol_accessor(object, &runtime::PropertyKey::Symbol(key.clone()))
            }
            _ => None,
        }
        .or_else(|| native_value_own_symbol_property(&target, &key).map(runtime::OrdinaryProperty::Data)),
        _ => runtime::throw_type_error("Reflect.getOwnPropertyDescriptor requires a property key".into()),
    };
    let Some(property) = property else {
        return NativeValue::Undefined;
    };
    let mut entries = Vec::new();
    let mut push = |name: &str, value: NativeValue| {
        native_record_define(&mut entries, runtime::string(name), value);
    };
    match property {
        runtime::OrdinaryProperty::Data(property) => {
            push("value", property.value);
            push("writable", NativeValue::Boolean(property.writable));
            push("enumerable", NativeValue::Boolean(property.enumerable));
            push("configurable", NativeValue::Boolean(property.configurable));
        }
        runtime::OrdinaryProperty::Accessor(property) => {
            push("get", property.get);
            push("set", property.set);
            push("enumerable", NativeValue::Boolean(property.enumerable));
            push("configurable", NativeValue::Boolean(property.configurable));
        }
    }
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        entries,
        hash_index: NativeHashIndex::default(),
        symbol_properties: None,
    }))
}
fn native_descriptor_flag(value: NativeValue, name: &str) -> Option<bool> {
    match value {
        NativeValue::Undefined => None,
        NativeValue::Boolean(value) => Some(value),
        _ => runtime::throw_error_code(
            format!("js-rust JSR1031: property descriptor {name} requires a boolean"),
            "JSR1031",
        ),
    }
}
fn native_define_ordinary_accessor(
    target: NativeValue,
    key: NativeValue,
    getter: NativeValue,
    setter: NativeValue,
    enumerable: NativeValue,
    configurable: NativeValue,
) -> NativeValue {
    let NativeValue::String(key) = key else {
        runtime::throw_error_code(
            "js-rust JSR1031: accessor keys require strings".into(),
            "JSR1031",
        )
    };
    if !native_value_is_function(&getter) && !matches!(getter, NativeValue::Undefined) {
        runtime::throw_type_error("Getter must be a function or undefined".into());
    }
    if !native_value_is_function(&setter) && !matches!(setter, NativeValue::Undefined) {
        runtime::throw_type_error("Setter must be a function or undefined".into());
    }
    let Some(weak) = native_getter_registry_key(&target) else {
        runtime::throw_error_code(
            "js-rust JSR1031: accessor target requires an ordinary object or function".into(),
            "JSR1031",
        );
    };
    let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).unwrap_or_default();
    let property_key = runtime::PropertyKey::String(key.clone());
    if registry.properties.get(&property_key).is_none() {
        if let Some(store) = native_getter_store(&target) {
            if let Some(value) = store.with(|data| {
                data.entries
                    .iter()
                    .find(|(name, _)| name == &key)
                    .map(|(_, value)| value.clone())
            }) {
                let data = runtime::OrdinaryDescriptor {
                    value: Some(value),
                    writable: Some(true),
                    enumerable: Some(true),
                    configurable: Some(true),
                    get: None,
                    set: None,
                };
                registry
                    .properties
                    .define(
                        property_key.clone(),
                        &data,
                        true,
                        NativeValue::Undefined,
                        native_value_eq,
                    )
                    .expect("existing data property");
            }
        }
    }
    let descriptor = runtime::OrdinaryDescriptor {
        get: Some(getter),
        set: Some(setter),
        enumerable: native_descriptor_flag(enumerable, "enumerable"),
        configurable: native_descriptor_flag(configurable, "configurable"),
        ..Default::default()
    };
    if registry
        .properties
        .define(
            property_key,
            &descriptor,
            !registry.frozen,
            NativeValue::Undefined,
            native_value_eq,
        )
        .is_err()
    {
        runtime::throw_type_error(format!("Cannot redefine property: {}", key));
    }
    if let Some(store) = native_getter_store(&target) {
        store.with_mut(|data| {
            if !data.entries.iter().any(|(name, _)| name == &key) {
                data.entries.push((key.clone(), NativeValue::Undefined));
            }
        });
    }
    runtime::weak_map_set(&weak, &weak, registry);
    NATIVE_HAS_GETTERS.with(|flag| flag.set(true));
    target
}
fn native_define_ordinary_setter(
    target: NativeValue,
    key: NativeValue,
    setter: NativeValue,
    enumerable: NativeValue,
    configurable: NativeValue,
) -> NativeValue {
    let NativeValue::String(key) = key else {
        runtime::throw_error_code("js-rust JSR1031: setter keys require strings".into(), "JSR1031")
    };
    if !native_value_is_function(&setter) && !matches!(setter, NativeValue::Undefined) {
        runtime::throw_type_error("Setter must be a function or undefined".into());
    }
    let Some(weak) = native_getter_registry_key(&target) else {
        runtime::throw_error_code(
            "js-rust JSR1031: setter target requires an ordinary object, function, or class instance".into(),
            "JSR1031",
        );
    };
    let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).unwrap_or_default();
    let property_key = runtime::PropertyKey::String(key.clone());
    if registry.properties.get(&property_key).is_none() {
        if let Some(store) = native_getter_store(&target) {
            if let Some(value) = store.with(|data| data.entries.iter().find(|(name, _)| name == &key).map(|(_, value)| value.clone())) {
                let data = runtime::OrdinaryDescriptor {
                    value: Some(value), writable: Some(true), enumerable: Some(true), configurable: Some(true), get: None, set: None,
                };
                registry.properties.define(property_key.clone(), &data, true, NativeValue::Undefined, native_value_eq).expect("existing data property");
            }
        }
    }
    let descriptor = runtime::OrdinaryDescriptor {
        set: Some(setter),
        enumerable: native_descriptor_flag(enumerable, "enumerable"),
        configurable: native_descriptor_flag(configurable, "configurable"),
        ..Default::default()
    };
    if registry.properties.define(property_key, &descriptor, !registry.frozen, NativeValue::Undefined, native_value_eq).is_err() {
        runtime::throw_type_error(format!("Cannot redefine property: {}", key));
    }
    if let Some(store) = native_getter_store(&target) {
        store.with_mut(|data| {
            if !data.entries.iter().any(|(name, _)| name == &key) {
                data.entries.push((key.clone(), NativeValue::Undefined));
            }
        });
    }
    runtime::weak_map_set(&weak, &weak, registry);
    NATIVE_HAS_GETTERS.with(|flag| flag.set(true));
    target
}
fn native_getter_define_data(
    target: &NativeValue,
    key: &runtime::JsString,
    value: NativeValue,
) -> bool {
    if !NATIVE_HAS_GETTERS.with(|flag| flag.get()) {
        return false;
    }
    let Some(store) = native_getter_store(target) else {
        return false;
    };
    let mut registry = native_getter_registry(&store);
    let property_key = runtime::PropertyKey::String(key.clone());
    if registry.properties.get(&property_key).is_none() {
        return false;
    }
    let descriptor = runtime::OrdinaryDescriptor {
        value: Some(value.clone()),
        writable: Some(true),
        enumerable: Some(true),
        configurable: Some(true),
        get: None,
        set: None,
    };
    if registry
        .properties
        .define(
            property_key.clone(),
            &descriptor,
            true,
            NativeValue::Undefined,
            native_value_eq,
        )
        .is_err()
    {
        runtime::throw_type_error(format!("Cannot redefine property: {}", key));
    }
    assert!(registry.properties.delete(&property_key));
    store.with_mut(|data| native_record_define(&mut data.entries, key.clone(), value));
    let weak = runtime::WeakKey::new(&store);
    if registry.properties.own_keys(false).is_empty() && !registry.frozen {
        runtime::weak_map_delete::<NativeGetters>(&weak, &weak);
    } else {
        runtime::weak_map_set(&weak, &weak, registry);
    }
    true
}
fn native_array_index(key: &runtime::JsString) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    (index != u32::MAX && *key == index.to_string()).then_some(index)
}
/// Array elements are always writable, enumerable and configurable here, so
/// only a definition that leaves them so can be represented.
fn native_define_array_element(
    target: &NativeValue,
    key: &runtime::JsString,
    descriptor: runtime::DataDescriptor<NativeValue>,
) -> bool {
    let current = native_array_own_descriptor(target, key);
    let flags = [descriptor.writable, descriptor.enumerable, descriptor.configurable];
    if *key == "length" || flags.iter().any(|flag| !flag.unwrap_or(current.is_some())) {
        return false;
    }
    match (descriptor.value, current) {
        (Some(value), _) => native_value_set(target.clone(), key.clone(), value),
        (None, None) => native_value_set(target.clone(), key.clone(), NativeValue::Undefined),
        (None, Some(_)) => {}
    }
    true
}
fn native_define_ordinary_data_descriptor(
    target: &NativeValue,
    key: &runtime::JsString,
    descriptor: runtime::DataDescriptor<NativeValue>,
) -> bool {
    let Some(weak) = native_getter_registry_key(target) else { return false };
    if native_value_is_array(target) && (*key == "length" || native_array_index(key).is_some()) {
        return native_define_array_element(target, key, descriptor);
    }
    let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).unwrap_or_default();
    let property_key = runtime::PropertyKey::String(key.clone());
    if registry.properties.get(&property_key).is_none() {
        if let Some(store) = native_getter_store(target) {
            if let Some(value) = store.with(|data| data.entries.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone())) {
                let current = runtime::OrdinaryDescriptor {
                    value: Some(value), writable: Some(true), enumerable: Some(true), configurable: Some(true), get: None, set: None,
                };
                registry.properties.define(property_key.clone(), &current, true, NativeValue::Undefined, native_value_eq).expect("existing data property");
            } else if let Some(value) = native_function_intrinsic(target, key) {
                let current = runtime::OrdinaryDescriptor {
                    value: Some(value), writable: Some(false), enumerable: Some(false), configurable: Some(true), get: None, set: None,
                };
                registry.properties.define(property_key.clone(), &current, true, NativeValue::Undefined, native_value_eq).expect("intrinsic function property");
            }
        } else if let Some(Some(value)) = native_array_own_property(target, key) {
            let current = runtime::OrdinaryDescriptor {
                value: Some(value), writable: Some(true), enumerable: Some(true), configurable: Some(true), get: None, set: None,
            };
            registry.properties.define(property_key.clone(), &current, true, NativeValue::Undefined, native_value_eq).expect("existing array property");
        }
    }
    let descriptor = runtime::OrdinaryDescriptor {
        value: descriptor.value,
        writable: descriptor.writable,
        enumerable: descriptor.enumerable,
        configurable: descriptor.configurable,
        get: None,
        set: None,
    };
    if registry.properties.define(property_key, &descriptor, !registry.frozen, NativeValue::Undefined, native_value_eq).is_err() {
        runtime::throw_type_error(format!("Cannot redefine property: {}", key));
    }
    if let Some(store) = native_getter_store(target) {
        store.with_mut(|data| {
            if !data.entries.iter().any(|(name, _)| name == key) {
                data.entries.push((key.clone(), NativeValue::Undefined));
            }
        });
    }
    runtime::weak_map_set(&weak, &weak, registry);
    NATIVE_HAS_GETTERS.with(|flag| flag.set(true));
    true
}
fn native_define_ordinary_getter(
    target: NativeValue,
    key: NativeValue,
    getter: NativeValue,
    enumerable: NativeValue,
    configurable: NativeValue,
) -> NativeValue {
    let key = match key {
        NativeValue::String(key) => key,
        NativeValue::Symbol(key) => {
            return native_define_symbol_getter(target, key, getter, enumerable, configurable);
        }
        _ => runtime::throw_error_code(
            "js-rust JSR1031: getter keys require strings or symbols".into(),
            "JSR1031",
        ),
    };
    if !native_value_is_function(&getter) && !matches!(getter, NativeValue::Undefined) {
        runtime::throw_type_error("Getter must be a function or undefined".into());
    }
    let Some(weak) = native_getter_registry_key(&target) else {
        runtime::throw_error_code(
            "js-rust JSR1031: getter target requires an ordinary object, function, or class instance".into(),
            "JSR1031",
        );
    };
    if native_function_properties(&target).is_some() {
        native_function_data_key(&key);
    }
    let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).unwrap_or_default();
    let property_key = runtime::PropertyKey::String(key.clone());
    if registry.properties.get(&property_key).is_none() {
        if let Some(value) = native_getter_store(&target).and_then(|store| store.with(|data| {
            data.entries
                .iter()
                .find(|(name, _)| name == &key)
                .map(|(_, value)| value.clone())
        })) {
            let data = runtime::OrdinaryDescriptor {
                value: Some(value),
                writable: Some(true),
                enumerable: Some(true),
                configurable: Some(true),
                get: None,
                set: None,
            };
            registry
                .properties
                .define(
                    property_key.clone(),
                    &data,
                    true,
                    NativeValue::Undefined,
                    native_value_eq,
                )
                .expect("existing data property");
        }
    }
    let descriptor = runtime::OrdinaryDescriptor {
        get: Some(getter),
        enumerable: native_descriptor_flag(enumerable, "enumerable"),
        configurable: native_descriptor_flag(configurable, "configurable"),
        ..Default::default()
    };
    if registry
        .properties
        .define(
            property_key,
            &descriptor,
            !registry.frozen,
            NativeValue::Undefined,
            native_value_eq,
        )
        .is_err()
    {
        runtime::throw_type_error(format!("Cannot redefine property: {}", key));
    }
    if let Some(store) = native_getter_store(&target) {
        store.with_mut(|data| {
            if !data.entries.iter().any(|(name, _)| name == &key) {
                data.entries.push((key, NativeValue::Undefined));
            }
        });
    }
    runtime::weak_map_set(&weak, &weak, registry);
    NATIVE_HAS_GETTERS.with(|flag| flag.set(true));
    target
}

// Symbol-keyed properties on ordinary objects (pino's prototype literal:
// `get [Symbol.toStringTag]`, `[lsCacheSym]: ...`, read from
// `Object.create(prototype)` instances through `this[sym]`).
fn native_symbol_accessor(
    object: &runtime::Gc<NativeRecordData>,
    key: &runtime::PropertyKey,
) -> Option<runtime::OrdinaryProperty<NativeValue>> {
    if !NATIVE_HAS_GETTERS.with(|flag| flag.get()) {
        return None;
    }
    let weak = runtime::WeakKey::new(object);
    runtime::weak_map_project::<NativeGetters, _>(&weak, &weak, |registry| {
        registry.properties.get(key).cloned()
    })?
}
/// [[Get]] for a symbol key: own accessor or data, then the prototype
/// chain, with `receiver` as `this` for inherited getters.
fn native_object_symbol_get(
    object: &runtime::Gc<NativeRecordData>,
    key: &runtime::JsSymbol,
    receiver: NativeValue,
) -> NativeValue {
    let property_key = runtime::PropertyKey::Symbol(key.clone());
    match native_symbol_accessor(object, &property_key) {
        Some(runtime::OrdinaryProperty::Accessor(property)) => {
            return if matches!(property.get, NativeValue::Undefined) {
                NativeValue::Undefined
            } else {
                native_value_call_with_this(property.get, receiver, vec![], "getter")
            };
        }
        Some(runtime::OrdinaryProperty::Data(property)) => return property.value,
        None => {}
    }
    if let Some(found) = object.with(|data| {
        data.symbol_properties
            .as_ref()
            .and_then(|table| table.get(&property_key))
            .map(|property| property.value.clone())
    }) {
        return found;
    }
    match native_instance_prototype(object) {
        Some(NativeValue::Object(next) | NativeValue::Record(_, next)) => {
            native_object_symbol_get(&next, key, receiver)
        }
        Some(other) => native_value_symbol_get(other, key.clone()),
        None => NativeValue::Undefined,
    }
}
/// Whether a write of `key` would meet an accessor on the object or its
/// ordinary prototype chain.
fn native_symbol_write_meets_accessor(
    object: &runtime::Gc<NativeRecordData>,
    key: &runtime::JsSymbol,
) -> bool {
    let property_key = runtime::PropertyKey::Symbol(key.clone());
    if matches!(
        native_symbol_accessor(object, &property_key),
        Some(runtime::OrdinaryProperty::Accessor(_))
    ) {
        return true;
    }
    let own = object.with(|data| {
        data.symbol_properties
            .as_ref()
            .is_some_and(|table| table.get(&property_key).is_some())
    });
    if own {
        return false;
    }
    match native_instance_prototype(object) {
        Some(NativeValue::Object(next) | NativeValue::Record(_, next)) => {
            native_symbol_write_meets_accessor(&next, key)
        }
        _ => false,
    }
}
fn native_define_symbol_getter(
    target: NativeValue,
    key: runtime::JsSymbol,
    getter: NativeValue,
    enumerable: NativeValue,
    configurable: NativeValue,
) -> NativeValue {
    if !native_value_is_function(&getter) && !matches!(getter, NativeValue::Undefined) {
        runtime::throw_type_error("Getter must be a function or undefined".into());
    }
    let (NativeValue::Object(store) | NativeValue::Record(_, store)) = &target else {
        runtime::throw_error_code(
            "js-rust JSR1031: symbol-keyed getters require an ordinary object".into(),
            "JSR1031",
        )
    };
    let store = store.clone();
    let weak = runtime::WeakKey::new(&store);
    let mut registry = runtime::weak_map_get::<NativeGetters>(&weak, &weak).unwrap_or_default();
    let property_key = runtime::PropertyKey::Symbol(key.clone());
    let descriptor = runtime::OrdinaryDescriptor {
        get: Some(getter),
        enumerable: native_descriptor_flag(enumerable, "enumerable"),
        configurable: native_descriptor_flag(configurable, "configurable"),
        ..Default::default()
    };
    if registry
        .properties
        .define(
            property_key.clone(),
            &descriptor,
            !registry.frozen,
            NativeValue::Undefined,
            native_value_eq,
        )
        .is_err()
    {
        runtime::throw_type_error(format!(
            "Cannot redefine property: {}",
            runtime::symbol_to_string(&key)
        ));
    }
    // Keep the key in the own symbol list (getOwnPropertySymbols order);
    // reads consult the accessor first.
    store.with_mut(|data| {
        let table = data
            .symbol_properties
            .get_or_insert_with(runtime::DataPropertyTable::new);
        if table.get(&property_key).is_none() {
            let slot = runtime::DataDescriptor {
                value: Some(NativeValue::Undefined),
                writable: Some(true),
                enumerable: Some(true),
                configurable: Some(true),
            };
            table
                .define(property_key, &slot, true, NativeValue::Undefined, |_, _| false)
                .expect("new symbol accessor slot");
        }
    });
    runtime::weak_map_set(&weak, &weak, registry);
    NATIVE_HAS_GETTERS.with(|flag| flag.set(true));
    target
}

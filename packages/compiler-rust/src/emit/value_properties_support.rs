// Ordinary function data slots deliberately exclude intrinsic descriptors and prototypes.
fn native_global_unescape_value() -> NativeValue {
    let global = native_global_object();
    let key = runtime::string("unescape");
    if !native_value_has_own(global.clone(), key.clone()) {
        runtime::throw_reference_error("unescape is not defined".into());
    }
    native_value_get(global, key)
}
fn native_legacy_unescape(args: Vec<NativeValue>) -> NativeValue {
    let first = args.into_iter().next().unwrap_or(NativeValue::Undefined);
    NativeValue::String(runtime::string_unescape(&native_value_string(first)))
}

fn native_function_shadow(value: &NativeValue, key: &runtime::JsString) -> Option<NativeValue> {
    if !matches!(key.well_formed_utf8(), Some("bind" | "call" | "apply")) {
        return None;
    }
    native_function_properties(value)?.with(|data| {
        data.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    })
}

fn native_function_data_key(key: &runtime::JsString) {
    // `toString`/`valueOf` are ordinary writable data on a function (they live
    // on Function.prototype); an own slot shadows them (@protobufjs/codegen).
    if matches!(key.well_formed_utf8(), Some("name" | "length" | "caller" | "arguments" | "constructor" | "__proto__" | "hasOwnProperty" | "isPrototypeOf" | "propertyIsEnumerable" | "toLocaleString")) {
        runtime::throw_type_error("js-rust: intrinsic function properties require their native member contract".into());
    }
}
/// Reads of the members a function inherits from `Function.prototype` and
/// `Object.prototype`. Writes stay refused, so no own slot can shadow them.
fn native_function_inherited(
    function: &NativeValue,
    key: &runtime::JsString,
) -> Option<NativeValue> {
    match key.well_formed_utf8()? {
        // Async and generator functions inherit other constructors, which
        // are not values here.
        "constructor" => {
            let source = native_function_to_string(function).unwrap_or_default();
            let source = source.to_utf8_lossy();
            let special = ["async", "*", "function*", "function *"]
                .iter()
                .any(|prefix| source.starts_with(prefix));
            (!special).then_some(NativeValue::WebConstructor(NATIVE_FUNCTION_CONSTRUCTOR))
        }
        "hasOwnProperty" => Some(NativeValue::ObjectHasOwnProperty),
        "isPrototypeOf" => Some(NativeValue::ObjectIsPrototypeOf),
        _ => None,
    }
}
// Owning property operations shared by dot and computed writes.
/// Read `key` from `prototype` on behalf of `receiver`, so inherited
/// accessors observe the original object as `this`.
fn native_prototype_get(
    prototype: NativeValue,
    key: &runtime::JsString,
    receiver: NativeValue,
) -> NativeValue {
    if matches!(prototype, NativeValue::Null) {
        return NativeValue::Undefined;
    }
    if let Some(found) = native_getter_read_with_receiver(&prototype, key, &receiver) {
        return found;
    }
    if let NativeValue::Object(object) | NativeValue::Record(_, object) = &prototype {
        if let Some(found) = object.with(|o| {
            o.entries
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        }) {
            return found;
        }
        if let Some(next) = native_instance_prototype(object) {
            return native_prototype_get(next, key, receiver);
        }
    }
    native_value_get(prototype, key.clone())
}

fn native_regex_properties(regex: &runtime::JsRegex) -> &NativeValue {
    runtime::regex_properties(regex, || native_ordinary_object_construct(Vec::new()))
}

fn native_value_set(value: NativeValue, key: runtime::JsString, field: NativeValue) {
    if let NativeValue::Regex(regex) = &value {
        if key == "lastIndex" {
            if let NativeValue::Number(index) = field {
                runtime::regex_set_last_index(regex, index);
                return;
            }
            runtime::throw_error_code("js-rust: only numeric RegExp.lastIndex writes are ported".into(), "JSR1031");
        }
        return native_value_set(native_regex_properties(regex).clone(), key, field);
    }
    if let NativeValue::Promise(promise) = &value {
        runtime::promise_own_set(promise, &native_promise_data_key(&key), field);
        return;
    }
    // `ref.fn = fn` on a WeakRef (on-exit-leak-free): WeakRef objects take
    // ordinary own properties beside their internal referent slot.
    if let NativeValue::WeakRef(store) = &value {
        native_record_set(store, key, field);
        return;
    }
    // `view[i] = x` on an erased typed array: canonical integer keys store
    // the element (out-of-range writes are ignored, as for typed arrays).
    if let Some(index) = key.well_formed_utf8().and_then(|text| text.parse::<usize>().ok().filter(|index| index.to_string() == text))
        && native_typed_array_set(&value, index as f64, &field)
    {
        return;
    }
    if native_net_socket_property(&value, &key).is_some() {
        runtime::throw_error_code(
            "js-rust: assigning socket state properties is not supported yet".into(),
            "JSR1031",
        );
    }
    if let NativeValue::Proxy(proxy) = &value {
        if !native_proxy_set(
            proxy,
            NativeValue::String(key),
            field,
            value.clone(),
        ) {
            runtime::throw_type_error("Proxy set trap returned false".into());
        }
        return;
    }
    if native_getter_write(&value, &key, field.clone()) {
        return;
    }
    if key == "__proto__" && !matches!(&value, NativeValue::RawJson(_)) {
        runtime::throw_type_error("js-rust: ordinary prototype writes are not ported".into());
    }
    if key == "undefined" && let Some(owner) = native_bytes_property_key(&value) {
        runtime::weak_map_set(&owner, &owner, field);
        return;
    }
    if native_bytes_expando_store(&value, &key, &field) {
        return;
    }
    if let NativeValue::Wasm(wasm) = &value
        && native_wasm_set(wasm, &key, &field)
    {
        return;
    }
    if let NativeValue::Zlib(zlib) = &value
        && native_zlib_set(zlib, &key, &field)
    {
        return;
    }
    if native_instance_property_set(&value, &key, &field) {
        return;
    }
    if let Some(properties) = native_function_properties(&value) {
        native_function_data_key(&key);
        native_record_set(&properties, key, field);
        return;
    }
    // [[Set]] on an ordinary object without an own property consults its
    // prototype chain: an inherited accessor runs its setter on the original
    // receiver and an inherited read-only data property rejects the write.
    if let NativeValue::Object(object) = &value
        && !object.with(|o| native_property_index(o, &key).is_some())
    {
        let mut next = native_instance_prototype(object);
        while let Some(prototype) = next {
            match native_getter_lookup(&prototype, &key) {
                Some(runtime::OrdinaryProperty::Accessor(_)) => {
                    native_getter_write_with_receiver(&prototype, &key, field, &value);
                    return;
                }
                Some(runtime::OrdinaryProperty::Data(property)) => {
                    if !property.writable {
                        runtime::throw_type_error(format!(
                            "Cannot assign to read only property '{}' of object",
                            key
                        ));
                    }
                    break;
                }
                None => {}
            }
            next = match &prototype {
                NativeValue::Object(parent)
                    if !parent.with(|o| o.entries.iter().any(|(k, _)| *k == key)) =>
                {
                    native_instance_prototype(parent)
                }
                _ => None,
            };
        }
    }
    match value {
        NativeValue::RawJson(raw) => raw.refuse_write(&key),
        NativeValue::Object(object) => object.with_mut(|o| native_property_store(o, key, field)),
        NativeValue::Array(array) => {
            if key == "length" {
                if let NativeValue::Number(length) = field {
                    runtime::array_set_length(&array, length);
                } else {
                    runtime::throw_type_error(
                        "js-rust: erased array length writes require a number".into(),
                    );
                }
            } else if let Ok(index) = key.parse::<u32>() {
                if index != u32::MAX && key == index.to_string() {
                    runtime::array_set(&array, index as f64, field);
                } else {
                    runtime::array_property_set(&array, key, field);
                }
            } else {
                runtime::array_property_set(&array, key, field);
            }
        }
        NativeValue::Record(_, object) => {
            if key == "__proto__" {
                runtime::throw_type_error(
                    "js-rust: ordinary prototype writes are not ported".into(),
                );
            }
            native_record_set(&object, key, field);
        }
        _ => runtime::throw_type_error(
            "js-rust: property writes require a native plain object".into(),
        ),
    }
}
// Keep JS data properties separate from typed host slots such as child.
fn native_promise_data_key(key: &runtime::JsString) -> String {
    let Some(text) = key.well_formed_utf8() else {
        runtime::throw_type_error("Promise property keys require well-formed UTF-8".into())
    };
    format!("js:{text}")
}
fn native_promise_keys(promise: &runtime::JsPromise<NativeValue>) -> Vec<runtime::JsString> {
    let mut keys = Vec::new();
    for key in runtime::promise_own_keys(promise) {
        let name = runtime::string(key.strip_prefix("js:").unwrap_or(&key));
        if !keys.contains(&name) {
            keys.push(name);
        }
    }
    keys
}
fn native_promise_own(promise: &runtime::JsPromise<NativeValue>, key: &runtime::JsString) -> Option<NativeValue> {
    runtime::promise_own_get(promise, &native_promise_data_key(key))
}
fn native_value_has_own(value: NativeValue, key: runtime::JsString) -> bool {
    if let NativeValue::Regex(regex) = &value {
        return key == "lastIndex" || native_value_has_own(native_regex_properties(regex).clone(), key);
    }
    if let NativeValue::Promise(promise) = &value
        && native_promise_own(promise, &key).is_some()
    {
        return true;
    }
    if key == "length" && native_value_is_array(&value) { return true; }
    if key == "raw" && native_array_own_descriptor(&value, &key).is_some() { return true; }
    if native_value_is_function(&value) {
        if key == "name" || key == "length" { return true; }
        if key == "prototype" {
            return !matches!(native_value_get(value, key), NativeValue::Undefined);
        }
        if native_function_properties(&value).is_none() {
            if matches!(key.well_formed_utf8(), Some("bind" | "call" | "apply" | "toString" | "valueOf" | "constructor")) {
                return false;
            }
            return !matches!(native_value_get(value, key), NativeValue::Undefined);
        }
    }
    // Intrinsic members are never own slots: writes to them are refused.
    if let Some(properties) = native_function_properties(&value) {
        return properties.with(|data| data.entries.iter().any(|(name, _)| *name == key));
    }
    match &value {
        NativeValue::Undefined | NativeValue::Null => {
            runtime::throw_type_error("Cannot convert undefined or null to object".into())
        }
        NativeValue::Number(_)
        | NativeValue::BigInt(_)
        | NativeValue::Boolean(_)
        | NativeValue::Symbol(_) => return false,
        NativeValue::String(text) => {
            return key == "length"
                || key.parse::<usize>().ok().is_some_and(|index| {
                    key == index.to_string() && index < text.encode_utf16().count()
                });
        }
        NativeValue::Array(array) => {
            return key == "length"
                || runtime::array_property_has(array, &key)
                || key.parse::<u32>().ok().is_some_and(|index| {
                    index != u32::MAX
                        && key == index.to_string()
                        && runtime::array_has(array, index as f64)
                });
        }
        _ => {}
    }
    native_value_own_keys(&value).iter().any(|k| k == &key)
}
fn native_value_has_own_key(value: NativeValue, key: NativeValue) -> bool {
    match key {
        NativeValue::Symbol(_) => native_value_has_own_symbol_key(value, key),
        NativeValue::String(key) => native_value_has_own(value, key),
        key @ (NativeValue::Undefined
        | NativeValue::Null
        | NativeValue::Number(_)
        | NativeValue::BigInt(_)
        | NativeValue::Boolean(_)) => native_value_has_own(value, native_value_string(key)),
        _ => runtime::throw_type_error(
            "js-rust: object property keys with ToPrimitive hooks are not ported".into(),
        ),
    }
}
fn native_array_index_keys<T: runtime::ArrayElement>(array: &runtime::JsArray<T>) -> Vec<runtime::JsString> {
    let mut keys = runtime::array_own_index_keys(array);
    keys.extend(runtime::array_property_keys(array));
    keys
}
fn native_index_keys(length: usize) -> Vec<runtime::JsString> {
    (0..length).map(|index| index.to_string().into()).collect()
}

fn native_object_assign_args(arguments: NativeValue) -> NativeValue {
    let mut args = native_value_apply_arguments(&arguments).into_iter();
    let target = args.next().unwrap_or(NativeValue::Undefined);
    if matches!(target, NativeValue::Null | NativeValue::Undefined) {
        runtime::throw_type_error("Cannot convert undefined or null to object".into());
    }
    let target = native_ordinary_object_construct(vec![target]);
    for source in args {
        native_object_assign_copy(target.clone(), source);
    }
    target
}

// Object.assign snapshots every own key before invoking any getter, then
// checks the current descriptor immediately before reading each property.
fn native_object_assign_copy(target: NativeValue, source: NativeValue) {
    if matches!(target, NativeValue::Null | NativeValue::Undefined) {
        runtime::throw_type_error("Cannot convert undefined or null to object".into());
    }
    if matches!(source, NativeValue::Null | NativeValue::Undefined) {
        return;
    }
    let mut keys = match &source {
        NativeValue::Number(_) | NativeValue::BigInt(_) | NativeValue::Boolean(_) | NativeValue::Symbol(_) => Vec::new(),
        NativeValue::String(text) => native_index_keys(text.encode_utf16().count()),
        _ => native_value_own_keys(&source),
    };
    keys.sort_by_key(|key| key.parse::<u32>().ok().filter(|index| *index != u32::MAX && *key == index.to_string()).map(|index| (0, index)).unwrap_or((1, 0)));
    let symbols = native_value_own_symbols(&source);
    for key in keys {
        let exists = native_getter_lookup(&source, &key).is_some()
            || native_value_has_own(source.clone(), key.clone());
        if exists && native_getter_enumerable(&source, &key) {
            let field = native_value_get(source.clone(), key.clone());
            native_value_set(target.clone(), key, field);
        }
    }
    for key in symbols {
        if native_value_own_symbol_property(&source, &key).is_some_and(|property| property.enumerable) {
            let field = native_value_symbol_get(source.clone(), key.clone());
            native_value_symbol_set(target.clone(), key, field);
        }
    }
}

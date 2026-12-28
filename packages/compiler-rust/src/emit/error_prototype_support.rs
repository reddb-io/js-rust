// `Error.prototype` as an ordinary object (js-yaml's ES5 YAMLException:
// `X.prototype = Object.create(Error.prototype)`). Objects whose prototype
// chain reaches it inherit `name`, `message` and `toString`, and pass
// `instanceof Error`.
thread_local! {
    static NATIVE_ERROR_PROTOTYPE: std::cell::RefCell<Option<runtime::Gc<NativeRecordData>>> = const { std::cell::RefCell::new(None) };
}
fn native_error_prototype_value() -> NativeValue {
    if let Some(object) = NATIVE_ERROR_PROTOTYPE.with(|slot| slot.borrow().clone()) {
        return NativeValue::Object(object);
    }
    let object = runtime::Gc::new(NativeRecordData {
        null_prototype: false,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    });
    NATIVE_ERROR_PROTOTYPE.with(|slot| *slot.borrow_mut() = Some(object.clone()));
    native_set_instance_prototype(&object, native_object_prototype_value());
    let value = NativeValue::Object(object);
    for (key, field) in [
        ("name", NativeValue::String(runtime::string("Error"))),
        ("message", NativeValue::String(runtime::string(""))),
        ("toString", NativeValue::ErrorPrototypeToString),
    ] {
        native_define_ordinary_data_descriptor(
            &value,
            &runtime::string(key),
            runtime::DataDescriptor {
                value: Some(field),
                writable: Some(true),
                enumerable: Some(false),
                configurable: Some(true),
            },
        );
    }
    value
}
/// Whether `value` is an ordinary object whose prototype chain reaches
/// `Error.prototype`.
fn native_ordinary_error_object(value: &NativeValue) -> bool {
    if native_inherited_instance(value).is_some_and(|instance| native_value_is_error(&instance)) {
        return true;
    }
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = value else {
        return false;
    };
    let Some(prototype) = NATIVE_ERROR_PROTOTYPE.with(|slot| slot.borrow().clone()) else {
        return false;
    };
    let mut current = object.clone();
    loop {
        match native_instance_prototype(&current) {
            Some(NativeValue::Object(next) | NativeValue::Record(_, next)) => {
                if next.ptr_eq(&prototype) {
                    return true;
                }
                current = next;
            }
            _ => return false,
        }
    }
}
/// ECMA-262 Error.prototype.toString.
fn native_error_prototype_to_string(receiver: NativeValue) -> NativeValue {
    if matches!(
        receiver,
        NativeValue::Undefined
            | NativeValue::Null
            | NativeValue::Number(_)
            | NativeValue::String(_)
            | NativeValue::Boolean(_)
            | NativeValue::BigInt(_)
            | NativeValue::Symbol(_)
    ) {
        runtime::throw_type_error(
            "Error.prototype.toString requires that 'this' be an Object".into(),
        );
    }
    let name = match native_value_get(receiver.clone(), runtime::string("name")) {
        NativeValue::Undefined => runtime::string("Error"),
        other => native_value_string(other),
    };
    let message = match native_value_get(receiver, runtime::string("message")) {
        NativeValue::Undefined => runtime::string(""),
        other => native_value_string(other),
    };
    NativeValue::String(if name.is_empty() {
        message
    } else if message.is_empty() {
        name
    } else {
        runtime::string_concat(
            &runtime::string_concat(&name, &runtime::string(": ")),
            &message,
        )
    })
}

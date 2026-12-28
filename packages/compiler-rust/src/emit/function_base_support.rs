/// A class's `prototype` object, when something has read it.
fn native_class_stored_prototype(class: NativeClass) -> Option<NativeValue> {
    native_class_properties(class).with(|data| {
        data.entries
            .iter()
            .find(|(name, _)| name == "prototype")
            .map(|(_, value)| value.clone())
    })
}
/// The object that code linked a class's `prototype` to in place of the
/// prototype of its native base, such as a constructor function's.
fn native_class_foreign_prototype(class: NativeClass) -> Option<NativeValue> {
    let Some(NativeValue::Object(prototype)) = native_class_stored_prototype(class) else {
        return None;
    };
    let link = native_instance_prototype(&prototype)?;
    if matches!(link, NativeValue::Null) || native_runtime_error_class(class) {
        return None;
    }
    let inherited = native_class_parent(class).and_then(native_class_stored_prototype);
    (!inherited.is_some_and(|parent| native_value_eq(&parent, &link))).then_some(link)
}
fn native_prototype_has(prototype: &NativeValue, key: &runtime::JsString) -> bool {
    let mut current = Some(prototype.clone());
    while let Some(value) = current {
        let Some(store) = native_getter_store(&value) else {
            return false;
        };
        if native_value_has_own(value, key.clone()) {
            return true;
        }
        current = native_instance_prototype(&store);
    }
    false
}
fn native_class_foreign_member(
    class: NativeClass,
    key: &runtime::JsString,
    receiver: &NativeValue,
) -> Option<NativeValue> {
    let link = native_class_foreign_prototype(class)?;
    native_prototype_has(&link, key).then(|| native_prototype_get(link, key, receiver.clone()))
}
/// A property that an instance does not own itself.
fn native_instance_inherited(object: runtime::Gc<NativeInstance>, key: &str) -> NativeValue {
    let class = object.with(|object| object.class);
    native_class_dynamic_member(class, &runtime::string(key), NativeValue::Instance(object))
        .unwrap_or(NativeValue::Undefined)
}
/// Whether instances of a class inherit `key` from an object outside the
/// class graph.
fn native_class_inherits_foreign(class: NativeClass, key: &runtime::JsString) -> bool {
    let mut current = Some(class);
    while let Some(class) = current {
        if native_class_foreign_prototype(class)
            .is_some_and(|link| native_prototype_has(&link, key))
        {
            return true;
        }
        current = native_class_parent(class);
    }
    false
}
/// Whether the prototype chain of a class's instances holds the `prototype`
/// of a constructor function.
fn native_class_foreign_instance(class: NativeClass, constructor: &NativeValue) -> bool {
    let Some(store) = native_function_properties(constructor) else {
        return false;
    };
    let Some(target) = store.with(|data| {
        data.entries
            .iter()
            .find(|(key, _)| key == "prototype")
            .map(|(_, value)| value.clone())
    }) else {
        return false;
    };
    let mut current = Some(class);
    while let Some(class) = current {
        if let Some(link) = native_class_foreign_prototype(class)
            && (native_value_eq(&link, &target)
                || native_getter_store(&link)
                    .is_some_and(|object| native_prototype_chain_holds(&object, &store)))
        {
            return true;
        }
        current = native_class_parent(class);
    }
    false
}
/// The first prototype of an instance that can hold enumerable properties.
/// Methods are not enumerable, so a prototype nothing has read has none.
fn native_instance_enumerable_prototype(value: &NativeValue) -> Option<NativeValue> {
    let NativeValue::Instance(object) = value else {
        return None;
    };
    let mut current = Some(object.with(|object| object.class));
    while let Some(class) = current {
        if let Some(prototype) = native_class_stored_prototype(class) {
            return Some(prototype);
        }
        current = native_class_parent(class);
    }
    None
}
/// The constructor function a class extends.
fn native_class_function_parent(class: NativeClass) -> Option<NativeValue> {
    native_instance_prototype(&native_class_properties(class))
}
/// A static member that a class inherits from its constructor function.
fn native_class_function_static(
    class: NativeClass,
    key: &runtime::JsString,
) -> Option<NativeValue> {
    let mut current = Some(class);
    while let Some(class) = current {
        if let Some(function) = native_class_function_parent(class) {
            return native_prototype_has(&function, key)
                .then(|| native_value_get(function, key.clone()));
        }
        current = native_class_parent(class);
    }
    None
}
fn native_class_extend_function(class: NativeValue, function: NativeValue) {
    if !native_value_is_function(&function) {
        runtime::throw_type_error("Class extends value is not a constructor or null".into());
    }
    let NativeValue::Callable(_) = &function else {
        runtime::throw_error_code(
            "js-rust JSR1031: a class that extends this kind of constructor is not ported".into(),
            "JSR1031",
        );
    };
    let base = native_value_get(function.clone(), runtime::string("prototype"));
    if native_getter_store(&base).is_none() {
        if matches!(base, NativeValue::Undefined) {
            runtime::throw_type_error("Class extends value is not a constructor or null".into());
        }
        runtime::throw_type_error(
            "Class extends value does not have valid prototype property".into(),
        );
    }
    let Some(identity) = native_value_class(&class) else {
        unreachable!("validated class value");
    };
    let prototype = native_value_get(class, runtime::string("prototype"));
    native_set_object_prototype(prototype, base);
    native_set_instance_prototype(&native_class_properties(identity), function);
}
/// `super(...args)`: the function runs with the new instance as `this`.
fn native_class_super_function(object: runtime::Gc<NativeInstance>, args: Vec<NativeValue>) {
    let mut current = Some(object.with(|object| object.class));
    let function = loop {
        let Some(class) = current else {
            runtime::throw_type_error("Super constructor is not a constructor".into());
        };
        if let Some(function) = native_class_function_parent(class) {
            break function;
        }
        current = native_class_parent(class);
    };
    let instance = NativeValue::Instance(object);
    let result = native_value_call_with_this(function, instance.clone(), args, "super");
    if native_constructor_result_is_object(&result) && !native_value_eq(&result, &instance) {
        runtime::throw_error_code(
            "js-rust JSR1031: a base constructor that returns another object is not ported".into(),
            "JSR1031",
        );
    }
}
fn native_class_super_member(
    class: NativeClass,
    key: &runtime::JsString,
    receiver: NativeValue,
) -> NativeValue {
    let mut current = native_class_parent(class);
    while let Some(owner) = current {
        let prototype = native_error_instance_prototype(owner);
        if native_value_has_own(prototype.clone(), key.clone()) {
            return native_prototype_get(prototype, key, receiver);
        }
        if let Some(value) = native_class_own_accessor(owner, key, &receiver) {
            return value;
        }
        current = native_class_parent(owner);
    }
    match native_error_instance_prototype(class) {
        NativeValue::Object(prototype) => match native_instance_prototype(&prototype) {
            Some(link) => native_prototype_get(link, key, receiver),
            None => native_prototype_get(native_object_prototype_value(), key, receiver),
        },
        _ => NativeValue::Undefined,
    }
}

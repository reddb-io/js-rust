// Static methods and getters of a class reached through an untyped value.
// `native_class_static_value` (generated) creates the ones lowering demanded.
// A method becomes an ordinary own property on its first read, so later
// reads and writes see one function object.
enum NativeClassStatic {
    Method(NativeValue),
    Getter(NativeValue),
    WriteOnly,
}

/// What an assignment to a declared static name reaches.
enum NativeClassStaticWrite {
    Data,
    ReadOnly,
    Setter(NativeValue),
}

/// `Class[key] = value` where the class, or one it extends, declares `key`
/// as a static member. Answers whether an accessor took the write.
fn native_class_static_set(
    value: &NativeValue,
    key: &runtime::JsString,
    field: &NativeValue,
) -> bool {
    let Some(class) = native_value_class(value) else {
        return false;
    };
    let mut current = Some(class);
    while let Some(owner) = current {
        let own = native_class_properties(owner)
            .with(|data| data.entries.iter().any(|(name, _)| name == key));
        if own {
            return false;
        }
        if native_class_own_static(owner, key) {
            return match native_class_static_write(owner, key) {
                NativeClassStaticWrite::Data => {
                    // The declared method becomes the property to replace.
                    if owner == class {
                        native_class_value_get(class, key, value);
                    }
                    false
                }
                NativeClassStaticWrite::ReadOnly => runtime::throw_type_error(format!(
                    "Cannot set property {key} of class {} which has only a getter",
                    native_class_js_name(owner)
                )),
                NativeClassStaticWrite::Setter(setter) => {
                    native_value_call_with_this(setter, value.clone(), vec![field.clone()], "setter");
                    true
                }
            };
        }
        current = native_class_parent(owner);
    }
    false
}

fn native_class_own_static(class: NativeClass, key: &runtime::JsString) -> bool {
    key.well_formed_utf8()
        .is_some_and(|key| native_class_static_names(native_class_layout(class)).contains(&key))
}

fn native_value_own_static(value: &NativeValue, key: &runtime::JsString) -> bool {
    native_value_class(value).is_some_and(|class| native_class_own_static(class, key))
}

fn native_value_has_static(value: &NativeValue, key: &runtime::JsString) -> bool {
    // A superclass can acquire a data property after declaration. Its slot
    // is present even when it holds undefined. Neither lookup invokes a getter.
    native_value_class(value).is_some_and(|class| {
        native_class_has_static(class, key) || native_class_get(class, key).is_some()
    })
}

fn native_class_has_static(class: NativeClass, key: &runtime::JsString) -> bool {
    let mut current = Some(class);
    while let Some(class) = current {
        if native_class_own_static(class, key) {
            return true;
        }
        current = native_class_parent(class);
    }
    false
}

/// `Class[key]`, including the static methods and getters it inherits.
fn native_class_value_get(
    class: NativeClass,
    key: &runtime::JsString,
    receiver: &NativeValue,
) -> Option<NativeValue> {
    if !native_class_has_static(class, key) {
        return native_class_get(class, key);
    }
    let mut current = class;
    loop {
        let own = native_class_properties(current)
            .with(|data| data.entries.iter().any(|(name, _)| name == key));
        if own {
            return native_class_get(current, key);
        }
        if native_class_own_static(current, key) {
            return Some(match native_class_static_value(current, key) {
                NativeClassStatic::Method(method) => {
                    let store = NativeValue::Object(native_class_properties(current));
                    native_define_ordinary_data_descriptor(
                        &store,
                        key,
                        runtime::DataDescriptor {
                            value: Some(method.clone()),
                            writable: Some(true),
                            enumerable: Some(false),
                            configurable: Some(true),
                        },
                    );
                    method
                }
                NativeClassStatic::WriteOnly => NativeValue::Undefined,
                NativeClassStatic::Getter(getter) => {
                    native_value_call_with_this(getter, receiver.clone(), vec![], "getter")
                }
            });
        }
        current = native_class_parent(current)?;
    }
}

/// What a class value prints: its name, and that of the class it extends.
/// Builtin constructors print as functions.
fn native_inspect_class(value: &NativeValue) -> Option<(String, Option<String>)> {
    let class = native_value_class(value)?;
    if native_inspect_builtin_class(class).is_some() || native_runtime_error_class(class) {
        return None;
    }
    let parent = match native_value_get_prototype(value.clone()) {
        parent if native_value_is_function(&parent) => native_inspect_name(&parent),
        _ => native_class_parent(class).map_or_else(String::new, |parent| native_class_js_name(parent).into()),
    };
    Some((native_inspect_name(value), (!parent.is_empty()).then_some(parent)))
}

/// Whether a value is the `Error` constructor, whose `stackTraceLimit` prints.
fn native_inspect_error_constructor(value: &NativeValue) -> bool {
    native_value_class(value)
        .is_some_and(|class| native_runtime_error_class(class) && native_class_js_name(class) == "Error")
}

/// The class of an instance; an anonymous one gives the name it inherits.
fn native_inspect_instance_constructor(value: &NativeValue) -> Option<String> {
    let NativeValue::Instance(object) = value else { return None };
    let mut class = object.with(|data| data.class);
    loop {
        let name = native_class_js_name(class);
        if !name.is_empty() {
            return Some(name.into());
        }
        if let Some(function) = native_class_function_parent(class) {
            return Some(native_inspect_name(&function));
        }
        match native_class_parent(class) {
            Some(parent) => class = parent,
            None => return Some("Object".into()),
        }
    }
}

/// The nearest builtin class of an instance.
fn native_inspect_builtin_ancestor(value: &NativeValue) -> Option<&'static str> {
    let NativeValue::Instance(object) = value else { return None };
    let mut current = Some(object.with(|data| data.class));
    while let Some(class) = current {
        if let Some(name) = native_inspect_builtin_class(class) {
            return Some(name);
        }
        current = native_class_parent(class);
    }
    None
}

/// The builtin class an instance belongs to when Node prints state of it that
/// is not kept here.
fn native_inspect_foreign(value: &NativeValue) -> Option<String> {
    if !matches!(value, NativeValue::Instance(_)) {
        return native_inspect_foreign_value(value);
    }
    if let Some(name) = native_inspect_builtin_ancestor(value)
        && !matches!(name, "Map" | "WeakMap" | "WeakSet" | "String" | "Number" | "Boolean")
    {
        return Some(format!("an instance of {name}"));
    }
    native_value_bytes(value).is_some().then(|| "an instance of a byte array subclass".into())
}

/// Properties a constructor of an error defined without making them enumerable.
fn native_error_hides(value: &NativeValue, key: &runtime::JsString) -> bool {
    let NativeValue::Instance(object) = value else { return false };
    object.with(|data| data.error.as_ref().is_some_and(|error| error.hidden.iter().any(|name| key == *name)))
}

fn native_error_define(error: &mut NativeErrorData, key: &'static str, value: NativeValue) {
    js_data_set(&mut error.own, runtime::string(key), value);
    if !error.hidden.contains(&key) {
        error.hidden.push(key);
    }
}

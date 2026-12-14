// The target holds only a static plan index. Each evaluation allocates a
// distinct callable and ordinary properties, traced by NativeCallable.
fn native_generated_function(index: usize, factory: bool) -> NativeValue {
    let (target, name, length) = if factory {
        (NativeCallableTarget::Factory(index), "anonymous", 0.0)
    } else {
        (NativeCallableTarget::Generated(index), native_generated_name(index), 1.0)
    };
    let value = NativeValue::Callable(runtime::Gc::new(NativeCallable {
        target: Some(target),
        properties: Some(native_function_properties_new()),
    }));
    for (key, field) in [
        ("name", NativeValue::String(runtime::string(name))),
        ("length", NativeValue::Number(length)),
    ] {
        native_define_ordinary_data_descriptor(&value, &runtime::string(key), runtime::DataDescriptor {
            value: Some(field), writable: Some(false), enumerable: Some(false), configurable: Some(true),
        });
    }
    native_function_prototype(value.clone());
    value
}

fn native_generated_copy(receiver: NativeValue, input: NativeValue) {
    if !native_value_test(&input, "truthy") {
        return;
    }
    let NativeValue::Array(keys) = native_value_keys(input.clone()) else { unreachable!() };
    for key in runtime::array_values(&keys) {
        let NativeValue::String(key) = key else { unreachable!() };
        // The guard and the assignment are separate reads. Both can run a getter.
        if !matches!(native_value_get(input.clone(), key.clone()), NativeValue::Null | NativeValue::Undefined)
            && key != "__proto__"
        {
            let value = native_value_get(input.clone(), key.clone());
            native_value_set(receiver.clone(), key, value);
        }
    }
}

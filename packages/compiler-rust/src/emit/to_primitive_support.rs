fn native_object_number(value: NativeValue) -> f64 {
    if native_value_is_array(&value) {
        return runtime::number_from_string(&native_value_string(value));
    }
    if native_value_is_instance(&value)
        || matches!(value, NativeValue::Record(..) | NativeValue::Object(_) | NativeValue::Callable(_))
    {
        let exotic = native_value_symbol_get(value.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::ToPrimitive));
        if !matches!(exotic, NativeValue::Undefined | NativeValue::Null) {
            let primitive = native_value_call_with_this(exotic, value,
                vec![NativeValue::String(runtime::string("number"))], "[Symbol.toPrimitive]");
            if native_value_test(&primitive, "objectInstance") {
                runtime::throw_type_error("Cannot convert object to primitive value".into());
            }
            return native_compare_number(&primitive);
        }
    }
    for key in ["valueOf", "toString"] {
        let method = native_value_get(value.clone(), runtime::string(key));
        if native_value_is_function(&method) {
            let result = native_value_call_with_this(method, value.clone(), vec![], key);
            if !native_value_test(&result, "objectInstance") {
                return native_compare_number(&result);
            }
        }
    }
    runtime::throw_type_error("Cannot convert object to primitive value".into())
}

// `String(instance)` / `${instance}` on an erased class instance: Node's
// ToPrimitive with the string hint. `[Symbol.toPrimitive]("string")` wins;
// otherwise OrdinaryToPrimitive tries `toString` then `valueOf`, keeping the
// first primitive result. Without either override the inherited
// Object.prototype.toString gives `[object Tag]`.
fn native_instance_to_string(value: NativeValue) -> runtime::JsString {
    let exotic = native_value_symbol_get(
        value.clone(),
        runtime::symbol_well_known(runtime::WellKnownSymbol::ToPrimitive),
    );
    if !matches!(exotic, NativeValue::Undefined | NativeValue::Null) {
        if !native_value_is_function(&exotic) {
            runtime::throw_type_error(format!(
                "{} is not a function",
                native_value_inspect(exotic)
            ));
        }
        let result = native_value_call_with_this(
            exotic,
            value,
            vec![NativeValue::String(runtime::string("string"))],
            "[Symbol.toPrimitive]",
        );
        if native_value_test(&result, "objectInstance") {
            runtime::throw_type_error("Cannot convert object to primitive value".into());
        }
        return native_value_string(result);
    }
    for name in ["toString", "valueOf"] {
        let key = runtime::string(name);
        if !native_instance_defines(&value, &key) {
            // Neither the instance nor its class chain overrides the method:
            // the Object.prototype default applies. `valueOf` returns the
            // object itself, so only `toString` produces the primitive.
            if name == "toString" {
                let tag = native_value_symbol_get(
                    value.clone(),
                    runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag),
                );
                return match tag {
                    NativeValue::String(tag) => runtime::JsString::from(format!("[object {}]", tag.to_utf8_lossy())),
                    _ => runtime::string("[object Object]"),
                };
            }
            continue;
        }
        let method = native_value_get(value.clone(), key);
        if native_value_is_function(&method) {
            let result = native_value_call_with_this(method, value.clone(), Vec::new(), name);
            if !native_value_test(&result, "objectInstance") {
                return native_value_string(result);
            }
        }
    }
    runtime::throw_type_error("Cannot convert object to primitive value".into())
}

// Array destructuring: the first `count` items the value iterates over, or
// all of them (`usize::MAX`) when the pattern ends in a rest element.
fn native_value_iter_n(value: NativeValue, count: usize, message: Option<&str>) -> NativeValue {
    let whole = count == usize::MAX;
    if let NativeValue::String(text) = &value {
        if whole {
            return NativeValue::Array(native_value_iterable_drained(value));
        }
        let output = runtime::array_new(Vec::new());
        let points = runtime::string_iteration_prefix(text, count);
        for index in 0..count {
            runtime::array_push(&output, points.get(index).cloned().map(NativeValue::String).unwrap_or(NativeValue::Undefined));
        }
        return NativeValue::Array(output);
    }
    if let Some(length) = native_iteration_length(&value) {
        let output = runtime::array_new(Vec::new());
        for index in 0..if whole { length } else { count } {
            let item = if index < length { native_iteration_item(&value, index) } else { NativeValue::Undefined };
            runtime::array_push(&output, item);
        }
        return NativeValue::Array(output);
    }
    if native_value_test(&value, "map") || native_value_test(&value, "set") {
        // Nothing observes the difference between a snapshot and an iterator.
        let items = native_value_iterable_drained(value);
        if whole {
            return NativeValue::Array(items);
        }
        let length = runtime::array_len(&items) as usize;
        let items = NativeValue::Array(items);
        let output = runtime::array_new(Vec::new());
        for index in 0..count {
            let item = if index < length { native_iteration_item(&items, index) } else { NativeValue::Undefined };
            runtime::array_push(&output, item);
        }
        return NativeValue::Array(output);
    }
    let factory = native_value_iterator_factory(&value, message);
    if whole {
        return NativeValue::Array(native_value_iterable_drained(value));
    }
    let iterator = native_value_call_with_this(factory, value, Vec::new(), "Symbol.iterator");
    let next = native_value_get(iterator.clone(), runtime::string("next"));
    let output = runtime::array_new(Vec::new());
    let mut done = false;
    for _ in 0..count {
        let mut item = NativeValue::Undefined;
        if !done {
            let step = native_value_call_with_this(next.clone(), iterator.clone(), Vec::new(), "next");
            if !native_value_test(&step, "objectInstance") {
                runtime::throw_type_error("Iterator result is not an object".into());
            }
            done = native_value_test(&native_value_get(step.clone(), runtime::string("done")), "truthy");
            if !done {
                item = native_value_get(step, runtime::string("value"));
            }
        }
        runtime::array_push(&output, item);
    }
    if !done {
        // The pattern took what it needs: let the iterator clean up.
        let close = native_value_get(iterator.clone(), runtime::string("return"));
        if !native_value_test(&close, "nullish") {
            native_value_call_with_this(close, iterator, Vec::new(), "return");
        }
    }
    NativeValue::Array(output)
}

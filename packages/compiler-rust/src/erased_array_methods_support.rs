// Array.prototype methods on erased (dynamic) arrays. Each operation reads the
// receiver's length once, skips holes where the specification does, invokes
// callbacks with (value, index, array) and an optional thisArg, and returns
// owning NativeValue results. No source text is evaluated.
fn native_array_dyn_method_index(key: &runtime::JsString) -> Option<u8> {
    Some(match key.well_formed_utf8().unwrap_or("") {
        "filter" => 0,
        "find" => 1,
        "findIndex" => 2,
        "findLast" => 3,
        "findLastIndex" => 4,
        "forEach" => 5,
        "flatMap" => 6,
        "flat" => 7,
        "includes" => 8,
        "slice" => 9,
        "reduce" => 10,
        "concat" => 11,
        "at" => 12,
        "shift" => 14,
        "pop" => 15,
        "lastIndexOf" => 16,
        "reverse" => NATIVE_ARRAY_REVERSE,
        "sort" => NATIVE_ARRAY_SORT,
        _ => return None,
    })
}

fn native_array_dyn_method_name(method: u8) -> &'static str {
    match method {
        0 => "Array.prototype.filter",
        1 => "Array.prototype.find",
        2 => "Array.prototype.findIndex",
        3 => "Array.prototype.findLast",
        4 => "Array.prototype.findLastIndex",
        5 => "Array.prototype.forEach",
        6 => "Array.prototype.flatMap",
        7 => "Array.prototype.flat",
        8 => "Array.prototype.includes",
        9 => "Array.prototype.slice",
        10 => "Array.prototype.reduce",
        11 => "Array.prototype.concat",
        NATIVE_TYPED_ARRAY_FILL => "%TypedArray%.prototype.fill",
        NATIVE_TYPED_ARRAY_SUBARRAY => "%TypedArray%.prototype.subarray",
        14 => "Array.prototype.shift",
        15 => "Array.prototype.pop",
        16 => "Array.prototype.lastIndexOf",
        NATIVE_ARRAY_REVERSE => "Array.prototype.reverse",
        NATIVE_ARRAY_SORT => "Array.prototype.sort",
        _ => "Array.prototype.at",
    }
}

fn native_array_dyn_callback(args: &[NativeValue], name: &str) -> (NativeValue, NativeValue) {
    let callback = args.first().cloned().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {
        runtime::throw_type_error(format!("{name} callback is not a function"));
    }
    (callback, args.get(1).cloned().unwrap_or(NativeValue::Undefined))
}

fn native_array_dyn_relative(value: Option<&NativeValue>, length: f64, default: f64) -> f64 {
    let Some(value) = value.filter(|value| !matches!(value, NativeValue::Undefined)) else {
        return default;
    };
    let number = native_compare_number(value);
    let integer = if number.is_nan() { 0.0 } else { number.trunc() };
    if integer < 0.0 {
        (length + integer).max(0.0)
    } else {
        integer.min(length)
    }
}

fn native_array_dyn_flatten_into(target: &runtime::JsArray<NativeValue>, value: NativeValue, depth: f64) {
    if depth > 0.0 && native_value_is_array(&value) {
        let length = native_array_map_length(&value);
        for index in 0..length as usize {
            if let Some(item) = native_array_map_slot(&value, index as f64) {
                native_array_dyn_flatten_into(target, item, depth - 1.0);
            }
        }
    } else {
        runtime::array_push(target, value);
    }
}

// `%TypedArray%.prototype.fill` borrowed as a value (ssh2's utils.js:
// `Object.getPrototypeOf(Uint8Array.prototype).fill`, then `.call(buf, ...)`).
// It is reachable only through the typed array prototype objects below, not
// through erased array property lookup.
const NATIVE_TYPED_ARRAY_FILL: u8 = 13;
const NATIVE_TYPED_ARRAY_SUBARRAY: u8 = 17;
const NATIVE_ARRAY_REVERSE: u8 = 18;
const NATIVE_ARRAY_SORT: u8 = 19;

thread_local! {
    static NATIVE_TYPED_ARRAY_PROTOTYPES: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}

/// `Uint8Array.prototype`, whose prototype is `%TypedArray%.prototype`.
fn native_uint8_array_prototype() -> NativeValue {
    NATIVE_TYPED_ARRAY_PROTOTYPES.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let object = |entries: Vec<(runtime::JsString, NativeValue)>| {
                    runtime::Gc::new(NativeMap {
                        null_prototype: false,
                        symbol_properties: None,
                        entries,
                        hash_index: NativeHashIndex::default(),
                    })
                };
                let typed_array = object(vec![
                    (runtime::string("fill"), NativeValue::ArrayDynMethod(NATIVE_TYPED_ARRAY_FILL)),
                    (runtime::string("subarray"), NativeValue::ArrayDynMethod(NATIVE_TYPED_ARRAY_SUBARRAY)),
                ]);
                let uint8 = object(vec![(
                    runtime::string("BYTES_PER_ELEMENT"),
                    NativeValue::Number(1.0),
                )]);
                native_set_instance_prototype(&uint8, NativeValue::Object(typed_array));
                NativeValue::Object(uint8)
            })
            .clone()
    })
}

fn native_typed_array_fill(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let Some(bytes) = native_value_bytes(&receiver) else {
        runtime::throw_type_error("this is not a typed array.".into());
    };
    let length = runtime::bytes_len(&bytes);
    let value = native_compare_number(&args.first().cloned().unwrap_or(NativeValue::Undefined));
    let start = native_array_dyn_relative(args.get(1), length, 0.0);
    let end = native_array_dyn_relative(args.get(2), length, length);
    let mut index = start;
    while index < end {
        runtime::bytes_set(&bytes, index, value);
        index += 1.0;
    }
    receiver
}

fn native_array_dyn_call(receiver: NativeValue, args: Vec<NativeValue>, method: u8) -> NativeValue {
    if method == NATIVE_TYPED_ARRAY_SUBARRAY {
        // A borrowed method uses its call-time receiver and shares its backing store.
        if let Some(bytes) = native_value_bytes(&receiver)
            && let Some(value) = native_bytes_invoke(&bytes, "subarray", &args)
        {
            return value;
        }
        return native_typed_invoke(&receiver, "subarray", &args)
            .unwrap_or_else(|| runtime::throw_type_error("this is not a typed array.".into()));
    }
    if method == NATIVE_TYPED_ARRAY_FILL {
        return native_typed_array_fill(receiver, args);
    }
    if method == 14 || method == 15 {
        return native_array_shift_pop(&receiver, method == 14);
    }
    if method == NATIVE_ARRAY_REVERSE {
        let Some(array) = native_array_to_dynamic(&receiver) else {
            runtime::throw_type_error(
                "Array.prototype.reverse called on unsupported receiver".into(),
            )
        };
        runtime::array_reverse(&array);
        return receiver;
    }
    if method == NATIVE_ARRAY_SORT {
        let comparator = args.first().cloned().unwrap_or(NativeValue::Undefined);
        if !matches!(comparator, NativeValue::Undefined) && !native_value_is_function(&comparator) {
            runtime::throw_type_error(format!(
                "The comparison function must be either a function or undefined: {}",
                native_value_inspect(comparator)
            ));
        }
        let Some(array) = native_array_to_dynamic(&receiver) else {
            runtime::throw_type_error("Array.prototype.sort called on unsupported receiver".into())
        };
        if matches!(comparator, NativeValue::Undefined) {
            native_value_sort_default(NativeValue::Array(array));
        } else {
            native_value_sort_with(NativeValue::Array(array), comparator);
        }
        return receiver;
    }
    let name = native_array_dyn_method_name(method);
    let length = native_array_map_length(&receiver);
    if method == 16 {
        // Strict equality searched backwards from fromIndex, skipping holes.
        if length == 0.0 {
            return NativeValue::Number(-1.0);
        }
        let search = args.first().cloned().unwrap_or(NativeValue::Undefined);
        let from = match args.get(1) {
            None => length - 1.0,
            Some(value) => {
                let value = native_compare_number(value);
                if value.is_nan() { 0.0 } else { value.trunc() }
            }
        };
        let start = if from >= 0.0 { from.min(length - 1.0) } else { length + from };
        if start < 0.0 {
            return NativeValue::Number(-1.0);
        }
        for index in (0..=start as usize).rev() {
            if let Some(value) = native_array_map_slot(&receiver, index as f64)
                && native_value_eq(&value, &search)
            {
                return NativeValue::Number(index as f64);
            }
        }
        return NativeValue::Number(-1.0);
    }
    let invoke = |callback: &NativeValue, this_arg: &NativeValue, value: NativeValue, index: usize| {
        native_value_call_with_this(
            callback.clone(),
            this_arg.clone(),
            vec![value, NativeValue::Number(index as f64), receiver.clone()],
            name,
        )
    };
    match method {
        0 => {
            let (callback, this_arg) = native_array_dyn_callback(&args, name);
            let result = runtime::array_new::<NativeValue>(Vec::new());
            for index in 0..length as usize {
                if let Some(value) = native_array_map_slot(&receiver, index as f64) {
                    let selected = invoke(&callback, &this_arg, value.clone(), index);
                    if native_value_test(&selected, "truthy") {
                        runtime::array_push(&result, value);
                    }
                }
            }
            NativeValue::Array(result)
        }
        1 | 2 => {
            let (callback, this_arg) = native_array_dyn_callback(&args, name);
            for index in 0..length as usize {
                let value = native_array_map_slot(&receiver, index as f64).unwrap_or(NativeValue::Undefined);
                if native_value_test(&invoke(&callback, &this_arg, value.clone(), index), "truthy") {
                    return if method == 1 { value } else { NativeValue::Number(index as f64) };
                }
            }
            if method == 1 { NativeValue::Undefined } else { NativeValue::Number(-1.0) }
        }
        3 | 4 => {
            let (callback, this_arg) = native_array_dyn_callback(&args, name);
            for index in (0..length as usize).rev() {
                let value = native_array_map_slot(&receiver, index as f64).unwrap_or(NativeValue::Undefined);
                if native_value_test(&invoke(&callback, &this_arg, value.clone(), index), "truthy") {
                    return if method == 3 { value } else { NativeValue::Number(index as f64) };
                }
            }
            if method == 3 { NativeValue::Undefined } else { NativeValue::Number(-1.0) }
        }
        5 => {
            let (callback, this_arg) = native_array_dyn_callback(&args, name);
            for index in 0..length as usize {
                if let Some(value) = native_array_map_slot(&receiver, index as f64) {
                    invoke(&callback, &this_arg, value, index);
                }
            }
            NativeValue::Undefined
        }
        6 => {
            let (callback, this_arg) = native_array_dyn_callback(&args, name);
            let result = runtime::array_new::<NativeValue>(Vec::new());
            for index in 0..length as usize {
                if let Some(value) = native_array_map_slot(&receiver, index as f64) {
                    let mapped = invoke(&callback, &this_arg, value, index);
                    native_array_dyn_flatten_into(&result, mapped, 1.0);
                }
            }
            NativeValue::Array(result)
        }
        7 => {
            let depth = match args.first() {
                None | Some(NativeValue::Undefined) => 1.0,
                Some(value) => {
                    let depth = native_compare_number(value);
                    if depth.is_nan() { 0.0 } else { depth.trunc() }
                }
            };
            let result = runtime::array_new::<NativeValue>(Vec::new());
            for index in 0..length as usize {
                if let Some(value) = native_array_map_slot(&receiver, index as f64) {
                    native_array_dyn_flatten_into(&result, value, depth);
                }
            }
            NativeValue::Array(result)
        }
        8 => {
            let needle = args.first().cloned().unwrap_or(NativeValue::Undefined);
            let start = native_array_dyn_relative(args.get(1), length, 0.0);
            for index in start as usize..length as usize {
                let value = native_array_map_slot(&receiver, index as f64).unwrap_or(NativeValue::Undefined);
                if native_value_same_key(&value, &needle) {
                    return NativeValue::Boolean(true);
                }
            }
            NativeValue::Boolean(false)
        }
        9 => {
            let start = native_array_dyn_relative(args.first(), length, 0.0);
            let end = native_array_dyn_relative(args.get(1), length, length);
            let result = runtime::array_new::<NativeValue>(Vec::new());
            runtime::array_set_length(&result, (end - start).max(0.0));
            let mut target = 0.0;
            let mut index = start;
            while index < end {
                match native_array_map_slot(&receiver, index) {
                    Some(NativeValue::Undefined) => runtime::array_set_undefined(&result, target),
                    Some(value) => runtime::array_set(&result, target, value),
                    None => {}
                }
                index += 1.0;
                target += 1.0;
            }
            NativeValue::Array(result)
        }
        10 => {
            let callback = args.first().cloned().unwrap_or(NativeValue::Undefined);
            if !native_value_is_function(&callback) {
                runtime::throw_type_error(format!("{name} callback is not a function"));
            }
            let mut index = 0;
            let mut accumulator = if args.len() >= 2 {
                args[1].clone()
            } else {
                loop {
                    if index >= length as usize {
                        runtime::throw_type_error("Reduce of empty array with no initial value".into());
                    }
                    if let Some(value) = native_array_map_slot(&receiver, index as f64) {
                        index += 1;
                        break value;
                    }
                    index += 1;
                }
            };
            while index < length as usize {
                if let Some(value) = native_array_map_slot(&receiver, index as f64) {
                    accumulator = native_value_call_with_this(
                        callback.clone(),
                        NativeValue::Undefined,
                        vec![accumulator, value, NativeValue::Number(index as f64), receiver.clone()],
                        name,
                    );
                }
                index += 1;
            }
            accumulator
        }
        11 => {
            let result = runtime::array_new::<NativeValue>(Vec::new());
            for source in std::iter::once(receiver.clone()).chain(args) {
                if native_value_is_array(&source) {
                    let count = native_array_map_length(&source);
                    let offset = runtime::array_len(&result);
                    runtime::array_set_length(&result, offset + count);
                    for index in 0..count as usize {
                        match native_array_map_slot(&source, index as f64) {
                            Some(NativeValue::Undefined) => runtime::array_set_undefined(&result, offset + index as f64),
                            Some(value) => runtime::array_set(&result, offset + index as f64, value),
                            None => {}
                        }
                    }
                } else {
                    runtime::array_push(&result, source);
                }
            }
            NativeValue::Array(result)
        }
        _ => {
            let relative = match args.first() {
                None | Some(NativeValue::Undefined) => 0.0,
                Some(value) => {
                    let number = native_compare_number(value);
                    if number.is_nan() { 0.0 } else { number.trunc() }
                }
            };
            let index = if relative < 0.0 { length + relative } else { relative };
            if index < 0.0 || index >= length {
                return NativeValue::Undefined;
            }
            native_array_map_slot(&receiver, index).unwrap_or(NativeValue::Undefined)
        }
    }
}

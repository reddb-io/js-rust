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

/// The length a borrowed `Array.prototype` method reads from a receiver that
/// is not an array: a string, `arguments` or any object with a `length`.
fn native_array_like_length(value: &NativeValue) -> f64 {
    let length = match value {
        NativeValue::Undefined | NativeValue::Null => runtime::throw_type_error(
            "Array.prototype method called on null or undefined".into(),
        ),
        value => native_value_get(value.clone(), runtime::string("length")),
    };
    if matches!(length, NativeValue::Undefined) {
        return 0.0;
    }
    let length = native_compare_number(&length);
    if length.is_nan() { 0.0 } else { length.trunc().clamp(0.0, 9_007_199_254_740_991.0) }
}

/// The element at `index` of such a receiver, or `None` for a hole.
fn native_array_like_slot(value: &NativeValue, index: f64) -> Option<NativeValue> {
    let key = runtime::JsString::from((index as usize).to_string());
    let holes = native_value_test(value, "objectInstance") && native_value_bytes(value).is_none();
    if holes && !native_value_has_key(value.clone(), key.clone()) {
        return None;
    }
    Some(native_value_get(value.clone(), key))
}

/// `push`, `unshift`, `pop`, `shift` and `reverse` on an object that only
/// looks like an array: an instance of a constructor function that inherits
/// from `Array.prototype`, or a receiver passed to `call`.
fn native_array_like_mutate(receiver: &NativeValue, method: &str, args: Vec<NativeValue>) -> NativeValue {
    if !native_value_test(receiver, "objectInstance") || native_value_bytes(receiver).is_some() {
        runtime::throw_error_code(
            format!("js-rust JSR1031: Array.prototype.{method} on this kind of receiver is not ported"),
            "JSR1031",
        );
    }
    let key = |index: f64| runtime::JsString::from((index as usize).to_string());
    let read = |index: f64| native_array_like_slot(receiver, index);
    let write = |index: f64, value: Option<NativeValue>| match value {
        Some(value) => native_value_set(receiver.clone(), key(index), value),
        None => {
            native_delete_computed(receiver.clone(), NativeValue::String(key(index)), true);
        }
    };
    let resize = |length: f64| {
        native_value_set(receiver.clone(), runtime::string("length"), NativeValue::Number(length));
        NativeValue::Number(length)
    };
    let length = native_array_like_length(receiver);
    let added = args.len() as f64;
    match method {
        "push" => {
            for (index, value) in args.into_iter().enumerate() {
                write(length + index as f64, Some(value));
            }
            resize(length + added)
        }
        "unshift" => {
            if added > 0.0 {
                for index in (0..length as usize).rev() {
                    write(index as f64 + added, read(index as f64));
                }
                for (index, value) in args.into_iter().enumerate() {
                    write(index as f64, Some(value));
                }
            }
            resize(length + added)
        }
        "pop" | "shift" => {
            if length == 0.0 {
                resize(0.0);
                return NativeValue::Undefined;
            }
            let removed = read(if method == "pop" { length - 1.0 } else { 0.0 });
            if method == "shift" {
                for index in 1..length as usize {
                    write(index as f64 - 1.0, read(index as f64));
                }
            }
            write(length - 1.0, None);
            resize(length - 1.0);
            removed.unwrap_or(NativeValue::Undefined)
        }
        _ => {
            for lower in 0..length as usize / 2 {
                let (lower, upper) = (lower as f64, length - 1.0 - lower as f64);
                let (first, last) = (read(lower), read(upper));
                write(lower, last);
                write(upper, first);
            }
            receiver.clone()
        }
    }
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
        method if method >= NATIVE_TYPED_ARRAY_FIRST => "%TypedArray%.prototype method",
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
const NATIVE_TYPED_ARRAY_FIRST: u8 = 20;

/// The other `%TypedArray%.prototype` methods, borrowed as values
/// (`Uint8Array.prototype.includes.call(view, byte)`).
const NATIVE_TYPED_ARRAY_METHODS: [&str; 8] = [
    "set", "slice", "indexOf", "lastIndexOf", "includes", "at", "join", "copyWithin",
];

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
                let mut methods = vec![
                    (runtime::string("fill"), NativeValue::ArrayDynMethod(NATIVE_TYPED_ARRAY_FILL)),
                    (runtime::string("subarray"), NativeValue::ArrayDynMethod(NATIVE_TYPED_ARRAY_SUBARRAY)),
                ];
                methods.extend(NATIVE_TYPED_ARRAY_METHODS.iter().zip(NATIVE_TYPED_ARRAY_FIRST..).map(
                    |(name, method)| (runtime::string(name), NativeValue::ArrayDynMethod(method)),
                ));
                let typed_array = object(methods);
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
    // A `class X extends Uint8Array` instance is a typed array receiver; the
    // borrowed method runs even where the class overrides the name.
    if matches!(receiver, NativeValue::Instance(_)) {
        let name = match method {
            NATIVE_TYPED_ARRAY_FILL => Some("fill"),
            NATIVE_TYPED_ARRAY_SUBARRAY => Some("subarray"),
            method => method
                .checked_sub(NATIVE_TYPED_ARRAY_FIRST)
                .and_then(|index| NATIVE_TYPED_ARRAY_METHODS.get(usize::from(index)).copied()),
        };
        if let Some(value) = name.and_then(|name| native_byte_subclass_invoke(&receiver, name, &args)) {
            return value;
        }
    }
    if method >= NATIVE_TYPED_ARRAY_FIRST {
        let name = NATIVE_TYPED_ARRAY_METHODS[usize::from(method - NATIVE_TYPED_ARRAY_FIRST)];
        if let Some(bytes) = native_value_bytes(&receiver)
            && let Some(value) = native_bytes_invoke(&bytes, name, &args)
        {
            return value;
        }
        return native_typed_invoke(&receiver, name, &args)
            .unwrap_or_else(|| runtime::throw_type_error("this is not a typed array.".into()));
    }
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
            return native_array_like_mutate(&receiver, "reverse", args);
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

/// Methods of `Array.prototype` held as host functions.
fn native_array_host_method(name: &str) -> Option<NativeValue> {
    const METHODS: &[&str] = &["copyWithin", "entries", "fill", "keys", "reduceRight", "toReversed", "toSorted", "toSpliced", "with"];
    if name == "values" {
        return Some(NativeValue::ArrayIteratorFactory);
    }
    METHODS.iter().find(|method| **method == name).map(|name| NativeValue::Host("Array.prototype", name))
}

/// The elements of a receiver; a hole reads `undefined`.
fn native_array_host_elements(receiver: &NativeValue) -> Vec<NativeValue> {
    (0..native_array_map_length(receiver) as usize)
        .map(|index| native_array_map_slot(receiver, index as f64).unwrap_or(NativeValue::Undefined))
        .collect()
}

fn native_array_host_call(name: &'static str, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let length = native_array_map_length(&receiver);
    let dynamic = || native_array_to_dynamic(&receiver).unwrap_or_else(|| {
        runtime::throw_error_code(
            format!("js-rust: Array.prototype.{name} on this kind of receiver is not ported"),
            "JSR1031",
        )
    });
    let relative = |index: usize, default: f64| native_array_dyn_relative(args.get(index), length, default);
    match name {
        "entries" | "keys" => {
            let kind = if name == "keys" { runtime::ArrayIteratorKind::Keys } else { runtime::ArrayIteratorKind::Entries };
            NativeValue::ArrayIterator(runtime::array_iterator_new(&dynamic(), kind))
        }
        "fill" => {
            let array = dynamic();
            let value = args.first().cloned().unwrap_or(NativeValue::Undefined);
            for index in relative(1, 0.0) as usize..relative(2, length) as usize {
                match &value {
                    NativeValue::Undefined => runtime::array_set_undefined(&array, index as f64),
                    value => runtime::array_set(&array, index as f64, value.clone()),
                }
            }
            receiver
        }
        "copyWithin" => {
            runtime::array_copy_within(&dynamic(), relative(0, 0.0), relative(1, 0.0), relative(2, length));
            receiver
        }
        "reduceRight" => {
            let callback = args.first().cloned().unwrap_or(NativeValue::Undefined);
            if !native_value_is_function(&callback) {
                runtime::throw_type_error(format!("{} is not a function", native_value_inspect(callback)));
            }
            let mut accumulator = args.get(1).cloned();
            for index in (0..length as usize).rev() {
                let Some(value) = native_array_map_slot(&receiver, index as f64) else { continue };
                accumulator = Some(match accumulator {
                    None => value,
                    Some(accumulator) => native_value_call_with_this(
                        callback.clone(),
                        NativeValue::Undefined,
                        vec![accumulator, value, NativeValue::Number(index as f64), receiver.clone()],
                        "Array.prototype.reduceRight",
                    ),
                });
            }
            accumulator.unwrap_or_else(|| runtime::throw_type_error("Reduce of empty array with no initial value".into()))
        }
        "toReversed" => {
            let mut elements = native_array_host_elements(&receiver);
            elements.reverse();
            NativeValue::Array(runtime::array_new(elements))
        }
        "toSorted" => {
            // The comparator is checked before the elements are read.
            if let Some(comparator) = args.first().filter(|value| !matches!(value, NativeValue::Undefined))
                && !native_value_is_function(comparator)
            {
                runtime::throw_type_error(format!(
                    "The comparison function must be either a function or undefined: {}",
                    native_value_inspect(comparator.clone())
                ));
            }
            let sorted = NativeValue::Array(runtime::array_new(native_array_host_elements(&receiver)));
            native_array_dyn_call(sorted, args, NATIVE_ARRAY_SORT)
        }
        "toSpliced" => {
            let mut elements = native_array_host_elements(&receiver);
            let start = relative(0, 0.0);
            let skip = match args.len() {
                0 => 0.0,
                1 => length - start,
                _ => {
                    let skip = native_compare_number(&args[1]);
                    if skip.is_nan() { 0.0 } else { skip.trunc().clamp(0.0, length - start) }
                }
            };
            elements.splice(start as usize..(start + skip) as usize, args.into_iter().skip(2));
            NativeValue::Array(runtime::array_new(elements))
        }
        _ => {
            let index = args.first().map_or(0.0, native_compare_number);
            let index = if index.is_nan() { 0.0 } else { index.trunc() };
            let actual = if index < 0.0 { length + index } else { index };
            if actual < 0.0 || actual >= length {
                runtime::throw_range_error(format!("Invalid index : {}", js_string_number(index)));
            }
            let mut elements = native_array_host_elements(&receiver);
            elements[actual as usize] = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
            NativeValue::Array(runtime::array_new(elements))
        }
    }
}

// `process.hrtime([time])`: a monotonic `[seconds, nanoseconds]` pair from an
// arbitrary origin (here, native process creation), or the difference from
// an earlier pair. Argument validation follows Node's ERR_INVALID_ARG_TYPE and
// ERR_OUT_OF_RANGE messages; non-number elements are refused.
fn native_process_hrtime(time: NativeValue) -> NativeValue {
    let now = runtime::process_hrtime_pair();
    let (seconds, nanos) = match time {
        NativeValue::Undefined => now,
        previous if native_value_is_array(&previous) => {
            let length = native_value_get(previous.clone(), runtime::string("length"));
            if !matches!(length, NativeValue::Number(count) if count == 2.0) {
                runtime::throw_range_error_code(
                    format!(
                        "The value of \"time\" is out of range. It must be 2. Received {}",
                        native_value_string(length)
                    ),
                    "ERR_OUT_OF_RANGE",
                );
            }
            let (NativeValue::Number(previous_seconds), NativeValue::Number(previous_nanos)) = (
                native_value_get(previous.clone(), runtime::string("0")),
                native_value_get(previous, runtime::string("1")),
            ) else {
                runtime::throw_error_code(
                    "js-rust: process.hrtime with non-number time elements is not ported".into(),
                    "JSR1031",
                );
            };
            let mut seconds = now.0 - previous_seconds;
            let mut nanos = now.1 - previous_nanos;
            if nanos < 0.0 {
                seconds -= 1.0;
                nanos += 1e9;
            }
            (seconds, nanos)
        }
        other => {
            let received = match &other {
                NativeValue::Undefined
                | NativeValue::Null
                | NativeValue::Number(_)
                | NativeValue::Boolean(_)
                | NativeValue::String(_) => native_util_inherits_received(&other),
                value => {
                    // Node names an object by its constructor.
                    let constructor = native_value_get(value.clone(), runtime::string("constructor"));
                    match native_value_get(constructor, runtime::string("name")) {
                        NativeValue::String(name) if !name.to_utf8_lossy().is_empty() => {
                            format!("an instance of {}", name.to_utf8_lossy())
                        }
                        _ => native_util_inherits_received(value),
                    }
                }
            };
            runtime::throw_type_error_code(
                format!("The \"time\" argument must be an instance of Array. Received {received}"),
                "ERR_INVALID_ARG_TYPE",
            );
        }
    };
    NativeValue::Array(runtime::array_new(vec![
        NativeValue::Number(seconds),
        NativeValue::Number(nanos),
    ]))
}

// `RegExp.prototype.test` reached as a function value on an erased RegExp
// (`check[0].test(software)` in ssh2's getCompatFlags).
fn native_regex_test_call(receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let NativeValue::Regex(regex) = receiver else {
        runtime::throw_type_error(format!(
            "Method RegExp.prototype.test called on incompatible receiver {}",
            native_value_inspect(receiver)
        ));
    };
    let text = native_value_string(args.first().cloned().unwrap_or(NativeValue::Undefined));
    NativeValue::Boolean(runtime::regex_test(&regex, &text))
}

// Hash.prototype.update/digest/copy on an erased native hash handle.
#[allow(dead_code)]
fn native_crypto_hash_call(
    hash: &runtime::JsCryptoHash,
    recv: &NativeValue,
    method: &str,
    args: &[NativeValue],
    rebox: &dyn Fn(runtime::JsCryptoHash) -> NativeValue,
) -> NativeValue {
    match method {
        "update" => {
            let data = args.first().cloned().unwrap_or(NativeValue::Undefined);
            if let NativeValue::String(text) = &data {
                // An encoding Node does not know reads the text as UTF-8.
                match args.get(1) {
                    Some(NativeValue::String(encoding)) if runtime::buffer_is_encoding(encoding) => {
                        let bytes = runtime::buffer_from_string(text, encoding);
                        let _ = runtime::crypto_hash_update_bytes(hash, &bytes);
                    }
                    _ => {
                        let _ = runtime::crypto_hash_update_string(hash, text);
                    }
                }
            } else if let Some(bytes) = native_value_bytes(&data) {
                let _ = runtime::crypto_hash_update_bytes(hash, &bytes);
            } else {
                runtime::throw_type_error_code(
                    format!(
                        "The \"data\" argument must be of type string or an instance of Buffer, TypedArray, or DataView. Received {}",
                        native_util_inherits_received(&data)
                    ),
                    "ERR_INVALID_ARG_TYPE",
                );
            }
            recv.clone()
        }
        "digest" => match args.first() {
            None | Some(NativeValue::Undefined | NativeValue::Null) => {
                native_bytes_value(runtime::crypto_hash_digest_buffer(hash))
            }
            Some(NativeValue::String(encoding)) if encoding == "buffer" => {
                native_bytes_value(runtime::crypto_hash_digest_buffer(hash))
            }
            Some(NativeValue::String(encoding)) => {
                NativeValue::String(runtime::crypto_hash_digest_string_handle(hash, encoding))
            }
            Some(_) => runtime::throw_error_code(
                "js-rust: Hash.digest with a non-string encoding is not ported".into(),
                "JSR1031",
            ),
        },
        _ => rebox(runtime::crypto_hash_copy(hash)),
    }
}

// `String.prototype.replace` reached on an erased string (esprima's
// `messageFormat.replace(/%(\d)/g, function (whole, idx) { ... })`): a string
// or RegExp pattern with a string or callback replacement.
fn native_string_replace_call(receiver: NativeValue, args: Vec<NativeValue>, all: bool) -> NativeValue {
    let method = if all { "replaceAll" } else { "replace" };
    if matches!(receiver, NativeValue::Undefined | NativeValue::Null) {
        runtime::throw_type_error(format!("String.prototype.{method} called on null or undefined"));
    }
    let pattern = args.first().cloned().unwrap_or(NativeValue::Undefined);
    let replacement = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    if matches!(&pattern, NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::Callable(_)) {
        let replace = native_value_symbol_get(pattern.clone(), runtime::symbol_well_known(runtime::WellKnownSymbol::Replace));
        if !matches!(replace, NativeValue::Undefined | NativeValue::Null) {
            if !native_value_is_function(&replace) {
                runtime::throw_type_error("@@replace is not callable".into());
            }
            return native_value_call_with_this(replace, pattern, vec![receiver, replacement], "Symbol.replace");
        }
    }
    let subject = native_value_string(receiver);
    let callback = native_value_is_function(&replacement);
    match pattern {
        NativeValue::Regex(regex) if callback => NativeValue::String(runtime::regex_replace_captures(&subject, &regex, all, |matched| {
            let mut call_args = vec![NativeValue::String(matched.matched)];
            call_args.extend(matched.captures.into_iter().map(|capture| capture.map(NativeValue::String).unwrap_or(NativeValue::Undefined)));
            call_args.push(NativeValue::Number(matched.offset as f64));
            call_args.push(NativeValue::String(matched.input));
            if let Some(groups) = matched.groups {
                call_args.push(NativeValue::Object(runtime::Gc::new(NativeMap {
                    null_prototype: true,
                    symbol_properties: None,
                    entries: groups.into_iter()
                        .map(|(key, value)| (key, value.map(NativeValue::String).unwrap_or(NativeValue::Undefined)))
                        .collect(),
                    hash_index: NativeHashIndex::default(),
                })));
            }
            native_value_string(native_value_call(replacement.clone(), call_args, "replace callback"))
        })),
        NativeValue::Regex(regex) => {
            let replacement = native_value_string(replacement);
            NativeValue::String(if all || runtime::regex_flags(&regex).to_utf8_lossy().contains('g') {
                runtime::regex_replace_all(&subject, &regex, &replacement)
            } else {
                runtime::regex_replace(&subject, &regex, &replacement)
            })
        }
        pattern => {
            let search = native_value_string(pattern);
            if !callback {
                let replacement = native_value_string(replacement);
                return NativeValue::String(if all {
                    runtime::string_replace_all(&subject, &search, &replacement)
                } else {
                    runtime::string_replace(&subject, &search, &replacement)
                });
            }
            let units: Vec<u16> = subject.encode_utf16().collect();
            let length = search.encode_utf16().count();
            let mut output: Vec<u16> = Vec::new();
            let mut copied = 0;
            let mut from = 0;
            while from <= units.len() {
                let found = runtime::string_index_of(&subject, &search, from as f64);
                if found < 0.0 {
                    break;
                }
                let offset = found as usize;
                let result = native_value_string(native_value_call(
                    replacement.clone(),
                    vec![NativeValue::String(search.clone()), NativeValue::Number(found), NativeValue::String(subject.clone())],
                    "replace callback",
                ));
                output.extend_from_slice(&units[copied..offset]);
                output.extend(result.encode_utf16());
                copied = offset + length;
                from = offset + length.max(1);
                if !all {
                    break;
                }
            }
            output.extend_from_slice(&units[copied..]);
            NativeValue::String(runtime::string_from_utf16(&output))
        }
    }
}

/// Methods of `String.prototype` that a value of any type can still name.
const NATIVE_STRING_HOST_METHODS: &[&str] = &["at", "concat", "matchAll", "replaceAll", "search", "toLocaleLowerCase", "toLocaleUpperCase"];
fn native_string_host_method(name: &str) -> Option<NativeValue> {
    // The older names are the same functions.
    let same = match name {
        "trimLeft" => "trimStart",
        "trimRight" => "trimEnd",
        _ => "",
    };
    if let Some(method) = NATIVE_STRING_METHOD_NAMES.iter().position(|method| !same.is_empty() && *method == same) {
        return Some(NativeValue::StringMethod(method as u8));
    }
    NATIVE_STRING_HOST_METHODS.iter().find(|method| **method == name).map(|name| NativeValue::Host("String.prototype", name))
}
fn native_string_host_call(name: &str, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    if name == "replaceAll" {
        return native_string_replace_call(receiver, args, true);
    }
    if matches!(receiver, NativeValue::Undefined | NativeValue::Null) {
        runtime::throw_type_error(format!("String.prototype.{name} called on null or undefined"));
    }
    let argument = args.first().cloned().unwrap_or(NativeValue::Undefined);
    if let ("search" | "matchAll", NativeValue::Object(_) | NativeValue::Record(..)) = (name, &argument) {
        let symbol = if name == "search" { runtime::WellKnownSymbol::Search } else { runtime::WellKnownSymbol::MatchAll };
        let method = native_value_symbol_get(argument.clone(), runtime::symbol_well_known(symbol));
        if !matches!(method, NativeValue::Undefined | NativeValue::Null) {
            return native_value_call_with_this(method, argument, vec![receiver], name);
        }
    }
    let subject = native_value_string(receiver);
    match name {
        "at" => {
            let index = native_compare_number(&argument);
            let index = if index.is_nan() { 0.0 } else { index.trunc() };
            let index = if index < 0.0 { index + runtime::string_len(&subject) } else { index };
            if index < 0.0 || index >= runtime::string_len(&subject) {
                return NativeValue::Undefined;
            }
            NativeValue::String(runtime::string_char_at(&subject, index))
        }
        "concat" => NativeValue::String(args.into_iter().fold(subject, |text, value| {
            runtime::string_concat(&text, &native_value_string(value))
        })),
        "search" => {
            let NativeValue::Regex(regex) = native_regex_construct(vec![argument], false) else { unreachable!() };
            NativeValue::Number(runtime::regex_search(&subject, &regex))
        }
        "matchAll" => {
            let regex = match argument {
                NativeValue::Regex(regex) if !runtime::regex_flags(&regex).to_utf8_lossy().contains('g') => {
                    runtime::throw_type_error("String.prototype.matchAll called with a non-global RegExp argument".into())
                }
                NativeValue::Undefined => runtime::regex_new("", "g"),
                NativeValue::Regex(regex) => regex,
                other => runtime::regex_new(&native_value_string(other), "g"),
            };
            let rows = runtime::regex_match_all(&subject, &regex, |value| {
                value.map(NativeValue::String).unwrap_or(NativeValue::Undefined)
            });
            let rows = runtime::array_values(&rows).into_iter().map(NativeValue::Array).collect();
            NativeValue::ArrayIterator(runtime::array_iterator_new(&runtime::array_new(rows), runtime::ArrayIteratorKind::Values))
        }
        _ if !matches!(argument, NativeValue::Undefined) => native_host_unported("String.prototype", "locale arguments"),
        "toLocaleLowerCase" => NativeValue::String(runtime::string_to_lower_case(&subject)),
        _ => NativeValue::String(runtime::string_to_upper_case(&subject)),
    }
}

// `Array.apply(thisArg, list)` is `Array(...list)` (redeyed's
// `Array.apply(0, Array(n)).join(' ')`): one numeric argument is a length
// with holes (RangeError when invalid); otherwise the values themselves.
#[allow(dead_code)]
fn native_array_apply_construct(list: NativeValue) -> NativeValue {
    let values = match &list {
        NativeValue::Undefined | NativeValue::Null => Vec::new(),
        // Holes in the argument list (`Array(n)`) are read as undefined.
        NativeValue::Array(array) => (0..runtime::array_len(array) as usize)
            .map(|index| {
                if runtime::array_state(array, index as f64) == 1.0 {
                    runtime::array_get(array, index as f64)
                } else {
                    NativeValue::Undefined
                }
            })
            .collect(),
        _ => native_value_apply_arguments(&list),
    };
    if let [NativeValue::Number(length)] = values.as_slice() {
        let array = runtime::array_new(Vec::<NativeValue>::new());
        runtime::array_set_length(&array, *length);
        return NativeValue::Array(array);
    }
    NativeValue::Array(runtime::array_new(values))
}

// Promise.prototype.then/catch on an erased Promise: a new promise settled by
// the handler's result (a returned promise is followed); a handler that throws
// rejects it; a missing handler passes the outcome through.
#[allow(dead_code)]
fn native_promise_then_call(
    source: runtime::JsPromise<NativeValue>,
    fulfilled: Option<NativeValue>,
    rejected: Option<NativeValue>,
) -> NativeValue {
    NativeValue::Promise(native_promise_then(
        source,
        vec![
            fulfilled.unwrap_or(NativeValue::Undefined),
            rejected.unwrap_or(NativeValue::Undefined),
        ],
    ))
}

// `then`/`catch` (method ids 26/27) called on their Promise receiver.
#[allow(dead_code)]
fn native_promise_method_call(method: u8, receiver: NativeValue, args: Vec<NativeValue>) -> NativeValue {
    let NativeValue::Promise(promise) = receiver else {
        runtime::throw_type_error(format!(
            "Method Promise.prototype.{} called on incompatible receiver {}",
            if method == 26 { "then" } else { "catch" },
            native_value_inspect(receiver)
        ));
    };
    if method == 26 {
        native_promise_then_call(promise, args.first().cloned(), args.get(1).cloned())
    } else {
        native_promise_then_call(promise, None, args.first().cloned())
    }
}

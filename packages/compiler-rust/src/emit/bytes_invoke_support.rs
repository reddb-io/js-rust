// Methods called on a Uint8Array/Buffer reached through an erased value
// (an unchecked JavaScript parameter, a dynamic field). Typed receivers lower
// these calls statically; this table gives the erased path the same runtime
// operations. Unlisted methods keep the existing erased-member TypeError.
fn native_bytes_invoke(
    bytes: &runtime::JsBytes<u8>,
    method: &str,
    args: &[NativeValue],
) -> Option<NativeValue> {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let number = |index: usize, default: f64| match arg(index) {
        NativeValue::Undefined => default,
        value => native_compare_number(&value),
    };
    let buffer = runtime::bytes_is_buffer(bytes);
    let length = runtime::bytes_len(bytes) as f64;
    let value = match method {
        // Buffer.prototype.fill(value, offset, end, encoding): a string is
        // encoded (the encoding may take the offset position) and a byte view
        // repeated; numbers keep the typed-array path below.
        "fill" if buffer
            && (matches!(arg(0), NativeValue::String(_)) || native_value_bytes(&arg(0)).is_some()) =>
        {
            let (start, end, encoding) = match arg(1) {
                NativeValue::String(encoding) => (0.0, length, encoding),
                _ => {
                    let encoding = match arg(3) {
                        NativeValue::String(encoding) => encoding,
                        _ => runtime::string("utf8"),
                    };
                    (native_fill_index(number(1, 0.0), length), native_fill_index(number(2, length), length), encoding)
                }
            };
            let pattern = match arg(0) {
                NativeValue::String(text) => runtime::bytes_with_read_slice(&runtime::buffer_from_string(&text, &encoding), |slice| slice.unwrap_or(&[]).to_vec()),
                other => runtime::bytes_with_read_slice(&native_value_bytes(&other).expect("checked byte fill"), |slice| slice.unwrap_or(&[]).to_vec()),
            };
            if pattern.is_empty() {
                if matches!(arg(0), NativeValue::String(_)) {
                    let mut index = start;
                    while index < end {
                        runtime::bytes_set(bytes, index, 0.0);
                        index += 1.0;
                    }
                    return Some(native_bytes_value(bytes.clone()));
                }
                runtime::throw_type_error_code("The argument 'value' is invalid. Received Buffer(0) []".into(), "ERR_INVALID_ARG_VALUE");
            }
            let mut index = start;
            let mut cursor = 0usize;
            while index < end {
                runtime::bytes_set(bytes, index, f64::from(pattern[cursor % pattern.len()]));
                cursor += 1;
                index += 1.0;
            }
            native_bytes_value(bytes.clone())
        }
        "toString" if buffer => {
            let encoding = match arg(0) {
                NativeValue::Undefined => runtime::string("utf8"),
                value => native_value_string(value),
            };
            if args.len() <= 1 {
                NativeValue::String(runtime::bytes_to_string_checked(bytes, &encoding))
            } else {
                NativeValue::String(runtime::bytes_to_string_checked_range(
                    bytes,
                    &encoding,
                    number(1, 0.0),
                    number(2, f64::MAX),
                ))
            }
        }
        "toString" => NativeValue::String(runtime::bytes_join(bytes, &runtime::string(","))),
        "slice" => native_bytes_value(runtime::bytes_slice_method(
            bytes,
            number(0, 0.0),
            number(1, f64::INFINITY),
        )),
        "subarray" => native_bytes_value(runtime::bytes_slice(
            bytes,
            number(0, 0.0),
            number(1, f64::INFINITY),
            true,
        )),
        "copyWithin" => {
            runtime::bytes_copy_within(
                bytes,
                number(0, 0.0),
                number(1, 0.0),
                !matches!(arg(2), NativeValue::Undefined),
                number(2, 0.0),
            );
            native_bytes_value(bytes.clone())
        }
        "copy" if buffer => {
            let Some(target) = native_value_bytes(&arg(0)) else {
                runtime::throw_type_error_code(
                    "The \"target\" argument must be an instance of Buffer or Uint8Array.".into(),
                    "ERR_INVALID_ARG_TYPE",
                )
            };
            NativeValue::Number(runtime::bytes_copy_into(
                bytes,
                &target,
                args.len().saturating_sub(1),
                number(1, 0.0),
                number(2, 0.0),
                number(3, 0.0),
            ))
        }
        // Buffer.prototype.indexOf and its relatives look for text, for
        // bytes or for one byte value.
        "indexOf" | "lastIndexOf" | "includes" if buffer => {
            let forward = method != "lastIndexOf";
            let (offset, encoding) = match (arg(1), arg(2)) {
                (NativeValue::String(encoding), _) => (f64::NAN, encoding),
                (offset, encoding) => (
                    match offset {
                        NativeValue::Undefined => f64::NAN,
                        value => native_compare_number(&value),
                    },
                    match encoding {
                        NativeValue::Undefined => runtime::string("utf8"),
                        value => native_value_string(value),
                    },
                ),
            };
            let needle = match arg(0) {
                NativeValue::Number(value) => Err(value),
                NativeValue::String(text) => Ok(runtime::buffer_from_string(&text, &encoding)),
                value => Ok(native_value_bytes(&value).unwrap_or_else(|| {
                    runtime::throw_type_error_code(
                        "The \"value\" argument must be one of type number or string or an instance of Buffer or Uint8Array.".into(),
                        "ERR_INVALID_ARG_TYPE",
                    )
                })),
            };
            let found = match needle {
                Err(value) => runtime::bytes_index_of_num(bytes, value, offset, forward),
                Ok(needle) => {
                    let wide = ["ucs2", "ucs-2", "utf16le", "utf-16le"]
                        .iter()
                        .any(|name| encoding.to_utf8_lossy().eq_ignore_ascii_case(name));
                    runtime::bytes_index_of(bytes, &needle, offset, if wide { 2.0 } else { 1.0 }, forward)
                }
            };
            if method == "includes" { NativeValue::Boolean(found >= 0.0) } else { NativeValue::Number(found) }
        }
        "equals" if buffer => {
            let Some(other) = native_value_bytes(&arg(0)) else {
                runtime::throw_type_error_code(
                    "The \"otherBuffer\" argument must be an instance of Buffer or Uint8Array.".into(),
                    "ERR_INVALID_ARG_TYPE",
                )
            };
            NativeValue::Boolean(runtime::bytes_equals(bytes, &other))
        }
        // Numeric accessors, with the offset defaulting to 0. Writes take
        // `value = +value` (undefined writes NaN's bits, or 0 for integers).
        name if buffer && native_buffer_numeric_method(name).is_some() => {
            let (write, kind) = native_buffer_numeric_method(name).expect("checked numeric method");
            let variable = matches!(kind, "ube" | "ule" | "ibe" | "ile");
            NativeValue::Number(match (write, variable) {
                (true, true) => runtime::bytes_write_num_var(
                    bytes,
                    kind,
                    number(0, f64::NAN),
                    number(1, f64::NAN),
                    number(2, f64::NAN),
                ),
                (true, false) => {
                    runtime::bytes_write_num(bytes, kind, number(0, f64::NAN), number(1, 0.0))
                }
                (false, true) => runtime::bytes_read_num_var(
                    bytes,
                    kind,
                    number(0, f64::NAN),
                    number(1, f64::NAN),
                ),
                (false, false) => runtime::bytes_read_num(bytes, kind, number(0, 0.0)),
            })
        }
        // Buffer.prototype's per-encoding internals: `xSlice(start, end)` and
        // `xWrite(string, offset, length)`.
        "utf8Slice" | "ucs2Slice" | "latin1Slice" | "asciiSlice" | "hexSlice" | "base64Slice"
        | "base64urlSlice"
            if buffer =>
        {
            NativeValue::String(runtime::bytes_to_string_checked_range(
                bytes,
                &runtime::string(native_buffer_internal_encoding(method)),
                number(0, 0.0),
                number(1, f64::MAX),
            ))
        }
        "write" if buffer => NativeValue::Number(native_buffer_write_dynamic(bytes, args.to_vec())),
        "utf8Write" | "ucs2Write" | "latin1Write" | "asciiWrite" | "hexWrite" | "base64Write"
        | "base64urlWrite"
            if buffer =>
        {
            let offset = match arg(1) {
                NativeValue::Undefined => NativeValue::Number(0.0),
                offset => offset,
            };
            NativeValue::Number(native_buffer_write_dynamic(
                bytes,
                vec![
                    arg(0),
                    offset,
                    arg(2),
                    NativeValue::String(runtime::string(native_buffer_internal_encoding(method))),
                ],
            ))
        }
        _ => return None,
    };
    Some(value)
}

/// The methods `native_bytes_invoke` dispatches for this receiver.
fn native_bytes_has_method(bytes: &runtime::JsBytes<u8>, method: &str) -> bool {
    let buffer = runtime::bytes_is_buffer(bytes);
    matches!(method, "toString" | "slice" | "subarray" | "copyWithin")
        || (buffer && matches!(method, "copy" | "equals" | "write"))
        || (buffer && native_buffer_numeric_method(method).is_some())
        || (buffer && !native_buffer_internal_encoding(method).is_empty())
}

/// `readInt32BE`-style accessors as (writes, numeric kind); the `ube`/`ibe`
/// families take their byte length as an operand.
fn native_buffer_numeric_method(method: &str) -> Option<(bool, &'static str)> {
    let (write, name) = match method.strip_prefix("read") {
        Some(name) => (false, name),
        None => (true, method.strip_prefix("write")?),
    };
    let kind = match name {
        "Int8" => "i8",
        "UInt8" | "Uint8" => "u8",
        "Int16BE" => "i16be",
        "Int16LE" => "i16le",
        "UInt16BE" | "Uint16BE" => "u16be",
        "UInt16LE" | "Uint16LE" => "u16le",
        "Int32BE" => "i32be",
        "Int32LE" => "i32le",
        "UInt32BE" | "Uint32BE" => "u32be",
        "UInt32LE" | "Uint32LE" => "u32le",
        "FloatBE" => "f32be",
        "FloatLE" => "f32le",
        "DoubleBE" => "f64be",
        "DoubleLE" => "f64le",
        "IntBE" => "ibe",
        "IntLE" => "ile",
        "UIntBE" | "UintBE" => "ube",
        "UIntLE" | "UintLE" => "ule",
        _ => return None,
    };
    Some((write, kind))
}

/// The encoding of a `utf8Slice`/`latin1Write`-style internal, else "".
fn native_buffer_internal_encoding(method: &str) -> &'static str {
    match method {
        "utf8Slice" | "utf8Write" => "utf8",
        "ucs2Slice" | "ucs2Write" => "utf16le",
        "latin1Slice" | "latin1Write" => "latin1",
        "asciiSlice" | "asciiWrite" => "ascii",
        "hexSlice" | "hexWrite" => "hex",
        "base64Slice" | "base64Write" => "base64",
        "base64urlSlice" | "base64urlWrite" => "base64url",
        _ => "",
    }
}

/// `new Int32Array(source[, byteOffset[, length]])` with an erased source: a
/// view over an ArrayBuffer, a zero-filled array of a numeric length, or a
/// copy of an array-like (offsets apply only to ArrayBuffer sources).
fn native_typed_from_dynamic<T: runtime::ByteElement>(
    source: NativeValue,
    has_offset: bool,
    offset: f64,
    has_length: bool,
    length: f64,
) -> runtime::JsBytes<T> {
    match source {
        NativeValue::ArrayBuffer(buffer) => runtime::bytes_typed_view::<T>(
            &buffer,
            if has_offset { offset } else { 0.0 },
            has_length.then_some(length),
        ),
        NativeValue::Number(size) => runtime::bytes_alloc::<T>(size),
        NativeValue::Undefined => runtime::bytes_alloc::<T>(0.0),
        NativeValue::Array(values) => {
            let numbers = runtime::array_values(&values)
                .into_iter()
                .map(|value| native_compare_number(&value))
                .collect::<Vec<_>>();
            runtime::bytes_from_array::<T>(&runtime::array_new(numbers))
        }
        other if !native_value_test(&other, "objectInstance") => {
            runtime::bytes_alloc::<T>(native_compare_number(&other))
        }
        other => runtime::bytes_from_array::<T>(&runtime::array_new(
            if native_value_test(&other, "map") || native_value_test(&other, "set") {
                runtime::array_values(&native_value_iterable_drained(other))
                    .iter()
                    .map(native_compare_number)
                    .collect()
            } else {
                native_typed_source_numbers(&other)
            },
        )),
    }
}

/// %TypedArray%.prototype methods any erased typed array answers (Emscripten's
/// `HEAP8.set(array, pointer)`, `HEAPU8.subarray(a, b)`).
fn native_typed_generic_method(method: &str) -> bool {
    matches!(method, "set" | "subarray" | "slice" | "fill" | "indexOf" | "lastIndexOf" | "includes" | "at" | "join")
}

fn native_typed_source_numbers(source: &NativeValue) -> Vec<f64> {
    if let Some(bytes) = native_value_bytes(source) {
        return runtime::bytes_u8_values(&bytes).into_iter().map(f64::from).collect();
    }
    if let NativeValue::Array(values) = source {
        return runtime::array_values(values).iter().map(native_compare_number).collect();
    }
    let count = native_compare_number(&native_value_get(source.clone(), runtime::string("length")));
    let count = if count.is_finite() && count > 0.0 { count as usize } else { 0 };
    (0..count)
        .map(|index| native_compare_number(&native_value_get(source.clone(), runtime::string(&index.to_string()))))
        .collect()
}

fn native_typed_generic_invoke<T: runtime::ByteElement>(
    bytes: &runtime::JsBytes<T>,
    method: &str,
    args: &[NativeValue],
    wrap: &dyn Fn(runtime::JsBytes<T>) -> NativeValue,
) -> Option<NativeValue> {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let length = runtime::bytes_len(bytes);
    let relative = |index: usize, default: f64| -> f64 {
        match arg(index) {
            NativeValue::Undefined => default,
            value => {
                let number = native_compare_number(&value);
                let integer = if number.is_nan() { 0.0 } else { number.trunc() };
                if integer < 0.0 { (length + integer).max(0.0) } else { integer.min(length) }
            }
        }
    };
    Some(match method {
        "set" => {
            let offset = match arg(1) {
                NativeValue::Undefined => 0.0,
                value => native_compare_number(&value).trunc(),
            };
            let values = native_typed_source_numbers(&arg(0));
            if offset < 0.0 || offset + values.len() as f64 > length {
                runtime::throw_range_error("offset is out of bounds".into());
            }
            for (index, value) in values.into_iter().enumerate() {
                runtime::bytes_set(bytes, offset + index as f64, value);
            }
            NativeValue::Undefined
        }
        "subarray" => wrap(runtime::bytes_slice(bytes, relative(0, 0.0), relative(1, length), true)),
        "slice" => wrap(runtime::bytes_slice(bytes, relative(0, 0.0), relative(1, length), false)),
        "fill" => {
            let value = native_compare_number(&arg(0));
            let start = relative(1, 0.0);
            let end = relative(2, length);
            let mut index = start;
            while index < end {
                runtime::bytes_set(bytes, index, value);
                index += 1.0;
            }
            wrap(bytes.clone())
        }
        // Elements are numbers and nothing is converted: "1" is never found.
        "indexOf" | "lastIndexOf" if !matches!(arg(0), NativeValue::Number(_)) => NativeValue::Number(-1.0),
        "includes" if !matches!(arg(0), NativeValue::Number(_)) => NativeValue::Boolean(false),
        "indexOf" | "includes" => {
            let target = native_compare_number(&arg(0));
            let start = relative(1, 0.0);
            let mut found = -1.0;
            let mut index = start;
            while index < length {
                if runtime::bytes_get(bytes, index) == target {
                    found = index;
                    break;
                }
                index += 1.0;
            }
            if method == "includes" {
                NativeValue::Boolean(found >= 0.0 || (target.is_nan() && (start as usize..length as usize).any(|i| runtime::bytes_get(bytes, i as f64).is_nan())))
            } else {
                NativeValue::Number(found)
            }
        }
        "lastIndexOf" => {
            let target = native_compare_number(&arg(0));
            let from = match args.get(1) {
                None => length - 1.0,
                Some(value) => {
                    let number = native_compare_number(value);
                    let integer = if number.is_nan() { 0.0 } else { number.trunc() };
                    if integer < 0.0 { length + integer } else { integer.min(length - 1.0) }
                }
            };
            let mut index = from;
            while index >= 0.0 && runtime::bytes_get(bytes, index) != target {
                index -= 1.0;
            }
            NativeValue::Number(if index >= 0.0 { index } else { -1.0 })
        }
        "at" => {
            let index = native_compare_number(&arg(0));
            let index = if index.is_nan() { 0.0 } else { index.trunc() };
            let index = if index < 0.0 { length + index } else { index };
            if index < 0.0 || index >= length {
                NativeValue::Undefined
            } else {
                NativeValue::Number(runtime::bytes_get(bytes, index))
            }
        }
        "join" => {
            let separator = match arg(0) {
                NativeValue::Undefined => runtime::string(","),
                value => native_value_string(value),
            };
            let parts = (0..length as usize)
                .map(|index| js_string_number(runtime::bytes_get(bytes, index as f64)))
                .collect::<Vec<_>>();
            NativeValue::String(runtime::JsString::from(parts.join(&separator.to_utf8_lossy().to_owned())))
        }
        _ => return None,
    })
}

/// String conversion of a typed array: a Buffer's UTF-8 text, otherwise the
/// comma-joined elements (%TypedArray%.prototype.toString).
fn native_typed_array_string(value: &NativeValue) -> Option<runtime::JsString> {
    if let Some(bytes) = native_value_bytes(value) {
        return Some(if runtime::bytes_is_buffer(&bytes) {
            runtime::bytes_to_string_checked(&bytes, &runtime::string("utf8"))
        } else {
            runtime::bytes_join(&bytes, &runtime::string(","))
        });
    }
    match native_typed_invoke(value, "join", &[]) {
        Some(NativeValue::String(text)) => Some(text),
        // Array.prototype.toString is join(","): `"no such type: " + path`
        // with an array path (protobufjs).
        _ if native_value_is_array(value) => match native_array_join(value.clone(), Vec::new()) {
            NativeValue::String(text) => Some(text),
            _ => None,
        },
        _ => None,
    }
}

/// Buffer.prototype.fill's relative offset clamped into [0, length].
fn native_fill_index(value: f64, length: f64) -> f64 {
    let value = if value.is_nan() { 0.0 } else { value.trunc() };
    if value < 0.0 { (length + value).max(0.0) } else { value.min(length) }
}

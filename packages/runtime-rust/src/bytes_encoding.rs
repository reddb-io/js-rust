pub fn atomics_wait(bytes: &JsBytes<i32>, index: f64, expected: f64, timeout_ms: f64) -> JsString {
    if bytes_get(bytes, index) != f64::from(to_int32(expected)) {
        return string("not-equal");
    }
    if !timeout_ms.is_finite() || !(0.0..=60_000.0).contains(&timeout_ms) {
        throw_range_error(
            "js-rust: native Atomics.wait timeout must be finite and between 0 and 60000 ms"
                .to_owned(),
        );
    }
    if timeout_ms.is_finite() && timeout_ms > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(timeout_ms / 1000.0));
    }
    string("timed-out")
}

fn bytes_relative_index(index: f64, length: usize, default: usize) -> usize {
    if index.is_nan() {
        return 0;
    }
    if index == f64::INFINITY {
        return length;
    }
    if index == f64::NEG_INFINITY {
        return 0;
    }
    let index = index.trunc();
    if index < 0.0 {
        (length as f64 + index).max(0.0) as usize
    } else if index.is_finite() {
        index.min(length as f64) as usize
    } else {
        default
    }
}

pub fn bytes_slice<T: ByteElement>(
    bytes: &JsBytes<T>,
    start: f64,
    end: f64,
    view: bool,
) -> JsBytes<T> {
    bytes.with(|data| {
        let start = bytes_relative_index(start, data.length, 0);
        let end = bytes_relative_index(end, data.length, data.length).max(start);
        // Views over a byte backing count `offset` in bytes.
        let width = if data.backing.is_some() { std::mem::size_of::<T>() } else { 1 };
        if view {
            Gc::new(BytesData {
                extension: None,
                buffer: data.buffer,
                storage: data.storage.clone(),
                backing: data.backing.clone(),
                offset: data.offset + start * width,
                length: end - start,
            })
        } else {
            let copied = if let Some(backing) = &data.backing {
                (start..end)
                    .map(|index| T::from_number(backed_get::<T>(backing, data.offset, index)))
                    .collect()
            } else {
                data.storage.borrow()[data.offset + start..data.offset + end].to_vec()
            };
            Gc::new(BytesData {
                extension: None,
                buffer: false,
                length: copied.len(),
                storage: Rc::new(RefCell::new(copied)),
                backing: None,
                offset: 0,
            })
        }
    })
}

/// The view's offset within its `.buffer`. Native Buffers are not pooled, so
/// a Buffer's absolute offset differs from the position Node's shared pool
/// would report; it is always consistent with the same view's `.buffer`
/// (`new FastBuffer(buf.buffer, buf.byteOffset + start, n)` addresses `buf`).
/// Statically typed Buffer `.byteOffset` reads remain a compile-time refusal.
pub fn bytes_byte_offset(bytes: &JsBytes<u8>) -> f64 {
    bytes.with(|data| data.offset as f64)
}

fn data_view_index(value: f64) -> Option<usize> {
    let value = if value.is_nan() { 0.0 } else { value.trunc() };
    (value.is_finite() && value >= 0.0 && value <= usize::MAX as f64).then_some(value as usize)
}

/// The bytes a typed array covers, sharing its storage.
pub fn bytes_byte_view<T: ByteElement>(bytes: &JsBytes<T>) -> JsBytes<u8> {
    let width = std::mem::size_of::<T>();
    bytes.with(|data| {
        let (backing, offset) = match &data.backing {
            Some(backing) => (backing.clone(), data.offset),
            None => (T::byte_backing(&data.storage), data.offset * width),
        };
        Gc::new(BytesData {
            extension: None,
            storage: Rc::new(RefCell::new(Vec::new())),
            backing: Some(backing),
            offset,
            length: data.length * width,
            buffer: false,
        })
    })
}

pub fn data_view_new<T: ByteElement>(
    bytes: &JsBytes<T>,
    byte_offset: f64,
    has_length: bool,
    byte_length: f64,
) -> JsBytes<u8> {
    let backing = bytes.with(|data| {
        data.backing
            .clone()
            .unwrap_or_else(|| T::byte_backing(&data.storage))
    });
    let total = backing.byte_len();
    let Some(start) = data_view_index(byte_offset) else {
        throw_range_error(format!(
            "Start offset {} is outside the bounds of the buffer",
            format_number(byte_offset)
        ));
    };
    if start > total {
        throw_range_error(format!(
            "Start offset {} is outside the bounds of the buffer",
            format_number(byte_offset)
        ));
    }
    let length = if has_length {
        let Some(length) = data_view_index(byte_length) else {
            throw_range_error(format!(
                "Invalid DataView length {}",
                format_number(byte_length)
            ));
        };
        if length > total - start {
            throw_range_error(format!(
                "Invalid DataView length {}",
                format_number(byte_length)
            ));
        }
        length
    } else {
        total - start
    };
    Gc::new(BytesData {
        extension: None,
        buffer: false,
        storage: Rc::new(RefCell::new(Vec::new())),
        backing: Some(backing),
        offset: start,
        length,
    })
}

fn data_view_width(kind: &str) -> usize {
    match kind {
        "u8" | "i8" => 1,
        "u16" | "i16" => 2,
        "u32" | "i32" | "f32" => 4,
        "u64" | "i64" | "f64" => 8,
        _ => panic!("js-rust: invalid DataView numeric kind"),
    }
}

fn data_view_offset(bytes: &JsBytes<u8>, value: f64, width: usize) -> usize {
    let length = bytes.with(|data| data.length);
    let offset = data_view_index(value);
    if offset.is_none_or(|offset| offset > length || width > length - offset) {
        throw_range_error("Offset is outside the bounds of the DataView".to_owned());
    }
    offset.expect("validated DataView offset")
}

pub fn data_view_get(
    bytes: &JsBytes<u8>,
    kind: &str,
    byte_offset: f64,
    little_endian: bool,
) -> f64 {
    let width = data_view_width(kind);
    let offset = data_view_offset(bytes, byte_offset, width);
    if kind == "u64" || kind == "i64" {
        let value = bytes_read_unsigned(bytes, offset, width, little_endian);
        return if kind == "i64" {
            (value as i64) as f64
        } else {
            value as f64
        };
    }
    let endian = if little_endian { "le" } else { "be" };
    let token = match kind {
        "u8" | "i8" => kind.to_owned(),
        _ => format!("{kind}{endian}"),
    };
    bytes_read_num(bytes, &token, offset as f64)
}

/// `TextEncoder.prototype.encodeInto`: writes whole code points while they fit
/// (lone surrogates as U+FFFD) and returns UTF-16 units read and bytes written.
pub fn text_encode_into(source: &JsString, destination: &JsBytes<u8>) -> (f64, f64) {
    let capacity = bytes_len_usize(destination);
    let mut read = 0;
    let mut written = 0;
    for unit in char::decode_utf16(source.encode_utf16()) {
        let (character, units) = match unit {
            Ok(character) => (character, character.len_utf16()),
            Err(_) => (char::REPLACEMENT_CHARACTER, 1),
        };
        let mut buffer = [0; 4];
        let encoded = character.encode_utf8(&mut buffer).as_bytes();
        if written + encoded.len() > capacity {
            break;
        }
        for byte in encoded {
            bytes_u8_set_at(destination, written, *byte);
            written += 1;
        }
        read += units;
    }
    (read as f64, written as f64)
}

/// `getBigUint64` / `getBigInt64`.
pub fn data_view_get_big(
    bytes: &JsBytes<u8>,
    signed: bool,
    byte_offset: f64,
    little_endian: bool,
) -> JsBigInt {
    let offset = data_view_offset(bytes, byte_offset, 8);
    let value = bytes_read_unsigned(bytes, offset, 8, little_endian);
    if signed {
        bigint_from_i64(value as i64)
    } else {
        bigint_from_u64(value)
    }
}

/// `setBigUint64` / `setBigInt64` store the value modulo 2^64.
pub fn data_view_set_big(
    bytes: &JsBytes<u8>,
    byte_offset: f64,
    value: &JsBigInt,
    little_endian: bool,
) {
    let offset = data_view_offset(bytes, byte_offset, 8);
    bytes_write_unsigned(bytes, offset, 8, little_endian, bigint_low_u64(value));
}

pub fn data_view_set(
    bytes: &JsBytes<u8>,
    kind: &str,
    byte_offset: f64,
    value: f64,
    little_endian: bool,
) {
    let width = data_view_width(kind);
    let offset = data_view_offset(bytes, byte_offset, width);
    let bits = match kind {
        "u8" | "i8" | "u16" | "i16" | "u32" | "i32" => u64::from(to_uint32(value)),
        "f32" => u64::from((value as f32).to_bits()),
        "f64" => value.to_bits(),
        _ => panic!("js-rust: invalid DataView setter kind"),
    };
    bytes_write_unsigned(bytes, offset, width, little_endian, bits);
}

pub fn buffer_write_uint_be(
    bytes: &JsBytes<u8>,
    value: f64,
    byte_offset: f64,
    byte_length: f64,
) -> f64 {
    if !byte_length.is_finite() || byte_length.fract() != 0.0 || !(1.0..=6.0).contains(&byte_length)
    {
        throw_range_error("The value of byteLength is out of range".to_owned());
    }
    let width = byte_length as usize;
    let offset = data_view_offset(bytes, byte_offset, width);
    let limit = 2_f64.powi((width * 8) as i32);
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 || value >= limit {
        throw_range_error("The value is out of range".to_owned());
    }
    bytes_write_unsigned(bytes, offset, width, false, value as u64);
    (offset + width) as f64
}

pub fn buffer_read_uint_be(bytes: &JsBytes<u8>, byte_offset: f64, byte_length: f64) -> f64 {
    if !byte_length.is_finite() || byte_length.fract() != 0.0 || !(1.0..=6.0).contains(&byte_length)
    {
        throw_range_error("The value of byteLength is out of range".to_owned());
    }
    let width = byte_length as usize;
    let offset = data_view_offset(bytes, byte_offset, width);
    bytes_read_unsigned(bytes, offset, width, false) as f64
}

pub fn bytes_set_from<T: ByteElement>(target: &JsBytes<T>, source: &JsBytes<T>, offset: f64) {
    let offset = if offset.is_nan() { 0.0 } else { offset.trunc() };
    let target_length = target.with(|data| data.length);
    // Snapshot through the view's storage model before any target write. The
    // source and target can overlap even when their view handles differ.
    let source_values = bytes_values(source);
    if offset < 0.0
        || !offset.is_finite()
        || offset > target_length as f64
        || source_values.len() > target_length - offset as usize
    {
        throw_range_error("offset is out of bounds".to_owned());
    }
    if target.with(|data| data.backing.is_some()) {
        for (index, value) in source_values.into_iter().enumerate() {
            bytes_set_usize(target, offset as usize + index, value.to_number());
        }
    } else {
        target.with(|data| {
            let start = data.offset + offset as usize;
            data.storage.borrow_mut()[start..start + source_values.len()]
                .copy_from_slice(&source_values);
        });
    }
}

fn decode_bytes(values: &[u8], encoding: &str) -> JsString {
    match encoding {
        "hex" => {
            let mut output = String::with_capacity(values.len() * 2);
            for byte in values {
                use std::fmt::Write;
                let _ = write!(output, "{byte:02x}");
            }
            JsString::from(output)
        }
        "base64" => JsString::from(bytes_base64_encode(values)),
        "base64url" => JsString::from(
            bytes_base64_encode(values)
                .replace('+', "-")
                .replace('/', "_")
                .trim_end_matches('=')
                .to_owned(),
        ),
        "utf8" | "utf-8" => JsString::from(String::from_utf8_lossy(values).as_ref()),
        "utf16le" => {
            let units: Vec<u16> = values
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            string_from_utf16(&units)
        }
        "latin1" => JsString::from(
            values
                .iter()
                .map(|byte| char::from(*byte))
                .collect::<String>(),
        ),
        "ascii" => JsString::from(
            values
                .iter()
                .map(|byte| char::from(*byte & 0x7f))
                .collect::<String>(),
        ),
        other => throw_type_error(format!("Unknown encoding: {other}")),
    }
}

#[cfg(test)]
#[path = "bytes_encoding.test.rs"]
mod bytes_encoding_tests;

fn bytes_decode_index(index: f64, length: usize) -> usize {
    if index.is_nan() || index <= 0.0 {
        0
    } else if index >= length as f64 {
        length
    } else {
        index.trunc() as usize
    }
}

fn bytes_decode_bounds(length: usize, start: f64, end: f64) -> (usize, usize) {
    let start = bytes_decode_index(start, length);
    let end = bytes_decode_index(end, length).max(start);
    (start, end)
}

fn normalize_buffer_encoding(encoding: &str) -> Option<&'static str> {
    if encoding.eq_ignore_ascii_case("utf8") || encoding.eq_ignore_ascii_case("utf-8") {
        Some("utf8")
    } else if encoding.eq_ignore_ascii_case("hex") {
        Some("hex")
    } else if encoding.eq_ignore_ascii_case("base64") {
        Some("base64")
    } else if encoding.eq_ignore_ascii_case("base64url") {
        Some("base64url")
    } else if encoding.eq_ignore_ascii_case("latin1") || encoding.eq_ignore_ascii_case("binary") {
        Some("latin1")
    } else if encoding.eq_ignore_ascii_case("ascii") {
        Some("ascii")
    } else if encoding.eq_ignore_ascii_case("utf16le")
        || encoding.eq_ignore_ascii_case("utf-16le")
        || encoding.eq_ignore_ascii_case("ucs2")
        || encoding.eq_ignore_ascii_case("ucs-2")
    {
        Some("utf16le")
    } else {
        None
    }
}

fn checked_buffer_encoding(encoding: &JsString) -> &'static str {
    normalize_buffer_encoding(encoding).unwrap_or_else(|| {
        throw_value(JsError {
            identity: Rc::new(()),
            name: "TypeError".to_owned(),
            message: format!("Unknown encoding: {encoding}"),
            code: Some("ERR_UNKNOWN_ENCODING".to_owned()),
            cause: None,
            dom: None,
        })
    })
}

pub fn fs_read_file_encoded(path: &JsString, encoding: &JsString) -> JsString {
    let encoding = normalize_buffer_encoding(encoding).unwrap_or_else(|| {
        throw_type_error_code(
            format!("The argument 'encoding' is invalid encoding. Received '{encoding}'"),
            "ERR_INVALID_ARG_VALUE",
        )
    });
    let bytes = fs_read_file_bytes(path);
    bytes_to_string(&bytes, &string(encoding))
}

pub fn fs_read_file_encoded_promise(path: &JsString, encoding: &JsString) -> JsPromise<JsString> {
    let path = path.clone();
    let encoding = encoding.clone();
    promise_from_sync(move || fs_read_file_encoded(&path, &encoding))
}

pub fn bytes_to_string(bytes: &JsBytes<u8>, encoding: &JsString) -> JsString {
    bytes_to_string_range(bytes, encoding, 0.0, f64::INFINITY)
}

pub fn bytes_to_string_range(
    bytes: &JsBytes<u8>,
    encoding: &JsString,
    start: f64,
    end: f64,
) -> JsString {
    let values = bytes_u8_values(bytes);
    let (start, end) = bytes_decode_bounds(values.len(), start, end);
    decode_bytes(&values[start..end], encoding)
}

pub fn bytes_to_string_checked(bytes: &JsBytes<u8>, encoding: &JsString) -> JsString {
    if bytes.with(|data| data.length) == 0 {
        return empty_string();
    }
    let encoding = checked_buffer_encoding(encoding);
    bytes_to_string(bytes, &string(encoding))
}

pub fn bytes_to_string_checked_range(
    bytes: &JsBytes<u8>,
    encoding: &JsString,
    start: f64,
    end: f64,
) -> JsString {
    let (start, end) = bytes.with(|data| bytes_decode_bounds(data.length, start, end));
    if start == end {
        return empty_string();
    }
    let encoding = checked_buffer_encoding(encoding);
    bytes_to_string_range(bytes, &string(encoding), start as f64, end as f64)
}

fn string_decoder_unpack(pending: f64) -> Vec<u8> {
    let packed = pending as u32;
    let length = (packed & 0xff).min(3) as usize;
    (0..length)
        .map(|index| (packed >> (8 * (index + 1))) as u8)
        .collect()
}

fn string_decoder_pack(bytes: &[u8]) -> f64 {
    let mut packed = bytes.len().min(3) as u32;
    for (index, byte) in bytes.iter().take(3).enumerate() {
        packed |= u32::from(*byte) << (8 * (index + 1));
    }
    f64::from(packed)
}

fn string_decoder_combined(pending: f64, chunk: &JsBytes<u8>) -> Vec<u8> {
    let mut combined = string_decoder_unpack(pending);
    combined.extend(bytes_u8_values(chunk));
    combined
}

fn string_decoder_utf8_tail(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let byte = bytes[bytes.len() - back];
        if byte & 0xc0 == 0x80 {
            continue;
        }
        let needed = if byte & 0xe0 == 0xc0 {
            2
        } else if byte & 0xf0 == 0xe0 {
            3
        } else if byte & 0xf8 == 0xf0 {
            4
        } else {
            return 0;
        };
        return usize::from(back < needed) * back;
    }
    0
}

fn string_decoder_base64(values: &[u8], url: bool) -> JsString {
    let output = bytes_base64_encode(values);
    if url {
        JsString::from(
            output
                .replace('+', "-")
                .replace('/', "_")
                .trim_end_matches('=')
                .to_owned(),
        )
    } else {
        JsString::from(output)
    }
}

fn string_decoder_utf16_step(pending: f64, chunk: &JsBytes<u8>) -> (JsString, f64) {
    let held = string_decoder_unpack(pending);
    let chunk = bytes_u8_values(chunk);
    let mut complete = Vec::with_capacity(4);
    let mut offset = 0;
    if !held.is_empty() {
        let total = if held.len() == 1 { 2 } else { 4 };
        let needed = total - held.len();
        if chunk.len() < needed {
            let mut next = held;
            next.extend_from_slice(&chunk);
            return (empty_string(), string_decoder_pack(&next));
        }
        complete.extend_from_slice(&held);
        complete.extend_from_slice(&chunk[..needed]);
        offset = needed;
    }
    let rest = &chunk[offset..];
    let keep = if rest.len() % 2 == 1 {
        rest.len() - 1
    } else if rest.len() >= 2 {
        let last = u16::from_le_bytes([rest[rest.len() - 2], rest[rest.len() - 1]]);
        if (0xd800..=0xdbff).contains(&last) {
            rest.len() - 2
        } else {
            rest.len()
        }
    } else {
        0
    };
    let next = string_decoder_pack(&rest[keep..]);
    complete.extend_from_slice(&rest[..keep]);
    (decode_bytes(&complete, "utf16le"), next)
}

fn string_decoder_step(encoding: &JsString, pending: f64, chunk: &JsBytes<u8>) -> (JsString, f64) {
    match encoding.to_utf8_lossy() {
        "utf16le" => string_decoder_utf16_step(pending, chunk),
        "base64" | "base64url" => {
            let combined = string_decoder_combined(pending, chunk);
            let tail = combined.len() % 3;
            let complete = combined.len() - tail;
            (
                string_decoder_base64(&combined[..complete], encoding == "base64url"),
                string_decoder_pack(&combined[complete..]),
            )
        }
        "latin1" | "ascii" | "hex" => {
            let values = bytes_u8_values(chunk);
            (decode_bytes(&values, encoding), 0.0)
        }
        "utf8" | "utf-8" => {
            let combined = string_decoder_combined(pending, chunk);
            let tail = string_decoder_utf8_tail(&combined);
            let complete = combined.len() - tail;
            (
                decode_bytes(&combined[..complete], "utf8"),
                string_decoder_pack(&combined[complete..]),
            )
        }
        other => panic!("js-rust: invalid canonical StringDecoder encoding '{other}'"),
    }
}

pub fn string_decoder_write(encoding: &JsString, pending: f64, chunk: &JsBytes<u8>) -> JsString {
    string_decoder_step(encoding, pending, chunk).0
}

pub fn string_decoder_next(encoding: &JsString, pending: f64, chunk: &JsBytes<u8>) -> f64 {
    string_decoder_step(encoding, pending, chunk).1
}

pub fn string_decoder_end(encoding: &JsString, pending: f64) -> JsString {
    let pending = string_decoder_unpack(pending);
    match encoding.to_utf8_lossy() {
        "base64" => string_decoder_base64(&pending, false),
        "base64url" => string_decoder_base64(&pending, true),
        "utf16le" => decode_bytes(&pending, "utf16le"),
        "latin1" | "ascii" | "hex" => empty_string(),
        "utf8" | "utf-8" => decode_bytes(&pending, "utf8"),
        other => panic!("js-rust: invalid canonical StringDecoder encoding '{other}'"),
    }
}

fn bytes_from_vec(values: Vec<u8>) -> JsBytes<u8> {
    Gc::new(BytesData {
        extension: None,
        buffer: false,
        length: values.len(),
        storage: Rc::new(RefCell::new(values)),
        backing: None,
        offset: 0,
    })
}

fn bytes_hex_decode(text: &str) -> Vec<u8> {
    fn nibble(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let mut output = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().as_chunks::<2>().0 {
        let (Some(high), Some(low)) = (nibble(pair[0]), nibble(pair[1])) else {
            break;
        };
        output.push((high << 4) | low);
    }
    output
}

fn bytes_base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

pub fn bytes_base64_decode(text: &str) -> Vec<u8> {
    let values: Vec<u8> = text
        .bytes()
        .take_while(|byte| *byte != b'=')
        .filter_map(bytes_base64_value)
        .collect();
    let mut output = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        output.push((chunk[0] << 2) | (chunk[1] >> 4));
        if chunk.len() >= 3 {
            output.push((chunk[1] << 4) | (chunk[2] >> 2));
        }
        if chunk.len() == 4 {
            output.push((chunk[2] << 6) | chunk[3]);
        }
    }
    output
}

fn bytes_base64_encode(values: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(values.len().div_ceil(3) * 4);
    for chunk in values.chunks(3) {
        output.push(char::from(ALPHABET[(chunk[0] >> 2) as usize]));
        output.push(char::from(
            ALPHABET[((chunk[0] & 3) << 4 | chunk.get(1).copied().unwrap_or(0) >> 4) as usize],
        ));
        if let Some(second) = chunk.get(1) {
            output.push(char::from(
                ALPHABET[((second & 15) << 2 | chunk.get(2).copied().unwrap_or(0) >> 6) as usize],
            ));
        } else {
            output.push('=');
        }
        if let Some(third) = chunk.get(2) {
            output.push(char::from(ALPHABET[(third & 63) as usize]));
        } else {
            output.push('=');
        }
    }
    output
}

fn buffer_string_bytes(value: &JsString, encoding: &JsString) -> Vec<u8> {
    match encoding.to_utf8_lossy() {
        "hex" => bytes_hex_decode(value),
        "base64" | "base64url" => bytes_base64_decode(value),
        "utf8" | "utf-8" => value.as_bytes().to_vec(),
        "utf16le" => value.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        "latin1" | "ascii" => value.encode_utf16().map(|unit| unit as u8).collect(),
        other => throw_type_error(format!("Unknown encoding: {other}")),
    }
}

pub fn buffer_from_string(value: &JsString, encoding: &JsString) -> JsBytes<u8> {
    let encoding = if encoding.is_empty() {
        "utf8"
    } else {
        checked_buffer_encoding(encoding)
    };
    let bytes = bytes_from_vec(buffer_string_bytes(value, &string(encoding)));
    bytes.with_mut(|data| data.buffer = true);
    bytes
}

/// Write a string into the existing Buffer window, preserving character boundaries.
pub fn buffer_write_string(
    bytes: &JsBytes<u8>,
    value: &JsString,
    offset: f64,
    length: f64,
    encoding: &JsString,
) -> f64 {
    let encoding = if encoding.is_empty() {
        "utf8"
    } else {
        checked_buffer_encoding(encoding)
    };
    let mut encoded = buffer_string_bytes(value, &string(encoding));
    let limit = length as usize;
    if encoded.len() > limit {
        let end = match encoding {
            "utf8" => std::str::from_utf8(&encoded[..limit])
                .map_or_else(|error| error.valid_up_to(), |_| limit),
            "utf16le" => limit - limit % 2,
            _ => limit,
        };
        encoded.truncate(end);
    }
    for (index, byte) in encoded.iter().enumerate() {
        bytes_set(bytes, offset + index as f64, f64::from(*byte));
    }
    encoded.len() as f64
}

/// Buffer.from(view) copies elements into an independent Buffer owner.
/// Keep bytes_copy unbranded: Uint8Array construction has different semantics.
pub fn buffer_from_bytes(value: &JsBytes<u8>) -> JsBytes<u8> {
    let bytes = bytes_copy(value);
    bytes.with_mut(|data| data.buffer = true);
    bytes
}

/// Buffer.from(view.buffer, view.byteOffset, view.byteLength) shares the
/// exact window and backing store with the owning Uint8Array view.
pub fn buffer_from_u8_window_view(value: &JsBytes<u8>) -> JsBytes<u8> {
    value.with(|data| {
        Gc::new(BytesData {
            extension: None,
            storage: data.storage.clone(),
            backing: data.backing.clone(),
            offset: data.offset,
            length: data.length,
            buffer: true,
        })
    })
}

pub fn buffer_concat(values: &JsArray<JsBytes<u8>>) -> JsBytes<u8> {
    let mut output = Vec::new();
    values.with(|array| {
        for bytes in array.elements().iter() {
            output.extend_from_slice(&bytes_u8_values(bytes));
        }
    });
    let result = bytes_from_vec(output);
    result.with_mut(|data| data.buffer = true);
    result
}

pub fn buffer_concat_len(values: &JsArray<JsBytes<u8>>, total: f64) -> JsBytes<u8> {
    if array_len(values) == 0.0 {
        let result = bytes_empty();
        result.with_mut(|data| data.buffer = true);
        return result;
    }
    bytes_validate_offset("length", total, 9_007_199_254_740_991.0);
    let mut output = vec![0; total as usize];
    let mut offset = 0;
    values.with(|array| {
        for bytes in array.elements().iter() {
            if offset == output.len() {
                break;
            }
            let part = bytes_u8_values(bytes);
            let count = part.len().min(output.len() - offset);
            output[offset..offset + count].copy_from_slice(&part[..count]);
            offset += count;
        }
    });
    let result = bytes_from_vec(output);
    result.with_mut(|data| data.buffer = true);
    result
}

pub fn buffer_byte_length_string(value: &JsString, encoding: &JsString) -> f64 {
    let units: Vec<u16> = value.encode_utf16().collect();
    let supplied = encoding.to_utf8_lossy();
    let encoding = normalize_buffer_encoding(supplied).unwrap_or("utf8");
    match encoding {
        "latin1" | "ascii" => units.len() as f64,
        "utf16le" => (units.len() * 2) as f64,
        "hex" => (units.len() / 2) as f64,
        "base64" | "base64url" => {
            let mut length = units.len();
            if units.get(length.wrapping_sub(1)) == Some(&u16::from(b'=')) {
                length -= 1;
            }
            if units.get(length.wrapping_sub(1)) == Some(&u16::from(b'=')) {
                length -= 1;
            }
            ((length * 3) >> 2) as f64
        }
        "utf8" | "utf-8" => value.len() as f64,
        other => panic!("js-rust: invalid canonical Buffer encoding '{other}'"),
    }
}

pub fn buffer_is_encoding(value: &JsString) -> bool {
    normalize_buffer_encoding(value).is_some()
}

fn bytes_num_width(kind: &str) -> usize {
    match kind {
        "u8" | "i8" => 1,
        "u16be" | "u16le" | "i16be" | "i16le" => 2,
        "u32be" | "u32le" | "i32be" | "i32le" | "f32be" | "f32le" => 4,
        "f64be" | "f64le" => 8,
        _ => panic!("js-rust: invalid bytes numeric kind"),
    }
}

fn bytes_bounds_error(value: f64, length: f64, value_name: Option<&str>) -> ! {
    if value.floor() != value {
        throw_value(JsError {
            identity: Rc::new(()),
            name: "RangeError".to_owned(),
            message: format!(
                "The value of \"{}\" is out of range. It must be an integer. Received {}",
                value_name.unwrap_or("offset"),
                bytes_received_number(value)
            ),
            code: Some("ERR_OUT_OF_RANGE".to_owned()),
            cause: None,
            dom: None,
        });
    }
    if length < 0.0 {
        throw_value(JsError {
            identity: Rc::new(()),
            name: "RangeError".to_owned(),
            message: "Attempt to access memory outside buffer bounds".to_owned(),
            code: Some("ERR_BUFFER_OUT_OF_BOUNDS".to_owned()),
            cause: None,
            dom: None,
        });
    }
    throw_value(JsError {
        identity: Rc::new(()),
        name: "RangeError".to_owned(),
        message: format!(
            "The value of \"{}\" is out of range. It must be >= {} and <= {}. Received {}",
            value_name.unwrap_or("offset"),
            usize::from(value_name.is_some()),
            format_number(length),
            bytes_received_number(value)
        ),
        code: Some("ERR_OUT_OF_RANGE".to_owned()),
        cause: None,
        dom: None,
    })
}

fn bytes_num_offset(bytes: &JsBytes<u8>, offset: f64, width: usize) -> usize {
    let capacity = bytes.with(|data| data.length as f64) - width as f64;
    if offset.floor() != offset || capacity < 0.0 || offset < 0.0 || offset > capacity {
        bytes_bounds_error(offset, capacity, None);
    }
    offset as usize
}

fn bytes_check_int(
    bytes: &JsBytes<u8>,
    value: f64,
    offset: f64,
    width: usize,
    signed: bool,
) -> usize {
    let exponent = width * 8 - usize::from(signed);
    let limit = 2_f64.powi(exponent as i32);
    let (minimum, maximum) = if signed {
        (-limit, limit - 1.0)
    } else {
        (0.0, limit - 1.0)
    };
    if value > maximum || value < minimum {
        let requirement = if width > 4 {
            if signed {
                format!(">= -(2 ** {exponent}) and < 2 ** {exponent}")
            } else {
                format!(">= 0 and < 2 ** {exponent}")
            }
        } else {
            format!(
                ">= {} and <= {}",
                format_number(minimum),
                format_number(maximum)
            )
        };
        throw_value(JsError {
            identity: Rc::new(()),
            name: "RangeError".to_owned(),
            message: format!(
                "The value of \"value\" is out of range. It must be {requirement}. Received {}",
                bytes_received_number(value)
            ),
            code: Some("ERR_OUT_OF_RANGE".to_owned()),
            cause: None,
            dom: None,
        });
    }
    bytes_num_offset(bytes, offset, width)
}

fn bytes_read_unsigned(
    bytes: &JsBytes<u8>,
    offset: usize,
    width: usize,
    little_endian: bool,
) -> u64 {
    let mut value = 0_u64;
    for index in 0..width {
        let source = if little_endian {
            index
        } else {
            width - 1 - index
        };
        value |= u64::from(bytes_u8_at(bytes, offset + source)) << (8 * index);
    }
    value
}

fn bytes_write_unsigned(
    bytes: &JsBytes<u8>,
    offset: usize,
    width: usize,
    little_endian: bool,
    value: u64,
) {
    for index in 0..width {
        let target = if little_endian {
            index
        } else {
            width - 1 - index
        };
        bytes_u8_set_at(bytes, offset + target, (value >> (8 * index)) as u8);
    }
}

pub fn bytes_read_u64(bytes: &JsBytes<u8>, offset: f64, little_endian: bool) -> u64 {
    let offset = bytes_num_offset(bytes, offset, 8);
    bytes_read_unsigned(bytes, offset, 8, little_endian)
}

pub fn bytes_write_u64(bytes: &JsBytes<u8>, offset: f64, little_endian: bool, value: u64) -> f64 {
    let offset = bytes_num_offset(bytes, offset, 8);
    bytes_write_unsigned(bytes, offset, 8, little_endian, value);
    (offset + 8) as f64
}

pub fn data_view_read_u64(bytes: &JsBytes<u8>, offset: f64, little_endian: bool) -> u64 {
    let offset = data_view_offset(bytes, offset, 8);
    bytes_read_unsigned(bytes, offset, 8, little_endian)
}

pub fn data_view_write_u64(bytes: &JsBytes<u8>, offset: f64, little_endian: bool, value: u64) {
    let offset = data_view_offset(bytes, offset, 8);
    bytes_write_unsigned(bytes, offset, 8, little_endian, value);
}

pub fn bytes_read_num(bytes: &JsBytes<u8>, kind: &str, offset: f64) -> f64 {
    let width = bytes_num_width(kind);
    let offset = bytes_num_offset(bytes, offset, width);
    let input: Vec<u8> = (0..width)
        .map(|index| bytes_u8_at(bytes, offset + index))
        .collect();
    match kind {
        "u8" => f64::from(input[0]),
        "i8" => f64::from(input[0] as i8),
        "u16be" => f64::from(u16::from_be_bytes([input[0], input[1]])),
        "u16le" => f64::from(u16::from_le_bytes([input[0], input[1]])),
        "i16be" => f64::from(i16::from_be_bytes([input[0], input[1]])),
        "i16le" => f64::from(i16::from_le_bytes([input[0], input[1]])),
        "u32be" => f64::from(u32::from_be_bytes(input.try_into().expect("four bytes"))),
        "u32le" => f64::from(u32::from_le_bytes(input.try_into().expect("four bytes"))),
        "i32be" => f64::from(i32::from_be_bytes(input.try_into().expect("four bytes"))),
        "i32le" => f64::from(i32::from_le_bytes(input.try_into().expect("four bytes"))),
        "f32be" => f64::from(f32::from_be_bytes(input.try_into().expect("four bytes"))),
        "f32le" => f64::from(f32::from_le_bytes(input.try_into().expect("four bytes"))),
        "f64be" => f64::from_be_bytes(input.try_into().expect("eight bytes")),
        "f64le" => f64::from_le_bytes(input.try_into().expect("eight bytes")),
        _ => unreachable!(),
    }
}

pub fn bytes_write_num(bytes: &JsBytes<u8>, kind: &str, value: f64, offset: f64) -> f64 {
    let width = bytes_num_width(kind);
    let integer = !matches!(kind, "f32be" | "f32le" | "f64be" | "f64le");
    let signed = matches!(kind, "i8" | "i16be" | "i16le" | "i32be" | "i32le");
    let offset = if integer {
        bytes_check_int(bytes, value, offset, width, signed)
    } else {
        bytes_num_offset(bytes, offset, width)
    };
    let bits = match kind {
        "u8" | "u16be" | "u16le" | "u32be" | "u32le" | "i8" | "i16be" | "i16le" | "i32be"
        | "i32le" => (if value.is_nan() {
            0
        } else {
            value.trunc() as i64
        } as u64)
            .to_be_bytes(),
        "f32be" | "f32le" => u64::from((value as f32).to_bits()).to_be_bytes(),
        "f64be" | "f64le" => value.to_bits().to_be_bytes(),
        _ => unreachable!(),
    };
    let source = &bits[8 - width..];
    if kind.ends_with("le") {
        for (index, source) in source.iter().rev().enumerate() {
            bytes_u8_set_at(bytes, offset + index, *source);
        }
    } else {
        for (index, source) in source.iter().enumerate() {
            bytes_u8_set_at(bytes, offset + index, *source);
        }
    }
    (offset + width) as f64
}

fn bytes_num_var_kind(kind: &str) -> (bool, bool) {
    match kind {
        "ube" => (false, false),
        "ule" => (false, true),
        "ibe" => (true, false),
        "ile" => (true, true),
        _ => panic!("js-rust: invalid variable-width bytes numeric kind"),
    }
}

fn bytes_num_var_width(byte_length: f64) -> usize {
    if byte_length.floor() != byte_length || !(1.0..=6.0).contains(&byte_length) {
        bytes_bounds_error(byte_length, 6.0, Some("byteLength"));
    }
    byte_length as usize
}

pub fn bytes_read_num_var(bytes: &JsBytes<u8>, kind: &str, offset: f64, byte_length: f64) -> f64 {
    let width = bytes_num_var_width(byte_length);
    let offset = bytes_num_offset(bytes, offset, width);
    let (signed, little_endian) = bytes_num_var_kind(kind);
    let value = bytes_read_unsigned(bytes, offset, width, little_endian);
    if signed && value & (1_u64 << (width * 8 - 1)) != 0 {
        (value as i64 - (1_i64 << (width * 8))) as f64
    } else {
        value as f64
    }
}

pub fn bytes_write_num_var(
    bytes: &JsBytes<u8>,
    kind: &str,
    value: f64,
    offset: f64,
    byte_length: f64,
) -> f64 {
    let width = bytes_num_var_width(byte_length);
    let (signed, little_endian) = bytes_num_var_kind(kind);
    let offset = bytes_check_int(bytes, value, offset, width, signed);
    let value = if value.is_nan() {
        0
    } else {
        value.trunc() as i64
    } as u64;
    bytes_write_unsigned(bytes, offset, width, little_endian, value);
    (offset + width) as f64
}

/// Buffer's unsafe allocation permits unspecified contents. Rust keeps them
/// initialized without exposing uninitialized memory or a JavaScript engine.
pub fn buffer_alloc(size: f64) -> JsBytes<u8> {
    if !size.is_finite() || !(0.0..=9_007_199_254_740_991.0).contains(&size) {
        throw_value(JsError {
            identity: Rc::new(()),
            name: "RangeError".to_owned(),
            message: format!(
                "The value of \"size\" is out of range. It must be >= 0 && <= 9007199254740991. Received {}",
                bytes_received_number(size)
            ),
            code: Some("ERR_OUT_OF_RANGE".to_owned()),
            cause: None,
            dom: None,
        });
    }
    let count = size.trunc() as usize;
    let mut storage = Vec::new();
    if storage.try_reserve_exact(count).is_err() {
        throw_range_error("Array buffer allocation failed".to_owned());
    }
    storage.resize(count, 0);
    Gc::new(BytesData {
        extension: None,
        storage: Rc::new(RefCell::new(storage)),
        backing: None,
        offset: 0,
        length: count,
        buffer: true,
    })
}

pub fn bytes_is_buffer(bytes: &JsBytes<u8>) -> bool {
    bytes.with(|data| data.buffer)
}

pub fn bytes_slice_method(bytes: &JsBytes<u8>, start: f64, end: f64) -> JsBytes<u8> {
    bytes_slice(bytes, start, end, bytes_is_buffer(bytes))
}

pub fn bytes_source_offset(bytes: &JsBytes<u8>) -> f64 {
    bytes_byte_offset(bytes)
}

#[cfg(test)]
mod buffer_allocation_tests {
    use super::*;
    #[test]
    fn string_factories_normalize_encodings_and_keep_buffer_brands() {
        let value = buffer_from_string(&string("ab"), &string("UTF-16LE"));
        assert!(bytes_is_buffer(&value));
        assert_eq!(bytes_join(&value, &string(",")).as_ref(), "97,0,98,0");
        let empty_encoding = buffer_from_string(&string("é"), &string(""));
        assert_eq!(
            bytes_join(&empty_encoding, &string(",")).as_ref(),
            "195,169"
        );
        assert!(bytes_is_buffer(&empty_encoding));
        let empty = buffer_from_string(&string(""), &string("utf8"));
        assert!(bytes_is_buffer(&empty));
        assert!(!empty.ptr_eq(&buffer_from_string(&string(""), &string("utf8"))));
    }
    #[test]
    fn buffer_view_copies_keep_brand_without_sharing_storage() {
        let plain = bytes_from_array::<u8>(&array_new(vec![65.0, 66.0]));
        let copy = buffer_from_bytes(&plain);
        assert!(!bytes_is_buffer(&plain));
        assert!(bytes_is_buffer(&copy));
        bytes_set(&plain, 0.0, 90.0);
        assert_eq!(bytes_get(&copy, 0.0), 65.0);
        let second = buffer_from_bytes(&copy);
        bytes_set(&copy, 1.0, 91.0);
        assert!(bytes_is_buffer(&second));
        assert_eq!(bytes_get(&second, 1.0), 66.0);
        assert!(!bytes_is_buffer(&bytes_copy(&second)));
    }
    #[test]
    fn brands_follow_views_but_not_typed_array_copies() {
        let owner = buffer_alloc(4.0);
        assert!(bytes_is_buffer(&owner));
        bytes_set(&owner, 1.0, 20.0);
        let view = bytes_slice_method(&owner, 1.0, 3.0);
        assert!(bytes_is_buffer(&view));
        bytes_set(&view, 0.0, 91.0);
        assert_eq!(bytes_get(&owner, 1.0), 91.0);
        let copied = bytes_copy(&owner);
        assert!(!bytes_is_buffer(&copied));
        bytes_set(&copied, 1.0, 7.0);
        assert_eq!(bytes_get(&owner, 1.0), 91.0);
        let intrinsic_copy = bytes_slice(&owner, 1.0, 3.0, false);
        assert!(!bytes_is_buffer(&intrinsic_copy));
        let plain = bytes_from_array::<u8>(&array_new(vec![1.0, 2.0]));
        let sliced = bytes_slice_method(&plain, 0.0, 1.0);
        assert!(!bytes_is_buffer(&sliced));
        bytes_set(&sliced, 0.0, 9.0);
        assert_eq!(bytes_get(&plain, 0.0), 1.0);
    }
    #[test]
    fn fresh_buffers_are_initialized_and_do_not_share_owners() {
        let first = buffer_alloc(2.9);
        let second = buffer_alloc(2.0);
        assert_eq!(bytes_len(&first), 2.0);
        assert!(!first.ptr_eq(&second));
        assert_eq!(bytes_join(&first, &string(",")).as_ref(), "0,0");
        bytes_set(&first, 0.0, 99.0);
        assert_eq!(bytes_get(&second, 0.0), 0.0);
        assert!(bytes_is_buffer(&buffer_alloc(-0.0)));
    }
    #[test]
    fn buffer_offsets_address_the_same_backing_store_through_typed_aliases() {
        // Buffer.alloc has its own backing store in Node. A nested slice
        // retains the cumulative offset, but a typed array copy starts at zero.
        let owner = buffer_alloc(8.0);
        let view = bytes_slice_method(&owner, 2.0, 7.0);
        let nested = bytes_slice_method(&view, 3.0, 5.0);
        let copy = bytes_copy(&nested);
        assert_eq!(bytes_source_offset(&owner), 0.0);
        assert_eq!(bytes_source_offset(&view), 2.0);
        assert_eq!(bytes_source_offset(&nested), 5.0);
        assert_eq!(bytes_source_offset(&copy), 0.0);

        let backing = bytes_array_buffer(&nested);
        let offset = bytes_source_offset(&nested);
        let alias = buffer_array_buffer_view(&backing, offset, Some(bytes_len(&nested)));
        bytes_set(&alias, 0.0, 91.0);
        assert_eq!(bytes_get(&owner, 5.0), 91.0);
        assert_eq!(bytes_get(&copy, 0.0), 0.0);

        let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            buffer_array_buffer_view(&backing, offset, Some(4.0));
        }))
        .unwrap_err();
        let caught = caught_from_panic(failure);
        assert_eq!(caught_error_name(&caught).as_ref(), "RangeError");
        assert_eq!(caught_error_message(&caught).as_ref(), "Invalid typed array length: 4");
    }
}

/// `TypedArray.prototype.copyWithin(target, start[, end])` on a byte view:
/// relative indices clamp to the view, the move behaves like memmove, and
/// the receiver is returned.
pub fn bytes_copy_within(
    bytes: &JsBytes<u8>,
    target: f64,
    start: f64,
    has_end: bool,
    end: f64,
) -> JsBytes<u8> {
    let length = bytes.with(|data| data.length);
    let to = bytes_relative_index(target, length, 0);
    let from = bytes_relative_index(start, length, 0);
    let last = if has_end {
        bytes_relative_index(end, length, length)
    } else {
        length
    };
    let count = last.saturating_sub(from).min(length - to);
    if count == 0 {
        return bytes.clone();
    }
    if bytes.with(|data| data.backing.is_some()) {
        // Shared ArrayBuffer views write through their backing model.
        let values = bytes_values(bytes);
        for index in 0..count {
            bytes_set_usize(bytes, to + index, values[from + index].to_number());
        }
    } else {
        bytes.with(|data| {
            let mut storage = data.storage.borrow_mut();
            let window = &mut storage[data.offset..data.offset + data.length];
            window.copy_within(from..from + count, to);
        });
    }
    bytes.clone()
}

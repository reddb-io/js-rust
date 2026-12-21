use unicode_normalization::UnicodeNormalization;

#[track_caller]
fn array_index(index: f64, allow_end: bool, len: usize) -> usize {
    if !index.is_finite() || index < 0.0 || index.fract() != 0.0 || index > usize::MAX as f64 {
        panic!("js-rust: invalid array index");
    }
    let index = index as usize;
    if index > len || (!allow_end && index == len) {
        // A typed slot cannot hold the `undefined` a JavaScript read past the
        // end produces. Raise a catchable TypeError rather than aborting.
        throw_type_error(format!(
            "js-rust: array index {index} is out of bounds for length {len}"
        ));
    }
    index
}

pub fn empty_string() -> JsString {
    JsString::from("")
}

pub fn string<S: JsStringSource + ?Sized>(value: &S) -> JsString {
    value.to_js_string()
}

pub fn string_concat(left: &JsString, right: &JsString) -> JsString {
    let mut result = JsStringBuilder::new();
    result.push_str(left);
    result.push_str(right);
    result.finish()
}

/// ECMAScript's legacy global `escape` (Annex B): `A-Z a-z 0-9 @*_+-./` stay,
/// other UTF-16 units below 256 become `%XX`, the rest `%uXXXX` (uppercase hex).
pub fn string_escape(value: &JsString) -> JsString {
    let mut output = String::new();
    for unit in value.encode_utf16() {
        let keep = matches!(unit, 0x41..=0x5a | 0x61..=0x7a | 0x30..=0x39)
            || matches!(unit, 0x40 | 0x2a | 0x5f | 0x2b | 0x2d | 0x2e | 0x2f);
        if keep {
            output.push(unit as u8 as char);
        } else if unit < 256 {
            output.push_str(&format!("%{unit:02X}"));
        } else {
            output.push_str(&format!("%u{unit:04X}"));
        }
    }
    JsString::from(output.as_str())
}

/// ECMAScript's legacy global `unescape` decodes individual UTF-16 units;
/// unlike decodeURIComponent it neither decodes UTF-8 nor rejects bad escapes.
pub fn string_unescape(value: &JsString) -> JsString {
    fn hex(unit: u16) -> Option<u16> {
        match unit {
            0x30..=0x39 => Some(unit - 0x30),
            0x41..=0x46 => Some(unit - 0x41 + 10),
            0x61..=0x66 => Some(unit - 0x61 + 10),
            _ => None,
        }
    }
    let source = value.encode_utf16().collect::<Vec<_>>();
    let mut output = Vec::with_capacity(source.len());
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'%' as u16 {
            let wide = source.get(index + 1) == Some(&(b'u' as u16));
            let digits = if wide { 4 } else { 2 };
            let start = index + 1 + usize::from(wide);
            if let Some(encoded) = source.get(start..start + digits)
                && let Some(decoded) = encoded.iter().try_fold(0_u16, |value, digit| {
                    hex(*digit).map(|digit| (value << 4) | digit)
                })
            {
                output.push(decoded);
                index = start + digits;
                continue;
            }
        }
        output.push(source[index]);
        index += 1;
    }
    JsString::from_utf16(&output)
}

pub fn string_raw(raw: &JsArray<JsString>, substitutions: &JsArray<JsString>) -> JsString {
    let raw_len = array_len(raw);
    let substitutions_len = array_len(substitutions);
    let mut output = JsStringBuilder::new();
    let mut index = 0.0;
    while index < raw_len {
        output.push_str(&array_get(raw, index));
        if index + 1.0 < raw_len && index < substitutions_len { output.push_str(&array_get(substitutions, index)); }
        index += 1.0;
    }
    output.finish()
}

pub fn string_is_well_formed(value: &JsString) -> bool { value.is_well_formed() }
pub fn string_to_well_formed(value: &JsString) -> JsString {
    if value.is_well_formed() { value.clone() } else { string(value.to_utf8_lossy()) }
}

fn uri_unescaped(byte: u8, keep_reserved: bool) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
        )
        || (keep_reserved
            && matches!(
                byte,
                b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'#'
            ))
}

fn encode_uri(value: &JsString, keep_reserved: bool) -> JsString {
    if !value.is_well_formed() { throw_uri_error("URI malformed".to_owned()); }
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    if value
        .as_bytes()
        .iter()
        .all(|byte| uri_unescaped(*byte, keep_reserved))
    {
        return value.clone();
    }
    let mut encoded = Vec::with_capacity(value.len().saturating_mul(3));
    for byte in value.as_bytes() {
        if uri_unescaped(*byte, keep_reserved) {
            encoded.push(*byte);
        } else {
            encoded.push(b'%');
            encoded.push(HEX[usize::from(byte >> 4)]);
            encoded.push(HEX[usize::from(byte & 0x0f)]);
        }
    }
    JsString::from(String::from_utf8(encoded).expect("URI encoding emits ASCII"))
}

pub fn string_encode_uri_component(value: &JsString) -> JsString {
    encode_uri(value, false)
}

pub fn string_encode_uri(value: &JsString) -> JsString {
    encode_uri(value, true)
}

fn uri_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn uri_hex_byte(units: &[u16], index: usize) -> Option<u8> {
    if units.get(index) != Some(&u16::from(b'%')) {
        return None;
    }
    let high = uri_hex_nibble(u8::try_from(*units.get(index + 1)?).ok()?)?;
    let low = uri_hex_nibble(u8::try_from(*units.get(index + 2)?).ok()?)?;
    Some((high << 4) | low)
}

fn decode_uri_try(value: &JsString, keep_reserved: bool) -> Option<JsString> {
    let units = value.encode_utf16().collect::<Vec<_>>();
    let mut decoded = Vec::with_capacity(units.len());
    let mut index = 0usize;
    while index < units.len() {
        if units[index] != u16::from(b'%') {
            decoded.push(units[index]);
            index += 1;
            continue;
        }

        let leading = uri_hex_byte(&units, index)?;
        let escape_start = index;
        index += 3;
        if leading < 0x80 {
            if keep_reserved && matches!(leading, b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'#') {
                decoded.extend_from_slice(&units[escape_start..index]);
            } else {
                decoded.push(u16::from(leading));
            }
            continue;
        }

        let (continuations, first_low, first_high) = match leading {
            0xc2..=0xdf => (1, 0x80, 0xbf),
            0xe0 => (2, 0xa0, 0xbf),
            0xe1..=0xec | 0xee..=0xef => (2, 0x80, 0xbf),
            0xed => (2, 0x80, 0x9f),
            0xf0 => (3, 0x90, 0xbf),
            0xf1..=0xf3 => (3, 0x80, 0xbf),
            0xf4 => (3, 0x80, 0x8f),
            _ => return None,
        };
        let mut sequence = vec![leading];
        for continuation_index in 0..continuations {
            let continuation = uri_hex_byte(&units, index)?;
            let valid = if continuation_index == 0 {
                (first_low..=first_high).contains(&continuation)
            } else {
                (0x80..=0xbf).contains(&continuation)
            };
            if !valid {
                return None;
            }
            sequence.push(continuation);
            index += 3;
        }
        decoded.extend(std::str::from_utf8(&sequence).ok()?.encode_utf16());
    }
    Some(JsString::from_utf16(&decoded))
}

pub fn string_decode_uri_component(value: &JsString) -> JsString {
    decode_uri_try(value, false)
        .unwrap_or_else(|| throw_uri_error("URI malformed".to_owned()))
}

pub fn string_decode_uri(value: &JsString) -> JsString {
    decode_uri_try(value, true)
        .unwrap_or_else(|| throw_uri_error("URI malformed".to_owned()))
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn string_atob(value: &JsString) -> JsString {
    // Node 24 `lib/buffer.js` atob: every character is validated before the
    // forgiving-base64 length check, so an out-of-alphabet character or a
    // misplaced `=` reports "Invalid character" ahead of a bad length.
    fn invalid() -> ! {
        throw_dom_exception("InvalidCharacterError", "Invalid character")
    }
    let mut encoded = Vec::new();
    let mut significant = 0usize;
    let mut equals = 0usize;
    for byte in value.bytes() {
        match byte {
            b'\t' | b'\n' | 0x0c | b'\r' | b' ' => {}
            b'=' => {
                significant += 1;
                equals += 1;
                if equals > 2 {
                    invalid();
                }
            }
            byte if base64_value(byte).is_some() => {
                if equals > 0 {
                    invalid();
                }
                significant += 1;
                encoded.push(byte);
            }
            _ => invalid(),
        }
    }
    let mut remainder = significant % 4;
    if remainder == 0 {
        remainder = (significant - equals) % 4;
    } else if equals > 0 {
        invalid();
    }
    if remainder == 1 {
        throw_dom_exception(
            "InvalidCharacterError",
            "The string to be decoded is not correctly encoded.",
        );
    }

    let mut output = String::with_capacity(encoded.len() / 4 * 3);
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in encoded {
        let value = base64_value(byte).expect("validated above");
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(char::from(((accumulator >> bits) & 0xff) as u8));
            accumulator &= if bits == 0 { 0 } else { (1 << bits) - 1 };
        }
    }
    JsString::from(output)
}

pub fn string_btoa(value: &JsString) -> JsString {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut bytes = Vec::with_capacity(value.len());
    for ch in value.chars() {
        let code = u32::from(ch);
        if code > 0xff {
            throw_dom_exception("InvalidCharacterError", "Invalid character");
        }
        bytes.push(code as u8);
    }

    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(*chunk.get(1).unwrap_or(&0));
        let third = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (first << 16) | (second << 8) | third;
        output.push(char::from(ALPHABET[((triple >> 18) & 0x3f) as usize]));
        output.push(char::from(ALPHABET[((triple >> 12) & 0x3f) as usize]));
        output.push(if chunk.len() > 1 {
            char::from(ALPHABET[((triple >> 6) & 0x3f) as usize])
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            char::from(ALPHABET[(triple & 0x3f) as usize])
        } else {
            '='
        });
    }
    JsString::from(output)
}

pub fn string_base64_missing_argument() -> JsString {
    throw_type_error_code(
        "The \"input\" argument must be specified".to_owned(),
        "ERR_MISSING_ARGS",
    )
}

pub fn string_len(value: &JsString) -> f64 {
    value.encode_utf16().count() as f64
}

pub fn string_code_point_at_string(value: &JsString, index: f64) -> JsString {
    let units: Vec<u16> = value.encode_utf16().collect();
    let index = if index.is_nan() { 0.0 } else { index.trunc() };
    if !index.is_finite() || index < 0.0 || index >= units.len() as f64 { return empty_string(); }
    let start = index as usize;
    let end = advance_string_index(&units, start, true).min(units.len());
    string_from_utf16(&units[start..end])
}

/// The string's iteration elements (`[...value]`, `Array.from(value)`): one
/// string per code point, with lone surrogates kept as single units.
pub fn string_code_point_strings(value: &JsString) -> Vec<JsString> {
    let units: Vec<u16> = value.encode_utf16().collect();
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < units.len() {
        let end = advance_string_index(&units, start, true).min(units.len());
        pieces.push(string_from_utf16(&units[start..end]));
        start = end;
    }
    pieces
}

pub fn string_char_at(value: &JsString, index: f64) -> JsString {
    let index = if index.is_nan() { 0.0 } else { index.trunc() };
    if !index.is_finite() || index < 0.0 || index > usize::MAX as f64 { return empty_string(); }
    value.encode_utf16().nth(index as usize).map_or_else(empty_string, |unit| string_from_utf16(&[unit]))
}

pub fn string_at(value: &JsString, index: f64) -> JsString {
    let units: Vec<u16> = value.encode_utf16().collect();
    let relative = if index.is_nan() { 0.0 } else { index.trunc() };
    let absolute = if relative >= 0.0 {
        relative
    } else {
        units.len() as f64 + relative
    };
    if !absolute.is_finite() || absolute < 0.0 || absolute >= units.len() as f64 {
        throw_type_error("expected string, got undefined".to_owned());
    }
    string_from_utf16(&units[absolute as usize..absolute as usize + 1])
}

pub fn string_char_code_at(value: &JsString, index: f64) -> f64 {
    let index = if index.is_nan() { 0.0 } else { index.trunc() };
    if !index.is_finite() || index < 0.0 || index > usize::MAX as f64 {
        return f64::NAN;
    }
    value
        .encode_utf16()
        .nth(index as usize)
        .map_or(f64::NAN, f64::from)
}

/// `String.prototype.codePointAt`: the full CODE POINT at a UTF-16 index
/// (surrogate pairs combine into one number above BMP), NaN out of range —
/// the spec's ToOrdBMP + pair combination over the runtime's well-formed
/// storage.
pub fn string_code_point_at(value: &JsString, index: f64) -> f64 {
    let index = if index.is_nan() { 0.0 } else { index.trunc() };
    if !index.is_finite() || index < 0.0 || index > usize::MAX as f64 {
        return f64::NAN;
    }
    let index = index as usize;
    let units: Vec<u16> = value.encode_utf16().collect();
    let first = match units.get(index) {
        Some(u) => *u,
        None => return f64::NAN,
    };
    if !(0xd800..=0xdbff).contains(&first) {
        return f64::from(first);
    }
    match units.get(index + 1) {
        Some(second) if (0xdc00..=0xdfff).contains(second) => {
            65536.0 + ((f64::from(first) - 55296.0) * 1024.0) + (f64::from(*second) - 56320.0)
        }
        _ => f64::from(first),
    }
}

fn relative_string_index(index: f64, len: usize) -> usize {
    let index = if index.is_nan() { 0.0 } else { index.trunc() };
    if index == f64::NEG_INFINITY {
        return 0;
    }
    if index == f64::INFINITY {
        return len;
    }
    if index < 0.0 {
        (len as f64 + index).clamp(0.0, len as f64) as usize
    } else {
        index.clamp(0.0, len as f64) as usize
    }
}

pub fn string_index_of(value: &JsString, search: &JsString, from_index: f64) -> f64 {
    let haystack: Vec<u16> = value.encode_utf16().collect();
    let needle: Vec<u16> = search.encode_utf16().collect();
    let start = if from_index.is_nan() {
        0
    } else if from_index == f64::INFINITY {
        haystack.len()
    } else {
        from_index.trunc().clamp(0.0, haystack.len() as f64) as usize
    };
    if needle.is_empty() {
        return start as f64;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map_or(-1.0, |index| (start + index) as f64)
}

/// Deterministic native comparison for the no-locale `localeCompare` subset.
/// ECMAScript only specifies the sign of the result. Comparing UTF-16 units
/// matches ordinary filename ordering used by native compiler workloads while
/// avoiding a platform locale dependency.
pub fn string_locale_compare(value: &JsString, other: &JsString) -> f64 {
    use std::cmp::Ordering;
    match value.encode_utf16().cmp(other.encode_utf16()) {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    }
}

pub fn string_last_index_of(value: &JsString, search: &JsString, position: f64) -> f64 {
    let haystack: Vec<u16> = value.encode_utf16().collect();
    let needle: Vec<u16> = search.encode_utf16().collect();
    let position = if position.is_nan() || position == f64::INFINITY {
        haystack.len()
    } else {
        position.trunc().clamp(0.0, haystack.len() as f64) as usize
    };
    if needle.is_empty() {
        return position as f64;
    }
    let Some(last_start) = haystack.len().checked_sub(needle.len()) else {
        return -1.0;
    };
    haystack
        .windows(needle.len())
        .take(position.min(last_start) + 1)
        .rposition(|window| window == needle)
        .map_or(-1.0, |index| index as f64)
}

pub fn string_compare_utf16(left: &JsString, right: &JsString) -> i32 {
    use std::cmp::Ordering;

    match left.encode_utf16().cmp(right.encode_utf16()) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

pub fn string_substring(value: &JsString, start: f64, end: f64) -> JsString {
    let units: Vec<u16> = value.encode_utf16().collect();
    let clamp = |index: f64| {
        if index.is_nan() || index <= 0.0 {
            0
        } else if index == f64::INFINITY {
            units.len()
        } else {
            index.trunc().min(units.len() as f64) as usize
        }
    };
    let mut start = clamp(start);
    let mut end = clamp(end);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    string_from_utf16(&units[start..end])
}

pub fn string_substr(value: &JsString, start: f64, length: f64) -> JsString {
    let units: Vec<u16> = value.encode_utf16().collect();
    let start = relative_string_index(start, units.len());
    let length = if length.is_nan() { 0.0 } else { length.trunc() };
    if length <= 0.0 {
        return empty_string();
    }
    let end = if length == f64::INFINITY {
        units.len()
    } else {
        (start as f64 + length).min(units.len() as f64) as usize
    };
    string_from_utf16(&units[start..end])
}

pub fn string_normalize(value: &JsString, form: &JsString) -> JsString {
    let Some(form) = form.well_formed_utf8() else {
        throw_range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.".to_owned());
    };
    if !matches!(form, "NFC" | "NFD" | "NFKC" | "NFKD") {
        throw_range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.".to_owned());
    }
    let mut output = JsStringBuilder::new();
    let mut run = String::new();
    let flush = |run: &mut String, output: &mut JsStringBuilder| {
        if run.is_empty() {
            return;
        }
        let normalized = match form {
            "NFC" => run.nfc().collect::<String>(),
            "NFD" => run.nfd().collect::<String>(),
            "NFKC" => run.nfkc().collect::<String>(),
            "NFKD" => run.nfkd().collect::<String>(),
            _ => unreachable!(),
        };
        output.push_str(&normalized);
        run.clear();
    };
    for item in char::decode_utf16(value.encode_utf16()) {
        match item {
            Ok(ch) => run.push(ch),
            Err(error) => {
                flush(&mut run, &mut output);
                output.push_unit(error.unpaired_surrogate());
            }
        }
    }
    flush(&mut run, &mut output);
    output.finish()
}

pub fn string_slice(value: &JsString, start: f64, end: f64) -> JsString {
    let units: Vec<u16> = value.encode_utf16().collect();
    let start = relative_string_index(start, units.len());
    let end = relative_string_index(end, units.len());
    if end <= start {
        return empty_string();
    }
    string_from_utf16(&units[start..end])
}

// Node 24's 64-bit ceiling is measured in UTF-16 units, not UTF-8 bytes.
const MAX_STRING_UTF16_LENGTH: f64 = 536_870_888.0;

pub fn string_repeat(value: &JsString, count: f64) -> JsString {
    let integer = if count.is_nan() { 0.0 } else { count.trunc() };
    if !integer.is_finite() || integer < 0.0 {
        throw_range_error(format!("Invalid count value: {}", format_number(count)));
    }
    if integer == 0.0 || value.is_empty() {
        return empty_string();
    }
    // The pinned 64-bit Node runtime exposes this UTF-16 code-unit ceiling
    // as buffer.constants.MAX_STRING_LENGTH. Check before casting/allocating.
    let length = value.encode_utf16().count() as f64;
    if integer > MAX_STRING_UTF16_LENGTH / length {
        throw_range_error("Invalid string length".to_owned());
    }
    let count = integer as usize;
    if let Some(text) = value.well_formed_utf8() {
        JsString::from(text.repeat(count))
    } else {
        JsString::from_utf16(&value.encode_utf16().collect::<Vec<_>>().repeat(count))
    }
}

fn string_pad(value: &JsString, max_length: f64, fill: &JsString, at_start: bool) -> JsString {
    let target = if max_length.is_nan() {
        0.0
    } else {
        max_length.trunc()
    };
    let value_units: Vec<u16> = value.encode_utf16().collect();
    if target <= value_units.len() as f64 || fill.is_empty() {
        return value.clone();
    }
    if !target.is_finite() || target > MAX_STRING_UTF16_LENGTH {
        throw_range_error("Invalid string length".to_owned());
    }
    let target = target as usize;
    let fill_units: Vec<u16> = fill.encode_utf16().collect();
    let pad_length = target - value_units.len();
    let mut padded = Vec::with_capacity(target);
    let append_padding = |output: &mut Vec<u16>| {
        output.extend(fill_units.iter().copied().cycle().take(pad_length));
    };
    if at_start {
        append_padding(&mut padded);
        padded.extend_from_slice(&value_units);
    } else {
        padded.extend_from_slice(&value_units);
        append_padding(&mut padded);
    }
    string_from_utf16(&padded)
}

pub fn string_pad_start(value: &JsString, max_length: f64, fill: &JsString) -> JsString {
    string_pad(value, max_length, fill, true)
}

pub fn string_pad_end(value: &JsString, max_length: f64, fill: &JsString) -> JsString {
    string_pad(value, max_length, fill, false)
}

fn append_string_substitution(
    output: &mut Vec<u16>,
    source: &[u16],
    matched: &[u16],
    position: usize,
    replacement: &[u16],
) {
    let mut index = 0usize;
    while index < replacement.len() {
        if replacement[index] != u16::from(b'$') || index + 1 == replacement.len() {
            output.push(replacement[index]);
            index += 1;
            continue;
        }
        match replacement[index + 1] {
            next if next == u16::from(b'$') => output.push(u16::from(b'$')),
            next if next == u16::from(b'&') => output.extend_from_slice(matched),
            next if next == u16::from(b'`') => output.extend_from_slice(&source[..position]),
            next if next == u16::from(b'\'') => {
                output.extend_from_slice(&source[position + matched.len()..]);
            }
            _ => {
                // With no captures or named captures, $n and $<name>
                // remain literal. Consume only '$'; the next unit is
                // handled by the following iteration.
                output.push(u16::from(b'$'));
                index += 1;
                continue;
            }
        }
        index += 2;
    }
}

fn string_find_units(source: &[u16], search: &[u16], start: usize) -> Option<usize> {
    if start > source.len() {
        return None;
    }
    if search.is_empty() {
        return Some(start);
    }
    source[start..]
        .windows(search.len())
        .position(|window| window == search)
        .map(|position| start + position)
}

pub fn string_replace(value: &JsString, search: &JsString, replacement: &JsString) -> JsString {
    let source: Vec<u16> = value.encode_utf16().collect();
    let needle: Vec<u16> = search.encode_utf16().collect();
    let template: Vec<u16> = replacement.encode_utf16().collect();
    let Some(position) = string_find_units(&source, &needle, 0) else {
        return value.clone();
    };
    let mut output = Vec::with_capacity(source.len().saturating_add(template.len()));
    output.extend_from_slice(&source[..position]);
    append_string_substitution(&mut output, &source, &needle, position, &template);
    output.extend_from_slice(&source[position + needle.len()..]);
    string_from_utf16(&output)
}

pub fn string_replace_all(value: &JsString, search: &JsString, replacement: &JsString) -> JsString {
    let source: Vec<u16> = value.encode_utf16().collect();
    let needle: Vec<u16> = search.encode_utf16().collect();
    let template: Vec<u16> = replacement.encode_utf16().collect();
    let advance = needle.len().max(1);
    let mut output = Vec::with_capacity(source.len());
    let mut end_of_last_match = 0usize;
    let mut search_from = 0usize;
    let mut matched_any = false;
    while let Some(position) = string_find_units(&source, &needle, search_from) {
        matched_any = true;
        output.extend_from_slice(&source[end_of_last_match..position]);
        append_string_substitution(&mut output, &source, &needle, position, &template);
        end_of_last_match = position + needle.len();
        if position == source.len() {
            break;
        }
        search_from = position + advance;
    }
    if !matched_any {
        return value.clone();
    }
    output.extend_from_slice(&source[end_of_last_match..]);
    string_from_utf16(&output)
}

pub fn string_to_lower_case(value: &JsString) -> JsString {
    string_change_case(value, false)
}

pub fn string_to_upper_case(value: &JsString) -> JsString {
    string_change_case(value, true)
}

fn javascript_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

pub fn string_trim(value: &JsString) -> JsString {
    string_trim_units(value, true, true)
}

pub fn string_trim_start(value: &JsString) -> JsString {
    string_trim_units(value, true, false)
}

pub fn string_trim_end(value: &JsString) -> JsString {
    string_trim_units(value, false, true)
}

pub fn string_split(value: &JsString, separator: &JsString, limit: f64) -> JsArray<JsString> {
    let limit = to_uint32(limit) as usize;
    if limit == 0 { return array_new(Vec::new()); }
    let units: Vec<u16> = value.encode_utf16().collect();
    let sep: Vec<u16> = separator.encode_utf16().collect();
    if sep.is_empty() {
        return array_new(units.iter().take(limit).map(|unit| string_from_utf16(&[*unit])).collect());
    }
    let mut parts = Vec::new();
    let mut start = 0;
    while let Some(offset) = units[start..].windows(sep.len()).position(|part| part == sep) {
        let end = start + offset;
        parts.push(string_from_utf16(&units[start..end]));
        if parts.len() == limit { return array_new(parts); }
        start = end + sep.len();
    }
    parts.push(string_from_utf16(&units[start..]));
    array_new(parts)
}

const SELF_REEXEC_MARKER: &str = "\u{1f}js-rust-self-reexec";

thread_local! {
    static PROCESS_ENTRY_SCRIPT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Record the canonical path of the program's entry module. Like
/// `node <entry>`, `process.argv[1]` then names that module, so the
/// `import.meta.url === pathToFileURL(process.argv[1]).href` main-module
/// idiom holds for the entry module only.
pub fn process_set_entry_script(path: &str) {
    PROCESS_ENTRY_SCRIPT.with(|slot| *slot.borrow_mut() = Some(path.to_owned()));
    PROCESS_ARGV.with(|slot| *slot.borrow_mut() = None);
}

fn process_entry_script() -> Option<String> {
    PROCESS_ENTRY_SCRIPT.with(|slot| slot.borrow().clone())
}

pub fn process_argv() -> JsArray<JsString> {
    PROCESS_ARGV.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(argv) = slot.as_ref() {
            return argv.clone();
        }
        let mut native = std::env::args();
        let executable = native.next().unwrap_or_else(|| "js-rust".to_owned());
        let first = native.next();
        let default_script = process_entry_script().unwrap_or_else(|| executable.clone());
        let script = if first.as_deref() == Some(SELF_REEXEC_MARKER) {
            native.next().unwrap_or(default_script)
        } else {
            default_script
        };
        let mut values = vec![JsString::from(executable.as_str()), JsString::from(script.as_str())];
        if let Some(first) = first.filter(|value| value != SELF_REEXEC_MARKER) {
            values.push(JsString::from(first));
        }
        values.extend(native.map(JsString::from));
        let argv = array_new(values);
        *slot = Some(argv.clone());
        argv
    })
}

pub fn process_platform() -> JsString {
    string(if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "linux"
    })
}

pub fn process_cwd() -> JsString {
    let cwd = std::env::current_dir()
        .unwrap_or_else(|_| trap_other("js-rust: process.cwd() failed\n".to_owned()));
    JsString::from(cwd.to_string_lossy().as_ref())
}

pub fn process_chdir(path: &JsString) {
    if let Err(error) = std::env::set_current_dir(path.to_utf8_lossy()) {
        // Node includes both the unchanged working directory and the
        // requested destination in a failed chdir diagnostic.
        if let Ok(from) = std::env::current_dir() {
            throw_fs_error2(
                "chdir",
                &JsString::from(from.to_string_lossy().as_ref()),
                path,
                error,
            );
        }
        throw_fs_error("chdir", path, error);
    }
}

#[cfg(all(not(windows), not(target_os = "wasi")))]
pub fn process_umask(mask: f64) -> f64 {
    use rustix::fs::{Mode, RawMode};

    let read_only = mask < 0.0;
    let raw_mode: RawMode = if read_only { 0 } else { mask as RawMode };
    let next = Mode::from_raw_mode(raw_mode);
    let previous = rustix::process::umask(next);
    if read_only {
        rustix::process::umask(previous);
    }
    f64::from(previous.bits())
}

#[cfg(windows)]
static PROCESS_UMASK: Mutex<u32> = Mutex::new(0);

#[cfg(target_os = "wasi")]
static PROCESS_UMASK: Mutex<u32> = Mutex::new(0o22);

#[cfg(any(windows, target_os = "wasi"))]
pub fn process_umask(mask: f64) -> f64 {
    let mut current = PROCESS_UMASK.lock().expect("js-rust: process umask lock poisoned");
    let previous = *current;
    if mask >= 0.0 {
        *current = (mask as u32) & 0o777;
    }
    f64::from(previous)
}

pub fn process_pid() -> f64 {
    f64::from(std::process::id())
}

thread_local! {
    static PROCESS_WARNING_HINTED: Cell<bool> = const { Cell::new(false) };
}

pub fn process_warning_report(
    name: &JsString,
    message: &JsString,
    code: Option<&JsString>,
    detail: Option<&JsString>,
) {
    let _ = std::io::Write::flush(&mut std::io::stdout());
    eprint!("(node:{}) ", std::process::id());
    if let Some(code) = code {
        eprint!("[{code}] ");
    }
    eprint!("{name}: {message}");
    if let Some(detail) = detail {
        eprint!("\n{detail}");
    }
    eprintln!();
    if !PROCESS_WARNING_HINTED.with(|hinted| hinted.replace(true)) {
        // Node names the deprecation-specific trace flag for deprecations.
        let flag = if name.to_utf8_lossy() == "DeprecationWarning" {
            "--trace-deprecation"
        } else {
            "--trace-warnings"
        };
        eprintln!("(Use `node {flag} ...` to show where the warning was created)");
    }
}

pub fn process_exit(code: f64) -> ! {
    process_exit_code_set(code);
    process_exit_default()
}

thread_local! {
    static PROCESS_EXIT_HOOK: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

/// The generated `exit` event dispatcher, run by `process.exit()`.
pub fn process_set_exit_hook(hook: fn()) {
    PROCESS_EXIT_HOOK.with(|slot| slot.set(Some(hook)));
}

pub fn process_exit_default() -> ! {
    use std::io::Write;
    if let Some(hook) = PROCESS_EXIT_HOOK.with(|slot| slot.take()) {
        hook();
    }
    process_exit_begin();
    #[cfg(feature = "island-v8")]
    {
        v8_code_cache_flush();
        v8_trace_summary();
    }
    terminal_finish();
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(process_exit_code())
}

thread_local! {
    static PROCESS_EXIT_CODE: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    static PROCESS_EXITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn process_exit_begin() {
    PROCESS_EXITING.with(|slot| slot.set(true));
}

pub fn process_exiting() -> bool {
    PROCESS_EXITING.with(std::cell::Cell::get)
}

thread_local! {
    static PROCESS_SOURCE_MAPS_ENABLED: Cell<bool> = const { Cell::new(false) };
}

pub fn process_set_source_maps_enabled(enabled: bool) {
    PROCESS_SOURCE_MAPS_ENABLED.set(enabled);
}

pub fn process_source_maps_enabled() -> bool {
    PROCESS_SOURCE_MAPS_ENABLED.get()
}

pub fn process_exit_code_set(code: f64) {
    let requirement = if !code.is_finite() || code.fract() != 0.0 {
        Some("an integer")
    } else if code.abs() > 9_007_199_254_740_991.0 {
        Some(">= -9007199254740991 && <= 9007199254740991")
    } else {
        None
    };
    if let Some(requirement) = requirement {
        throw_range_error_code(
            format!("The value of \"code\" is out of range. It must be {requirement}. Received {}", bytes_received_number(code)),
            "ERR_OUT_OF_RANGE",
        );
    }
    PROCESS_EXIT_CODE.with(|slot| slot.set(Some(to_int32(code))));
}

pub fn process_exit_code() -> i32 {
    PROCESS_EXIT_CODE.with(std::cell::Cell::get).unwrap_or(0)
}

// The public property distinguishes an unset code from an explicit zero.
pub fn process_exit_code_opt() -> Option<f64> {
    PROCESS_EXIT_CODE.with(std::cell::Cell::get).map(f64::from)
}

pub fn process_is_tty(fd: f64) -> bool {
    use std::io::IsTerminal;
    match fd as i32 {
        0 => std::io::stdin().is_terminal(),
        1 => std::io::stdout().is_terminal(),
        2 => std::io::stderr().is_terminal(),
        _ => false,
    }
}

pub fn process_stdin_destroy() {
    stdin_destroy();
}

fn process_status_id(prefix: &str, id_flag: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix(prefix)?
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            })
        })
        .or_else(|| {
            let output = std::process::Command::new("id")
                .arg(id_flag)
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        })
        .unwrap_or(0.0)
}

pub fn process_getuid() -> f64 {
    process_status_id("Uid:", "-u")
}

pub fn process_getgid() -> f64 {
    process_status_id("Gid:", "-g")
}

pub fn process_geteuid() -> f64 {
    #[cfg(all(not(windows), not(target_os = "wasi")))]
    {
        f64::from(rustix::process::geteuid().as_raw())
    }
    #[cfg(any(windows, target_os = "wasi"))]
    {
        unreachable!("effective IDs are not available on this target")
    }
}

pub fn process_getegid() -> f64 {
    #[cfg(all(not(windows), not(target_os = "wasi")))]
    {
        f64::from(rustix::process::getegid().as_raw())
    }
    #[cfg(any(windows, target_os = "wasi"))]
    {
        unreachable!("effective IDs are not available on this target")
    }
}

pub fn process_exec_path() -> JsString {
    JsString::from(
        std::env::current_exe()
            .expect("js-rust: executable path is unavailable")
            .to_string_lossy()
            .as_ref(),
    )
}

pub fn process_arch() -> JsString {
    string(if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86") {
        "ia32"
    } else {
        std::env::consts::ARCH
    })
}

thread_local! {
    static PROCESS_ENV_WRITES: RefCell<Vec<(String, Option<JsString>)>> = const { RefCell::new(Vec::new()) };
}

fn process_env_name_eq(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn process_env_write(name: &JsString, value: Option<JsString>) {
    PROCESS_ENV_WRITES.with(|writes| {
        let mut writes = writes.borrow_mut();
        if let Some((_, stored)) = writes
            .iter_mut()
            .find(|(stored, _)| process_env_name_eq(stored, name))
        {
            *stored = value;
        } else {
            writes.push((name.to_string(), value));
        }
    });
}

pub fn process_env_get(name: &JsString) -> Option<JsString> {
    if let Some(value) = PROCESS_ENV_WRITES.with(|writes| {
        writes
            .borrow()
            .iter()
            .find(|(stored, _)| process_env_name_eq(stored, name))
            .map(|(_, value)| value.clone())
    }) {
        return value;
    }
    std::env::var_os(name.to_utf8_lossy()).map(|value| JsString::from(value.to_string_lossy().as_ref()))
}

pub fn process_env_set(name: &JsString, value: &JsString) {
    if name.contains('\0') || name.contains('=') || value.contains('\0') {
        throw_type_error("process.env names cannot contain '=' or NUL and values cannot contain NUL".into());
    }
    process_env_write(name, Some(value.clone()));
}

pub fn process_env_unset(name: &JsString) {
    process_env_write(name, None);
}

pub fn process_env_pairs() -> JsArray<JsString> {
    PROCESS_ENV_WRITES.with(|writes| {
        let writes = writes.borrow();
        let mut seen = Vec::new();
        let mut pairs = Vec::new();
        for (name, value) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            seen.push(name.clone());
            let value = writes
                .iter()
                .find(|(stored, _)| process_env_name_eq(stored, &name))
                .map_or_else(
                    || Some(JsString::from(value.to_string_lossy().as_ref())),
                    |(_, value)| value.clone(),
                );
            if let Some(value) = value {
                pairs.push(JsString::from(name));
                pairs.push(value);
            }
        }
        for (name, value) in writes.iter() {
            if !seen.iter().any(|seen| process_env_name_eq(seen, name))
                && let Some(value) = value
            {
                pairs.push(JsString::from(name.as_str()));
                pairs.push(value.clone());
            }
        }
        array_new(pairs)
    })
}

pub fn process_env_apply(command: &mut std::process::Command) {
    PROCESS_ENV_WRITES.with(|writes| {
        for (name, value) in writes.borrow().iter() {
            match value {
                Some(value) => command.env(name, value.to_utf8_lossy()),
                None => command.env_remove(name),
            };
        }
    });
}

const NODE_COMPAT_VERSION: &str = "24.0.0";
const NODE_COMPAT_USER_AGENT: &str = "Node.js/24";

pub fn process_versions_node() -> JsString {
    string(target_node_version())
}

/// `require('worker_threads').isMainThread`: native binaries run on their main thread.
pub fn worker_is_main_thread() -> bool {
    true
}

/// `require('worker_threads').threadId` on the main thread.
pub fn worker_thread_id() -> f64 {
    0.0
}

pub fn process_version() -> JsString {
    string(&format!("v{}", target_node_version()))
}

pub fn navigator_user_agent() -> JsString {
    string(NODE_COMPAT_USER_AGENT)
}

pub fn process_versions_openssl() -> JsString {
    string("3.5.5")
}

#[cfg(test)]
mod process_exit_code_tests {
    use super::*;

    #[test]
    fn invalid_exit_code_preserves_state_and_throws_range_error() {
        std::thread::spawn(|| {
            process_exit_code_set(7.0);
            for code in [1.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 9_007_199_254_740_992.0, -9_007_199_254_740_992.0] {
                let payload = std::panic::catch_unwind(|| process_exit_code_set(code))
                    .expect_err("invalid exit code must throw");
                let caught = caught_from_panic(payload);
                assert_eq!(caught_error_name(&caught).as_ref(), "RangeError");
                assert_eq!(caught_error_code(&caught).map(|code| code.to_string()), Some("ERR_OUT_OF_RANGE".to_owned()));
                assert_eq!(process_exit_code_opt(), Some(7.0));
                assert!(!process_exiting());
            }
        })
        .join()
        .expect("exit-code checks must pass");
    }

    #[test]
    fn unset_exit_code_is_distinct_from_explicit_zero() {
        // A fresh thread has independent process state, so this test cannot
        // leave an exit code behind for another runtime test.
        std::thread::spawn(|| {
            assert_eq!(process_exit_code_opt(), None);
            assert_eq!(process_exit_code(), 0);
            process_exit_code_set(0.0);
            assert_eq!(process_exit_code_opt(), Some(0.0));
            assert_eq!(process_exit_code(), 0);
            process_exit_code_set(4_294_967_297.0);
            assert_eq!(process_exit_code_opt(), Some(1.0));
            assert_eq!(process_exit_code(), 1);
            process_exit_code_set(-1.0);
            assert_eq!(process_exit_code_opt(), Some(-1.0));
            assert_eq!(process_exit_code(), -1);
        })
        .join()
        .expect("exit-code checks must pass");
    }
}

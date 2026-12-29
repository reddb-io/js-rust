pub struct RegexData {
    compiled: Rc<regress::Regex>,
    source: JsString,
    flags: JsString,
    unicode: bool,
    ascii_fast_path: bool,
    global: bool,
    sticky: bool,
    named_groups: Vec<(JsString, usize)>,
    last_index: Cell<f64>,
    // Generated binaries own their concrete property value type. Keep
    // per-instance properties off the shared compiled pattern.
    properties: std::cell::OnceCell<Box<dyn std::any::Any>>,
}

fn regex_named_capture_groups(pattern: &str) -> Vec<(JsString, usize)> {
    let bytes = pattern.as_bytes();
    let mut groups = Vec::new();
    let mut capture_index = 0usize;
    let mut in_class = false;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index = (index + 2).min(bytes.len()),
            b']' if in_class => { in_class = false; index += 1; }
            b'[' if !in_class => { in_class = true; index += 1; }
            b'(' if !in_class => {
                if bytes.get(index + 1) != Some(&b'?') {
                    capture_index += 1;
                    index += 1;
                    continue;
                }
                if bytes.get(index + 2) == Some(&b'<') &&
                    !matches!(bytes.get(index + 3), Some(b'=') | Some(b'!'))
                {
                    let start = index + 3;
                    let Some(end) = bytes[start..].iter().position(|byte| *byte == b'>').map(|offset| start + offset) else {
                        return Vec::new();
                    };
                    let Ok(name) = std::str::from_utf8(&bytes[start..end]) else { return Vec::new(); };
                    // Escaped group names need ECMAScript identifier escape
                    // decoding. Keep the runtime claim narrow rather than
                    // exposing a wrongly named property.
                    if name.contains('\\') { return Vec::new(); }
                    capture_index += 1;
                    groups.push((string(name), capture_index));
                    index = end + 1;
                    continue;
                }
                index += 2;
            }
            _ => index += 1,
        }
    }
    groups
}

pub type JsRegex = Rc<RegexData>;

pub fn regex_properties<T: 'static>(regex: &JsRegex, init: impl FnOnce() -> T) -> &T {
    regex
        .properties
        .get_or_init(|| Box::new(init()))
        .downcast_ref()
        .expect("one native property type per regex")
}

fn validate_regex_flags(flags: &str) -> String {
    let mut seen = 0u8;
    for flag in flags.chars() {
        let bit = match flag {
            'd' => 1 << 0,
            'g' => 1 << 1,
            'i' => 1 << 2,
            'm' => 1 << 3,
            's' => 1 << 4,
            'u' => 1 << 5,
            'v' => 1 << 6,
            'y' => 1 << 7,
            _ => throw_syntax_error_trap(format!(
                "Invalid flags supplied to RegExp constructor '{flags}'"
            )),
        };
        if seen & bit != 0 {
            throw_syntax_error_trap(format!(
                "Invalid flags supplied to RegExp constructor '{flags}'"
            ));
        }
        seen |= bit;
    }
    if seen & (1 << 5) != 0 && seen & (1 << 6) != 0 {
        throw_syntax_error_trap(format!(
            "Invalid flags supplied to RegExp constructor '{flags}'"
        ));
    }

    "dgimsuvy"
        .chars()
        .enumerate()
        .filter_map(|(index, flag)| (seen & (1 << index) != 0).then_some(flag))
        .collect()
}

// Compiled patterns are immutable. LastIndex and observable object identity
// belong to the JS wrapper, including for two evaluations of one literal.
const REGEX_CACHE_SLOTS: usize = 64;
struct CachedRegex {
    source: JsString,
    flags: JsString,
    compiled: Rc<regress::Regex>,
    ascii_fast_path: bool,
    named_groups: Vec<(JsString, usize)>,
}
thread_local! {
    static REGEX_PROGRAMS: RefCell<[Option<CachedRegex>; REGEX_CACHE_SLOTS]> =
        const { RefCell::new([const { None }; REGEX_CACHE_SLOTS]) };
}

impl CachedRegex {
    fn instantiate(&self) -> JsRegex {
        Rc::new(RegexData {
            compiled: self.compiled.clone(),
            source: self.source.clone(),
            flags: self.flags.clone(),
            unicode: self.flags.contains('u') || self.flags.contains('v'),
            ascii_fast_path: self.ascii_fast_path,
            global: self.flags.contains('g'),
            sticky: self.flags.contains('y'),
            named_groups: self.named_groups.clone(),
            last_index: Cell::new(0.0),
            properties: std::cell::OnceCell::new(),
        })
    }
}

pub fn regex_new<S: JsStringSource + ?Sized>(pattern: &S, flags: &str) -> JsRegex {
    let flags = validate_regex_flags(flags);
    let pattern = pattern.to_js_string();
    let source = if pattern.is_empty() { string("(?:)") } else { pattern };
    // Limit the retained set to short patterns, including dynamic inputs.
    // A collision can only evict a program, never change which pattern runs.
    let cacheable = source.to_utf8_lossy().len() <= 1024;
    let hash = source.stable_hash();
    let slot = (hash ^ (hash >> 32)) as usize % REGEX_CACHE_SLOTS;
    if cacheable && let Some(regex) = REGEX_PROGRAMS.with(|cache| {
        let cache = cache.borrow();
        let entry = cache[slot].as_ref()?;
        (entry.source == source && entry.flags == flags).then(|| entry.instantiate())
    }) {
        return regex;
    }
    // Compile outside of the borrow. Invalid patterns must throw every time.
    let pattern_text = source.to_utf8_lossy();
    let named_groups = regex_named_capture_groups(pattern_text);
    let parsed_flags = regress::Flags::from(flags.as_str());
    let unicode = flags.contains('u') || flags.contains('v');
    // regress's ASCII executor narrows a repeated atom to u8 before checking
    // its minimum count, so even an optional wide character can fail. Unicode
    // case folding can also map non-ASCII letters to ASCII ones.
    let ascii_fast_path = pattern_text.is_ascii()
        && !pattern_text.contains(r"\u")
        && (!unicode || !flags.contains('i'));
    let compiled = if unicode {
        regress::Regex::from_unicode(char::decode_utf16(source.encode_utf16()).map(|unit| match unit { Ok(ch) => u32::from(ch), Err(error) => u32::from(error.unpaired_surrogate()) }), parsed_flags)
    } else {
        regress::Regex::from_unicode(source.encode_utf16().map(u32::from), parsed_flags)
    }
    .unwrap_or_else(|error| throw_syntax_error_trap(error.to_string()));
    let entry = CachedRegex {
        compiled: Rc::new(compiled),
        ascii_fast_path,
        source,
        flags: string(&flags),
        named_groups,
    };
    let result = entry.instantiate();
    if cacheable {
        REGEX_PROGRAMS.with(|cache| cache.borrow_mut()[slot] = Some(entry));
    }
    result
}

fn regex_find(
    regex: &JsRegex,
    units: StringUnits<'_>,
    start: usize,
    sticky: bool,
) -> Option<regress::Match> {
    if start > units.len() { return None; }
    let (matched, start) = match units {
        StringUnits::Ascii(text) if regex.ascii_fast_path => {
            (regex.compiled.find_from_ascii(text, start).next(), start)
        }
        StringUnits::Ascii(text) => {
            let units = text.encode_utf16().collect::<Vec<_>>();
            (regex.compiled.find_from_utf16(&units, start).next(), start)
        }
        // ECMAScript's Unicode matcher starts at the code point containing
        // lastIndex, including when lastIndex names its trailing surrogate.
        StringUnits::Wide(units) if regex.unicode => {
            let start = if start > 0 && start < units.len()
                && (0xdc00..=0xdfff).contains(&units[start])
                && (0xd800..=0xdbff).contains(&units[start - 1]) { start - 1 } else { start };
            (regex.compiled.find_from_utf16(units, start).next(), start)
        }
        StringUnits::Wide(units) => (regex.compiled.find_from_ucs2(units, start).next(), start),
    };
    matched.filter(|matched| !sticky || matched.start() == start)
}

fn advance_string_index(units: StringUnits<'_>, index: usize, unicode: bool) -> usize {
    if unicode
        && let StringUnits::Wide(units) = units
        && let (Some(first), Some(second)) = (units.get(index), units.get(index.saturating_add(1)))
        && (0xd800..=0xdbff).contains(first)
        && (0xdc00..=0xdfff).contains(second)
    {
        return index + 2;
    }
    index.saturating_add(1)
}

pub fn string_from_utf16(units: &[u16]) -> JsString {
    JsString::from_utf16(units)
}

pub fn string_from_char_codes(codes: &JsArray<f64>) -> JsString {
    let units = (0..array_len(codes) as usize)
        .map(|index| to_uint32(array_get(codes, index as f64)) as u16)
        .collect::<Vec<_>>();
    string_from_utf16(&units)
}

pub fn string_from_code_points(codes: &JsArray<f64>) -> JsString {
    let mut units = Vec::with_capacity(array_len(codes) as usize);
    for index in 0..array_len(codes) as usize {
        let value = array_get(codes, index as f64);
        if !value.is_finite() || value.fract() != 0.0 || !(0.0..=0x10ffff as f64).contains(&value) {
            throw_range_error(format!("Invalid code point {}", format_number(value)));
        }
        let point = value as u32;
        if point <= 0xffff {
            units.push(point as u16);
        } else {
            let astral = point - 0x10000;
            units.push(0xd800 | (astral >> 10) as u16);
            units.push(0xdc00 | (astral & 0x3ff) as u16);
        }
    }
    string_from_utf16(&units)
}

pub fn string_from_char_code_bytes<T: ByteElement>(codes: &JsBytes<T>) -> JsString {
    let units = (0..bytes_len(codes) as usize)
        .map(|index| to_uint32(bytes_get(codes, index as f64)) as u16)
        .collect::<Vec<_>>();
    string_from_utf16(&units)
}

pub fn regex_test(regex: &JsRegex, text: &JsString) -> bool {
    let units = text.units();
    let stateful = regex.global || regex.sticky;
    let start = if stateful { regex_start_index(regex) } else { 0 };
    let found = regex_find(regex, units, start, regex.sticky);
    if stateful {
        regex
            .last_index
            .set(found.as_ref().map_or(0.0, |matched| matched.end() as f64));
    }
    found.is_some()
}

pub fn regex_hits(regex: &JsRegex, text: &JsString) -> bool {
    let units = text.units();
    regex_find(regex, units, 0, false).is_some()
}

fn regex_named_group_values(units: StringUnits<'_>, matched: &regress::Match) -> Vec<(JsString, Option<JsString>)> {
    let mut groups = Vec::new();
    for (name, capture) in matched.named_groups() {
        let text = capture.map(|range| units.string(range));
        // Duplicate names in disjoint alternatives share one property.
        if let Some((_, value)) = groups.iter_mut().find(|(key, _)| key == name) {
            if text.is_some() {
                *value = text;
            }
        } else {
            groups.push((string(name), text));
        }
    }
    groups
}

fn regex_match_row<T: ArrayElement>(
    units: StringUnits<'_>,
    matched: &regress::Match,
    capture: &impl Fn(Option<JsString>) -> T,
) -> JsArray<T> {
    let mut values = Vec::with_capacity(matched.captures.len() + 1);
    values.push(capture(Some(units.string(matched.range()))));
    for group in &matched.captures {
        values.push(capture(
            group
                .as_ref()
                .map(|range| units.string(range.clone())),
        ));
    }
    array_new(values)
}

pub fn regex_match<T: ArrayElement>(
    subject: &JsString,
    regex: &JsRegex,
    capture: impl Fn(Option<JsString>) -> T,
) -> Option<JsArray<T>> {
    let units = subject.units();
    if regex.global {
        regex.last_index.set(0.0);
        let mut values = Vec::new();
        let mut position = 0usize;
        while position <= units.len() {
            let Some(matched) = regex_find(regex, units, position, regex.sticky) else {
                break;
            };
            let start = matched.start();
            let end = matched.end();
            values.push(capture(Some(units.string(matched.range()))));
            position = if start == end {
                advance_string_index(units, end, regex.unicode)
            } else {
                end
            };
        }
        regex.last_index.set(0.0);
        return (!values.is_empty()).then(|| array_new(values));
    }
    let start = if regex.sticky {
        regex_start_index(regex)
    } else {
        0
    };
    let matched = regex_find(regex, units, start, regex.sticky);
    if regex.sticky {
        regex
            .last_index
            .set(matched.as_ref().map_or(0.0, |matched| matched.end() as f64));
    }
    matched.map(|matched| {
        let row = regex_match_row(units, &matched, &capture);
        array_set_regex_metadata(
            &row, matched.start() as f64, subject.clone(), regex.named_groups.clone(),
            regex_named_group_values(units, &matched),
        );
        row
    })
}

pub fn regex_search(subject: &JsString, regex: &JsRegex) -> f64 {
    let units = subject.units();
    regex_find(regex, units, 0, regex.sticky).map_or(-1.0, |matched| matched.start() as f64)
}

fn regex_match_all_impl<T: ArrayElement>(
    subject: &JsString,
    regex: &JsRegex,
    indices: Option<&JsArray<f64>>,
    capture: impl Fn(Option<JsString>) -> T,
) -> JsArray<JsArray<T>> {
    if !regex.global {
        throw_type_error(
            "String.prototype.matchAll called with a non-global RegExp argument".to_owned(),
        );
    }
    let units = subject.units();
    let mut rows = Vec::new();
    let mut position = regex_start_index(regex);
    while position <= units.len() {
        let Some(matched) = regex_find(regex, units, position, regex.sticky) else {
            break;
        };
        let start = matched.start();
        let end = matched.end();
        if let Some(indices) = indices {
            array_push(indices, start as f64);
        }
        let row = regex_match_row(units, &matched, &capture);
        array_set_regex_metadata(
            &row, matched.start() as f64, subject.clone(), regex.named_groups.clone(),
            regex_named_group_values(units, &matched),
        );
        rows.push(row);
        position = if start == end {
            advance_string_index(units, end, regex.unicode)
        } else {
            end
        };
    }
    array_new(rows)
}

pub fn regex_match_all<T: ArrayElement>(
    subject: &JsString,
    regex: &JsRegex,
    capture: impl Fn(Option<JsString>) -> T,
) -> JsArray<JsArray<T>> {
    regex_match_all_impl(subject, regex, None, capture)
}

pub fn regex_match_all_into<T: ArrayElement>(
    subject: &JsString,
    regex: &JsRegex,
    indices: &JsArray<f64>,
    capture: impl Fn(Option<JsString>) -> T,
) -> JsArray<JsArray<T>> {
    regex_match_all_impl(subject, regex, Some(indices), capture)
}

fn regex_put_substitution(
    output: &mut JsStringBuilder,
    subject: StringUnits<'_>,
    matched: &regress::Match,
    replacement: &[u16],
) {
    let whole = matched.range();
    let has_named_groups = matched.named_groups().next().is_some();
    let mut index = 0usize;
    while index < replacement.len() {
        if replacement[index] != b'$' as u16 || index + 1 >= replacement.len() {
            output.push_unit(replacement[index]);
            index += 1;
            continue;
        }
        let next = replacement[index + 1];
        if next == b'$' as u16 {
            output.push_unit(b'$' as u16);
            index += 2;
        } else if next == b'&' as u16 {
            output.push_units(subject, whole.clone());
            index += 2;
        } else if next == b'`' as u16 {
            output.push_units(subject, 0..whole.start);
            index += 2;
        } else if next == b'\'' as u16 {
            output.push_units(subject, whole.end..subject.len());
            index += 2;
        } else if (b'0' as u16..=b'9' as u16).contains(&next) {
            let mut group = (next - b'0' as u16) as usize;
            let mut consumed = 2usize;
            if index + 2 < replacement.len() {
                let second = replacement[index + 2];
                if (b'0' as u16..=b'9' as u16).contains(&second) {
                    let two_digit = group * 10 + (second - b'0' as u16) as usize;
                    if (1..=matched.captures.len()).contains(&two_digit) {
                        group = two_digit;
                        consumed = 3;
                    }
                }
            }
            if (1..=matched.captures.len()).contains(&group) {
                if let Some(range) = matched.group(group) {
                    output.push_units(subject, range);
                }
                index += consumed;
            } else {
                output.push_unit(b'$' as u16);
                index += 1;
            }
        } else if next == b'<' as u16 && has_named_groups {
            let mut close = index + 2;
            while close < replacement.len() && replacement[close] != b'>' as u16 {
                close += 1;
            }
            if close == replacement.len() {
                output.push_unit(b'$' as u16);
                index += 1;
                continue;
            }
            let name = String::from_utf16_lossy(&replacement[index + 2..close]);
            if let Some(range) = matched
                .named_groups()
                .find_map(|(candidate, range)| (candidate == name).then_some(range).flatten())
            {
                output.push_units(subject, range);
            }
            index = close + 1;
        } else {
            output.push_unit(b'$' as u16);
            index += 1;
        }
    }
}

fn regex_replace_impl(
    subject: &JsString,
    regex: &JsRegex,
    replacement: &JsString,
    require_global: bool,
) -> JsString {
    if require_global && !regex.global {
        throw_type_error(
            "String.prototype.replaceAll called with a non-global RegExp argument".to_owned(),
        );
    }
    let units = subject.units();
    let replacement_units: Vec<u16> = replacement.encode_utf16().collect();
    let mut output = JsStringBuilder::new();
    let mut next = 0usize;
    let mut position = if regex.sticky && !regex.global {
        regex_start_index(regex)
    } else {
        0
    };
    if regex.global {
        regex.last_index.set(0.0);
    }
    while position <= units.len() {
        let Some(matched) = regex_find(regex, units, position, regex.sticky) else {
            if regex.global || regex.sticky {
                regex.last_index.set(0.0);
            }
            break;
        };
        let range = matched.range();
        if regex.global || regex.sticky {
            regex.last_index.set(range.end as f64);
        }
        output.push_units(units, next..range.start);
        regex_put_substitution(&mut output, units, &matched, &replacement_units);
        next = range.end;
        if !regex.global {
            break;
        }
        position = if range.start == range.end {
            advance_string_index(units, range.end, regex.unicode)
        } else {
            range.end
        };
    }
    if regex.global {
        regex.last_index.set(0.0);
    }
    output.push_units(units, next..units.len());
    output.finish()
}

pub fn regex_replace(subject: &JsString, regex: &JsRegex, replacement: &JsString) -> JsString {
    regex_replace_impl(subject, regex, replacement, false)
}

pub fn regex_replace_all(subject: &JsString, regex: &JsRegex, replacement: &JsString) -> JsString {
    regex_replace_impl(subject, regex, replacement, true)
}

pub fn regex_replace_callback(
    subject: &JsString,
    regex: &JsRegex,
    replacement: Rc<dyn Fn(JsString) -> JsString>,
) -> JsString {
    regex_replace_captures(subject, regex, false, |matched| replacement(matched.matched))
}

include!("regex_replace.rs");

pub fn regex_split(subject: &JsString, regex: &JsRegex, limit: f64) -> JsArray<JsString> {
    regex_split_into(subject, regex, limit, |piece| {
        piece.unwrap_or_else(|| {
            throw_type_error(
                "split() with an unmatched capture needs an undefined-capable result".to_owned(),
            )
        })
    })
}

/// RegExp separators insert every capture, including a present undefined
/// element for a group that did not participate in the match.
pub fn regex_split_into<T: ArrayElement>(
    subject: &JsString,
    regex: &JsRegex,
    limit: f64,
    piece: impl Fn(Option<JsString>) -> T,
) -> JsArray<T> {
    let limit = to_uint32(limit) as usize;
    if limit == 0 {
        return array_new(Vec::new());
    }
    let units = subject.units();
    if units.is_empty() {
        return if regex_find(regex, units, 0, regex.sticky).is_some() {
            array_new(Vec::new())
        } else {
            array_new(vec![piece(Some(empty_string()))])
        };
    }
    let mut pieces = Vec::new();
    let mut previous = 0usize;
    let mut position = 0usize;
    while position < units.len() {
        let Some(matched) = regex_find(regex, units, position, regex.sticky) else {
            if !regex.sticky {
                break;
            }
            position = advance_string_index(units, position, regex.unicode);
            continue;
        };
        let range = matched.range();
        // An unanchored search can find a trailing zero-width match. Split
        // only probes positions strictly before the end of the input.
        if range.start == units.len() {
            break;
        }
        if range.end == previous {
            position = advance_string_index(units, range.start, regex.unicode);
        } else {
            pieces.push(piece(Some(units.string(previous..range.start))));
            if pieces.len() == limit {
                return array_new(pieces);
            }
            for capture in &matched.captures {
                pieces.push(piece(capture.as_ref().map(|range| units.string(range.clone()))));
                if pieces.len() == limit {
                    return array_new(pieces);
                }
            }
            previous = range.end;
            position = previous;
        }
    }
    pieces.push(piece(Some(units.string(previous..units.len()))));
    array_new(pieces)
}

pub fn regex_source(regex: &JsRegex) -> JsString {
    // EscapeRegExpPattern serializes a pattern back into literal syntax.
    // Compilation still uses the original source; only this property changes.
    let mut units = Vec::new();
    let mut escaped = false;
    let mut class_depth = 0usize;
    let unicode_sets = regex.flags.to_utf8_lossy().contains('v');
    for unit in regex.source.encode_utf16() {
        let line = match unit {
            10 => Some("n"),
            13 => Some("r"),
            0x2028 => Some("u2028"),
            0x2029 => Some("u2029"),
            _ => None,
        };
        if let Some(line) = line {
            if !escaped { units.push(u16::from(b'\\')); }
            units.extend(line.encode_utf16());
            escaped = false;
            continue;
        }
        if escaped {
            units.push(unit);
            escaped = false;
            continue;
        }
        match unit {
            92 => escaped = true,
            91 if class_depth == 0 || unicode_sets => class_depth += 1,
            93 => class_depth = class_depth.saturating_sub(1),
            47 if class_depth == 0 => units.push(u16::from(b'\\')),
            _ => {}
        }
        units.push(unit);
    }
    string_from_utf16(&units)
}

pub fn regex_flags(regex: &JsRegex) -> JsString {
    regex.flags.clone()
}

// lastIndex stores the assigned number verbatim. ToLength happens only
// when a stateful operation executes, never when the property is written.
fn regex_start_index(regex: &JsRegex) -> usize {
    let value = regex.last_index.get();
    if value.is_nan() || value <= 0.0 { 0 } else { value.floor().min(9_007_199_254_740_991.0) as usize }
}

pub fn regex_last_index(regex: &JsRegex) -> f64 { regex.last_index.get() }

pub fn regex_set_last_index(regex: &JsRegex, value: f64) {
    regex.last_index.set(value);
}

pub fn regex_exec<T: ArrayElement>(regex: &JsRegex, subject: &JsString,
    capture: impl Fn(Option<JsString>) -> T) -> Option<JsArray<T>> {
    let units = subject.units();
    let stateful = regex.global || regex.sticky;
    let start = if stateful { regex_start_index(regex) } else { 0 };
    let matched = regex_find(regex, units, start, regex.sticky);
    if stateful { regex.last_index.set(matched.as_ref().map_or(0.0, |m| m.end() as f64)); }
    matched.map(|matched| {
        let row = regex_match_row(units, &matched, &capture);
        array_set_regex_metadata(
            &row, matched.start() as f64, subject.clone(), regex.named_groups.clone(),
            regex_named_group_values(units, &matched),
        );
        row
    })
}

pub fn regexp_escape(value: &JsString) -> JsString {
    use std::fmt::Write as _;

    let mut output = String::with_capacity(value.len());
    for (index, ch) in value.chars().enumerate() {
        let code = u32::from(ch);
        let leading_alphanumeric = index == 0 && ch.is_ascii_alphanumeric();
        let syntax = matches!(
            ch,
            '^' | '$'
                | '\\'
                | '.'
                | '*'
                | '+'
                | '?'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '|'
                | '/'
        );
        let control = match ch {
            '\t' => Some('t'),
            '\n' => Some('n'),
            '\u{000b}' => Some('v'),
            '\u{000c}' => Some('f'),
            '\r' => Some('r'),
            _ => None,
        };
        let hex_escaped = matches!(
            ch,
            ',' | '-'
                | '='
                | '<'
                | '>'
                | '#'
                | '&'
                | '!'
                | '%'
                | ':'
                | ';'
                | '@'
                | '~'
                | '\''
                | '`'
                | '"'
                | ' '
                | '\u{00a0}'
                | '\u{1680}'
                | '\u{2000}'
                ..='\u{200a}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{3000}'
                    | '\u{feff}'
        );
        if leading_alphanumeric {
            write!(&mut output, "\\x{code:02x}").expect("writing to String cannot fail");
        } else if syntax {
            output.push('\\');
            output.push(ch);
        } else if let Some(control) = control {
            output.push('\\');
            output.push(control);
        } else if hex_escaped {
            if code < 0x100 {
                write!(&mut output, "\\x{code:02x}").expect("writing to String cannot fail");
            } else {
                write!(&mut output, "\\u{code:04x}").expect("writing to String cannot fail");
            }
        } else {
            output.push(ch);
        }
    }
    JsString::from(output)
}

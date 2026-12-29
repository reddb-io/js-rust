//! JavaScript strings preserve UTF-16 code units, including lone surrogates.
//! Their UTF-8 view is a lossy host boundary; language operations use units
//! and equality.
//!
//! Short ASCII text, which most property names and tokens are, is stored
//! directly. Everything else is shared: it is hashed when a table needs it,
//! remembers its units when a program indexes it, and a concatenation joins
//! its parts when something reads them, so that building a text piece by
//! piece takes time in proportion to its length.
use std::cell::{OnceCell, RefCell};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, Range};
use std::rc::Rc;

#[derive(Clone)]
pub struct JsString {
    repr: Repr,
    /// Of short text; shared text keeps its own.
    stable_hash: u64,
}

#[derive(Clone)]
enum Repr {
    Short(Rc<str>),
    Shared(Rc<SharedString>),
}

const SHORT_LENGTH: usize = 128;
/// The text that a concatenation copies instead of keeping both parts.
const JOINED_LENGTH: usize = 128;

struct SharedString {
    /// In UTF-16 units.
    length: usize,
    text: OnceCell<Box<Text>>,
    /// The parts of a concatenation that nothing has read.
    parts: RefCell<Option<(JsString, JsString)>>,
}

struct Text {
    content: Content,
    units: OnceCell<Box<[u16]>>,
    lossy: OnceCell<String>,
    hash: OnceCell<u64>,
}

enum Content {
    Ascii(Box<str>),
    Utf8(Box<str>),
    /// Lone surrogates have no UTF-8 form.
    Units,
}

impl Text {
    fn new(content: Content) -> Self {
        Self {
            content,
            units: OnceCell::new(),
            lossy: OnceCell::new(),
            hash: OnceCell::new(),
        }
    }
    fn from_string(text: String) -> Self {
        let text = text.into_boxed_str();
        Self::new(if text.is_ascii() {
            Content::Ascii(text)
        } else {
            Content::Utf8(text)
        })
    }
    fn from_units(units: &[u16]) -> Self {
        String::from_utf16(units).map_or_else(
            |_| {
                let text = Self::new(Content::Units);
                let _ = text.units.set(units.into());
                text
            },
            Self::from_string,
        )
    }
    fn well_formed(&self) -> Option<&str> {
        match &self.content {
            Content::Ascii(text) | Content::Utf8(text) => Some(text),
            Content::Units => None,
        }
    }
    /// The units of text that is not ASCII.
    fn units(&self) -> &[u16] {
        self.units.get_or_init(|| {
            self.well_formed()
                .map_or_else(Vec::new, |text| text.encode_utf16().collect())
                .into_boxed_slice()
        })
    }
}

impl SharedString {
    fn flat(length: usize, text: Text) -> Rc<Self> {
        Rc::new(Self {
            length,
            text: OnceCell::from(Box::new(text)),
            parts: RefCell::new(None),
        })
    }
    fn text(&self) -> &Text {
        self.text.get_or_init(|| {
            let parts = self.parts.borrow_mut().take();
            let mut output = JsStringBuilder::new();
            let mut pending = Vec::new();
            if let Some((left, right)) = parts {
                pending.push(right);
                pending.push(left);
            }
            while let Some(part) = pending.pop() {
                if let Repr::Shared(shared) = &part.repr
                    && shared.text.get().is_none()
                    && let Some((left, right)) = &*shared.parts.borrow()
                {
                    pending.push(right.clone());
                    pending.push(left.clone());
                    continue;
                }
                output.push_str(&part);
            }
            Box::new(match output.units {
                Some(units) => Text::from_units(&units),
                None => Text::from_string(output.utf8),
            })
        })
    }
}

/// A concatenation may be as deep as the loop that built it.
impl Drop for SharedString {
    fn drop(&mut self) {
        let Some((left, right)) = self.parts.get_mut().take() else {
            return;
        };
        let mut pending = vec![left, right];
        while let Some(part) = pending.pop() {
            if let Repr::Shared(shared) = part.repr
                && let Ok(mut shared) = Rc::try_unwrap(shared)
                && let Some((left, right)) = shared.parts.get_mut().take()
            {
                pending.push(left);
                pending.push(right);
            }
        }
    }
}

fn stable_utf16_hash(units: impl Iterator<Item = u16>) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for unit in units {
        for byte in unit.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

#[derive(Clone)]
pub enum Utf16Units<'a> {
    Ascii(std::slice::Iter<'a, u8>),
    Utf8(std::str::EncodeUtf16<'a>),
    Utf16(std::iter::Copied<std::slice::Iter<'a, u16>>),
}

impl Iterator for Utf16Units<'_> {
    type Item = u16;
    fn next(&mut self) -> Option<u16> {
        match self {
            Self::Ascii(iter) => iter.next().map(|byte| u16::from(*byte)),
            Self::Utf8(iter) => iter.next(),
            Self::Utf16(iter) => iter.next(),
        }
    }
    fn nth(&mut self, index: usize) -> Option<u16> {
        match self {
            Self::Ascii(iter) => iter.nth(index).map(|byte| u16::from(*byte)),
            Self::Utf8(iter) => iter.nth(index),
            Self::Utf16(iter) => iter.nth(index),
        }
    }
    fn count(self) -> usize {
        match self {
            Self::Ascii(iter) => iter.len(),
            Self::Utf8(iter) => iter.count(),
            Self::Utf16(iter) => iter.len(),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Ascii(iter) => iter.size_hint(),
            Self::Utf8(iter) => iter.size_hint(),
            Self::Utf16(iter) => iter.size_hint(),
        }
    }
}

/// The units of a string for reads at any position.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringUnits<'a> {
    Ascii(&'a str),
    Wide(&'a [u16]),
}

impl StringUnits<'_> {
    pub fn len(self) -> usize {
        match self {
            Self::Ascii(text) => text.len(),
            Self::Wide(units) => units.len(),
        }
    }
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
    pub fn get(self, index: usize) -> Option<u16> {
        match self {
            Self::Ascii(text) => text.as_bytes().get(index).map(|byte| u16::from(*byte)),
            Self::Wide(units) => units.get(index).copied(),
        }
    }
    pub fn string(self, range: Range<usize>) -> JsString {
        match self {
            Self::Ascii(text) => JsString::from_ascii(&text[range]),
            Self::Wide(units) => JsString::from_utf16(&units[range]),
        }
    }
    /// The first position from `start` on where `search` occurs.
    pub fn find(self, search: Self, start: usize) -> Option<usize> {
        if start > self.len() {
            return None;
        }
        let found = match (self, search) {
            (Self::Ascii(text), Self::Ascii(search)) => text[start..].find(search),
            (Self::Ascii(_), Self::Wide(search)) => search.is_empty().then_some(0),
            (Self::Wide(units), Self::Ascii(search)) => {
                let search = search.bytes().map(u16::from).collect::<Vec<_>>();
                find_units(&units[start..], &search)
            }
            (Self::Wide(units), Self::Wide(search)) => find_units(&units[start..], search),
        };
        found.map(|index| start + index)
    }
    /// The last position up to `start` where `search` occurs.
    pub fn rfind(self, search: Self, start: usize) -> Option<usize> {
        let last = self.len().checked_sub(search.len())?.min(start);
        match (self, search) {
            (Self::Ascii(text), Self::Ascii(search)) => text[..last + search.len()].rfind(search),
            _ => (0..=last).rev().find(|index| {
                (0..search.len()).all(|offset| self.get(index + offset) == search.get(offset))
            }),
        }
    }
}

fn find_units(units: &[u16], search: &[u16]) -> Option<usize> {
    let Some((first, rest)) = search.split_first() else {
        return Some(0);
    };
    let mut from = 0;
    while let Some(offset) = units[from..].iter().position(|unit| unit == first) {
        let index = from + offset;
        if units[index + 1..].starts_with(rest) {
            return Some(index);
        }
        from = index + 1;
    }
    None
}

pub trait JsStringSource: fmt::Display {
    fn utf16_units(&self) -> Utf16Units<'_>;
    fn well_formed_utf8(&self) -> Option<&str>;
    fn to_js_string(&self) -> JsString {
        match self.well_formed_utf8() {
            Some(text) => JsString::from(text),
            None => JsString::from_utf16(&self.utf16_units().collect::<Vec<_>>()),
        }
    }
}
impl JsStringSource for str {
    fn utf16_units(&self) -> Utf16Units<'_> {
        Utf16Units::Utf8(self.encode_utf16())
    }
    fn well_formed_utf8(&self) -> Option<&str> {
        Some(self)
    }
}
impl JsStringSource for String {
    fn utf16_units(&self) -> Utf16Units<'_> {
        self.as_str().utf16_units()
    }
    fn well_formed_utf8(&self) -> Option<&str> {
        Some(self)
    }
}
impl JsStringSource for JsString {
    fn utf16_units(&self) -> Utf16Units<'_> {
        self.encode_utf16()
    }
    fn well_formed_utf8(&self) -> Option<&str> {
        match &self.repr {
            Repr::Short(text) => Some(text),
            Repr::Shared(shared) => shared.text().well_formed(),
        }
    }
    fn to_js_string(&self) -> JsString {
        self.clone()
    }
}

// A direct-mapped, per-thread table only holds literals from the program.
// Dynamic string contents and mutable JS objects never enter this cache.
const LITERAL_SLOTS: usize = 1024;
thread_local! {
    static LITERALS: std::cell::RefCell<[Option<(&'static str, JsString)>; LITERAL_SLOTS]> =
        const { std::cell::RefCell::new([const { None }; LITERAL_SLOTS]) };
}

impl JsString {
    /// Reuse the immutable backing and UTF-16 hash across executions of a
    /// literal. Rust can merge static strings, including overlapping slices.
    pub fn literal(text: &'static str) -> Self {
        let address = text.as_ptr() as usize;
        let index = (address ^ (address >> 10) ^ text.len()) % LITERAL_SLOTS;
        LITERALS.with(|table| {
            let mut table = table.borrow_mut();
            if let Some((source, value)) = &table[index]
                && std::ptr::eq(*source, text)
            {
                return value.clone();
            }
            let value = Self::from(text);
            table[index] = Some((text, value.clone()));
            value
        })
    }

    pub fn from_utf16(units: &[u16]) -> Self {
        if let [unit] = units
            && *unit < 0x80
        {
            return Self::ascii_character(*unit as u8);
        }
        if units.len() <= SHORT_LENGTH && units.iter().all(|unit| *unit < 0x80) {
            let text = units
                .iter()
                .map(|unit| *unit as u8 as char)
                .collect::<String>();
            return Self::short(&text);
        }
        Self::shared(SharedString::flat(units.len(), Text::from_units(units)))
    }
    /// Text that is known to be ASCII.
    pub(crate) fn from_ascii(text: &str) -> Self {
        if let [byte] = text.as_bytes() {
            Self::ascii_character(*byte)
        } else if text.len() <= SHORT_LENGTH {
            Self::short(text)
        } else {
            Self::shared(SharedString::flat(
                text.len(),
                Text::new(Content::Ascii(text.into())),
            ))
        }
    }
    fn ascii_character(byte: u8) -> Self {
        thread_local! {
            static CHARACTERS: RefCell<[Option<JsString>; 128]> =
                const { RefCell::new([const { None }; 128]) };
        }
        CHARACTERS.with(|characters| {
            characters.borrow_mut()[usize::from(byte)]
                .get_or_insert_with(|| Self::short(char::from(byte).encode_utf8(&mut [0; 4])))
                .clone()
        })
    }
    fn short(text: &str) -> Self {
        Self {
            repr: Repr::Short(Rc::from(text)),
            stable_hash: stable_utf16_hash(text.bytes().map(u16::from)),
        }
    }
    fn shared(shared: Rc<SharedString>) -> Self {
        Self {
            repr: Repr::Shared(shared),
            stable_hash: 0,
        }
    }
    pub fn concat(left: &Self, right: &Self) -> Self {
        if left.unit_len() == 0 {
            return right.clone();
        }
        if right.unit_len() == 0 {
            return left.clone();
        }
        let join = |left: &Self, right: &Self| {
            let mut result = JsStringBuilder::new();
            result.push_str(left);
            result.push_str(right);
            result.finish()
        };
        let length = left.unit_len() + right.unit_len();
        if length <= JOINED_LENGTH {
            return join(left, right);
        }
        let mut parts = (left.clone(), right.clone());
        // A loop that appends little keeps extending the last part.
        if let Repr::Shared(shared) = &left.repr
            && let Some((start, end)) = &*shared.parts.borrow()
            && end.unit_len() + right.unit_len() <= JOINED_LENGTH
        {
            parts = (start.clone(), join(end, right));
        }
        Self::shared(Rc::new(SharedString {
            length,
            text: OnceCell::new(),
            parts: RefCell::new(Some(parts)),
        }))
    }
    pub fn encode_utf16(&self) -> Utf16Units<'_> {
        match &self.repr {
            Repr::Short(text) => Utf16Units::Ascii(text.as_bytes().iter()),
            Repr::Shared(shared) => {
                let text = shared.text();
                match &text.content {
                    Content::Ascii(text) => Utf16Units::Ascii(text.as_bytes().iter()),
                    Content::Utf8(content) => match text.units.get() {
                        Some(units) => Utf16Units::Utf16(units.iter().copied()),
                        None => Utf16Units::Utf8(content.encode_utf16()),
                    },
                    Content::Units => Utf16Units::Utf16(text.units().iter().copied()),
                }
            }
        }
    }
    /// The length that JavaScript sees.
    pub fn unit_len(&self) -> usize {
        match &self.repr {
            Repr::Short(text) => text.len(),
            Repr::Shared(shared) => shared.length,
        }
    }
    pub fn units(&self) -> StringUnits<'_> {
        match &self.repr {
            Repr::Short(text) => StringUnits::Ascii(text),
            Repr::Shared(shared) => {
                let text = shared.text();
                match &text.content {
                    Content::Ascii(text) => StringUnits::Ascii(text),
                    _ => StringUnits::Wide(text.units()),
                }
            }
        }
    }
    pub fn ptr_eq(left: &Self, right: &Self) -> bool {
        match (&left.repr, &right.repr) {
            (Repr::Short(a), Repr::Short(b)) => Rc::ptr_eq(a, b),
            (Repr::Shared(a), Repr::Shared(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub fn is_well_formed(&self) -> bool {
        self.well_formed_utf8().is_some()
    }
    pub fn to_utf8_lossy(&self) -> &str {
        match &self.repr {
            Repr::Short(text) => text,
            Repr::Shared(shared) => {
                let text = shared.text();
                text.well_formed().unwrap_or_else(|| {
                    text.lossy
                        .get_or_init(|| String::from_utf16_lossy(text.units()))
                })
            }
        }
    }
    pub fn stable_hash(&self) -> u64 {
        match &self.repr {
            Repr::Short(_) => self.stable_hash,
            Repr::Shared(shared) => *shared
                .text()
                .hash
                .get_or_init(|| stable_utf16_hash(self.encode_utf16())),
        }
    }
}
impl Default for JsString {
    fn default() -> Self {
        Self::from("")
    }
}
impl From<&str> for JsString {
    fn from(value: &str) -> Self {
        if value.is_ascii() {
            Self::from_ascii(value)
        } else {
            Self::from(value.to_owned())
        }
    }
}
impl From<String> for JsString {
    fn from(value: String) -> Self {
        if value.len() <= SHORT_LENGTH && value.is_ascii() {
            return Self::from_ascii(&value);
        }
        let text = Text::from_string(value);
        let length = match &text.content {
            Content::Ascii(text) => text.len(),
            Content::Utf8(text) => text.encode_utf16().count(),
            Content::Units => 0,
        };
        Self::shared(SharedString::flat(length, text))
    }
}
impl From<&JsString> for JsString {
    fn from(value: &JsString) -> Self {
        value.clone()
    }
}
impl Deref for JsString {
    type Target = str;
    fn deref(&self) -> &str {
        self.to_utf8_lossy()
    }
}
impl fmt::Display for JsString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.to_utf8_lossy().fmt(f)
    }
}
impl fmt::Debug for JsString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(text) = self.well_formed_utf8() {
            return fmt::Debug::fmt(text, f);
        }
        f.write_str("\"")?;
        for item in char::decode_utf16(self.encode_utf16()) {
            match item {
                Ok(ch) => {
                    for escaped in ch.escape_debug() {
                        write!(f, "{escaped}")?;
                    }
                }
                Err(error) => write!(f, "\\u{:04x}", error.unpaired_surrogate())?,
            }
        }
        f.write_str("\"")
    }
}
impl PartialEq for JsString {
    fn eq(&self, other: &Self) -> bool {
        match (&self.repr, &other.repr) {
            (Repr::Short(a), Repr::Short(b)) => {
                Rc::ptr_eq(a, b) || (self.stable_hash == other.stable_hash && a == b)
            }
            _ if self.unit_len() != other.unit_len() => false,
            _ if Self::ptr_eq(self, other) => true,
            _ => match (self.well_formed_utf8(), other.well_formed_utf8()) {
                (Some(left), Some(right)) => left == right,
                (None, None) => self.encode_utf16().eq(other.encode_utf16()),
                _ => false,
            },
        }
    }
}
impl Eq for JsString {}
impl PartialOrd for JsString {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for JsString {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.units(), other.units()) {
            (StringUnits::Ascii(left), StringUnits::Ascii(right)) => left.cmp(right),
            _ => self.encode_utf16().cmp(other.encode_utf16()),
        }
    }
}
impl Hash for JsString {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // Strings are immutable, so their representation-independent UTF-16
        // fingerprint is computed once. Equal strings always feed the same
        // value to the caller's hasher; Eq still resolves collisions.
        self.stable_hash().hash(state);
    }
}
impl PartialEq<str> for JsString {
    fn eq(&self, other: &str) -> bool {
        // An ill-formed UTF-16 sequence cannot be equal to a Rust str,
        // including a lossy replacement.
        self.well_formed_utf8() == Some(other)
    }
}
impl PartialEq<&str> for JsString {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}
impl PartialEq<JsString> for str {
    fn eq(&self, other: &JsString) -> bool {
        other == self
    }
}
impl PartialEq<JsString> for &str {
    fn eq(&self, other: &JsString) -> bool {
        other == *self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literals_share_backing_but_check_length_and_content() {
        const TEXT: &str = "orders-😀";
        let first = JsString::literal(TEXT);
        let again = JsString::literal(TEXT);
        assert!(JsString::ptr_eq(&first, &again));
        assert_eq!(first, JsString::from(TEXT.to_owned()));
        assert_eq!(first.stable_hash(), JsString::from(TEXT).stable_hash());
        assert_eq!(JsString::literal(&TEXT[..6]), "orders");
        assert_ne!(JsString::literal(""), first);
        assert_ne!(JsString::literal("�"), JsString::from_utf16(&[0xd800]));
    }
    #[test]
    fn isolated_units_survive_and_do_not_equal_replacement_text() {
        let high = JsString::from_utf16(&[0xd83d]);
        let low = JsString::from_utf16(&[0xde00]);
        assert_eq!(high.encode_utf16().collect::<Vec<_>>(), [0xd83d]);
        assert_ne!(high, low);
        assert_ne!(high, JsString::from("�"));
        assert!(!high.is_well_formed());
        assert_eq!(high.to_utf8_lossy(), "�");
        assert_eq!(high.encode_utf16().collect::<Vec<_>>(), [0xd83d]);
        let joined = JsString::from_utf16(
            &high
                .encode_utf16()
                .chain(low.encode_utf16())
                .collect::<Vec<_>>(),
        );
        assert_eq!(joined, "😀");
        assert!(joined.is_well_formed());
    }
}

impl PartialEq<String> for JsString {
    fn eq(&self, other: &String) -> bool {
        self == other.as_str()
    }
}
impl PartialEq<String> for &JsString {
    fn eq(&self, other: &String) -> bool {
        *self == other.as_str()
    }
}

/// Append without erasing surrogate boundaries; ordinary text stays UTF-8.
#[derive(Default)]
pub struct JsStringBuilder {
    utf8: String,
    units: Option<Vec<u16>>,
}
impl JsStringBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push_str<S: JsStringSource + ?Sized>(&mut self, value: &S) {
        if self.units.is_none() {
            if let Some(text) = value.well_formed_utf8() {
                self.utf8.push_str(text);
                return;
            }
            self.units = Some(self.utf8.encode_utf16().collect());
            self.utf8.clear();
        }
        self.units
            .as_mut()
            .expect("UTF-16 builder initialized")
            .extend(value.utf16_units());
    }
    pub fn push_units(&mut self, value: StringUnits<'_>, range: Range<usize>) {
        match (value, &mut self.units) {
            (StringUnits::Ascii(text), None) => self.utf8.push_str(&text[range]),
            (StringUnits::Ascii(text), Some(units)) => {
                units.extend(text[range].bytes().map(u16::from));
            }
            (StringUnits::Wide(value), Some(units)) => units.extend_from_slice(&value[range]),
            (StringUnits::Wide(value), None) => {
                let start = self.utf8.len();
                for item in char::decode_utf16(value[range.clone()].iter().copied()) {
                    let Ok(character) = item else {
                        self.utf8.truncate(start);
                        let mut units = self.utf8.encode_utf16().collect::<Vec<_>>();
                        units.extend_from_slice(&value[range]);
                        self.utf8.clear();
                        self.units = Some(units);
                        return;
                    };
                    self.utf8.push(character);
                }
            }
        }
    }
    pub fn push(&mut self, value: char) {
        if let Some(units) = &mut self.units {
            units.extend_from_slice(value.encode_utf16(&mut [0; 2]));
        } else {
            self.utf8.push(value);
        }
    }
    pub fn push_unit(&mut self, unit: u16) {
        if let Some(ch) = char::from_u32(u32::from(unit)) {
            self.push(ch);
        } else {
            if self.units.is_none() {
                self.units = Some(self.utf8.encode_utf16().collect());
                self.utf8.clear();
            }
            self.units
                .as_mut()
                .expect("UTF-16 builder initialized")
                .push(unit);
        }
    }
    pub fn finish(self) -> JsString {
        match self.units {
            Some(units) => JsString::from_utf16(&units),
            None => JsString::from(self.utf8),
        }
    }
}
impl<T: JsStringSource + ?Sized> JsStringSource for &T {
    fn utf16_units(&self) -> Utf16Units<'_> {
        (*self).utf16_units()
    }
    fn well_formed_utf8(&self) -> Option<&str> {
        (*self).well_formed_utf8()
    }
    fn to_js_string(&self) -> JsString {
        (*self).to_js_string()
    }
}
impl JsStringSource for std::borrow::Cow<'_, str> {
    fn utf16_units(&self) -> Utf16Units<'_> {
        self.as_ref().utf16_units()
    }
    fn well_formed_utf8(&self) -> Option<&str> {
        Some(self.as_ref())
    }
}
impl AsRef<JsString> for JsString {
    /// Keep language equality on UTF-16 units. Host paths use an explicit
    /// `to_utf8_lossy()` boundary instead of another ambiguous `AsRef` impl.
    fn as_ref(&self) -> &JsString {
        self
    }
}
impl JsStringSource for JsStringBuilder {
    fn utf16_units(&self) -> Utf16Units<'_> {
        match &self.units {
            Some(units) => Utf16Units::Utf16(units.iter().copied()),
            None => self.utf8.utf16_units(),
        }
    }
    fn well_formed_utf8(&self) -> Option<&str> {
        self.units.is_none().then_some(self.utf8.as_str())
    }
}
impl fmt::Display for JsStringBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.to_js_string().fmt(f)
    }
}

#[cfg(test)]
mod language_tests {
    use crate::*;

    #[test]
    fn typed_json_map_compares_keys_by_utf16_units() {
        let source = string(r#"{"\ud800":1,"\ud801":2,"\ufffd":3,"\ud800":4,"a":5,"\u0061":6}"#);
        let map = json_parse_typed::<JsMap<JsString, f64>>(&source);
        assert_eq!(map_size(&map), 4.0);
        for (unit, expected) in [(0xd800, 4.0), (0xd801, 2.0), (0xfffd, 3.0), (0x61, 6.0)] {
            let key = JsString::from_utf16(&[unit]);
            assert_eq!(map_get_by(&map, &key, JsString::eq), Some(expected));
        }
    }

    #[test]
    fn utf16_roundtrips_through_language_operations() {
        let input = string("😀");
        let high = string_char_at(&input, 0.0);
        let low = string_slice(&input, 1.0, 2.0);
        assert_eq!(string_concat(&high, &low), input);
        assert_eq!(json_stringify(&high), "\"\\ud83d\"");
        assert_eq!(json_parse_typed::<JsString>(&json_stringify(&high)), high);
        assert_eq!(
            json_parse_typed::<JsString>(&string_concat(
                &string_concat(&string("\""), &high),
                &string("\"")
            )),
            high
        );
        assert_eq!(
            array_join(
                &string_split(&input, &empty_string(), 100.0),
                &empty_string()
            ),
            input
        );
        assert_eq!(string_trim(&string_concat(&string(" "), &high)), high);
        assert_eq!(
            string_to_upper_case(&string_concat(&string("a"), &high)),
            string_concat(&string("A"), &high)
        );
    }
}

#[cfg(test)]
mod shared_tests {
    use super::*;
    use crate::*;
    #[test]
    fn a_long_concatenation_reads_like_flat_text() {
        let mut built = JsString::default();
        let mut expected = String::new();
        for index in 0..20_000 {
            let piece = if index % 1000 == 0 { "é😀" } else { "ab" };
            built = string_concat(&built, &string(piece));
            expected.push_str(piece);
        }
        assert_eq!(built.unit_len(), expected.encode_utf16().count());
        assert_eq!(built.clone(), JsString::from(expected.clone()));
        assert_eq!(
            built.stable_hash(),
            JsString::from(expected.clone()).stable_hash()
        );
        assert_eq!(built, expected.as_str());
        let mut prefixed = JsString::default();
        for _ in 0..200_000 {
            prefixed = string_concat(&string("0123456789"), &prefixed);
        }
        assert_eq!(prefixed.unit_len(), 2_000_000);
        drop(prefixed.clone());
        assert_eq!(string_char_at(&prefixed, 1_999_999.0), "9");
        // Dropped without ever being read.
        let mut unread = string(&"x".repeat(200));
        for _ in 0..200_000 {
            unread = string_concat(&string("0123456789"), &unread);
        }
        drop(unread);
    }
    #[test]
    fn surrogate_halves_join_across_shared_parts() {
        let padding = "p".repeat(200);
        let left = string_concat(&string(&padding), &JsString::from_utf16(&[0xd83d]));
        let right = string_concat(&JsString::from_utf16(&[0xde00]), &string(&padding));
        assert!(!left.is_well_formed());
        let joined = string_concat(&left, &right);
        assert_eq!(joined, JsString::from(format!("{padding}😀{padding}")));
        assert!(joined.is_well_formed());
        assert_eq!(string_len(&joined), 402.0);
        assert_eq!(string_slice(&joined, 200.0, 202.0), "😀");
        assert_eq!(
            string_slice(&joined, 200.0, 201.0),
            JsString::from_utf16(&[0xd83d])
        );
    }
    #[test]
    fn searches_agree_between_ascii_and_wide_text() {
        for text in ["abcabc", "abcabcé"] {
            let text = string(text);
            assert_eq!(string_index_of(&text, &string("bc"), 0.0), 1.0);
            assert_eq!(string_index_of(&text, &string("bc"), 2.0), 4.0);
            assert_eq!(string_index_of(&text, &string("é"), 7.0), -1.0);
            assert_eq!(string_index_of(&text, &string(""), 99.0), string_len(&text));
            assert_eq!(string_last_index_of(&text, &string("abc"), f64::NAN), 3.0);
            assert_eq!(string_last_index_of(&text, &string("abc"), 2.0), 0.0);
            assert_eq!(string_last_index_of(&text, &string(""), 2.0), 2.0);
            assert_eq!(string_last_index_of(&text, &string("abcabcabc"), 0.0), -1.0);
        }
        assert_eq!(string_index_of(&string("abc"), &string("é"), 0.0), -1.0);
    }
    #[test]
    fn unicode_case_folding_reaches_ascii_text() {
        let regex = regex_new(r"^\u017f+$", "iu");
        assert!(regex_test(&regex, &string("sS")));
    }
}

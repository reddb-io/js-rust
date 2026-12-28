/// How `util.inspect` renders values. The defaults are the ones `console.log`
/// uses for a stream that takes no colors.
#[derive(Clone)]
pub struct InspectOptions {
    /// Levels below the inspected value that print; `None` prints all of them.
    pub depth: Option<f64>,
    pub colors: bool,
    pub sorted: bool,
    pub show_hidden: bool,
    /// Read accessors instead of naming them: those without a setter, and
    /// those that have one.
    pub getters: bool,
    pub setters: bool,
    pub custom: bool,
    pub show_proxy: bool,
    /// Inner levels that combine on one line; 0 puts every entry on its own.
    pub compact: f64,
    /// `compact: true`, the older layout that joins whatever fits a line.
    pub joined: bool,
    pub break_length: f64,
    pub max_array_length: f64,
    pub max_string_length: f64,
    pub numeric_separator: bool,
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self {
            depth: Some(2.0),
            colors: false,
            sorted: false,
            show_hidden: false,
            getters: false,
            setters: false,
            custom: true,
            show_proxy: false,
            compact: 3.0,
            joined: false,
            break_length: 80.0,
            max_array_length: 100.0,
            max_string_length: 10_000.0,
            numeric_separator: false,
        }
    }
}

/// The styles of `util.inspect.styles`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InspectStyle {
    Plain,
    Number,
    BigInt,
    Boolean,
    String,
    Symbol,
    Undefined,
    Null,
    Special,
    Date,
    Regexp,
    Module,
}

impl InspectStyle {
    fn color(self) -> Option<(u8, u8)> {
        Some(match self {
            Self::Plain => return None,
            Self::Number | Self::BigInt | Self::Boolean => (33, 39),
            Self::String | Self::Symbol => (32, 39),
            Self::Undefined => (90, 39),
            Self::Null => (1, 22),
            Self::Special => (36, 39),
            Self::Date => (35, 39),
            Self::Regexp => (31, 39),
            Self::Module => (4, 24),
        })
    }
}

/// What one value looks like, before its children are rendered.
pub enum InspectShape<V> {
    String(JsString),
    Number(f64),
    /// The digits of a bigint.
    BigInt(String),
    /// A value whose whole text is known.
    Text(String, InspectStyle),
    /// The text a custom inspection function returned.
    Custom(String),
    /// What a custom inspection function returned in place of the value.
    Replaced(V),
    Object(InspectObject<V>),
}

pub struct InspectObject<V> {
    /// Text before the braces, which starts the entry list: `Foo {`.
    pub prefix: String,
    /// Text of its own before the entries: a function, a date or an error.
    pub base: String,
    pub base_style: InspectStyle,
    pub list: bool,
    /// The placeholder of a value below the printed levels.
    pub name: String,
    pub items: Vec<InspectItem<V>>,
    /// The trailing items that are properties, which `sorted` arranges.
    pub properties: usize,
    /// Every element is a number, so the columns of a long list align right.
    pub numeric: bool,
}

impl<V> InspectObject<V> {
    /// An object whose `prefix` ends with the space before its brace.
    pub fn new(prefix: String, items: Vec<InspectItem<V>>) -> Self {
        Self {
            prefix,
            base: String::new(),
            base_style: InspectStyle::Plain,
            list: false,
            name: "[Object]".into(),
            properties: items.len(),
            items,
            numeric: false,
        }
    }
}

pub enum InspectItem<V> {
    Value(V),
    Pair(V, V),
    Property(InspectKey, V),
    /// One entry of a map iterator.
    Entry(V, V),
    /// An accessor, or another property whose text is known.
    Described(InspectKey, String, InspectStyle),
    /// What reading an accessor gave, after its label.
    Read(InspectKey, &'static str, V),
    /// `<rejected> value`.
    Labeled(&'static str, V),
    Text(String, InspectStyle),
    /// Array holes and items beyond the printed count.
    Holes(usize),
    More(usize),
}

pub struct InspectKey {
    pub name: InspectName,
    /// A property that is not enumerable prints in brackets.
    pub hidden: bool,
}

pub enum InspectName {
    Text(JsString),
    Symbol(JsString),
    /// A value the object computes, such as the length of an ArrayBuffer.
    Extra(&'static str),
}

type InspectDescribe<'a, V> = dyn Fn(&V, &InspectOptions, Option<f64>) -> InspectShape<V> + 'a;

struct InspectState<'a, V> {
    options: InspectOptions,
    describe: &'a InspectDescribe<'a, V>,
    same: &'a dyn Fn(&V, &V) -> bool,
    seen: Vec<V>,
    circular: Vec<V>,
    indentation: usize,
    current_depth: f64,
}

/// Renders a value like `util.inspect`. `describe` gives the shape of one value
/// and is told how many levels may still print below it; `same` is identity.
pub fn inspect_value<V: Clone>(
    value: &V,
    options: InspectOptions,
    describe: &InspectDescribe<'_, V>,
    same: &dyn Fn(&V, &V) -> bool,
) -> String {
    let mut state = InspectState {
        options,
        describe,
        same,
        seen: Vec::new(),
        circular: Vec::new(),
        indentation: 0,
        current_depth: 0.0,
    };
    state.value(value, 0.0)
}

fn inspect_paint(colors: bool, text: String, style: InspectStyle) -> String {
    match style.color() {
        Some((open, close)) if colors => format!("\u{1b}[{open}m{text}\u{1b}[{close}m"),
        _ => text,
    }
}

/// Text in the style of `util.inspect.styles`, for `options.stylize`.
pub fn inspect_styled(text: &str, style: &str) -> String {
    let style = match style {
        "number" | "bigint" | "boolean" => InspectStyle::Number,
        "string" | "symbol" => InspectStyle::String,
        "undefined" => InspectStyle::Undefined,
        "null" => InspectStyle::Null,
        "special" => InspectStyle::Special,
        "date" => InspectStyle::Date,
        "regexp" => InspectStyle::Regexp,
        "module" => InspectStyle::Module,
        _ => InspectStyle::Plain,
    };
    inspect_paint(true, text.into(), style)
}

/// The text without its color sequences, which take no room on a line.
fn inspect_uncolored(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('\u{1b}') {
        output.push_str(&rest[..start]);
        rest = rest[start..].find('m').map_or("", |end| &rest[start + end + 1..]);
    }
    output.push_str(rest);
    output
}

/// The units a line of output takes, without color sequences.
pub fn inspect_length(text: &str) -> usize {
    inspect_utf16_len(&inspect_uncolored(text))
}

fn inspect_plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// `util.inspect.defaultOptions.numericSeparator` groups digits by thousands.
pub fn inspect_separated(text: &str) -> String {
    let (sign, digits) = text.strip_prefix('-').map_or(("", text), |digits| ("-", digits));
    if !digits.starts_with(|first: char| first.is_ascii_digit()) || digits.contains('e') {
        return text.into();
    }
    let (whole, fraction) = digits.split_once('.').map_or((digits, None), |(a, b)| (a, Some(b)));
    let mut output = String::from(sign);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            output.push('_');
        }
        output.push(digit);
    }
    if let Some(fraction) = fraction {
        output.push('.');
        for (index, digit) in fraction.chars().enumerate() {
            if index > 0 && index % 3 == 0 {
                output.push('_');
            }
            output.push(digit);
        }
    }
    output
}

impl<V: Clone> InspectState<'_, V> {
    fn paint(&self, text: String, style: InspectStyle) -> String {
        inspect_paint(self.options.colors, text, style)
    }

    fn string(&self, value: &JsString) -> String {
        let units: Vec<u16> = value.encode_utf16().collect();
        let shown = units.len().min(self.options.max_string_length.max(0.0) as usize);
        let visible = &units[..shown];
        let split = !self.options.joined
            && shown > 16
            && shown as f64 > self.options.break_length - self.indentation as f64 - 4.0;
        let line = |units: &[u16]| {
            self.paint(inspect_quote(&string_from_utf16(units)), InspectStyle::String)
        };
        let mut output = if split && !visible.is_empty() {
            visible
                .split_inclusive(|unit| *unit == 10)
                .map(line)
                .collect::<Vec<_>>()
                .join(&format!(" +\n{}", " ".repeat(self.indentation + 2)))
        } else {
            line(visible)
        };
        if units.len() > shown {
            output.push_str(&format!(
                "... {}",
                inspect_plural(units.len() - shown, "more character")
            ));
        }
        output
    }

    fn number(&self, value: f64) -> String {
        let text = inspect_number(value).to_utf8_lossy().to_string();
        let text = if self.options.numeric_separator { inspect_separated(&text) } else { text };
        self.paint(text, InspectStyle::Number)
    }

    /// Lines the text up with the entry it belongs to.
    fn indented(&self, text: String) -> String {
        if self.indentation == 0 || !text.contains('\n') {
            return text;
        }
        text.replace('\n', &format!("\n{}", " ".repeat(self.indentation)))
    }

    fn value(&mut self, value: &V, level: f64) -> String {
        let remaining = self.options.depth.map(|depth| depth - level);
        let object = match (self.describe)(value, &self.options, remaining) {
            InspectShape::String(value) => return self.string(&value),
            InspectShape::Number(value) => return self.number(value),
            InspectShape::BigInt(digits) => {
                let digits =
                    if self.options.numeric_separator { inspect_separated(&digits) } else { digits };
                return self.paint(format!("{digits}n"), InspectStyle::BigInt);
            }
            InspectShape::Text(text, style) => return self.paint(text, style),
            InspectShape::Custom(text) => return self.indented(text),
            InspectShape::Replaced(value) => return self.value(&value, level),
            InspectShape::Object(object) => object,
        };
        if self.seen.iter().any(|seen| (self.same)(seen, value)) {
            let known = self.circular.iter().position(|seen| (self.same)(seen, value));
            let index = known.unwrap_or_else(|| {
                self.circular.push(value.clone());
                self.circular.len() - 1
            });
            return self.paint(format!("[Circular *{}]", index + 1), InspectStyle::Special);
        }
        self.object(value, object, level, remaining)
    }

    fn object(
        &mut self,
        value: &V,
        object: InspectObject<V>,
        level: f64,
        remaining: Option<f64>,
    ) -> String {
        let (open, close) = if object.list { ('[', ']') } else { ('{', '}') };
        let mut base = self.indented(object.base);
        if object.items.is_empty() {
            return if base.is_empty() {
                format!("{}{open}{close}", object.prefix)
            } else {
                self.paint(base, object.base_style)
            };
        }
        if remaining.is_some_and(|remaining| remaining < 0.0) {
            return if object.base_style == InspectStyle::Regexp {
                self.paint(base, InspectStyle::Regexp)
            } else {
                self.paint(object.name, InspectStyle::Special)
            };
        }
        let level = level + 1.0;
        self.seen.push(value.clone());
        self.current_depth = level;
        let mut output = Vec::with_capacity(object.items.len());
        for item in object.items {
            output.push(self.item(item, level, object.list));
        }
        let mut open = format!("{}{open}", object.prefix);
        if let Some(index) = self.circular.iter().position(|seen| (self.same)(seen, value)) {
            let reference =
                self.paint(format!("<ref *{}>", index + 1), InspectStyle::Special);
            if self.options.joined {
                open = format!("{reference} {open}");
            } else {
                base = if base.is_empty() { reference } else { format!("{reference} {base}") };
            }
        }
        self.seen.pop();
        if self.options.sorted {
            let start = if object.list { output.len() - object.properties } else { 0 };
            output[start..].sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
        }
        self.reduce(output, &base, &open, close, level, object.list.then_some(object.numeric))
    }

    fn item(&mut self, item: InspectItem<V>, level: f64, list: bool) -> String {
        let nested = |state: &mut Self, value: &V| {
            state.indentation += 2;
            let text = state.value(value, level);
            state.indentation -= 2;
            text
        };
        match item {
            InspectItem::Value(value) => nested(self, &value),
            InspectItem::Pair(key, value) => {
                let key = nested(self, &key);
                format!("{key} => {}", nested(self, &value))
            }
            InspectItem::Entry(key, value) => {
                self.indentation += 2;
                let entry = vec![self.value(&key, level), self.value(&value, level)];
                let text = self.reduce(entry, "", "[", ']', level, Some(false));
                self.indentation -= 2;
                text
            }
            InspectItem::Property(key, value) => {
                let hold = usize::from(self.options.joined && !list);
                self.indentation += hold;
                let mut text = nested(self, &value);
                self.indentation -= hold;
                if hold == 1 && self.width(&text) as f64 > self.options.break_length {
                    text = format!("\n{}{text}", " ".repeat(self.indentation + 3));
                    return format!("{}:{text}", self.key(&key));
                }
                format!("{}: {text}", self.key(&key))
            }
            InspectItem::Read(key, label, value) => {
                self.indentation += 2;
                let shape = (self.describe)(&value, &self.options, None);
                let simple = !matches!(
                    shape,
                    InspectShape::Object(_) | InspectShape::Replaced(_) | InspectShape::Custom(_)
                );
                let text = self.value(&value, level);
                self.indentation -= 2;
                let special = |text: String| self.paint(text, InspectStyle::Special);
                let text = if simple {
                    format!("{} {text}{}", special(format!("[{label}:")), special("]".into()))
                } else {
                    format!("{} {text}", special(format!("[{label}]")))
                };
                format!("{}: {text}", self.key(&key))
            }
            InspectItem::Described(key, text, style) => {
                format!("{}: {}", self.key(&key), self.paint(text, style))
            }
            InspectItem::Labeled(label, value) => {
                let label = self.paint(label.into(), InspectStyle::Special);
                format!("{label} {}", nested(self, &value))
            }
            InspectItem::Text(text, style) => self.paint(text, style),
            InspectItem::Holes(count) => self.paint(
                format!("<{}>", inspect_plural(count, "empty item")),
                InspectStyle::Undefined,
            ),
            InspectItem::More(count) => format!("... {}", inspect_plural(count, "more item")),
        }
    }

    fn key(&self, key: &InspectKey) -> String {
        let text = match &key.name {
            InspectName::Text(name) => {
                let text = inspect_key(name).to_utf8_lossy().to_string();
                let quoted = text.starts_with(['\'', '"', '`']);
                self.paint(text, if quoted { InspectStyle::String } else { InspectStyle::Plain })
            }
            InspectName::Symbol(name) => {
                // The description escapes like a string without its quotes.
                let quoted = inspect_quote(name);
                self.paint(quoted[1..quoted.len() - 1].to_owned(), InspectStyle::Symbol)
            }
            InspectName::Extra(name) => self.paint(format!("[{name}]"), InspectStyle::String),
        };
        if key.hidden { format!("[{text}]") } else { text }
    }

    fn length(&self, text: &str) -> usize {
        if self.options.colors {
            inspect_utf16_len(&inspect_uncolored(text))
        } else {
            inspect_utf16_len(text)
        }
    }

    fn width(&self, text: &str) -> usize {
        if self.options.colors {
            inspect_width(&inspect_uncolored(text))
        } else {
            inspect_width(text)
        }
    }

    /// Whether the entries fit one line that already holds `start` units.
    fn fits(&self, output: &[String], start: usize, base: &str) -> bool {
        let mut total = output.len() + start;
        if (total + output.len()) as f64 > self.options.break_length {
            return false;
        }
        for entry in output {
            total += self.length(entry);
            if total as f64 > self.options.break_length {
                return false;
            }
        }
        !base.contains('\n')
    }

    /// Combines the entries on one line when they are short and shallow enough.
    /// `list` tells whether the columns of a list align right.
    fn reduce(
        &self,
        mut output: Vec<String>,
        base: &str,
        open: &str,
        close: char,
        level: f64,
        list: Option<bool>,
    ) -> String {
        let indentation = format!("\n{}", " ".repeat(self.indentation));
        if self.options.joined {
            let base = if base.is_empty() { String::new() } else { format!(" {base}") };
            if self.fits(&output, 0, &base) {
                return format!("{open}{base} {} {close}", output.join(", "));
            }
            let first = if base.is_empty() && open.len() == 1 {
                " ".into()
            } else {
                format!("{base}{indentation}  ")
            };
            return format!("{open}{first}{} {close}", output.join(&format!(",{indentation}  ")));
        }
        let lead = if base.is_empty() { String::new() } else { format!("{base} ") };
        if self.options.compact >= 1.0 {
            let entries = output.len();
            if let Some(numeric) = list
                && entries > 6
            {
                output = self.columns(output, numeric);
            }
            if self.current_depth - level < self.options.compact && entries == output.len() {
                let start = output.len()
                    + self.indentation
                    + inspect_utf16_len(open)
                    + inspect_utf16_len(base)
                    + 10;
                if self.fits(&output, start, base) {
                    let joined = output.join(", ");
                    if !joined.contains('\n') {
                        return format!("{lead}{open} {joined} {close}");
                    }
                }
            }
        }
        format!(
            "{lead}{open}{indentation}  {}{indentation}{close}",
            output.join(&format!(",{indentation}  "))
        )
    }

    /// Lines the short entries of a long list up in columns.
    fn columns(&self, output: Vec<String>, numeric: bool) -> Vec<String> {
        // The last entry of a truncated list counts the ones left out.
        let more = output.len() as f64 > self.options.max_array_length;
        let count = output.len() - usize::from(more);
        let widths = output[..count].iter().map(|entry| self.width(entry)).collect::<Vec<_>>();
        let total = widths.iter().map(|width| width + 2).sum::<usize>() as f64;
        let longest = widths.iter().copied().max().unwrap_or(0);
        let widest = (longest + 2) as f64;
        let room = self.options.break_length - self.indentation as f64;
        if widest * 3.0 >= room || !(total / widest > 5.0 || longest <= 6) {
            return output;
        }
        let bias = (widest - total / output.len() as f64).sqrt();
        let biased = (widest - 3.0 - bias).max(1.0);
        let columns = ((2.5 * biased * count as f64).sqrt() / biased)
            .round()
            .min((room / widest).floor())
            .min(self.options.compact * 4.0)
            .min(15.0) as usize;
        if columns <= 1 {
            return output;
        }
        let spans = (0..columns)
            .map(|column| {
                widths.iter().skip(column).step_by(columns).copied().max().unwrap_or(0) + 2
            })
            .collect::<Vec<_>>();
        let mut lines = Vec::new();
        for start in (0..count).step_by(columns) {
            let end = (start + columns).min(count);
            let mut line = String::new();
            for index in start..end {
                let last = index + 1 == end;
                let padding = spans[index - start] - widths[index] - 2;
                if numeric {
                    line.push_str(&" ".repeat(padding));
                }
                line.push_str(&output[index]);
                if !last {
                    line.push_str(", ");
                    if !numeric {
                        line.push_str(&" ".repeat(padding));
                    }
                }
            }
            lines.push(line);
        }
        if more {
            lines.extend(output.into_iter().last());
        }
        lines
    }
}

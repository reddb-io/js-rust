pub fn number_to_string(value: f64) -> JsString {
    JsString::from(format_number(value))
}

pub fn number_is_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0
}

pub fn number_is_safe_integer(value: f64) -> bool {
    number_is_integer(value) && value.abs() <= 9_007_199_254_740_991.0
}

pub fn bool_to_string(value: bool) -> JsString {
    string(if value { "true" } else { "false" })
}

pub trait JsonValue {
    fn write_json(&self, writer: &mut JsonWriter);

    fn is_json_undefined(&self) -> bool {
        false
    }
}

pub trait JsonObject: Trace + ClearEdges + 'static {
    const IS_ARRAY: bool = false;

    fn write_json_object(&self, writer: &mut JsonWriter);
    fn json_identity(&self) -> Option<usize> { None }
}

enum JsonEdge {
    Property(String),
    Index(usize),
}

struct JsonSeen {
    identity: usize,
    is_array: bool,
    constructor: Option<JsString>,
    edge: Option<JsonEdge>,
}

pub struct JsonWriter {
    output: JsStringBuilder,
    stack: Vec<JsonSeen>,
}

impl JsonWriter {
    fn new() -> Self {
        Self {
            output: JsStringBuilder::new(),
            stack: Vec::new(),
        }
    }

    pub fn begin_array(&mut self) {
        self.output.push('[');
    }

    pub fn end_array(&mut self) {
        self.output.push(']');
    }

    pub fn begin_object(&mut self) {
        self.output.push('{');
    }

    pub fn end_object(&mut self) {
        self.output.push('}');
    }

    pub fn element<T: JsonValue>(&mut self, first: &mut bool, index: usize, value: &T) {
        if !*first {
            self.output.push(',');
        }
        *first = false;
        self.set_edge(JsonEdge::Index(index));
        value.write_json(self);
    }

    pub fn property<T: JsonValue, S: JsStringSource + ?Sized>(&mut self, first: &mut bool, name: &S, value: &T) {
        if value.is_json_undefined() {
            return;
        }
        if !*first {
            self.output.push(',');
        }
        *first = false;
        self.write_string(name);
        self.output.push(':');
        self.set_edge(JsonEdge::Property(name.to_string()));
        value.write_json(self);
    }

    fn set_edge(&mut self, edge: JsonEdge) {
        if let Some(container) = self.stack.last_mut() {
            container.edge = Some(edge);
        }
    }

    fn circular_message(&self, start: usize) -> String {
        let mut message = String::from("Converting circular structure to JSON\n    --> starting at ");
        push_json_constructor(&mut message, &self.stack[start]);
        let end = self.stack.len();
        let hops = end - 1 - start;
        if hops <= 3 {
            for index in start + 1..end {
                push_json_hop(&mut message, &self.stack, index);
            }
        } else {
            push_json_hop(&mut message, &self.stack, start + 1);
            push_json_hop(&mut message, &self.stack, start + 2);
            message.push_str("\n    |     ...");
            push_json_hop(&mut message, &self.stack, end - 1);
        }
        message.push_str("\n    --- ");
        push_json_edge(
            &mut message,
            self.stack[end - 1]
                .edge
                .as_ref()
                .expect("js-rust: circular JSON edge was not recorded"),
        );
        message.push_str(" closes the circle");
        message
    }

    pub fn write_null(&mut self) {
        self.output.push_str("null");
    }

    fn write_string<S: JsStringSource + ?Sized>(&mut self, value: &S) {
        self.output.push('"');
        for item in char::decode_utf16(value.utf16_units()) {
            let ch = match item { Ok(ch) => ch, Err(error) => {
                self.output.push_str(&format!("\\u{:04x}", error.unpaired_surrogate())); continue;
            } };
            match ch {
                '"' => self.output.push_str("\\\""),
                '\\' => self.output.push_str("\\\\"),
                '\u{0008}' => self.output.push_str("\\b"),
                '\u{000c}' => self.output.push_str("\\f"),
                '\n' => self.output.push_str("\\n"),
                '\r' => self.output.push_str("\\r"),
                '\t' => self.output.push_str("\\t"),
                '\u{0000}'..='\u{001f}' => {
                    self.output.push_str(&format!("\\u{:04x}", ch as u32));
                }
                _ => self.output.push(ch),
            }
        }
        self.output.push('"');
    }
}

fn push_json_edge(output: &mut String, edge: &JsonEdge) {
    match edge {
        JsonEdge::Property(name) => {
            output.push_str("property '");
            output.push_str(name);
            output.push('\'');
        }
        JsonEdge::Index(index) => {
            output.push_str("index ");
            output.push_str(&index.to_string());
        }
    }
}

fn push_json_constructor(output: &mut String, entry: &JsonSeen) {
    output.push_str("object with constructor '");
    match &entry.constructor {
        Some(name) => output.push_str(name.to_utf8_lossy()),
        None => output.push_str(if entry.is_array { "Array" } else { "Object" }),
    }
    output.push('\'');
}

fn push_json_hop(output: &mut String, stack: &[JsonSeen], index: usize) {
    output.push_str("\n    |     ");
    push_json_edge(
        output,
        stack[index - 1]
            .edge
            .as_ref()
            .expect("js-rust: circular JSON edge was not recorded"),
    );
    output.push_str(" -> ");
    push_json_constructor(output, &stack[index]);
}

impl JsonValue for f64 {
    fn write_json(&self, writer: &mut JsonWriter) {
        if self.is_finite() {
            writer.output.push_str(&format_number(*self));
        } else {
            writer.write_null();
        }
    }
}

impl JsonValue for bool {
    fn write_json(&self, writer: &mut JsonWriter) {
        writer.output.push_str(if *self { "true" } else { "false" });
    }
}

impl JsonValue for JsString {
    fn write_json(&self, writer: &mut JsonWriter) {
        writer.write_string(self);
    }
}

impl<T> JsonValue for Gc<T>
where
    T: JsonObject,
{
    fn write_json(&self, writer: &mut JsonWriter) {
        let id = self.with(|value| value.json_identity()).unwrap_or_else(|| self.identity());
        if let Some(start) = writer.stack.iter().position(|entry| entry.identity == id) {
            throw_type_error(writer.circular_message(start));
        }
        writer.stack.push(JsonSeen {
            identity: id,
            is_array: T::IS_ARRAY,
            constructor: None,
            edge: None,
        });
        self.with(|value| value.write_json_object(writer));
        let entry = writer
            .stack
            .pop()
            .expect("js-rust: JSON container stack underflow");
        assert_eq!(entry.identity, id);
    }
}

impl<T> JsonObject for ArrayData<T>
where
    T: ArrayElement + JsonValue,
{
    const IS_ARRAY: bool = true;

    fn write_json_object(&self, writer: &mut JsonWriter) {
        writer.begin_array();
        let mut first = true;
        if self.sparse.is_some() && self.view.is_none() {
            // Holes and present-undefined slots serialize as null, like Node.
            for index in 0..self.logical_len() {
                if self.slot_state(index) == ARRAY_VALUE {
                    writer.element(&mut first, index, &self.elements[index]);
                } else {
                    if !first {
                        writer.output.push(',');
                    }
                    first = false;
                    writer.write_null();
                }
            }
        } else {
            for (index, value) in self.elements().iter().enumerate() {
                writer.element(&mut first, index, value);
            }
        }
        writer.end_array();
    }
}

impl<V> JsonObject for MapData<JsString, V>
where
    V: HeapValue + JsonValue,
{
    fn json_identity(&self) -> Option<usize> { self.view.as_ref().map(|view| view.identity()) }

    fn write_json_object(&self, writer: &mut JsonWriter) {
        writer.begin_object();
        let mut first = true;
        for position in map_string_entry_order(self) {
            let key = self.entry_key(position).expect("js-rust: ordered JSON property points at a tombstone");
            let value = self.entry_value(position);
            writer.property(&mut first, &key, &value);
        }
        writer.end_object();
    }
}

pub fn json_write_map_properties<V>(
    writer: &mut JsonWriter,
    first: &mut bool,
    map: &JsMap<JsString, V>,
) where
    V: HeapValue + JsonValue,
{
    map.with(|data| {
        for position in map_string_entry_order(data) {
            let key = data.entry_key(position).expect("js-rust: ordered JSON property points at a tombstone");
            let value = data.entry_value(position);
            writer.property(first, &key, &value);
        }
    });
}

/// Serializes property reads without holding a map borrow across getters.
/// The source identity remains on the ordinary JSON cycle stack.
pub fn json_write_map_with<V, F>(map: &JsMap<JsString, V>, writer: &mut JsonWriter, read: F)
where
    V: HeapValue + JsonValue,
    F: Fn(&JsString, V) -> V,
{
    let identity = map_identity(map);
    if let Some(start) = writer.stack.iter().position(|entry| entry.identity == identity) {
        throw_type_error(writer.circular_message(start));
    }
    writer.stack.push(JsonSeen { identity, is_array: false, constructor: None, edge: None });
    writer.begin_object();
    let mut first = true;
    for (key, value) in map_string_entries_js_order(map) {
        writer.property(&mut first, &key, &read(&key, value));
    }
    writer.end_object();
    let entry = writer.stack.pop().expect("js-rust: JSON container stack underflow");
    assert_eq!(entry.identity, identity);
}

/// Keep source identities and snapshot keys/length, but read each property only
/// when visited. Replacers may mutate later properties without borrow conflicts.
pub fn json_write_replaced_object<V: HeapValue, T: JsonValue>(
    map: &JsMap<JsString, V>, writer: &mut JsonWriter, read: impl Fn(&JsString) -> T,
) {
    let keys = map_string_keys_js_order(map);
    let keys = (0..array_len(&keys) as usize).map(|index| array_get(&keys, index as f64)).collect();
    json_write_native_object(map_identity(map), None, keys, writer, read);
}

pub fn json_write_replaced_array<V: ArrayElement, T: JsonValue>(
    array: &JsArray<V>, writer: &mut JsonWriter, read: impl Fn(usize) -> T,
) {
    json_write_native_array(array_identity(array), array_len(array) as usize, writer, read);
}

pub fn json_stringify<T: JsonValue>(value: &T) -> JsString {
    if value.is_json_undefined() {
        return string("undefined");
    }
    let mut writer = JsonWriter::new();
    value.write_json(&mut writer);
    writer.output.finish()
}

pub fn json_stringify_indented<T: JsonValue, S: JsStringSource + ?Sized>(value: &T, indent: &S) -> JsString {
    let compact = json_stringify(value);
    let indent = indent.to_js_string();
    if indent.is_empty() { return compact; }
    let mut output = JsStringBuilder::new();
    let mut units = compact.encode_utf16().peekable();
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut previous = None;
    while let Some(unit) = units.next() {
        if in_string {
            output.push_unit(unit);
            if escaped { escaped = false; }
            else if unit == 0x5c { escaped = true; }
            else if unit == 0x22 { in_string = false; }
            previous = Some(unit);
            continue;
        }
        match unit {
            0x22 => { in_string = true; output.push_unit(unit); }
            0x7b | 0x5b => {
                output.push_unit(unit); depth += 1;
                let close = if unit == 0x7b { 0x7d } else { 0x5d };
                if units.peek() != Some(&close) {
                    output.push('\n');
                    for _ in 0..depth { output.push_str(&indent); }
                }
            }
            0x7d | 0x5d => {
                depth = depth.checked_sub(1).expect("js-rust: malformed compact JSON nesting");
                let open = if unit == 0x7d { 0x7b } else { 0x5b };
                if previous != Some(open) {
                    output.push('\n');
                    for _ in 0..depth { output.push_str(&indent); }
                }
                output.push_unit(unit);
            }
            0x2c => {
                output.push_str(",\n");
                for _ in 0..depth { output.push_str(&indent); }
            }
            0x3a => output.push_str(": "),
            _ => output.push_unit(unit),
        }
        previous = Some(unit);
    }
    output.finish()
}

pub enum JsonNode {
    Null,
    Bool(bool),
    Number(f64),
    String(JsString),
    Array(Vec<JsonNode>),
    Object(Vec<(JsString, JsonNode)>),
}

impl JsonValue for JsonNode {
    fn write_json(&self, writer: &mut JsonWriter) {
        match self {
            Self::Null => writer.write_null(),
            Self::Bool(value) => value.write_json(writer),
            Self::Number(value) => value.write_json(writer),
            Self::String(value) => value.write_json(writer),
            Self::Array(values) => {
                writer.begin_array();
                let mut first = true;
                for (index, value) in values.iter().enumerate() {
                    writer.element(&mut first, index, value);
                }
                writer.end_array();
            }
            Self::Object(fields) => {
                writer.begin_object();
                let mut first = true;
                for (key, value) in fields {
                    writer.property(&mut first, key, value);
                }
                writer.end_object();
            }
        }
    }
}

impl JsonNode {
    fn kind(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Array(_) => "array",
            Self::Object(_) => "object",
        }
    }
}

pub trait JsonDecode: Sized {
    fn decode_json(node: &JsonNode, path: &str) -> Result<Self, String>;
}

pub trait JsonObjectDecode: Trace + ClearEdges + Sized + 'static {
    fn decode_json_object(node: &JsonNode, path: &str) -> Result<Self, String>;
}

pub fn json_type_error(path: &str, expected: &str, node: &JsonNode) -> String {
    format!("expected {expected} at {path}, got {}", node.kind())
}

pub fn json_property_path(path: &str, property: &str) -> String {
    format!("{path}.{property}")
}

pub fn json_index_path(path: &str, index: usize) -> String {
    format!("{path}[{index}]")
}

pub fn json_expect_object<'a>(
    node: &'a JsonNode,
    path: &str,
) -> Result<&'a [(JsString, JsonNode)], String> {
    match node {
        JsonNode::Object(fields) => Ok(fields),
        _ => Err(json_type_error(path, "object", node)),
    }
}

pub fn json_expect_array<'a>(node: &'a JsonNode, path: &str) -> Result<&'a [JsonNode], String> {
    match node {
        JsonNode::Array(elements) => Ok(elements),
        _ => Err(json_type_error(path, "array", node)),
    }
}

pub fn json_object_field<'a, S: JsStringSource + ?Sized>(object: &'a [(JsString, JsonNode)], name: &S) -> Option<&'a JsonNode> {
    object
        .iter()
        .rev()
        .find_map(|(key, value)| key.encode_utf16().eq(name.utf16_units()).then_some(value))
}

pub fn json_required_field<'a, S: JsStringSource + ?Sized>(
    object: &'a [(JsString, JsonNode)],
    name: &S,
    path: &str,
) -> Result<&'a JsonNode, String> {
    json_object_field(object, name).ok_or_else(|| format!("expected property '{}' at {path}", name))
}

impl JsonDecode for f64 {
    fn decode_json(node: &JsonNode, path: &str) -> Result<Self, String> {
        match node {
            JsonNode::Number(value) => Ok(*value),
            _ => Err(json_type_error(path, "number", node)),
        }
    }
}

impl JsonDecode for bool {
    fn decode_json(node: &JsonNode, path: &str) -> Result<Self, String> {
        match node {
            JsonNode::Bool(value) => Ok(*value),
            _ => Err(json_type_error(path, "boolean", node)),
        }
    }
}

impl JsonDecode for JsString {
    fn decode_json(node: &JsonNode, path: &str) -> Result<Self, String> {
        match node {
            JsonNode::String(value) => Ok(value.clone()),
            _ => Err(json_type_error(path, "string", node)),
        }
    }
}

impl<T> JsonDecode for Gc<T>
where
    T: JsonObjectDecode,
{
    fn decode_json(node: &JsonNode, path: &str) -> Result<Self, String> {
        Ok(Gc::new(T::decode_json_object(node, path)?))
    }
}

impl<T> JsonObjectDecode for ArrayData<T>
where
    T: ArrayElement + JsonDecode,
{
    fn decode_json_object(node: &JsonNode, path: &str) -> Result<Self, String> {
        let elements = json_expect_array(node, path)?;
        let mut decoded = Vec::with_capacity(elements.len());
        for (index, element) in elements.iter().enumerate() {
            decoded.push(T::decode_json(element, &json_index_path(path, index))?);
        }
        Ok(Self {
            elements: decoded,
            auxiliary: None,
            properties: None, symbols: None,
            view: None,
            sparse: None,
        })
    }
}

impl<V> JsonObjectDecode for MapData<JsString, V>
where
    V: HeapValue + JsonDecode,
{
    fn decode_json_object(node: &JsonNode, path: &str) -> Result<Self, String> {
        let fields = json_expect_object(node, path)?;
        let mut entries: Vec<Option<(JsString, V)>> = Vec::with_capacity(fields.len());
        let mut positions = std::collections::HashMap::with_capacity(fields.len());
        for (key, value) in fields {
            let decoded = V::decode_json(value, &json_property_path(path, key))?;
            let position = *positions.entry(key.units()).or_insert(entries.len());
            match entries.get_mut(position) {
                Some(stored) => *stored = Some((string(key), decoded)),
                None => entries.push(Some((string(key), decoded))),
            }
        }
        Ok(Self {
            view: None,
            live: entries.len(),
            entries,
            // JSON object names are strings by construction. Symbol-keyed
            // properties are neither parsed from nor serialized to JSON.
            symbol_entries: Vec::new(),
            iteration_depth: 0,
            null_prototype: false,
            module_namespace: false,
            proxy_restricted: false,
            prototype: None,
        })
    }
}

pub fn json_parse_typed<T: JsonDecode>(text: &JsString) -> T {
    let node = json_parse_node(text).unwrap_or_else(|message| throw_syntax_error(message));
    T::decode_json(&node, "$").unwrap_or_else(|message| throw_type_error(message))
}

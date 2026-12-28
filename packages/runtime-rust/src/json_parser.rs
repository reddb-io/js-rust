/// `JSON.parse` over UTF-8, reporting the messages and positions V8 reports.
pub fn json_parse_node(text: &JsString) -> Result<JsonNode, String> {
    let normalized = json_source_utf8(text);
    JsonParser::new(&normalized)
        .parse()
        .map_err(|error| error.message(text, &normalized))
}

/// Rejected JSON text, located in the normalized UTF-8 source.
struct JsonSyntaxError {
    position: usize,
    /// `None` when the message follows from the unexpected token itself.
    message: Option<&'static str>,
}

/// Code units V8 shows on each side of an unexpected token.
const JSON_ERROR_CONTEXT: usize = 10;

impl JsonSyntaxError {
    fn message(&self, source: &JsString, normalized: &str) -> String {
        // `String(value)` of these values is a frequent mistaken input.
        if self.message.is_none()
            && self.position < normalized.len()
            && let spelling @ ("NaN" | "Infinity" | "undefined" | "[object Object]") = normalized
        {
            return format!("\"{spelling}\" is not valid JSON");
        }
        let units = source.encode_utf16().collect::<Vec<_>>();
        let position = if source.is_well_formed() {
            normalized[..self.position].encode_utf16().count()
        } else {
            JsonSourceLocations::new(source).unit(self.position)
        };
        let message = match (self.message, units.get(position)) {
            (Some(message), _) => message,
            (None, None) => return "Unexpected end of JSON input".into(),
            (None, Some(0x22)) => "Unexpected string",
            (None, Some(0x2d | 0x30..=0x39)) => "Unexpected number",
            (None, Some(unit)) => {
                let token = String::from_utf16_lossy(&[*unit]);
                let short = units.len() <= 2 * JSON_ERROR_CONTEXT;
                let start = if short { 0 } else { position.saturating_sub(JSON_ERROR_CONTEXT) };
                let end = if short || position + JSON_ERROR_CONTEXT >= units.len() {
                    units.len()
                } else {
                    position + JSON_ERROR_CONTEXT
                };
                return format!(
                    "Unexpected token '{token}', {}\"{}\"{} is not valid JSON",
                    if start == 0 { "" } else { "..." },
                    String::from_utf16_lossy(&units[start..end]),
                    if end == units.len() { "" } else { "..." },
                );
            }
        };
        let (mut line, mut line_start) = (1, 0);
        for (index, unit) in units[..position].iter().enumerate() {
            // `\r\n` ends one line, after its `\n`.
            let pair = *unit == 0x0d && index + 1 < position && units[index + 1] == 0x0a;
            if matches!(unit, 0x0a | 0x0d) && !pair {
                line += 1;
                line_start = index + 1;
            }
        }
        format!(
            "{message} in JSON at position {position} (line {line} column {})",
            position - line_start + 1
        )
        .replacen(" after JSON in JSON at", " after JSON at", 1)
    }
}

struct JsonParser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    position: usize,
    source_locations: Option<JsonSourceLocations>,
    last_source: Option<JsonSourceTree>,
}

type JsonParseResult<T> = Result<T, JsonSyntaxError>;

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            position: 0,
            source_locations: None,
            last_source: None,
        }
    }

    fn parse(mut self) -> JsonParseResult<JsonNode> {
        self.parse_value()
    }

    fn parse_value(&mut self) -> JsonParseResult<JsonNode> {
        let value = self.value()?;
        self.whitespace();
        if self.position != self.bytes.len() {
            return self.syntax("Unexpected non-whitespace character after JSON");
        }
        Ok(value)
    }

    fn value(&mut self) -> JsonParseResult<JsonNode> {
        self.whitespace();
        let start = self.position;
        let value = self.value_inner()?;
        if !matches!(&value, JsonNode::Array(_) | JsonNode::Object(_))
            && let Some(source) = &self.source_locations
        {
            self.last_source = Some(JsonSourceTree::Primitive(
                source.extract(start, self.position),
            ));
        }
        Ok(value)
    }

    fn value_inner(&mut self) -> JsonParseResult<JsonNode> {
        match self.peek() {
            Some(b'n') => {
                self.keyword(b"null")?;
                Ok(JsonNode::Null)
            }
            Some(b't') => {
                self.keyword(b"true")?;
                Ok(JsonNode::Bool(true))
            }
            Some(b'f') => {
                self.keyword(b"false")?;
                Ok(JsonNode::Bool(false))
            }
            Some(b'"') => Ok(JsonNode::String(self.string()?)),
            Some(b'[') => self.array(),
            Some(b'{') => self.object(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.unexpected(),
        }
    }

    fn array(&mut self) -> JsonParseResult<JsonNode> {
        self.position += 1;
        self.whitespace();
        let mut elements = Vec::new();
        let mut sources = Vec::new();
        if !self.take(b']') {
            loop {
                elements.push(self.value()?);
                if self.source_locations.is_some() {
                    sources.push(self.last_source.take().expect("JSON child source"));
                }
                self.whitespace();
                if self.take(b']') {
                    break;
                }
                if !self.take(b',') {
                    return self.syntax("Expected ',' or ']' after array element");
                }
            }
        }
        if self.source_locations.is_some() {
            self.last_source = Some(JsonSourceTree::Array(sources));
        }
        Ok(JsonNode::Array(elements))
    }

    fn object(&mut self) -> JsonParseResult<JsonNode> {
        self.position += 1;
        self.whitespace();
        let mut fields = Vec::new();
        let mut sources = Vec::new();
        if !self.take(b'}') {
            let mut expected = "Expected property name or '}'";
            loop {
                self.whitespace();
                if self.peek() != Some(b'"') {
                    return self.syntax(expected);
                }
                expected = "Expected double-quoted property name";
                let name = self.string()?;
                self.whitespace();
                if !self.take(b':') {
                    return self.syntax("Expected ':' after property name");
                }
                let value = self.value()?;
                if self.source_locations.is_some() {
                    let source = self.last_source.take().expect("JSON child source");
                    sources.push((name.clone(), source));
                }
                fields.push((name, value));
                self.whitespace();
                if self.take(b'}') {
                    break;
                }
                if !self.take(b',') {
                    return self.syntax("Expected ',' or '}' after property value");
                }
            }
        }
        if self.source_locations.is_some() {
            self.last_source = Some(JsonSourceTree::Object(sources));
        }
        Ok(JsonNode::Object(fields))
    }

    fn number(&mut self) -> JsonParseResult<JsonNode> {
        let start = self.position;
        self.take(b'-');
        if self.take(b'0') {
            // A leading zero stands alone.
            if self.digit() {
                return self.unexpected();
            }
        } else if self.digit() {
            self.digits();
        } else {
            return self.syntax("No number after minus sign");
        }
        if self.take(b'.') {
            if !self.digit() {
                return self.syntax("Unterminated fractional number");
            }
            self.digits();
        }
        if self.take(b'e') || self.take(b'E') {
            let _ = self.take(b'+') || self.take(b'-');
            if !self.digit() {
                return self.syntax("Exponent part is missing a number");
            }
            self.digits();
        }
        let value = self.text[start..self.position]
            .parse::<f64>()
            .expect("JSON number grammar");
        Ok(JsonNode::Number(value))
    }

    fn string(&mut self) -> JsonParseResult<JsString> {
        debug_assert_eq!(self.peek(), Some(b'"'));
        self.position += 1;
        let start = self.position;
        self.plain_characters();
        if self.peek() == Some(b'"') {
            let value = string(&self.text[start..self.position]);
            self.position += 1;
            return Ok(value);
        }
        let mut output = JsStringBuilder::new();
        output.push_str(&self.text[start..self.position]);
        loop {
            match self.peek() {
                None => return self.syntax("Unterminated string"),
                Some(b'"') => {
                    self.position += 1;
                    return Ok(output.finish());
                }
                Some(b'\\') => {
                    self.position += 1;
                    match self.peek() {
                        None => return self.unexpected(),
                        Some(b'"') => output.push('"'),
                        Some(b'\\') => output.push('\\'),
                        Some(b'/') => output.push('/'),
                        Some(b'b') => output.push('\u{0008}'),
                        Some(b'f') => output.push('\u{000c}'),
                        Some(b'n') => output.push('\n'),
                        Some(b'r') => output.push('\r'),
                        Some(b't') => output.push('\t'),
                        Some(b'u') => output.push_unit(self.hex_quad()?),
                        Some(_) => return self.syntax("Bad escaped character"),
                    }
                    self.position += 1;
                }
                Some(0x00..=0x1f) => {
                    return self.syntax("Bad control character in string literal");
                }
                Some(_) => {
                    let start = self.position;
                    self.plain_characters();
                    output.push_str(&self.text[start..self.position]);
                }
            }
        }
    }

    /// Skips to a delimiter. Every delimiter is ASCII, so both ends of the
    /// skipped range are character boundaries.
    fn plain_characters(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| byte >= 0x20 && !matches!(byte, b'"' | b'\\'))
        {
            self.position += 1;
        }
    }

    /// The four digits after `\u`, leaving the last one as the current byte.
    fn hex_quad(&mut self) -> JsonParseResult<u16> {
        let mut value = 0;
        for _ in 0..4 {
            self.position += 1;
            let digit = self.peek().and_then(|byte| char::from(byte).to_digit(16));
            let Some(digit) = digit else {
                return self.syntax("Bad Unicode escape");
            };
            value = value * 16 + digit as u16;
        }
        Ok(value)
    }

    fn keyword(&mut self, keyword: &[u8]) -> JsonParseResult<()> {
        for byte in keyword {
            if !self.take(*byte) {
                return self.unexpected();
            }
        }
        Ok(())
    }

    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.position += 1;
        }
    }

    fn digit(&self) -> bool {
        self.peek().is_some_and(|byte| byte.is_ascii_digit())
    }

    fn digits(&mut self) {
        while self.digit() {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.position += usize::from(found);
        found
    }

    fn syntax<T>(&self, message: &'static str) -> JsonParseResult<T> {
        Err(JsonSyntaxError {
            position: self.position,
            message: Some(message),
        })
    }

    fn unexpected<T>(&self) -> JsonParseResult<T> {
        Err(JsonSyntaxError {
            position: self.position,
            message: None,
        })
    }
}

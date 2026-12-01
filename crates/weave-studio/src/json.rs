//! A small, strict JSON implementation for the Studio API.
//!
//! No reflection, no unbounded recursion and no implicit number coercion. The
//! parser enforces depth, node-count and string limits; duplicate object keys
//! are rejected. The serializer always emits valid UTF-8 JSON.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use weave_core::error::{limit, Error, ErrorKind, Result};
use weave_core::limits::{MAX_JSON_DEPTH, MAX_JSON_NODES, MAX_STRING_LEN, MAX_VALUE_BYTES};

/// A JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    /// `null`
    Null,
    /// Boolean.
    Bool(bool),
    /// Signed integer that fits in i64.
    Int(i64),
    /// Finite floating point number.
    Float(f64),
    /// UTF-8 string.
    Str(String),
    /// Array.
    Array(Vec<Json>),
    /// Object with sorted, unique keys.
    Object(BTreeMap<String, Json>),
}

impl Json {
    /// Build an object from key/value pairs.
    pub fn object<I, K>(entries: I) -> Json
    where
        I: IntoIterator<Item = (K, Json)>,
        K: Into<String>,
    {
        Json::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    /// Build an array.
    pub fn array<I: IntoIterator<Item = Json>>(items: I) -> Json {
        Json::Array(items.into_iter().collect())
    }

    /// Convenience for string values.
    pub fn string(value: impl Into<String>) -> Json {
        Json::Str(value.into())
    }

    /// Object field lookup.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(map) => map.get(key),
            _ => None,
        }
    }

    /// Array/object accessor.
    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    /// String accessor.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(value) => Some(value),
            _ => None,
        }
    }

    /// Boolean accessor.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Integer accessor.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// Non-negative integer accessor.
    pub fn as_usize(&self) -> Option<usize> {
        match self {
            Json::Int(value) if *value >= 0 => usize::try_from(*value).ok(),
            _ => None,
        }
    }

    /// Numeric accessor accepting ints and floats.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Int(value) => Some(*value as f64),
            Json::Float(value) if value.is_finite() => Some(*value),
            _ => None,
        }
    }

    /// Serialize to compact JSON.
    pub fn render(&self) -> String {
        let mut out = String::new();
        write_value(self, &mut out);
        out
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

impl From<&str> for Json {
    fn from(value: &str) -> Self {
        Json::Str(value.to_string())
    }
}

impl From<String> for Json {
    fn from(value: String) -> Self {
        Json::Str(value)
    }
}

impl From<bool> for Json {
    fn from(value: bool) -> Self {
        Json::Bool(value)
    }
}

impl From<i64> for Json {
    fn from(value: i64) -> Self {
        Json::Int(value)
    }
}

impl From<usize> for Json {
    fn from(value: usize) -> Self {
        Json::Int(value as i64)
    }
}

impl From<u64> for Json {
    fn from(value: u64) -> Self {
        if value <= i64::MAX as u64 {
            Json::Int(value as i64)
        } else {
            Json::Float(value as f64)
        }
    }
}

fn write_value(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Int(value) => {
            let _ = write!(out, "{value}");
        }
        Json::Float(value) => {
            if !value.is_finite() {
                out.push_str("null");
            } else {
                let mut text = if value.fract() == 0.0 && value.abs() < 1e16 {
                    format!("{value:.1}")
                } else {
                    format!("{value}")
                };
                // Large integral floats render as `922337203685477580` with
                // Display. Without a decimal point or exponent the JSON parser
                // would classify the number as an Int after a round trip.
                if !text.contains('.') && !text.contains('e') && !text.contains('E') {
                    text.push_str(".0");
                }
                out.push_str(&text);
            }
        }
        Json::Str(value) => write_string(value, out),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Json::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_value(item, out);
            }
            out.push('}');
        }
    }
}

fn utf8_width(byte: u8) -> Option<usize> {
    match byte {
        0x00..=0x7f => Some(1),
        0xc2..=0xdf => Some(2),
        0xe0..=0xef => Some(3),
        0xf0..=0xf4 => Some(4),
        _ => None,
    }
}

fn write_string(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if ch < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// Parse one complete JSON document.
pub fn parse(bytes: &[u8]) -> Result<Json> {
    if bytes.len() > MAX_VALUE_BYTES {
        return Err(limit("JSON bytes", MAX_VALUE_BYTES));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Error::new(ErrorKind::InvalidValue, "JSON is not valid UTF-8"))?;
    let mut parser = Parser {
        bytes: text.as_bytes(),
        pos: 0,
        nodes: 0,
    };
    parser.skip_ws();
    let value = parser.value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(parser.error("trailing characters after JSON value"));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn error(&self, message: &str) -> Error {
        Error::new(
            ErrorKind::InvalidValue,
            format!("JSON at byte {}: {message}", self.pos),
        )
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(byte) = self.peek() {
            if matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect(&mut self, byte: u8) -> Result<()> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected `{}`", byte as char)))
        }
    }

    fn count_node(&mut self, depth: usize) -> Result<()> {
        if depth > MAX_JSON_DEPTH {
            return Err(limit("JSON depth", MAX_JSON_DEPTH));
        }
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > MAX_JSON_NODES {
            return Err(limit("JSON nodes", MAX_JSON_NODES));
        }
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Json> {
        self.count_node(depth)?;
        match self.peek() {
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.literal(b"true", Json::Bool(true)),
            Some(b'f') => self.literal(b"false", Json::Bool(false)),
            Some(b'n') => self.literal(b"null", Json::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            Some(_) => Err(self.error("unexpected character")),
            None => Err(self.error("unexpected end of input")),
        }
    }

    fn literal(&mut self, text: &[u8], value: Json) -> Result<Json> {
        if self.bytes.get(self.pos..self.pos + text.len()) == Some(text) {
            self.pos += text.len();
            Ok(value)
        } else {
            Err(self.error("invalid literal"))
        }
    }

    fn number(&mut self) -> Result<Json> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.error("leading zero in number"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.error("invalid number")),
        }
        let mut float = false;
        if self.peek() == Some(b'.') {
            float = true;
            self.pos += 1;
            let digits = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == digits {
                return Err(self.error("missing fraction digits"));
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            let digits = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == digits {
                return Err(self.error("missing exponent digits"));
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.error("invalid number encoding"))?;
        if float {
            let value: f64 = text
                .parse()
                .map_err(|_| self.error("number out of range"))?;
            if !value.is_finite() {
                return Err(self.error("number must be finite"));
            }
            Ok(Json::Float(value))
        } else {
            match text.parse::<i64>() {
                Ok(value) => Ok(Json::Int(value)),
                Err(_) => {
                    let value: f64 = text
                        .parse()
                        .map_err(|_| self.error("number out of range"))?;
                    if !value.is_finite() {
                        return Err(self.error("number must be finite"));
                    }
                    Ok(Json::Float(value))
                }
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let byte = self
                .peek()
                .ok_or_else(|| self.error("unterminated string"))?;
            match byte {
                b'"' => {
                    self.pos += 1;
                    if out.len() > MAX_STRING_LEN {
                        return Err(limit("string bytes", MAX_STRING_LEN));
                    }
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                }
                0..=0x1f => {
                    return Err(self.error("unescaped control character in string"));
                }
                _ => {
                    // The complete document was validated as UTF-8, so decode
                    // one scalar from at most four bytes instead of revalidating
                    // the whole remaining document for every character.
                    let start = self.pos;
                    let width = utf8_width(byte).ok_or_else(|| self.error("invalid UTF-8"))?;
                    let end = start
                        .checked_add(width)
                        .ok_or_else(|| self.error("string offset overflow"))?;
                    let slice = self
                        .bytes
                        .get(start..end)
                        .ok_or_else(|| self.error("truncated UTF-8 sequence"))?;
                    let text = std::str::from_utf8(slice)
                        .map_err(|_| self.error("invalid UTF-8 in string"))?;
                    let ch = text
                        .chars()
                        .next()
                        .ok_or_else(|| self.error("invalid UTF-8 in string"))?;
                    self.pos = end;
                    out.push(ch);
                    if out.len() > MAX_STRING_LEN {
                        return Err(limit("string bytes", MAX_STRING_LEN));
                    }
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<()> {
        let byte = self.peek().ok_or_else(|| self.error("truncated escape"))?;
        self.pos += 1;
        match byte {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{08}'),
            b'f' => out.push('\u{0c}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let first = self.hex4()?;
                let code = if (0xd800..=0xdbff).contains(&first) {
                    if self.peek() != Some(b'\\') {
                        return Err(self.error("high surrogate without low surrogate"));
                    }
                    self.pos += 1;
                    if self.peek() != Some(b'u') {
                        return Err(self.error("high surrogate without low surrogate"));
                    }
                    self.pos += 1;
                    let second = self.hex4()?;
                    if !(0xdc00..=0xdfff).contains(&second) {
                        return Err(self.error("invalid low surrogate"));
                    }
                    let code =
                        0x10000 + (((first - 0xd800) as u32) << 10) + (second - 0xdc00) as u32;
                    char::from_u32(code).ok_or_else(|| self.error("invalid surrogate pair"))?
                } else if (0xdc00..=0xdfff).contains(&first) {
                    return Err(self.error("unpaired low surrogate"));
                } else {
                    char::from_u32(first as u32)
                        .ok_or_else(|| self.error("invalid unicode escape"))?
                };
                out.push(code);
            }
            _ => return Err(self.error("unknown escape")),
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u16> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| self.error("truncated unicode escape"))?;
        let mut value: u16 = 0;
        for byte in slice {
            let digit = match byte {
                b'0'..=b'9' => *byte - b'0',
                b'a'..=b'f' => *byte - b'a' + 10,
                b'A'..=b'F' => *byte - b'A' + 10,
                _ => return Err(self.error("invalid unicode escape")),
            };
            value = (value << 4) | u16::from(digit);
        }
        self.pos += 4;
        Ok(value)
    }

    fn array(&mut self, depth: usize) -> Result<Json> {
        self.expect(b'[')?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        return Err(self.error("trailing comma in array"));
                    }
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.error("expected `,` or `]`")),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json> {
        self.expect(b'{')?;
        self.skip_ws();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.error("object key must be a string"));
            }
            let key = self.string()?;
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            let value = self.value(depth)?;
            if map.insert(key.clone(), value).is_some() {
                return Err(self.error(&format!("duplicate object key `{key}`")));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.error("trailing comma in object"));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(map));
                }
                _ => return Err(self.error("expected `,` or `}`")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(text: &str) -> Json {
        parse(text.as_bytes()).unwrap()
    }

    #[test]
    fn parses_scalars() {
        assert_eq!(parse_ok("null"), Json::Null);
        assert_eq!(parse_ok("true"), Json::Bool(true));
        assert_eq!(parse_ok("false"), Json::Bool(false));
        assert_eq!(parse_ok("0"), Json::Int(0));
        assert_eq!(parse_ok("-42"), Json::Int(-42));
        assert_eq!(parse_ok("1.5"), Json::Float(1.5));
        assert_eq!(parse_ok("1e3"), Json::Float(1000.0));
        assert_eq!(parse_ok("\"hi\""), Json::Str("hi".into()));
    }

    #[test]
    fn parses_nested_structures() {
        let value = parse_ok(r#"{"a":[1,2,{"b":true}],"c":null}"#);
        assert_eq!(value.get("c"), Some(&Json::Null));
        let array = value.get("a").unwrap().as_array().unwrap();
        assert_eq!(array.len(), 3);
        assert_eq!(array[2].get("b"), Some(&Json::Bool(true)));
    }

    #[test]
    fn parses_escapes_and_unicode() {
        assert_eq!(
            parse_ok(r#""a\nb\t\"c\\d\/e""#),
            Json::Str("a\nb\t\"c\\d/e".into())
        );
        assert_eq!(
            parse_ok(r#""\u00e9\u20ac\uD83D\uDE00""#),
            Json::Str("é€😀".into())
        );
    }

    #[test]
    fn serializer_escapes_roundtrip() {
        let text = "quote\" slash\\ newline\n tab\t control\u{01} emoji😀";
        let value = Json::Str(text.into());
        let encoded = value.to_string();
        assert_eq!(parse(encoded.as_bytes()).unwrap(), value);
        assert!(encoded.contains("\\u0001"));
    }

    #[test]
    fn object_keys_are_sorted_and_duplicates_rejected() {
        let value = parse_ok(r#"{"b":1,"a":2}"#);
        assert_eq!(value.to_string(), r#"{"a":2,"b":1}"#);
        assert!(parse(br#"{"a":1,"a":2}"#).is_err());
    }

    #[test]
    fn rejects_invalid_documents() {
        let cases: &[&[u8]] = &[
            b"",
            b" ",
            b"01",
            b"+1",
            b".5",
            b"1.",
            b"1e",
            b"1e+",
            b"--1",
            b"tru",
            b"nul",
            b"\"unterminated",
            b"\"bad\\x\"",
            b"\"\\u12\"",
            b"\"\\uD800\"",
            b"\"\\uDC00\"",
            b"\"\x01\"",
            b"[1,]",
            b"{\"a\":1,}",
            b"{a:1}",
            b"[1 2]",
            b"{} trailing",
            b"\xff",
            b"1e9999",
        ];
        for case in cases {
            assert!(
                parse(case).is_err(),
                "accepted {:?}",
                String::from_utf8_lossy(case)
            );
        }
    }

    #[test]
    fn enforces_depth_limit() {
        let deep = format!(
            "{}1{}",
            "[".repeat(MAX_JSON_DEPTH + 2),
            "]".repeat(MAX_JSON_DEPTH + 2)
        );
        assert!(parse(deep.as_bytes()).is_err());
        let ok = format!(
            "{}1{}",
            "[".repeat(MAX_JSON_DEPTH - 1),
            "]".repeat(MAX_JSON_DEPTH - 1)
        );
        assert!(parse(ok.as_bytes()).is_ok());
    }

    #[test]
    fn enforces_string_limit() {
        let huge = format!("\"{}\"", "x".repeat(MAX_STRING_LEN + 1));
        assert!(parse(huge.as_bytes()).is_err());
    }

    #[test]
    fn accessors_and_builders() {
        let value = Json::object([
            ("i", Json::Int(3)),
            ("f", Json::Float(2.5)),
            ("s", Json::string("x")),
            ("b", Json::Bool(true)),
            ("a", Json::array([Json::Null])),
        ]);
        assert_eq!(value.get("i").unwrap().as_i64(), Some(3));
        assert_eq!(value.get("f").unwrap().as_f64(), Some(2.5));
        assert_eq!(value.get("s").unwrap().as_str(), Some("x"));
        assert_eq!(value.get("b").unwrap().as_bool(), Some(true));
        assert_eq!(value.get("a").unwrap().as_array().unwrap().len(), 1);
        assert_eq!(value.get("missing"), None);
    }

    #[test]
    fn integral_floats_keep_their_type_after_roundtrip() {
        for value in [
            Json::Float(0.0),
            Json::Float(-0.0),
            Json::Float(1.0),
            Json::Float(9.223_372_036_854_775_8e17),
            Json::Float(1.5e300),
            Json::Float(f64::MAX),
        ] {
            let encoded = value.to_string();
            let parsed = parse(encoded.as_bytes()).unwrap();
            assert!(
                matches!(parsed, Json::Float(_)),
                "{encoded} lost its float type"
            );
            assert_eq!(parsed, value, "{encoded}");
        }
        let fuzz_case = br#"{"a":[922337203685477580.7,1.5e300]}"#;
        let first = parse(fuzz_case).unwrap();
        let encoded = first.to_string();
        assert_eq!(parse(encoded.as_bytes()).unwrap(), first);
    }

    #[test]
    fn large_integers_degrade_to_finite_float() {
        let value = parse_ok("9223372036854775808").as_f64().unwrap();
        assert!(value.is_finite());
        assert!(value > 9.2e18);
    }
}

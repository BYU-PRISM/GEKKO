//! A small JSON reader for the files APMonitor writes.
//!
//! Besides standard JSON it accepts `NaN`, `Inf`, `+Inf`, `-Inf` and
//! `Infinity`, which APMonitor writes for values that are not finite. All
//! of them read as NaN, the value Python GEKKO gives them.

use crate::error::{GekkoError, Result};

/// A JSON value. Objects keep the order of their keys.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    /// `null`
    Null,
    /// `true` or `false`
    Bool(bool),
    /// A number, with whether it was written as an integer.
    Number(f64, bool),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, in file order.
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Read a JSON document.
    pub fn parse(text: &str) -> Result<Json> {
        let mut p = Parser { bytes: text.as_bytes(), pos: 0 };
        p.space();
        let value = p.value()?;
        p.space();
        if p.pos != p.bytes.len() {
            return Err(p.error("text after the end of the document"));
        }
        Ok(value)
    }

    /// Member `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The members of an object, in file order.
    pub fn members(&self) -> &[(String, Json)] {
        match self {
            Json::Object(items) => items,
            _ => &[],
        }
    }

    /// The number, also for a number inside a one-element array.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(v, _) => Some(*v),
            Json::Bool(b) => Some(*b as i64 as f64),
            Json::Array(items) if items.len() == 1 => items[0].as_f64(),
            _ => None,
        }
    }

    /// The string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    /// The elements of an array.
    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    /// An array of numbers, or one number as an array of one. Values that
    /// are not numbers read as NaN.
    pub fn as_f64_vec(&self) -> Option<Vec<f64>> {
        match self {
            Json::Array(items) => Some(items.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect()),
            Json::Number(v, _) => Some(vec![*v]),
            _ => None,
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Parser<'_> {
    fn error(&self, what: &str) -> GekkoError {
        GekkoError::Parse(format!("JSON: {what} at byte {}", self.pos))
    }

    fn space(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn word(&mut self, word: &str) -> bool {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Result<Json> {
        match self.peek() {
            None => Err(self.error("unexpected end")),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(_) => {
                if self.word("null") {
                    Ok(Json::Null)
                } else if self.word("true") {
                    Ok(Json::Bool(true))
                } else if self.word("false") {
                    Ok(Json::Bool(false))
                } else {
                    self.number()
                }
            }
        }
    }

    fn number(&mut self) -> Result<Json> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'+') | Some(b'-')) {
            self.pos += 1;
        }
        for word in ["Infinity", "Inf", "NaN", "nan", "inf"] {
            if self.word(word) {
                return Ok(Json::Number(f64::NAN, false));
            }
        }
        let mut integer = true;
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => {}
                b'.' | b'e' | b'E' | b'+' | b'-' | b'd' | b'D' => integer = false,
                _ => break,
            }
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| self.error("bad number"))?;
        // Fortran may write the exponent with D
        let text = text.replace(['d', 'D'], "E");
        let text = text.strip_prefix('+').unwrap_or(&text);
        match text.parse::<f64>() {
            Ok(v) => Ok(Json::Number(v, integer)),
            Err(_) => Err(self.error("bad number")),
        }
    }

    fn string(&mut self) -> Result<String> {
        self.pos += 1; // opening quote
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = self.peek().ok_or_else(|| self.error("string without end"))?;
            self.pos += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = self.peek().ok_or_else(|| self.error("string without end"))?;
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let hex = self.bytes.get(self.pos..self.pos + 4).ok_or_else(|| self.error("bad escape"))?;
                            let hex = std::str::from_utf8(hex).map_err(|_| self.error("bad escape"))?;
                            let mut code = u32::from_str_radix(hex, 16).map_err(|_| self.error("bad escape"))?;
                            self.pos += 4;
                            // a character outside the basic plane is written as two escapes
                            if (0xd800..0xdc00).contains(&code) && self.bytes[self.pos..].starts_with(b"\\u") {
                                let low = self.bytes.get(self.pos + 2..self.pos + 6);
                                let low = low.and_then(|hex| std::str::from_utf8(hex).ok());
                                if let Some(low) = low.and_then(|hex| u32::from_str_radix(hex, 16).ok()) {
                                    if (0xdc00..0xe000).contains(&low) {
                                        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                                        self.pos += 6;
                                    }
                                }
                            }
                            let ch = char::from_u32(code).unwrap_or('\u{fffd}');
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| self.error("string is not UTF-8"))
    }

    fn array(&mut self) -> Result<Json> {
        self.pos += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.space();
            items.push(self.value()?);
            self.space();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.error("expected , or ]")),
            }
        }
    }

    fn object(&mut self) -> Result<Json> {
        self.pos += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(items));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err(self.error("expected a key"));
            }
            let key = self.string()?;
            self.space();
            if self.peek() != Some(b':') {
                return Err(self.error("expected :"));
            }
            self.pos += 1;
            self.space();
            let value = self.value()?;
            items.push((key, value));
            self.space();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(items));
                }
                _ => return Err(self.error("expected , or }")),
            }
        }
    }
}

/// Text of a string as a JSON string, with quotes.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_apm_writes() {
        let text = "{\n  \"time\" : [ 0.00              ,   2.0000000000E+00],\n  \"v1\" : [   1.0000000570E+00],\n \"APM\" : { \"IMODE\" : 3, \"OTOL\" :  1.0E-06 },\n \"SV\" : [\"v1\", \"slk_1\"], \"none\": [] }";
        let json = Json::parse(text).unwrap();
        assert_eq!(json.get("time").unwrap().as_f64_vec().unwrap(), vec![0.0, 2.0]);
        assert_eq!(json.get("v1").unwrap().as_f64().unwrap(), 1.000000057);
        assert_eq!(json.get("APM").unwrap().get("IMODE"), Some(&Json::Number(3.0, true)));
        assert_eq!(json.get("APM").unwrap().get("OTOL"), Some(&Json::Number(1e-6, false)));
        assert_eq!(json.get("SV").unwrap().as_array().unwrap()[1].as_str(), Some("slk_1"));
        assert_eq!(json.members().len(), 5);
    }

    #[test]
    fn values_that_are_not_finite_read_as_nan() {
        let json = Json::parse("{\"a\": [1.0, +Inf, -Inf, Inf, NaN, -Infinity, 2]}").unwrap();
        let v = json.get("a").unwrap().as_f64_vec().unwrap();
        assert_eq!(v[0], 1.0);
        assert!(v[1..6].iter().all(|x| x.is_nan()));
        assert_eq!(v[6], 2.0);
    }

    #[test]
    fn rejects_broken_documents() {
        assert!(Json::parse("{\"a\": [1, 2").is_err());
        assert!(Json::parse("{\"a\" 1}").is_err());
        assert!(Json::parse("[1] x").is_err());
    }

    #[test]
    fn a_pair_of_escapes_is_one_character() {
        let json = Json::parse(r#"["\ud83d\ude00", "\u00e9\ud83d", "\ud83dx"]"#).unwrap();
        let items = json.as_array().unwrap();
        assert_eq!(items[0].as_str(), Some("\u{1f600}"));
        assert_eq!(items[1].as_str(), Some("\u{e9}\u{fffd}"));
        assert_eq!(items[2].as_str(), Some("\u{fffd}x"));
    }

    #[test]
    fn strings_round_trip() {
        let quoted = quote("a \"b\"\n\\c");
        assert_eq!(Json::parse(&quoted).unwrap().as_str(), Some("a \"b\"\n\\c"));
    }
}

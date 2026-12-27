//! A strict JSON parser that keeps numbers as text, so that they can be converted like Jackson does.

use std::fmt::{self, Display};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    /// In the order of the text. A name may occur more than once.
    Object(Vec<(String, Json)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JsonError {
    pub message: String,
    /// byte offset
    pub offset: usize,
}

impl Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.message, self.offset)
    }
}

impl std::error::Error for JsonError {}

impl Json {
    /// Parses the first value of `text` and returns it with the offset of the byte after it.
    /// Anything that follows is ignored.
    pub fn parse_prefix(text: &str) -> Result<(Self, usize), JsonError> {
        let mut parser = Parser { text, offset: 0 };
        parser.skip_space();
        let value = parser.value(0)?;
        Ok((value, parser.offset))
    }
}

/// Jackson's `StreamReadConstraints` limit
const MAX_DEPTH: usize = 500;

struct Parser<'a> {
    text: &'a str,
    offset: usize,
}

impl Parser<'_> {
    fn error<T>(&self, message: impl Into<String>) -> Result<T, JsonError> {
        Err(JsonError {
            message: message.into(),
            offset: self.offset,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.offset).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.offset += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, JsonError> {
        if depth > MAX_DEPTH {
            return self.error("Document nesting depth exceeds the maximum");
        }
        match self.peek() {
            None => self.error("Unexpected end-of-input"),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => {
                for (name, value) in [
                    ("null", Json::Null),
                    ("true", Json::Bool(true)),
                    ("false", Json::Bool(false)),
                ] {
                    if self.text[self.offset..].starts_with(name) {
                        self.offset += name.len();
                        return Ok(value);
                    }
                }
                let c = self.text[self.offset..].chars().next().unwrap_or_default();
                self.error(format!("Unexpected character ('{c}')"))
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.offset += 1;
        let mut members = Vec::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.offset += 1;
            return Ok(Json::Object(members));
        }
        loop {
            self.skip_space();
            if self.peek() != Some(b'"') {
                return self.error("was expecting double-quote to start field name");
            }
            let name = self.string()?;
            self.skip_space();
            if self.peek() != Some(b':') {
                return self.error("was expecting a colon to separate field name and value");
            }
            self.offset += 1;
            self.skip_space();
            members.push((name, self.value(depth + 1)?));
            self.skip_space();
            match self.peek() {
                Some(b',') => self.offset += 1,
                Some(b'}') => {
                    self.offset += 1;
                    return Ok(Json::Object(members));
                }
                _ => return self.error("was expecting comma to separate Object entries"),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.offset += 1;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_space();
            items.push(self.value(depth + 1)?);
            self.skip_space();
            match self.peek() {
                Some(b',') => self.offset += 1,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(Json::Array(items));
                }
                _ => return self.error("was expecting comma to separate Array entries"),
            }
        }
    }

    fn digits(&mut self) -> Result<(), JsonError> {
        let start = self.offset;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.offset += 1;
        }
        if self.offset == start {
            return self.error("Decimal point or sign not followed by a digit");
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Json, JsonError> {
        let start = self.offset;
        if self.peek() == Some(b'-') {
            self.offset += 1;
        }
        let first = self.offset;
        self.digits()?;
        if self.offset - first > 1 && self.text.as_bytes()[first] == b'0' {
            return self.error("Leading zeroes not allowed");
        }
        if self.peek() == Some(b'.') {
            self.offset += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.offset += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            self.digits()?;
        }
        Ok(Json::Number(self.text[start..self.offset].into()))
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.offset += 1;
        let mut value = String::new();
        loop {
            let start = self.offset;
            while self
                .peek()
                .is_some_and(|c| c >= b' ' && c != b'"' && c != b'\\')
            {
                self.offset += 1;
            }
            value.push_str(&self.text[start..self.offset]);
            match self.peek() {
                None => return self.error("Unexpected end-of-input in a String value"),
                Some(b'"') => {
                    self.offset += 1;
                    return Ok(value);
                }
                Some(b'\\') => {
                    self.offset += 1;
                    value.push(self.escape()?);
                }
                Some(_) => return self.error("Illegal unquoted character in a String value"),
            }
        }
    }

    fn escape(&mut self) -> Result<char, JsonError> {
        let Some(c) = self.peek() else {
            return self.error("Unexpected end-of-input in an escape");
        };
        self.offset += 1;
        Ok(match c {
            b'"' | b'\\' | b'/' => c.into(),
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let high = self.hex4()?;
                if (0xD800..0xDC00).contains(&high) && self.text[self.offset..].starts_with("\\u") {
                    let after_high = self.offset;
                    self.offset += 2;
                    let low = self.hex4()?;
                    if (0xDC00..0xE000).contains(&low) {
                        let code = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                        return Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
                    }
                    self.offset = after_high;
                }
                // An unpaired surrogate cannot be represented.
                char::from_u32(high).unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            _ => {
                self.offset -= 1;
                return self.error("Unrecognized character escape");
            }
        })
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let digits = self.text.as_bytes().get(self.offset..self.offset + 4);
        let Some(digits) = digits.filter(|d| d.iter().all(u8::is_ascii_hexdigit)) else {
            return self.error("expected a hex-digit for character escape sequence");
        };
        self.offset += 4;
        Ok(digits.iter().fold(0, |value, &d| {
            value << 4 | char::from(d).to_digit(16).unwrap_or_default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Json, JsonError> {
        Json::parse_prefix(text).map(|(value, _)| value)
    }

    #[test]
    fn parses_every_kind_of_value() {
        let text = r#" {"a": [1, -2.50e+3, true, null], "b": {"\u3042\n\"": ""}, "a": false} rest"#;
        let (value, end) = Json::parse_prefix(text).unwrap();
        assert_eq!(&text[end..], " rest");
        let number = |text: &str| Json::Number(text.into());
        assert_eq!(
            value,
            Json::Object(vec![
                (
                    "a".into(),
                    Json::Array(vec![
                        number("1"),
                        number("-2.50e+3"),
                        Json::Bool(true),
                        Json::Null
                    ])
                ),
                (
                    "b".into(),
                    Json::Object(vec![("あ\n\"".into(), Json::String(String::new()))])
                ),
                ("a".into(), Json::Bool(false)),
            ])
        );
    }

    #[test]
    fn decodes_surrogates() {
        assert_eq!(parse(r#""\ud83c\udfb5""#), Ok(Json::String("🎵".into())));
        assert_eq!(parse(r#""\ud83cx""#), Ok(Json::String("\u{fffd}x".into())));
    }

    #[test]
    fn rejects_malformed_text() {
        for text in [
            "",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "{a:1}",
            "01",
            "-01",
            "1.",
            "-",
            "+1",
            "'a'",
            "\"a",
            "\"\n\"",
            "\"\\x\"",
            "\"\\u12\"",
            "tru",
            "[1 2]",
            "{\"a\" 1}",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
        assert_eq!(parse("0"), Ok(Json::Number("0".into())));
        assert_eq!(parse("-0.5"), Ok(Json::Number("-0.5".into())));
        assert!(parse(&"[".repeat(100_000)).is_err());
    }
}

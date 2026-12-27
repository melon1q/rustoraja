//! libGDX の `JsonReader`/`Json` と同じ緩い JSON。設定ファイルとスキン定義で使う
//!
//! 引用符なしの文字列、コメント、余分なカンマ、カンマの代わりの改行を受け付ける。

use std::fmt;

use serde::de::{self, DeserializeOwned, IntoDeserializer, Visitor, value::StrDeserializer};
use serde::{Deserializer, Serialize};

use crate::java_text;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Long(i64),
    Double(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError(String);

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JsonError {}

impl de::Error for JsonError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(message.to_string())
    }
}

impl JsonValue {
    pub fn parse(text: &str) -> Result<Self, JsonError> {
        let mut parser = Parser { text, position: 0 };
        parser.document()
    }

    /// オブジェクトのメンバー。名前の大文字小文字は区別しない
    pub fn get(&self, name: &str) -> Option<&Self> {
        self.members()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn members(&self) -> impl Iterator<Item = (&str, &Self)> {
        let members: &[_] = match self {
            Self::Object(members) => members,
            _ => &[],
        };
        members.iter().map(|(name, value)| (name.as_str(), value))
    }

    /// 配列の要素、またはオブジェクトのメンバーの値
    pub fn children(&self) -> Vec<&Self> {
        match self {
            Self::Array(values) => values.iter().collect(),
            Self::Object(members) => members.iter().map(|(_, value)| value).collect(),
            _ => Vec::new(),
        }
    }

    pub fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Self::Long(_) | Self::Double(_))
    }

    /// 文字列としての値。配列とオブジェクトには値がない
    pub fn as_string(&self) -> Option<String> {
        match self {
            Self::Bool(value) => Some(value.to_string()),
            Self::Long(value) => Some(value.to_string()),
            Self::Double(value) => Some(java_text::double_to_string(*value)),
            Self::String(value) => Some(value.clone()),
            Self::Null | Self::Array(_) | Self::Object(_) => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            Self::Long(value) => Some(*value != 0),
            Self::Double(value) => Some(*value != 0.0),
            Self::String(value) => Some(value.eq_ignore_ascii_case("true")),
            Self::Null | Self::Array(_) | Self::Object(_) => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Bool(value) => Some((*value).into()),
            Self::Long(value) => Some(*value),
            Self::Double(value) => Some(*value as i64),
            Self::String(value) => value.parse().ok(),
            Self::Null | Self::Array(_) | Self::Object(_) => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Long(value) => Some(*value as i32),
            Self::Double(value) => Some(*value as i32),
            Self::String(value) => value.parse().ok(),
            value => value.as_i64().map(|value| value as i32),
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Bool(value) => Some((*value).into()),
            Self::Long(value) => Some(*value as f64),
            Self::Double(value) => Some(*value),
            Self::String(value) => java_text::parse_double(value),
            Self::Null | Self::Array(_) | Self::Object(_) => None,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Long(value) => Some(*value as f32),
            Self::String(value) => java_text::parse_float(value),
            value => value.as_f64().map(|value| value as f32),
        }
    }

    /// `Json.fromJson` と同じ型変換をしながら読む。値が `null` のメンバーはないものとして扱う
    pub fn read<T: DeserializeOwned>(&self) -> Result<T, JsonError> {
        T::deserialize(self)
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Long(_) | Self::Double(_) => "number",
            Self::String(_) => "string",
            Self::Array(_) => "array",
            Self::Object(_) => "object",
        }
    }

    fn mismatch(&self, wanted: &str) -> JsonError {
        JsonError(format!(
            "Value cannot be converted to {wanted}: {}",
            self.type_name()
        ))
    }
}

pub fn from_str<T: DeserializeOwned>(text: &str) -> Result<T, JsonError> {
    JsonValue::parse(text)?.read()
}

/// 整形した JSON にする
pub fn to_string<T: Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string_pretty(value).expect("the ported types contain only JSON values")
}

struct Parser<'a> {
    text: &'a str,
    position: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.position).copied()
    }

    fn error<T>(&self) -> Result<T, JsonError> {
        let line = 1 + self.text[..self.position].matches('\n').count();
        Err(JsonError(format!("Error parsing JSON on line {line}")))
    }

    fn at_comment(&self) -> bool {
        let rest = &self.text.as_bytes()[self.position..];
        rest.starts_with(b"//") || rest.starts_with(b"/*")
    }

    /// 空白とコメントを読み飛ばす。改行があったかどうかを返す
    fn skip_space(&mut self) -> Result<bool, JsonError> {
        let mut newline = false;
        loop {
            match self.peek() {
                Some(b' ' | b'\t') => self.position += 1,
                Some(b'\r' | b'\n') => {
                    newline = true;
                    self.position += 1;
                }
                Some(b'/') if self.at_comment() => {
                    let block = self.text.as_bytes()[self.position + 1] == b'*';
                    let end = if block { "*/" } else { "\n" };
                    let body = &self.text[self.position + 2..];
                    self.position += match body.find(end) {
                        Some(length) if block => length + 4,
                        // 改行はカンマの代わりになるので残す
                        Some(length) => length + 2,
                        None if block => return self.error(),
                        None => body.len() + 2,
                    };
                }
                _ => return Ok(newline),
            }
        }
    }

    /// 要素の区切り。`false` なら次の要素はない
    fn separator(&mut self) -> Result<bool, JsonError> {
        let newline = self.skip_space()?;
        if self.peek() == Some(b',') {
            self.position += 1;
            self.skip_space()?;
            return Ok(true);
        }
        Ok(newline)
    }

    fn document(&mut self) -> Result<JsonValue, JsonError> {
        self.skip_space()?;
        let value = match self.peek() {
            None => return Ok(JsonValue::Null),
            Some(b'{' | b'[') => self.value()?,
            Some(_) => {
                // 波括弧のないオブジェクトか、1つの値
                let start = self.position;
                let named = self.name().is_ok() && {
                    self.skip_space()?;
                    self.peek() == Some(b':')
                };
                self.position = start;
                if named {
                    self.object(None)?
                } else {
                    self.value()?
                }
            }
        };
        self.skip_space()?;
        match self.peek() {
            None => Ok(value),
            Some(_) => self.error(),
        }
    }

    fn value(&mut self) -> Result<JsonValue, JsonError> {
        match self.peek() {
            Some(b'{') => {
                self.position += 1;
                self.object(Some(b'}'))
            }
            Some(b'[') => {
                self.position += 1;
                self.array()
            }
            Some(b'"') => self.quoted().map(JsonValue::String),
            Some(b':' | b',' | b'}' | b']') | None => self.error(),
            Some(_) => Ok(literal(self.unquoted(b"\r\n,}]"))),
        }
    }

    fn object(&mut self, end: Option<u8>) -> Result<JsonValue, JsonError> {
        let mut members = Vec::new();
        self.skip_space()?;
        let mut separated = true;
        loop {
            if self.peek() == end {
                self.position += usize::from(end.is_some());
                return Ok(JsonValue::Object(members));
            }
            if !separated {
                return self.error();
            }
            let name = self.name()?;
            self.skip_space()?;
            if self.peek() != Some(b':') {
                return self.error();
            }
            self.position += 1;
            self.skip_space()?;
            members.push((name, self.value()?));
            separated = self.separator()?;
        }
    }

    fn array(&mut self) -> Result<JsonValue, JsonError> {
        let mut values = Vec::new();
        self.skip_space()?;
        let mut separated = true;
        loop {
            if self.peek() == Some(b']') {
                self.position += 1;
                return Ok(JsonValue::Array(values));
            }
            if !separated {
                return self.error();
            }
            values.push(self.value()?);
            separated = self.separator()?;
        }
    }

    fn name(&mut self) -> Result<String, JsonError> {
        match self.peek() {
            Some(b'"') => self.quoted(),
            Some(b':' | b',' | b'}') | None => self.error(),
            Some(_) => Ok(self.unquoted(b"\r\n:").to_string()),
        }
    }

    fn unquoted(&mut self, end: &[u8]) -> &str {
        let start = self.position;
        while self
            .peek()
            .is_some_and(|c| !end.contains(&c) && !(c == b'/' && self.at_comment()))
        {
            self.position += 1;
        }
        self.text[start..self.position].trim_end_matches([' ', '\t'])
    }

    fn quoted(&mut self) -> Result<String, JsonError> {
        self.position += 1;
        let mut value = String::new();
        loop {
            let rest = &self.text[self.position..];
            let Some(length) = rest.find(['"', '\\']) else {
                return self.error();
            };
            value.push_str(&rest[..length]);
            self.position += length + 1;
            if rest.as_bytes()[length] == b'"' {
                return Ok(value);
            }
            let Some(escape) = self.peek() else {
                return self.error();
            };
            self.position += 1;
            value.push(match escape {
                b'"' | b'\\' | b'/' => escape.into(),
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => self.unicode()?,
                _ => return self.error(),
            });
        }
    }

    fn unicode(&mut self) -> Result<char, JsonError> {
        let Some(high) = self.hex() else {
            return self.error();
        };
        if (0xd800..0xdc00).contains(&high) && self.text[self.position..].starts_with("\\u") {
            let start = self.position;
            self.position += 2;
            if let Some(low @ 0xdc00..0xe000) = self.hex() {
                let code = 0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00);
                return Ok(char::from_u32(code).expect("a surrogate pair"));
            }
            self.position = start;
        }
        // 対になっていないサロゲートは文字にできない
        Ok(char::from_u32(high).unwrap_or(char::REPLACEMENT_CHARACTER))
    }

    fn hex(&mut self) -> Option<u32> {
        let digits = self.text.get(self.position..self.position + 4)?;
        let value = u32::from_str_radix(digits, 16).ok()?;
        self.position += 4;
        Some(value)
    }
}

/// 引用符なしの値の型を決める
fn literal(text: &str) -> JsonValue {
    match text {
        "true" => return JsonValue::Bool(true),
        "false" => return JsonValue::Bool(false),
        "null" => return JsonValue::Null,
        _ => {}
    }
    let digits = |c: u8| matches!(c, b'0'..=b'9' | b'-' | b'+');
    let fraction = |c: u8| matches!(c, b'.' | b'e' | b'E');
    let number = if text.bytes().all(digits) {
        text.parse().ok().map(JsonValue::Long)
    } else if text.bytes().all(|c| digits(c) || fraction(c)) {
        java_text::parse_double(text).map(JsonValue::Double)
    } else {
        None
    };
    number.unwrap_or_else(|| JsonValue::String(text.into()))
}

macro_rules! number {
    ($($method:ident $visit:ident $read:ident $type:ty,)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
            let value = match self {
                JsonValue::Long(_) | JsonValue::Double(_) | JsonValue::String(_) => self.$read(),
                _ => None,
            };
            let value = value.and_then(|value| <$type>::try_from(value).ok());
            visitor.$visit(value.ok_or_else(|| self.mismatch(stringify!($type)))?)
        }
    )*};
}

impl<'de> Deserializer<'de> for &'de JsonValue {
    type Error = JsonError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        match self {
            JsonValue::Null => visitor.visit_unit(),
            JsonValue::Bool(value) => visitor.visit_bool(*value),
            JsonValue::Long(value) => visitor.visit_i64(*value),
            JsonValue::Double(value) => visitor.visit_f64(*value),
            JsonValue::String(value) => visitor.visit_str(value),
            JsonValue::Array(_) => self.deserialize_seq(visitor),
            JsonValue::Object(_) => self.deserialize_map(visitor),
        }
    }

    number! {
        deserialize_i8 visit_i8 as_i32 i8,
        deserialize_i16 visit_i16 as_i32 i16,
        deserialize_i32 visit_i32 as_i32 i32,
        deserialize_i64 visit_i64 as_i64 i64,
        deserialize_u8 visit_u8 as_i32 u8,
        deserialize_u16 visit_u16 as_i32 u16,
        deserialize_u32 visit_u32 as_i32 u32,
        deserialize_u64 visit_u64 as_i64 u64,
        deserialize_f32 visit_f32 as_f32 f32,
        deserialize_f64 visit_f64 as_f64 f64,
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        match self {
            JsonValue::Bool(value) => visitor.visit_bool(*value),
            JsonValue::String(value) => visitor.visit_bool(value.eq_ignore_ascii_case("true")),
            JsonValue::Long(_) | JsonValue::Double(_) => visitor.visit_bool(false),
            _ => Err(self.mismatch("boolean")),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        // 配列の `null` 要素は空文字列とする
        if *self == JsonValue::Null {
            return visitor.visit_str("");
        }
        let value = self.as_string().ok_or_else(|| self.mismatch("string"))?;
        visitor.visit_string(value)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        self.deserialize_str(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        match self {
            JsonValue::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        match self {
            JsonValue::Array(values) => visitor.visit_seq(Elements(values.iter())),
            // 配列の `null` 要素
            JsonValue::Null => visitor.visit_seq(Elements([].iter())),
            _ => Err(self.mismatch("array")),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, JsonError> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        match self {
            JsonValue::Object(members) => visitor.visit_map(Members {
                members: members.iter(),
                value: None,
            }),
            _ => Err(self.mismatch("object")),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, JsonError> {
        match self {
            // 配列の `null` 要素。全てのメンバーが初期値になる
            JsonValue::Null => visitor.visit_map(Members {
                members: [].iter(),
                value: None,
            }),
            _ => self.deserialize_map(visitor),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, JsonError> {
        let name = self.as_string().ok_or_else(|| self.mismatch("enum"))?;
        let name: StrDeserializer<'_, JsonError> = name.as_str().into_deserializer();
        name.deserialize_enum("", &[], visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, JsonError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, JsonError> {
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        char bytes byte_buf unit unit_struct tuple_struct identifier
    }
}

struct Elements<'de>(std::slice::Iter<'de, JsonValue>);

impl<'de> de::SeqAccess<'de> for Elements<'de> {
    type Error = JsonError;

    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, JsonError> {
        self.0
            .next()
            .map(|value| seed.deserialize(value))
            .transpose()
    }
}

struct Members<'de> {
    members: std::slice::Iter<'de, (String, JsonValue)>,
    value: Option<&'de JsonValue>,
}

impl<'de> de::MapAccess<'de> for Members<'de> {
    type Error = JsonError;

    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, JsonError> {
        let Some((name, value)) = self.members.find(|member| member.1 != JsonValue::Null) else {
            return Ok(None);
        };
        self.value = Some(value);
        let name: StrDeserializer<'_, JsonError> = name.as_str().into_deserializer();
        seed.deserialize(name).map(Some)
    }

    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, JsonError> {
        seed.deserialize(self.value.take().expect("a key was read before"))
    }
}

/// `name()` と `ALL` を持つ列挙型を名前で読み書きする
macro_rules! serde_by_name {
    ($($type:ty),* $(,)?) => {$(
        impl serde::Serialize for $type {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                serializer.serialize_str(self.name())
            }
        }

        impl<'de> serde::Deserialize<'de> for $type {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                let name = String::deserialize(deserializer)?;
                Self::ALL.into_iter().find(|value| value.name() == name).ok_or_else(|| {
                    serde::de::Error::custom(format_args!("unknown {}: {name}", stringify!($type)))
                })
            }
        }
    )*};
}
pub(crate) use serde_by_name;

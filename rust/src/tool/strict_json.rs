//! JSON that is refused when a member is repeated or anything follows it

use std::{fmt, io};

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Self)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut elements: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(Strict(value)) = elements.next_element()? {
            values.push(value);
        }
        Ok(values.into())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<Value, A::Error> {
        let mut values = Map::new();
        while let Some((name, Strict(value))) = members.next_entry::<String, _>()? {
            if values.contains_key(&name) {
                return Err(A::Error::custom(format_args!("Duplicate field '{name}'")));
            }
            values.insert(name, value);
        }
        Ok(values.into())
    }
}

pub fn parse(bytes: &[u8]) -> io::Result<Value> {
    let Strict(value) = serde_json::from_slice(bytes)?;
    Ok(value)
}

#[test]
fn repeated_members_and_trailing_text_are_refused() {
    let text = br#"{"a":[1,-2,0.5,null,true],"b":{"a":"x"}}"#;
    let expected: Value = serde_json::from_slice(text).unwrap();
    assert_eq!(parse(text).unwrap(), expected);
    for bad in [
        r#"{"a":1,"a":1}"#,
        r#"[{"a":{"b":1,"b":2}}]"#,
        "{} {}",
        "",
        "{",
    ] {
        assert!(parse(bad.as_bytes()).is_err(), "{bad}");
    }
}

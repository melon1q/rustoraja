//! LuaJ と同じ値の変換

use mlua::{Error, Lua, Result, Value};

use crate::java_text::{double_to_string, float_to_string};

/// タイマーがオフ
pub const TIMER_OFF: i64 = i64::MIN;

pub fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim_matches(' ');
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1.0, digits),
        None => (1.0, text),
    };
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        return Some(sign * i64::from_str_radix(hex, 16).ok()? as f64);
    }
    let is_decimal = |c: char| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-');
    text.chars().all(is_decimal).then(|| text.parse().ok())?
}

/// 数か、数と読める文字列
pub fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(number) => Some(*number as f64),
        Value::Number(number) => Some(*number),
        Value::String(text) => parse_number(&text.to_str().ok()?),
        _ => None,
    }
}

pub fn is_number(value: &Value) -> bool {
    number(value).is_some()
}

/// 文字列か数
pub fn is_string(value: &Value) -> bool {
    matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    )
}

/// 数でなければ 0
pub fn long(value: &Value) -> i64 {
    number(value).unwrap_or(0.0) as i64
}

/// 数でなければ 0
pub fn int(value: &Value) -> i32 {
    long(value) as i32
}

/// 数でなければ 0
pub fn float(value: &Value) -> f32 {
    number(value).unwrap_or(0.0) as f32
}

pub fn boolean(value: &Value) -> bool {
    !matches!(value, Value::Nil | Value::Boolean(false))
}

/// 数の表記。整数は小数点を付けず、小数は `float` の精度
pub fn number_text(value: f64) -> String {
    const LONG_LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if value.is_nan() {
        "nan".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 { "inf" } else { "-inf" }.to_owned()
    } else if value.trunc() == value && (-LONG_LIMIT..LONG_LIMIT).contains(&value) {
        (value as i64).to_string()
    } else if value.abs() >= LONG_LIMIT || value as f32 == 0.0 {
        double_to_string(value)
    } else {
        float_to_string(value as f32)
    }
}

pub fn text(value: &Value) -> String {
    match value {
        Value::Nil => "nil".to_owned(),
        Value::Boolean(value) => value.to_string(),
        Value::Integer(value) => value.to_string(),
        Value::Number(value) => number_text(*value),
        Value::String(value) => value.to_string_lossy(),
        other => format!("{}: {:p}", other.type_name(), other.to_pointer()),
    }
}

fn mismatch(expected: &str, value: &Value) -> Error {
    Error::runtime(format!(
        "bad argument: {expected} expected, got {}",
        value.type_name()
    ))
}

pub fn check_number(value: &Value) -> Result<f64> {
    number(value).ok_or_else(|| mismatch("number", value))
}

pub fn check_long(value: &Value) -> Result<i64> {
    Ok(check_number(value)? as i64)
}

pub fn check_int(value: &Value) -> Result<i32> {
    Ok(check_long(value)? as i32)
}

pub fn check_text(value: &Value) -> Result<String> {
    if is_string(value) {
        Ok(text(value))
    } else {
        Err(mismatch("string", value))
    }
}

/// 値が nil なら `default`
pub fn optional<T>(value: &Value, default: T, check: fn(&Value) -> Result<T>) -> Result<T> {
    if value.is_nil() {
        Ok(default)
    } else {
        check(value)
    }
}

/// タイマーの値
pub fn timer(micros: Option<i64>) -> f64 {
    micros.unwrap_or(TIMER_OFF) as f64
}

pub fn timer_micros(value: &Value) -> Option<i64> {
    Some(long(value)).filter(|&micros| micros != TIMER_OFF)
}

/// 整数の項目。無い値は `Integer.MIN_VALUE`
pub fn integer_property(value: Option<i32>) -> i32 {
    value.unwrap_or(i32::MIN)
}

/// 小数の項目。無い値は `Float.MIN_VALUE`
pub fn float_property(value: Option<f32>) -> f64 {
    value.unwrap_or(f32::from_bits(1)).into()
}

pub fn string(lua: &Lua, text: &str) -> Result<Value> {
    lua.create_string(text).map(Value::String)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_follow_luaj() {
        let lua = Lua::new();
        let value = |text: &str| string(&lua, text).unwrap();
        for (text, expected) in [
            ("0x10", 16),
            (" 12 ", 12),
            ("1.9", 1),
            ("abc", 0),
            ("inf", 0),
        ] {
            assert_eq!(int(&value(text)), expected, "{text}");
        }
        assert_eq!(int(&Value::Number(3e9)), -1_294_967_296);
        assert_eq!(int(&Value::Boolean(true)), 0);
        assert!(is_number(&value("12")) && !is_number(&value("")));
        assert!(is_string(&Value::Integer(1)) && !is_string(&Value::Nil));
        for (number, expected) in [
            (1.5, "1.5"),
            (1e15, "1000000000000000"),
            (1e100, "1.0E100"),
            (1e-50, "1.0E-50"),
            (2f64.powi(63), "9.223372036854776E18"),
            (1.0 / 3.0, "0.33333334"),
            (f64::NAN, "nan"),
            (f64::NEG_INFINITY, "-inf"),
            (i64::MIN as f64, "-9223372036854775808"),
        ] {
            assert_eq!(number_text(number), expected);
        }
        assert_eq!(timer_micros(&Value::Number(timer(None))), None);
        assert_eq!(timer_micros(&Value::Number(timer(Some(5)))), Some(5));
    }
}

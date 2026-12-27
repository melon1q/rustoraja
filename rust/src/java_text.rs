//! Java string and number conversions that differ from the Rust standard library.

/// `String.trim()`: removes every character up to U+0020, but no other white space.
pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(|c| c <= ' ')
}

/// `Character.digit` for ASCII and full width characters, the ones that occur in charts.
fn digit(c: char, radix: u32) -> Option<u32> {
    let c = match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        'Ａ'..='Ｚ' => char::from(b'A' + (c as u32 - 'Ａ' as u32) as u8),
        'ａ'..='ｚ' => char::from(b'a' + (c as u32 - 'ａ' as u32) as u8),
        _ => c,
    };
    c.to_digit(radix)
}

/// `Integer.parseInt(text, radix)`
pub(crate) fn parse_int_radix(text: &str, radix: u32) -> Option<i32> {
    let (negative, digits) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() {
        return None;
    }
    let mut value = 0_i64;
    for c in digits.chars() {
        value = value * i64::from(radix) - i64::from(digit(c, radix)?);
        if value < i64::from(i32::MIN) {
            return None;
        }
    }
    (if negative { value } else { -value }).try_into().ok()
}

/// `Integer.parseInt(text)`
pub(crate) fn parse_int(text: &str) -> Option<i32> {
    parse_int_radix(text, 10)
}

/// The part of a floating point literal that Rust can parse, if `text` is one in Java.
/// Hexadecimal literals are not supported.
fn float_literal(text: &str) -> Option<&str> {
    let text = trim(text);
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if matches!(unsigned, "NaN" | "Infinity") {
        return Some(text);
    }
    let text = text.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(text);
    let is_number = !text.is_empty()
        && text
            .bytes()
            .all(|c| c.is_ascii_digit() || b"+-.eE".contains(&c));
    is_number.then_some(text)
}

/// `Double.parseDouble`
pub(crate) fn parse_double(text: &str) -> Option<f64> {
    float_literal(text)?.parse().ok()
}

/// `Float.parseFloat`
pub(crate) fn parse_float(text: &str) -> Option<f32> {
    float_literal(text)?.parse().ok()
}

/// `Double.toString`
pub(crate) fn double_to_string(value: f64) -> String {
    to_java_notation(value, &format!("{value:e}"), &format!("{value:.1e}"), |s| {
        s.parse() == Ok(value)
    })
}

/// `Float.toString`
pub(crate) fn float_to_string(value: f32) -> String {
    let scientific = (format!("{value:e}"), format!("{value:.1e}"));
    to_java_notation(value.into(), &scientific.0, &scientific.1, |s| {
        s.parse() == Ok(value)
    })
}

/// `shortest` and `two_digits` are the value in Rust's scientific notation. Java prefers two digits
/// to one if they are closer to the value, which is only visible for the smallest subnormals.
fn to_java_notation(
    value: f64,
    shortest: &str,
    two_digits: &str,
    is_exact: impl Fn(&str) -> bool,
) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if value.is_infinite() {
        return format!("{sign}Infinity");
    }
    if value == 0.0 {
        return format!("{sign}0.0");
    }
    let one_digit = !shortest.contains('.');
    let text = if one_digit && is_exact(two_digits) {
        two_digits
    } else {
        shortest
    };
    let (mantissa, exponent) = text.trim_start_matches('-').split_once('e').unwrap();
    let digits = mantissa.replace('.', "");
    let digits = match digits.trim_end_matches('0') {
        "" => "0",
        digits => digits,
    };
    let exponent: i32 = exponent.parse().unwrap();
    let or_zero = |fraction: &str| match fraction {
        "" => "0".to_string(),
        fraction => fraction.to_string(),
    };
    if !(-3..7).contains(&exponent) {
        return format!(
            "{sign}{}.{}E{exponent}",
            &digits[..1],
            or_zero(&digits[1..])
        );
    }
    if exponent < 0 {
        let zeros = "0".repeat((-exponent - 1) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let integer = exponent as usize + 1;
    let digits = format!("{digits:0<integer$}");
    format!(
        "{sign}{}.{}",
        &digits[..integer],
        or_zero(&digits[integer..])
    )
}

/// `String.length()`, in UTF-16 units
pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `text.substring(0, min(length, text.length()))`, without a half surrogate pair at the end
pub(crate) fn utf16_prefix(text: &str, length: usize) -> &str {
    let mut rest = length;
    let end = text.char_indices().find(|(_, c)| {
        let fits = c.len_utf16() <= rest;
        rest = rest.saturating_sub(c.len_utf16());
        !fits
    });
    end.map_or(text, |(end, _)| &text[..end])
}

/// `String.CASE_INSENSITIVE_ORDER`
pub(crate) fn compare_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars().map(fold_case).cmp(b.chars().map(fold_case))
}

/// `Character.toLowerCase(Character.toUpperCase(c))`
fn fold_case(c: char) -> char {
    fn single(mut mapped: impl Iterator<Item = char>, c: char) -> char {
        let first = mapped.next().unwrap_or(c);
        if mapped.next().is_none() { first } else { c }
    }
    let upper = single(c.to_uppercase(), c);
    // 'İ' だけは単純な対応が別にある
    if upper == 'İ' {
        return 'i';
    }
    single(upper.to_lowercase(), upper)
}

/// `Character.isWhitespace`
pub(crate) fn is_whitespace(c: char) -> bool {
    match c {
        '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{85}' => false,
        '\u{1c}'..='\u{1f}' => true,
        _ => c.is_whitespace(),
    }
}

/// `String.isBlank()`
pub(crate) fn is_blank(text: &str) -> bool {
    text.chars().all(is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_integers_like_java() {
        for (text, expected) in [
            ("12", Some(12)),
            ("+7", Some(7)),
            ("-2147483648", Some(i32::MIN)),
            ("2147483648", None),
            ("１２", Some(12)),
            ("", None),
            ("-", None),
            (" 1", None),
            ("1.0", None),
        ] {
            assert_eq!(parse_int(text), expected, "{text}");
        }
        assert_eq!(parse_int_radix("ZZ", 36), Some(1295));
        assert_eq!(parse_int_radix("zz", 36), Some(1295));
    }

    #[test]
    fn parses_floats_like_java() {
        for (text, expected) in [
            (" 1.5 ", Some(1.5)),
            ("1.", Some(1.0)),
            (".5f", Some(0.5)),
            ("1e3D", Some(1000.0)),
            ("-Infinity", Some(f64::NEG_INFINITY)),
            ("inf", None),
            ("infinity", None),
            ("nan", None),
            ("1,5", None),
            ("f", None),
            ("", None),
        ] {
            assert_eq!(parse_double(text), expected, "{text}");
        }
        assert!(parse_double("NaN").unwrap().is_nan());
        assert_eq!(parse_float("0.1"), Some(0.1));
    }

    #[test]
    fn formats_floats_like_java() {
        for (value, expected) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (100.0, "100.0"),
            (123.456, "123.456"),
            (0.001, "0.001"),
            (0.0001, "1.0E-4"),
            (9_999_999.0, "9999999.0"),
            (10_000_000.0, "1.0E7"),
            (1.234e25, "1.234E25"),
            (-0.05, "-0.05"),
            (f64::from_bits(1), "4.9E-324"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            assert_eq!(double_to_string(value), expected);
        }
        assert_eq!(float_to_string(0.1), "0.1");
        assert_eq!(float_to_string(1e10), "1.0E10");
        assert_eq!(float_to_string(f32::from_bits(1)), "1.4E-45");
    }
}

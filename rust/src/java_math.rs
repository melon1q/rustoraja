//! Java number semantics that differ from the Rust standard library.

/// `Math.round(double)`: ties go towards positive infinity, unlike [`f64::round`].
pub(crate) fn round_half_up(value: f64) -> i64 {
    let floor = value.floor();
    (if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }) as i64
}

/// `String.format(Locale.ROOT, "%.<decimals>f", value)` for finite values.
///
/// Java rounds the shortest decimal representation half up, while Rust rounds the exact binary
/// value half to even: 0.15 becomes "0.2" in Java and "0.1" in Rust.
pub(crate) fn format_fixed(value: f64, decimals: usize) -> String {
    let shortest = value.abs().to_string();
    let (integer, fraction) = shortest.split_once('.').unwrap_or((&shortest, ""));
    let round_up = fraction
        .as_bytes()
        .get(decimals)
        .is_some_and(|&d| d >= b'5');
    let kept = &fraction[..fraction.len().min(decimals)];
    let mut digits = format!("{integer}{kept:0<decimals$}").into_bytes();
    if round_up {
        // Carry over trailing nines.
        let nines = digits.iter().rev().take_while(|&&d| d == b'9').count();
        let first_nine = digits.len() - nines;
        digits[first_nine..].fill(b'0');
        match first_nine.checked_sub(1) {
            Some(last) => digits[last] += 1,
            None => digits.insert(0, b'1'),
        }
    }
    let mut text: String = digits.into_iter().map(char::from).collect();
    if decimals > 0 {
        text.insert(text.len() - decimals, '.');
    }
    if value.is_sign_negative() {
        text.insert(0, '-');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_like_java() {
        for (value, expected) in [
            (0.5, 1),
            (-0.5, 0),
            (-1.5, -1),
            (2.5, 3),
            (0.499_999_999_999_999_94, 0),
            (-1e-20, 0),
        ] {
            assert_eq!(round_half_up(value), expected, "{value}");
        }
    }

    #[test]
    fn formats_like_java() {
        for (value, decimals, expected) in [
            (0.15, 1, "0.2"),
            (0.25, 1, "0.3"),
            (1.005, 2, "1.01"),
            (9.96, 1, "10.0"),
            (99.5, 0, "100"),
            (3.0, 2, "3.00"),
            (-0.04, 1, "-0.0"),
            (20.0, 1, "20.0"),
        ] {
            assert_eq!(format_fixed(value, decimals), expected, "{value}");
        }
    }
}

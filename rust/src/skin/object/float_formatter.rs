const MAX_DIGITS: usize = 8;
const POWERS_OF_TEN: [f64; MAX_DIGITS + 1] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8];

/// 小数点数の配列表現フォーマッター
///
/// 配列の先頭は常に -1 で、符号・整数部・小数点・小数部が続く。値は 0-9 の数字か、
/// 逆ゼロ・小数点・符号の画像番号、または空白を表す -1。
#[derive(Debug, Clone)]
pub struct FloatFormatter {
    integer_digits: usize,
    fraction_digits: usize,
    /// 符号を表示するなら 1
    sign: usize,
    zero_padding: i32,
    digits: Vec<i32>,
}

impl FloatFormatter {
    const REVERSE_ZERO: i32 = 10;
    const DECIMAL_POINT: i32 = 11;
    const SIGN_SYMBOL: i32 = 12;

    /// 整数桁 + 小数桁 が 8 を超える場合は小数桁優先で 8 となる。
    ///
    /// `zero_padding` は 0: なし、1: 0 で埋める、2: 逆ゼロで埋める。範囲外は丸める
    pub fn new(integer_digits: i32, fraction_digits: i32, sign: bool, zero_padding: i32) -> Self {
        let integer = integer_digits.max(0) as usize;
        let fraction = (fraction_digits.max(0) as usize).min(MAX_DIGITS);
        let integer = integer.min(MAX_DIGITS - fraction);
        let sign = usize::from(sign);
        let length = Self::length_of(integer, fraction, sign);
        Self {
            integer_digits: integer,
            fraction_digits: fraction,
            sign,
            zero_padding: zero_padding.clamp(0, 2),
            digits: vec![-1; length + 1],
        }
    }

    const fn length_of(integer: usize, fraction: usize, sign: usize) -> usize {
        sign + integer + fraction + (fraction != 0) as usize
    }

    pub fn integer_digits(&self) -> usize {
        self.integer_digits
    }

    pub fn fraction_digits(&self) -> usize {
        self.fraction_digits
    }

    pub fn sign(&self) -> usize {
        self.sign
    }

    pub fn zero_padding(&self) -> i32 {
        self.zero_padding
    }

    pub fn digits(&self) -> &[i32] {
        &self.digits
    }

    /// 符号と小数点を含む桁数
    pub fn len(&self) -> usize {
        self.digits.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn calculate(&mut self, value: f64) -> &[i32] {
        self.digits.fill(-1);
        if self.is_empty() {
            return &self.digits;
        }
        if self.integer_digits == 0 && self.sign == 1 {
            self.digits[1] = Self::SIGN_SYMBOL;
            if self.fraction_digits == 0 {
                return &self.digits; // 符号のみ用
            }
        }

        let shown_integer_digits = if self.zero_padding == 0 {
            // 0 と負数は 1 桁として扱う
            let digits = (value as i32).checked_ilog10().unwrap_or(0) as usize + 1;
            digits.min(self.integer_digits)
        } else {
            self.integer_digits
        };
        let mut rest = (value * POWERS_OF_TEN[self.fraction_digits]) as i64;
        let mut index = Self::length_of(shown_integer_digits, self.fraction_digits, self.sign);
        for _ in 0..self.fraction_digits {
            self.digits[index] = (rest % 10) as i32;
            rest /= 10;
            index -= 1;
        }
        if self.fraction_digits != 0 {
            self.digits[index] = Self::DECIMAL_POINT;
            index -= 1;
        }
        // 小数桁がある場合、一の位は 0 でも逆ゼロにしない
        let mut units = true;
        while index > self.sign {
            self.digits[index] = if rest == 0 && self.zero_padding == 2 && !units {
                Self::REVERSE_ZERO
            } else {
                (rest % 10) as i32
            };
            units = false;
            rest /= 10;
            index -= 1;
        }
        if index == 1 && self.integer_digits != 0 {
            // 桁あふれしたら符号の代わりに上位の数字を表示する
            self.digits[1] = if value < POWERS_OF_TEN[self.integer_digits] {
                Self::SIGN_SYMBOL
            } else {
                (rest % 10) as i32
            };
        }
        &self.digits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(format: (i32, i32, bool, i32), value: f64, expected: &[i32]) {
        let mut formatter = FloatFormatter::new(format.0, format.1, format.2, format.3);
        assert_eq!(formatter.calculate(value), expected);
    }

    #[test]
    fn formats_digits() {
        check((3, 2, false, 0), 12.34, &[-1, 1, 2, 11, 3, 4, -1]);
        check((3, 2, false, 1), 12.34, &[-1, 0, 1, 2, 11, 3, 4]);
        check((3, 2, false, 2), 2.34, &[-1, 10, 10, 2, 11, 3, 4]);
        check((3, 1, true, 0), 5.5, &[-1, 12, 5, 11, 5, -1, -1]);
        check((0, 0, true, 0), 5.5, &[-1, 12]);
        check((0, 0, false, 0), 5.5, &[-1]);
    }

    #[test]
    fn fraction_digits_take_precedence() {
        let formatter = FloatFormatter::new(6, 5, false, 9);
        assert_eq!(
            (formatter.integer_digits(), formatter.fraction_digits()),
            (3, 5)
        );
        assert_eq!((formatter.zero_padding(), formatter.len()), (2, 9));
    }
}

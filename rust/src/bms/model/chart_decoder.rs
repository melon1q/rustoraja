use super::{BmsDecoder, BmsModel, BmsonDecoder, ChartInformation, DecodeLog};

/// 譜面デコーダー
pub trait ChartDecoder {
    /// 譜面をデコードする。失敗した場合の理由は [`decode_log`](Self::decode_log) で取得できる
    fn decode(&mut self, info: &ChartInformation) -> Option<BmsModel>;

    /// 最後のデコードで発生したログ
    fn decode_log(&self) -> &[DecodeLog];
}

/// 譜面の場所の拡張子に対応するデコーダー。対応していない場合は `None`
pub fn decoder_for(location: &str) -> Option<Box<dyn ChartDecoder>> {
    let location = location.to_lowercase();
    if [".bms", ".bme", ".bml", ".pms"]
        .iter()
        .any(|extension| location.ends_with(extension))
    {
        Some(Box::new(BmsDecoder::new()))
    } else if location.ends_with(".bmson") {
        Some(Box::new(BmsonDecoder::new()))
    } else {
        None
    }
}

/// 36進数2桁の値。大文字と小文字を区別しない
pub fn parse_int36(c1: char, c2: char) -> Option<i32> {
    let digit = |c: char| c.to_digit(36).map(|digit| digit as i32);
    Some(digit(c1)? * 36 + digit(c2)?)
}

/// 62進数2桁の値。大文字は小文字より小さい
pub fn parse_int62(c1: char, c2: char) -> Option<i32> {
    let digit = |c: char| match c {
        '0'..='9' => Some(c as i32 - '0' as i32),
        'A'..='Z' => Some(c as i32 - 'A' as i32 + 10),
        'a'..='z' => Some(c as i32 - 'a' as i32 + 36),
        _ => None,
    };
    Some(digit(c1)? * 62 + digit(c2)?)
}

/// 62進数2桁の文字列
pub fn to_base62(value: i32) -> String {
    let digit = |value: i32| {
        let digit = (value % 62) as u8;
        char::from(match digit {
            0..10 => b'0' + digit,
            10..36 => b'A' + digit - 10,
            _ => b'a' + digit - 36,
        })
    };
    [digit(value / 62), digit(value)].iter().collect()
}

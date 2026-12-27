use std::sync::LazyLock;

/// A character encoding, with the byte to character mapping of the Java charset of that name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encoding {
    Ms932,
    EucKr,
    Ms949,
    Utf8,
    Utf16Be,
    Utf16Le,
    Utf32Be,
    Utf32Le,
}

/// What Java writes for a character that the encoding does not have
const UNMAPPABLE: &[u8] = b"?";

impl Encoding {
    /// The canonical name in Java
    pub fn name(self) -> &'static str {
        match self {
            Self::Ms932 => "windows-31j",
            Self::EucKr => "EUC-KR",
            Self::Ms949 => "x-windows-949",
            Self::Utf8 => "UTF-8",
            Self::Utf16Be => "UTF-16BE",
            Self::Utf16Le => "UTF-16LE",
            Self::Utf32Be => "UTF-32BE",
            Self::Utf32Le => "UTF-32LE",
        }
    }

    /// Guesses the encoding of a BMS file from its byte order mark or, without one, by looking for
    /// an encoding that can represent `bytes`.
    pub fn detect(bytes: &[u8]) -> Self {
        Self::from_bom(bytes).unwrap_or_else(|| Self::from_garbled(bytes))
    }

    pub fn from_bom(bytes: &[u8]) -> Option<Self> {
        [
            (&[0, 0, 0xFE, 0xFF][..], Self::Utf32Be),
            (&[0xFF, 0xFE, 0, 0], Self::Utf32Le),
            (&[0xEF, 0xBB, 0xBF], Self::Utf8),
            (&[0xFE, 0xFF], Self::Utf16Be),
            (&[0xFF, 0xFE], Self::Utf16Le),
        ]
        .into_iter()
        .find_map(|(bom, encoding)| bytes.starts_with(bom).then_some(encoding))
    }

    /// The first encoding that turns `bytes` into text and back without a difference.
    pub fn from_garbled(bytes: &[u8]) -> Self {
        let sample = encoding_sample(bytes);
        let bytes = sample.as_deref().unwrap_or(bytes);
        [
            Self::EucKr,
            Self::Ms932,
            Self::Ms949,
            Self::Utf8,
            Self::Utf16Be,
            Self::Utf16Le,
            Self::Utf32Be,
            Self::Utf32Le,
        ]
        .into_iter()
        .find(|encoding| {
            let text = encoding.decode(bytes);
            let is_chart = text
                .iter()
                .any(|c| b"\n\r#".iter().any(|&bms_char| *c == u16::from(bms_char)));
            let encoded = encoding.encode(&text);
            let same = bytes.iter().zip(&encoded).take_while(|(a, b)| a == b);
            // An incomplete character at the end is not an error.
            is_chart && same.count() + 4 > bytes.len()
        })
        .unwrap_or(Self::Ms932)
    }

    /// Decodes `bytes`. Malformed input becomes U+FFFD.
    pub fn decode_to_string(self, bytes: &[u8]) -> String {
        String::from_utf16_lossy(&self.decode(bytes))
    }

    /// Decodes `bytes` to UTF-16. Malformed input becomes U+FFFD.
    pub(crate) fn decode(self, bytes: &[u8]) -> Vec<u16> {
        const REPLACEMENT: u16 = char::REPLACEMENT_CHARACTER as u16;
        let utf16 = |unit: fn([u8; 2]) -> u16| {
            let (units, rest) = bytes.as_chunks();
            let mut text: Vec<_> = char::decode_utf16(units.iter().copied().map(unit))
                .flat_map(|c| to_utf16(c.unwrap_or(char::REPLACEMENT_CHARACTER)))
                .collect();
            text.extend((!rest.is_empty()).then_some(REPLACEMENT));
            text
        };
        let utf32 = |unit: fn([u8; 4]) -> u32| {
            let (units, rest) = bytes.as_chunks();
            let mut text: Vec<_> = units
                .iter()
                .map(|&bytes| char::from_u32(unit(bytes)))
                .flat_map(|c| to_utf16(c.unwrap_or(char::REPLACEMENT_CHARACTER)))
                .collect();
            text.extend((!rest.is_empty()).then_some(REPLACEMENT));
            text
        };
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes).encode_utf16().collect(),
            Self::Utf16Be => utf16(u16::from_be_bytes),
            Self::Utf16Le => utf16(u16::from_le_bytes),
            Self::Utf32Be => utf32(u32::from_be_bytes),
            Self::Utf32Le => utf32(u32::from_le_bytes),
            Self::Ms932 | Self::EucKr | Self::Ms949 => self.decode_double_byte(bytes),
        }
    }

    fn encode(self, text: &[u16]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(text.len() * 2);
        for c in char::decode_utf16(text.iter().copied()) {
            let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
            match self {
                Self::Utf8 => bytes.extend(c.to_string().bytes()),
                Self::Utf16Be => bytes.extend(to_utf16(c).flat_map(u16::to_be_bytes)),
                Self::Utf16Le => bytes.extend(to_utf16(c).flat_map(u16::to_le_bytes)),
                Self::Utf32Be => bytes.extend((c as u32).to_be_bytes()),
                Self::Utf32Le => bytes.extend((c as u32).to_le_bytes()),
                Self::Ms932 | Self::EucKr | Self::Ms949 => self.encode_double_byte(c, &mut bytes),
            }
        }
        bytes
    }

    fn decode_double_byte(self, bytes: &[u8]) -> Vec<u16> {
        let is_lead = |b: u8| b >= 0x80 && self.lead_bytes()[usize::from(b)];
        let mut text = Vec::with_capacity(bytes.len());
        let mut rest = bytes;
        while let Some((&first, after_first)) = rest.split_first() {
            rest = after_first;
            let c = self.decode_single(first).or_else(|| {
                let (&second, after_second) = after_first.split_first()?;
                let c = self.decode_pair(first, second);
                // Java skips the second byte of an undefined pair unless it can start a character.
                if c.is_some()
                    || is_lead(first) && !is_lead(second) && self.decode_single(second).is_none()
                {
                    rest = after_second;
                }
                c
            });
            text.extend(to_utf16(c.unwrap_or(char::REPLACEMENT_CHARACTER)));
        }
        text
    }

    /// The bytes that start at least one character of two bytes
    fn lead_bytes(self) -> &'static [bool; 256] {
        static TABLES: LazyLock<[[bool; 256]; 3]> = LazyLock::new(|| {
            [Encoding::Ms932, Encoding::EucKr, Encoding::Ms949].map(|encoding| {
                std::array::from_fn(|first| {
                    (0..=255).any(|second| encoding.decode_pair(first as u8, second).is_some())
                })
            })
        });
        &TABLES[match self {
            Self::Ms932 => 0,
            Self::EucKr => 1,
            _ => 2,
        }]
    }

    fn decode_single(self, byte: u8) -> Option<char> {
        match byte {
            0..0x80 => Some(byte.into()),
            0xA1..=0xDF if self == Self::Ms932 => char::from_u32(0xFF61 + u32::from(byte) - 0xA1),
            _ => None,
        }
    }

    /// The tables of `encoding_rs` with the characters that Java maps differently
    fn decode_pair(self, first: u8, second: u8) -> Option<char> {
        if first < 0x80 || self.decode_single(first).is_some() {
            return None;
        }
        let table = match self {
            Self::Ms932 => encoding_rs::SHIFT_JIS,
            _ => {
                if self == Self::EucKr && (first < 0xA1 || !(0xA1..=0xFE).contains(&second)) {
                    return None;
                }
                match (self, first, second) {
                    (Self::EucKr, 0xA2, 0xE8) => return Some('\u{327E}'),
                    (Self::Ms949, 0xC9, 0xA1..=0xFE) => {
                        return char::from_u32(0xE000 + u32::from(second) - 0xA1);
                    }
                    (Self::Ms949, 0xFE, 0xA1..=0xFE) => {
                        return char::from_u32(0xE05E + u32::from(second) - 0xA1);
                    }
                    _ => encoding_rs::EUC_KR,
                }
            }
        };
        let bytes = [first, second];
        let text = table.decode_without_bom_handling_and_without_replacement(&bytes)?;
        let mut chars = text.chars();
        // 0x80 is not a lead byte in Java, but a character of its own in encoding_rs.
        chars.next().filter(|_| chars.next().is_none())
    }

    fn encode_double_byte(self, c: char, bytes: &mut Vec<u8>) {
        let code = c as u32;
        let private_use = match (self, code) {
            (Self::Ms932, 0xE000..=0xE757) => {
                let (row, cell) = ((code - 0xE000) / 188, (code - 0xE000) % 188);
                let second = cell + if cell < 0x3F { 0x40 } else { 0x41 };
                Some([0xF0 + row as u8, second as u8])
            }
            (Self::Ms949, 0xE000..=0xE05D) => Some([0xC9, (code - 0xE000 + 0xA1) as u8]),
            (Self::Ms949, 0xE05E..=0xE0BB) => Some([0xFE, (code - 0xE05E + 0xA1) as u8]),
            (Self::EucKr, 0x327E) => Some([0xA2, 0xE8]),
            _ => None,
        };
        if let Some(pair) = private_use {
            bytes.extend(pair);
            return;
        }
        let table = match self {
            Self::Ms932 => encoding_rs::SHIFT_JIS,
            _ => encoding_rs::EUC_KR,
        };
        let text = c.to_string();
        let (encoded, _, unmappable) = table.encode(&text);
        if unmappable || c == '\u{80}' {
            bytes.extend(UNMAPPABLE);
        } else {
            bytes.extend(&*encoded);
        }
    }
}

fn to_utf16(c: char) -> impl Iterator<Item = u16> {
    let mut buffer = [0; 2];
    let len = c.encode_utf16(&mut buffer).len();
    buffer.into_iter().take(len)
}

/// The lines that say something about the encoding, or `None` if `bytes` is not an ASCII compatible
/// BMS file.
fn encoding_sample(bytes: &[u8]) -> Option<Vec<u8>> {
    let has_bms_char = bytes.iter().any(|b| matches!(b, b'\n' | b'\r' | b'#'));
    if !has_bms_char || bytes.contains(&0) {
        return None;
    }
    let mut sample = vec![b'\n'];
    let mut end = 0;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        end += line.len();
        if !line.is_ascii() || end + 3 >= bytes.len() {
            sample.extend(line);
        }
    }
    Some(sample)
}

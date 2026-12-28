/// 色。各値は 0-1
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Default for Color {
    /// 透明な黒
    fn default() -> Self {
        Self::CLEAR
    }
}

impl Color {
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);
    pub const CLEAR: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const RED: Self = Self::new(1.0, 0.0, 0.0, 1.0);
    pub const GREEN: Self = Self::new(0.0, 1.0, 0.0, 1.0);
    pub const BLUE: Self = Self::new(0.0, 0.0, 1.0, 1.0);
    pub const CYAN: Self = Self::new(0.0, 1.0, 1.0, 1.0);
    pub const YELLOW: Self = Self::new(1.0, 1.0, 0.0, 1.0);
    pub const GRAY: Self = Self::new(
        0x7f as f32 / 255.0,
        0x7f as f32 / 255.0,
        0x7f as f32 / 255.0,
        1.0,
    );
    pub const GOLD: Self = Self::new(1.0, 0xd7 as f32 / 255.0, 0.0, 1.0);
    pub const ORANGE: Self = Self::new(1.0, 0xa5 as f32 / 255.0, 0.0, 1.0);
    pub const LIME: Self = Self::new(
        0x32 as f32 / 255.0,
        0xcd as f32 / 255.0,
        0x32 as f32 / 255.0,
        1.0,
    );

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// 0-1 の範囲に収める
    pub fn clamped(self) -> Self {
        Self::new(
            self.r.clamp(0.0, 1.0),
            self.g.clamp(0.0, 1.0),
            self.b.clamp(0.0, 1.0),
            self.a.clamp(0.0, 1.0),
        )
    }

    /// `RRGGBB` または `RRGGBBAA`。`#` で始まってもよい
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        let component = |index: usize| {
            let digits = hex.get(index * 2..index * 2 + 2)?;
            // Java also accepts a sign here
            i32::from_str_radix(digits, 16)
                .ok()
                .map(|value| value as f32 / 255.0)
        };
        let alpha = if hex.len() == 8 { component(3)? } else { 1.0 };
        Some(Self::new(
            component(0)?,
            component(1)?,
            component(2)?,
            alpha,
        ))
    }

    pub fn to_rgba8(self) -> [u8; 4] {
        let byte = |value: f32| (value * 255.0) as i32 as u8;
        [byte(self.r), byte(self.g), byte(self.b), byte(self.a)]
    }

    pub fn from_rgba8([r, g, b, a]: [u8; 4]) -> Self {
        let value = |byte: u8| f32::from(byte) / 255.0;
        Self::new(value(r), value(g), value(b), value(a))
    }
}

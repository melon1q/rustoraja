use super::keys;

/// 割り当てを変えられない操作用のキー
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlKey {
    /// 数字キー
    Num(u8),
    /// F1 から F12
    F(u8),
    Up,
    Down,
    Left,
    Right,
    Enter,
    Del,
    Escape,
}

impl ControlKey {
    pub const COUNT: usize = 29;

    pub fn all() -> impl Iterator<Item = Self> {
        let rest = [
            Self::Up,
            Self::Down,
            Self::Left,
            Self::Right,
            Self::Enter,
            Self::Del,
            Self::Escape,
        ];
        (0..10)
            .map(Self::Num)
            .chain((1..=12).map(Self::F))
            .chain(rest)
    }

    pub fn id(self) -> usize {
        match self {
            Self::Num(number) => number.into(),
            Self::F(number) => usize::from(number) + 9,
            Self::Up => 22,
            Self::Down => 23,
            Self::Left => 24,
            Self::Right => 25,
            Self::Enter => 26,
            Self::Del => 27,
            Self::Escape => 28,
        }
    }

    pub fn keycode(self) -> i32 {
        match self {
            Self::Num(number) => keys::NUM_0 + i32::from(number),
            Self::F(number) => keys::F1 + i32::from(number) - 1,
            Self::Up => keys::UP,
            Self::Down => keys::DOWN,
            Self::Left => keys::LEFT,
            Self::Right => keys::RIGHT,
            Self::Enter => keys::ENTER,
            Self::Del => keys::FORWARD_DEL,
            Self::Escape => keys::ESCAPE,
        }
    }

    /// 文字の入力にも使うキーか
    pub fn is_text(self) -> bool {
        matches!(self, Self::Num(_) | Self::Enter)
    }
}

#[test]
fn ids_are_in_order() {
    let ids: Vec<_> = ControlKey::all().map(ControlKey::id).collect();
    assert_eq!(ids, (0..ControlKey::COUNT).collect::<Vec<_>>());
    assert_eq!(ControlKey::F(12).keycode(), keys::F12);
}

/// LR2 HIDDEN/SUDDEN button values. These are note masks, not the movable HIDDEN cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteVisibility {
    Off,
    Hidden,
    Sudden,
    HiddenSudden,
}

impl NoteVisibility {
    pub const ALL: [Self; 4] = [Self::Off, Self::Hidden, Self::Sudden, Self::HiddenSudden];

    /// Unknown values are [`NoteVisibility::Off`].
    pub fn of(value: i32) -> Self {
        match value {
            1 => Self::Hidden,
            2 => Self::Sudden,
            3 => Self::HiddenSudden,
            _ => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Hidden => "HIDDEN",
            Self::Sudden => "SUDDEN",
            Self::HiddenSudden => "HIDDEN+SUDDEN",
        }
    }

    /// The visible part of the lane as fractions of its height: `(bottom, top)`.
    fn range(self) -> (f32, f32) {
        match self {
            Self::Off => (0.0, 1.0),
            Self::Hidden => (0.4, 1.0),
            Self::Sudden => (0.0, 0.4),
            Self::HiddenSudden => (0.35, 0.45),
        }
    }

    pub fn bottom(self, origin: f32, height: f32) -> f32 {
        origin + height * self.range().0
    }

    pub fn top(self, origin: f32, height: f32) -> f32 {
        origin + height * self.range().1
    }
}

use crate::bms::model::Mode;
use crate::skin::SkinType;

/// Physical side for single play; it does not change the chart mode or logical lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlaySide {
    #[default]
    P1,
    P2,
}

impl PlaySide {
    /// Modes with separate settings for each side
    pub(crate) const MODES: [Mode; 3] = [Mode::Beat5K, Mode::Beat7K, Mode::Keyboard24K];
    /// Skin types of [`Self::MODES`]
    pub(crate) const SKINS: [SkinType; 3] = [
        SkinType::Play5Keys,
        SkinType::Play7Keys,
        SkinType::Play24Keys,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::P1 => "1P",
            Self::P2 => "2P",
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::P1 => Self::P2,
            Self::P2 => Self::P1,
        }
    }

    pub fn supports(mode: Mode) -> bool {
        Self::index(mode).is_some()
    }

    pub fn supports_skin(skin: SkinType) -> bool {
        Self::SKINS.contains(&skin)
    }

    pub(crate) fn index(mode: Mode) -> Option<usize> {
        Self::MODES.iter().position(|&m| m == mode)
    }
}

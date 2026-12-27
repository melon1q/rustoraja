/// BMSPlayer のモード
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BmsPlayerMode {
    pub mode: Mode,
    /// リプレイ番号。リプレイ以外は 0
    pub id: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Play,
    Practice,
    Autoplay,
    Replay,
}

impl BmsPlayerMode {
    pub const PLAY: Self = Self::new(Mode::Play, 0);
    pub const PRACTICE: Self = Self::new(Mode::Practice, 0);
    pub const AUTOPLAY: Self = Self::new(Mode::Autoplay, 0);
    pub const REPLAY_1: Self = Self::new(Mode::Replay, 0);
    pub const REPLAY_2: Self = Self::new(Mode::Replay, 1);
    pub const REPLAY_3: Self = Self::new(Mode::Replay, 2);
    pub const REPLAY_4: Self = Self::new(Mode::Replay, 3);

    pub const fn new(mode: Mode, id: i32) -> Self {
        Self { mode, id }
    }

    /// `index` (0-3) に対応するリプレイモード。範囲外は `None`
    pub fn replay_mode(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::REPLAY_1),
            1 => Some(Self::REPLAY_2),
            2 => Some(Self::REPLAY_3),
            3 => Some(Self::REPLAY_4),
            _ => None,
        }
    }
}

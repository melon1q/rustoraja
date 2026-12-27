/// プレイモード
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Beat5K,
    Beat7K,
    Beat10K,
    Beat14K,
    Popn5K,
    Popn9K,
    Keyboard24K,
    Keyboard24KDouble,
}

impl Mode {
    pub const ALL: [Self; 8] = [
        Self::Beat5K,
        Self::Beat7K,
        Self::Beat10K,
        Self::Beat14K,
        Self::Popn5K,
        Self::Popn9K,
        Self::Keyboard24K,
        Self::Keyboard24KDouble,
    ];

    pub fn id(self) -> i32 {
        match self {
            Self::Beat5K => 5,
            Self::Beat7K => 7,
            Self::Beat10K => 10,
            Self::Beat14K => 14,
            Self::Popn5K | Self::Popn9K => 9,
            Self::Keyboard24K => 25,
            Self::Keyboard24KDouble => 50,
        }
    }

    /// モードの名称。bmson の mode_hint に対応する
    pub fn hint(self) -> &'static str {
        match self {
            Self::Beat5K => "beat-5k",
            Self::Beat7K => "beat-7k",
            Self::Beat10K => "beat-10k",
            Self::Beat14K => "beat-14k",
            Self::Popn5K => "popn-5k",
            Self::Popn9K => "popn-9k",
            Self::Keyboard24K => "keyboard-24k",
            Self::Keyboard24KDouble => "keyboard-24k-double",
        }
    }

    /// Java の enum 定数名
    pub fn name(self) -> &'static str {
        match self {
            Self::Beat5K => "BEAT_5K",
            Self::Beat7K => "BEAT_7K",
            Self::Beat10K => "BEAT_10K",
            Self::Beat14K => "BEAT_14K",
            Self::Popn5K => "POPN_5K",
            Self::Popn9K => "POPN_9K",
            Self::Keyboard24K => "KEYBOARD_24K",
            Self::Keyboard24KDouble => "KEYBOARD_24K_DOUBLE",
        }
    }

    /// プレイヤー数
    pub fn player(self) -> usize {
        match self {
            Self::Beat10K | Self::Beat14K | Self::Keyboard24KDouble => 2,
            _ => 1,
        }
    }

    /// 使用するキーの数
    pub fn key(self) -> usize {
        match self {
            Self::Beat5K => 6,
            Self::Beat7K => 8,
            Self::Beat10K => 12,
            Self::Beat14K => 16,
            Self::Popn5K => 5,
            Self::Popn9K => 9,
            Self::Keyboard24K => 26,
            Self::Keyboard24KDouble => 52,
        }
    }

    /// スクラッチキーアサイン
    pub fn scratch_key(self) -> &'static [usize] {
        match self {
            Self::Beat5K => &[5],
            Self::Beat7K => &[7],
            Self::Beat10K => &[5, 11],
            Self::Beat14K => &[7, 15],
            Self::Popn5K | Self::Popn9K => &[],
            Self::Keyboard24K => &[24, 25],
            Self::Keyboard24KDouble => &[24, 25, 50, 51],
        }
    }

    pub fn is_scratch_key(self, key: usize) -> bool {
        self.scratch_key().contains(&key)
    }

    /// mode_hint に対応する Mode。対応するものがない場合は `None`
    pub fn from_hint(hint: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.hint() == hint)
    }
}

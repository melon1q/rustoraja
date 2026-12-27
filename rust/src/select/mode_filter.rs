use crate::bms::model::Mode;
use crate::gdx_json::serde_by_name;

/// モードフィルター
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum ModeFilter {
    #[default]
    All,
    Beat7K,
    Beat14K,
    Popn9K,
    Beat5K,
    Beat10K,
    Keyboard24K,
    Keyboard24KDouble,
    Beat5KAnd7K,
    Beat10KAnd14K,
}

impl ModeFilter {
    pub const ALL: [Self; 10] = [
        Self::All,
        Self::Beat7K,
        Self::Beat14K,
        Self::Popn9K,
        Self::Beat5K,
        Self::Beat10K,
        Self::Keyboard24K,
        Self::Keyboard24KDouble,
        Self::Beat5KAnd7K,
        Self::Beat10KAnd14K,
    ];

    /// 設定ファイルに保存される名前
    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Beat7K => "BEAT_7K",
            Self::Beat14K => "BEAT_14K",
            Self::Popn9K => "POPN_9K",
            Self::Beat5K => "BEAT_5K",
            Self::Beat10K => "BEAT_10K",
            Self::Keyboard24K => "KEYBOARD_24K",
            Self::Keyboard24KDouble => "KEYBOARD_24K_DOUBLE",
            Self::Beat5KAnd7K => "BEAT_5K_7K",
            Self::Beat10KAnd14K => "BEAT_10K_14K",
        }
    }

    /// 初期設定で選べるフィルター。複合フィルターは含めない
    pub const DEFAULT: [Self; 8] = [
        Self::All,
        Self::Beat7K,
        Self::Beat14K,
        Self::Popn9K,
        Self::Beat5K,
        Self::Beat10K,
        Self::Keyboard24K,
        Self::Keyboard24KDouble,
    ];

    /// 表示名、スキンで使う番号、対象のモード。モードがなければ全て
    const fn spec(self) -> (&'static str, i32, &'static [Mode]) {
        match self {
            Self::All => ("ALL", 0, &[]),
            Self::Beat7K => ("7KEY", 2, &[Mode::Beat7K]),
            Self::Beat14K => ("14KEY", 4, &[Mode::Beat14K]),
            Self::Popn9K => ("9KEY", 5, &[Mode::Popn9K]),
            Self::Beat5K => ("5KEY", 1, &[Mode::Beat5K]),
            Self::Beat10K => ("10KEY", 3, &[Mode::Beat10K]),
            Self::Keyboard24K => ("24KEY", 6, &[Mode::Keyboard24K]),
            Self::Keyboard24KDouble => ("48KEY", 7, &[Mode::Keyboard24KDouble]),
            Self::Beat5KAnd7K => ("SINGLE", 8, &[Mode::Beat5K, Mode::Beat7K]),
            Self::Beat10KAnd14K => ("DOUBLE", 9, &[Mode::Beat10K, Mode::Beat14K]),
        }
    }

    pub const fn display_name(self) -> &'static str {
        self.spec().0
    }

    pub const fn skin_number(self) -> i32 {
        self.spec().1
    }

    pub fn primary_mode(self) -> Option<Mode> {
        self.spec().2.first().copied()
    }

    /// 譜面のモード ID がフィルターに合うか。0(不明)は常に合う
    pub fn matches(self, mode: i32) -> bool {
        let modes = self.spec().2;
        mode == 0 || modes.is_empty() || modes.iter().any(|m| m.id() == mode)
    }

    /// `enabled` にある次のフィルター。`direction` が負なら前のフィルター
    pub fn next_enabled(self, enabled: &[Self], direction: i32) -> Self {
        let count = Self::ALL.len();
        let step = if direction >= 0 { 1 } else { count - 1 };
        (1..=count)
            .map(|i| Self::ALL[(self as usize + step * i) % count])
            .find(|filter| enabled.contains(filter))
            .unwrap_or(Self::All)
    }

    pub fn from_mode(mode: Option<Mode>) -> Self {
        mode.and_then(|mode| {
            Self::ALL
                .into_iter()
                .find(|filter| filter.spec().2 == [mode])
        })
        .unwrap_or_default()
    }
}

serde_by_name!(ModeFilter);

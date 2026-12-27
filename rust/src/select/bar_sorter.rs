use crate::gdx_json::serde_by_name;

/// バーのソートアルゴリズム
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BarSorter {
    Title,
    Artist,
    Bpm,
    Length,
    Level,
    Clear,
    Score,
    MissCount,
    Duration,
    LastUpdate,
    RivalCompareClear,
    RivalCompareScore,
}

impl BarSorter {
    pub const ALL: [Self; 12] = [
        Self::Title,
        Self::Artist,
        Self::Bpm,
        Self::Length,
        Self::Level,
        Self::Clear,
        Self::Score,
        Self::MissCount,
        Self::Duration,
        Self::LastUpdate,
        Self::RivalCompareClear,
        Self::RivalCompareScore,
    ];

    /// 設定ファイルに保存される名前
    pub const fn name(self) -> &'static str {
        match self {
            Self::Title => "TITLE",
            Self::Artist => "ARTIST",
            Self::Bpm => "BPM",
            Self::Length => "LENGTH",
            Self::Level => "LEVEL",
            Self::Clear => "CLEAR",
            Self::Score => "SCORE",
            Self::MissCount => "MISSCOUNT",
            Self::Duration => "DURATION",
            Self::LastUpdate => "LASTUPDATE",
            Self::RivalCompareClear => "RIVALCOMPARE_CLEAR",
            Self::RivalCompareScore => "RIVALCOMPARE_SCORE",
        }
    }

    /// 初期設定で選べるソート
    pub const DEFAULT: [Self; 8] = [
        Self::Title,
        Self::Artist,
        Self::Bpm,
        Self::Length,
        Self::Level,
        Self::Clear,
        Self::Score,
        Self::MissCount,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sorter| sorter.name() == name)
    }
}

serde_by_name!(BarSorter);

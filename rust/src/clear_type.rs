/// クリアタイプ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClearType {
    NoPlay,
    Failed,
    AssistEasy,
    LightAssistEasy,
    Easy,
    Normal,
    Hard,
    ExHard,
    FullCombo,
    Perfect,
    Max,
}

crate::gdx_json::serde_by_name!(ClearType);

impl ClearType {
    /// 宣言順。並びは [`ClearType::id`] と一致する
    pub const ALL: [Self; 11] = [
        Self::NoPlay,
        Self::Failed,
        Self::AssistEasy,
        Self::LightAssistEasy,
        Self::Easy,
        Self::Normal,
        Self::Hard,
        Self::ExHard,
        Self::FullCombo,
        Self::Perfect,
        Self::Max,
    ];

    /// Java の enum 定数名
    pub const fn name(self) -> &'static str {
        match self {
            Self::NoPlay => "NoPlay",
            Self::Failed => "Failed",
            Self::AssistEasy => "AssistEasy",
            Self::LightAssistEasy => "LightAssistEasy",
            Self::Easy => "Easy",
            Self::Normal => "Normal",
            Self::Hard => "Hard",
            Self::ExHard => "ExHard",
            Self::FullCombo => "FullCombo",
            Self::Perfect => "Perfect",
            Self::Max => "Max",
        }
    }

    /// クリアタイプ ID
    pub const fn id(self) -> i32 {
        self as i32
    }

    /// クリアタイプに対応したゲージタイプ
    pub const fn gauge_types(self) -> &'static [i32] {
        match self {
            Self::LightAssistEasy => &[0],
            Self::Easy => &[1],
            Self::Normal => &[2, 6],
            Self::Hard => &[3, 7],
            Self::ExHard => &[4, 8],
            Self::FullCombo => &[5],
            Self::NoPlay | Self::Failed | Self::AssistEasy | Self::Perfect | Self::Max => &[],
        }
    }

    /// ID に対応するクリアタイプ。存在しない場合は `NoPlay`
    pub fn from_id(id: i32) -> Self {
        Self::ALL
            .into_iter()
            .find(|clear| clear.id() == id)
            .unwrap_or(Self::NoPlay)
    }

    /// ゲージタイプに対応するクリアタイプ
    pub fn from_gauge(gauge_type: i32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|clear| clear.gauge_types().contains(&gauge_type))
    }
}

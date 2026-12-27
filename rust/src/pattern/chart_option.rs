use crate::bms::model::Mode;

/// 譜面オプション
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartOption {
    Identity,
    Mirror,
    Random,
    Rotate,
    SRandom,
    Spiral,
    HRandom,
    AllScratch,
    MirrorEx,
    RandomEx,
    RotateEx,
    SRandomEx,
    Cross,
    Converge,
    SRandomNoThreshold,
    RandomPlayable,
    SRandomPlayable,
    Flip,
    Battle,
}

/// 譜面オプションがノーツを入れ替える単位
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartOptionUnit {
    None,
    Lane,
    Note,
    Player,
}

impl ChartOption {
    pub const ALL: [Self; 19] = [
        Self::Identity,
        Self::Mirror,
        Self::Random,
        Self::Rotate,
        Self::SRandom,
        Self::Spiral,
        Self::HRandom,
        Self::AllScratch,
        Self::MirrorEx,
        Self::RandomEx,
        Self::RotateEx,
        Self::SRandomEx,
        Self::Cross,
        Self::Converge,
        Self::SRandomNoThreshold,
        Self::RandomPlayable,
        Self::SRandomPlayable,
        Self::Flip,
        Self::Battle,
    ];
    pub const GENERAL: [Self; 10] = [
        Self::Identity,
        Self::Mirror,
        Self::Random,
        Self::Rotate,
        Self::SRandom,
        Self::Spiral,
        Self::HRandom,
        Self::AllScratch,
        Self::RandomEx,
        Self::SRandomEx,
    ];
    pub const PMS: [Self; 10] = [
        Self::Identity,
        Self::Mirror,
        Self::Random,
        Self::Rotate,
        Self::SRandomNoThreshold,
        Self::Spiral,
        Self::HRandom,
        Self::Converge,
        Self::RandomPlayable,
        Self::SRandomPlayable,
    ];

    pub const fn unit(self) -> ChartOptionUnit {
        match self {
            Self::Identity => ChartOptionUnit::None,
            Self::Mirror
            | Self::Random
            | Self::Rotate
            | Self::MirrorEx
            | Self::RandomEx
            | Self::RotateEx
            | Self::Cross
            | Self::RandomPlayable => ChartOptionUnit::Lane,
            Self::SRandom
            | Self::Spiral
            | Self::HRandom
            | Self::AllScratch
            | Self::SRandomEx
            | Self::Converge
            | Self::SRandomNoThreshold
            | Self::SRandomPlayable => ChartOptionUnit::Note,
            Self::Flip | Self::Battle => ChartOptionUnit::Player,
        }
    }

    /// 変更レーンにスクラッチレーンを含むか
    pub const fn modifies_scratch(self) -> bool {
        matches!(
            self,
            Self::AllScratch
                | Self::MirrorEx
                | Self::RandomEx
                | Self::RotateEx
                | Self::SRandomEx
                | Self::Converge
                | Self::RandomPlayable
                | Self::SRandomPlayable
                | Self::Flip
                | Self::Battle
        )
    }

    /// 設定に記録されている番号のオプション
    pub fn of(id: i32, mode: Mode) -> Self {
        let options = match mode {
            Mode::Popn5K | Mode::Popn9K => Self::PMS,
            _ => Self::GENERAL,
        };
        let option = usize::try_from(id).ok().and_then(|id| options.get(id));
        option.copied().unwrap_or(Self::Identity)
    }
}

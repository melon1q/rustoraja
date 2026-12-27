/// ライバルやリプレイの譜面を再現する方法
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChartReplicationMode {
    #[default]
    None,
    RivalChart,
    RivalOption,
    ReplayChart,
    ReplayOption,
}

impl ChartReplicationMode {
    /// 選曲画面で選べるもの
    pub const SELECTABLE: [Self; 3] = [Self::None, Self::RivalChart, Self::RivalOption];

    /// 選べない名前は [`None`](Self::None) とみなす
    pub fn from_name(name: &str) -> Self {
        let mut modes = Self::SELECTABLE.into_iter();
        modes.find(|mode| mode.name() == name).unwrap_or_default()
    }

    /// Java の enum 定数名
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::RivalChart => "RIVALCHART",
            Self::RivalOption => "RIVALOPTION",
            Self::ReplayChart => "REPLAYCHART",
            Self::ReplayOption => "REPLAYOPTION",
        }
    }
}

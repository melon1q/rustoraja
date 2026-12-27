/// FX をかける対象。並びは LR2 の FXTARGET ボタン(master/key/bgm)と同じ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffectTarget {
    /// 全バス合算後(システム音を含む)
    Master,
    /// 鍵盤音・判定音([`AudioBus::Key`](super::AudioBus::Key))
    Key,
    /// BG レーン([`AudioBus::Bg`](super::AudioBus::Bg))
    Bgm,
}

impl EffectTarget {
    pub const ALL: [Self; 3] = [Self::Master, Self::Key, Self::Bgm];

    /// 範囲外は [`EffectTarget::Master`]
    pub fn of(index: i32) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(Self::Master)
    }
}

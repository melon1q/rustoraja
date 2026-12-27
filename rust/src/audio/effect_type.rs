/// FX の種類。並びは LR2 の FXTYPE ボタン(none/reverb/delay/lpf/hpf/flanger/chorus/dist)と同じ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffectType {
    None,
    Reverb,
    Delay,
    Lowpass,
    Highpass,
    Flanger,
    Chorus,
    Distortion,
}

impl EffectType {
    pub const ALL: [Self; 8] = [
        Self::None,
        Self::Reverb,
        Self::Delay,
        Self::Lowpass,
        Self::Highpass,
        Self::Flanger,
        Self::Chorus,
        Self::Distortion,
    ];

    /// 範囲外は [`EffectType::None`]
    pub fn of(index: i32) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(Self::None)
    }
}

/// 各バンドの中心周波数(Hz)。LR2 の 7 バンド EQ と同じ並び
const BAND_FREQUENCIES: [f32; 7] = [62.0, 160.0, 400.0, 1000.0, 2500.0, 6250.0, 16000.0];

/// グラフィックイコライザーの設定値(不変)。
///
/// UI スレッドで作成し、ミキサースレッドへ受け渡す。
#[derive(Debug, Clone, Copy)]
pub struct EqualizerSettings {
    enabled: bool,
    gains: [f32; Self::BANDS],
}

impl EqualizerSettings {
    pub const BANDS: usize = BAND_FREQUENCIES.len();
    pub const MIN_GAIN_DB: f32 = -12.0;
    pub const MAX_GAIN_DB: f32 = 12.0;

    /// EQ 無効(全バンド 0dB)
    pub const FLAT: Self = Self {
        enabled: false,
        gains: [0.0; Self::BANDS],
    };

    /// `gains` は各バンドのゲイン(dB)。長さ不足・非有限値は 0dB、範囲外は丸める
    pub fn new(enabled: bool, gains: &[f32]) -> Self {
        Self {
            enabled,
            gains: Self::sanitize(gains),
        }
    }

    /// 保存値を正規化したコピーを返す
    pub fn sanitize(gains: &[f32]) -> [f32; Self::BANDS] {
        let mut result = [0.0; Self::BANDS];
        for (out, &gain) in result.iter_mut().zip(gains) {
            if gain.is_finite() {
                *out = gain.clamp(Self::MIN_GAIN_DB, Self::MAX_GAIN_DB);
            }
        }
        result
    }

    pub fn band_frequency(band: usize) -> f32 {
        BAND_FREQUENCIES[band]
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 指定バンドの設定ゲイン(dB)。無効時も設定値をそのまま返す
    pub fn gain(&self, band: usize) -> f32 {
        self.gains[band]
    }

    /// 実際に適用されるゲイン(dB)。無効時は 0
    pub fn effective_gain(&self, band: usize) -> f32 {
        if self.enabled { self.gains[band] } else { 0.0 }
    }

    pub fn gains(&self) -> [f32; Self::BANDS] {
        self.gains
    }

    /// 適用しても音が変わらないか
    pub fn is_flat(&self) -> bool {
        !self.enabled || self.gains.iter().all(|&gain| gain == 0.0)
    }
}

/// Java の `Arrays.equals(float[], float[])` と同じくビット単位で比べる(0.0 と -0.0 は異なる)
impl PartialEq for EqualizerSettings {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.gains.map(f32::to_bits) == other.gains.map(f32::to_bits)
    }
}

impl Eq for EqualizerSettings {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_values() {
        let s = EqualizerSettings::sanitize(&[20.0, -20.0, f32::NAN, f32::INFINITY, 3.5]);
        assert_eq!(s, [12.0, -12.0, 0.0, 0.0, 3.5, 0.0, 0.0]);
        assert_eq!(EqualizerSettings::sanitize(&[]), [0.0; 7]);
        assert_eq!(EqualizerSettings::sanitize(&[1.0; 9]), [1.0; 7]);
    }

    #[test]
    fn flatness_and_effective_gain() {
        assert!(EqualizerSettings::new(true, &[0.0; 7]).is_flat());
        assert!(!EqualizerSettings::new(true, &[5.0]).is_flat());
        let disabled = EqualizerSettings::new(false, &[5.0]);
        assert!(disabled.is_flat());
        assert_eq!((disabled.gain(0), disabled.effective_gain(0)), (5.0, 0.0));
    }

    #[test]
    fn equality_is_bitwise() {
        let of = |gain| EqualizerSettings::new(true, &[gain]);
        assert_eq!(of(1.0), of(1.0));
        assert_ne!(of(0.0), of(-0.0));
        assert_ne!(of(0.0), EqualizerSettings::FLAT);
    }
}

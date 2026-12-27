//! ゲーム内(スキンのスライダー・ボタン、Lua)からのイコライザー操作。
//!
//! 設定値([`AudioConfig`])を更新し、動作中のオーディオドライバへ即座に反映する。
//! LR2 と同じく1dB刻みで扱う。ドライバが `None` なら設定のみ更新する。

use super::{AudioDriver, EqualizerSettings};
use crate::AudioConfig;
use crate::java_math::round_half_up;

/// ゲインの刻み(dB)
pub const STEP_DB: f32 = 1.0;

const RANGE_DB: f32 = EqualizerSettings::MAX_GAIN_DB - EqualizerSettings::MIN_GAIN_DB;

/// スライダー位置(0.0 - 1.0)をゲイン(dB)に変換する
pub fn rate_to_gain(rate: f32) -> f32 {
    if !rate.is_finite() {
        return 0.0;
    }
    round_gain(EqualizerSettings::MIN_GAIN_DB + rate.clamp(0.0, 1.0) * RANGE_DB)
}

/// ゲイン(dB)をスライダー位置(0.0 - 1.0)に変換する
pub fn gain_to_rate(gain: f32) -> f32 {
    let gain = gain.clamp(
        EqualizerSettings::MIN_GAIN_DB,
        EqualizerSettings::MAX_GAIN_DB,
    );
    (gain - EqualizerSettings::MIN_GAIN_DB) / RANGE_DB
}

/// 刻みに丸める
pub fn round_gain(gain: f32) -> f32 {
    if !gain.is_finite() {
        return 0.0;
    }
    round_half_up(f64::from(gain / STEP_DB)) as i32 as f32 * STEP_DB
}

/// バンドのゲインを設定し、ドライバへ反映する
pub fn set_gain(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    band: usize,
    gain: f32,
) {
    let rounded = round_gain(gain);
    if band < EqualizerSettings::BANDS && config.equalizer_gain(band) != rounded {
        config.set_equalizer_gain(band, rounded);
        apply(config, driver);
    }
}

pub fn set_enabled(config: &mut AudioConfig, driver: Option<&dyn AudioDriver>, is_enabled: bool) {
    if config.equalizer_enabled != is_enabled {
        config.equalizer_enabled = is_enabled;
        apply(config, driver);
    }
}

pub fn toggle(config: &mut AudioConfig, driver: Option<&dyn AudioDriver>) {
    set_enabled(config, driver, !config.equalizer_enabled);
}

/// 全バンドを0dBに戻す(有効/無効は変えない)
pub fn reset(config: &mut AudioConfig, driver: Option<&dyn AudioDriver>) {
    config.set_equalizer(&[]);
    apply(config, driver);
}

/// 設定値をドライバへ反映する
pub fn apply(config: &AudioConfig, driver: Option<&dyn AudioDriver>) {
    if let Some(driver) = driver {
        driver.set_equalizer(config.equalizer_settings());
    }
}

/// Port of `EqualizerControlTest.java`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_gains() {
        for (rate, gain) in [
            (0.0, -12.0),
            (1.0, 12.0),
            (0.5, 0.0),
            (-1.0, -12.0),
            (2.0, 12.0),
            (f32::NAN, 0.0),
        ] {
            assert_eq!(rate_to_gain(rate), gain);
        }
        for gain in -12..=12 {
            assert_eq!(rate_to_gain(gain_to_rate(gain as f32)), gain as f32);
        }
        assert_eq!(round_gain(-0.2).to_bits(), 0);
        assert_eq!((round_gain(2.5), round_gain(-2.6)), (3.0, -3.0));
    }

    #[test]
    fn the_configuration_changes_without_a_driver() {
        let mut config = AudioConfig::default();
        set_gain(&mut config, None, 2, 4.4);
        assert_eq!(config.equalizer_gain(2), 4.0);
        set_gain(&mut config, None, 9, 4.0);
        assert_eq!(config.equalizer().len(), EqualizerSettings::BANDS);
        toggle(&mut config, None);
        assert!(config.equalizer_enabled);
        reset(&mut config, None);
        assert_eq!(config.equalizer_gain(2), 0.0);
        assert!(config.equalizer_enabled);
    }
}

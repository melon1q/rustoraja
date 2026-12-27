//! ゲーム内(スキンのスライダー・ボタン、Lua)からのFX操作。
//!
//! 設定値([`AudioConfig`])を更新し、動作中のオーディオドライバへ即座に反映する。
//! 範囲外のスロットは無視する。

use super::{AudioDriver, EffectSettings, EffectTarget, EffectType};
use crate::AudioConfig;
use crate::java_math::round_half_up;

/// スライダー位置(0.0 - 1.0)をパラメータ(0 - 100)に変換する
pub fn rate_to_param(rate: f32) -> i32 {
    if !rate.is_finite() {
        return EffectSettings::DEFAULT_PARAM;
    }
    round_half_up(f64::from(
        rate.clamp(0.0, 1.0) * EffectSettings::PARAM_MAX as f32,
    )) as i32
}

/// パラメータ(0 - 100)をスライダー位置(0.0 - 1.0)に変換する
pub fn param_to_rate(param: i32) -> f32 {
    param.clamp(0, EffectSettings::PARAM_MAX) as f32 / EffectSettings::PARAM_MAX as f32
}

pub fn set_enabled(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    slot: usize,
    is_enabled: bool,
) {
    if slot < EffectSettings::SLOTS && config.is_effect_enabled(slot) != is_enabled {
        config.set_effect_slot_enabled(slot, is_enabled);
        apply(config, driver);
    }
}

pub fn toggle(config: &mut AudioConfig, driver: Option<&dyn AudioDriver>, slot: usize) {
    set_enabled(config, driver, slot, !config.is_effect_enabled(slot));
}

pub fn set_type(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    slot: usize,
    effect_type: i32,
) {
    let is_valid = (0..EffectType::ALL.len() as i32).contains(&effect_type);
    if slot < EffectSettings::SLOTS && is_valid && config.effect_type(slot) != effect_type {
        config.set_effect_type(slot, effect_type);
        apply(config, driver);
    }
}

/// 種類を順に切り替える
pub fn cycle_type(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    slot: usize,
    is_forward: bool,
) {
    let next = cycle(config.effect_type(slot), EffectType::ALL.len(), is_forward);
    set_type(config, driver, slot, next);
}

pub fn set_target(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    slot: usize,
    target: i32,
) {
    let is_valid = (0..EffectTarget::ALL.len() as i32).contains(&target);
    if slot < EffectSettings::SLOTS && is_valid && config.effect_target(slot) != target {
        config.set_effect_target(slot, target);
        apply(config, driver);
    }
}

/// 対象を順に切り替える
pub fn cycle_target(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    slot: usize,
    is_forward: bool,
) {
    let target = config.effect_target(slot);
    let next = cycle(target, EffectTarget::ALL.len(), is_forward);
    set_target(config, driver, slot, next);
}

/// `value` は 0 - 100。範囲外は丸める
pub fn set_param(
    config: &mut AudioConfig,
    driver: Option<&dyn AudioDriver>,
    slot: usize,
    param: usize,
    value: i32,
) {
    let value = value.clamp(0, EffectSettings::PARAM_MAX);
    let is_valid = slot < EffectSettings::SLOTS && param < EffectSettings::PARAMS;
    if is_valid && config.effect_param(slot, param) != value {
        config.set_effect_param(slot, param, value);
        apply(config, driver);
    }
}

/// 設定値をドライバへ反映する
pub fn apply(config: &AudioConfig, driver: Option<&dyn AudioDriver>) {
    if let Some(driver) = driver {
        driver.set_effects(config.effect_settings());
    }
}

fn cycle(current: i32, size: usize, is_forward: bool) -> i32 {
    let size = size as i32;
    (current + if is_forward { 1 } else { size - 1 }) % size
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_params() {
        assert_eq!(
            [-1.0, 0.0, 0.505, 1.0, 9.0].map(rate_to_param),
            [0, 0, 51, 100, 100]
        );
        assert_eq!(rate_to_param(f32::NAN), EffectSettings::DEFAULT_PARAM);
        assert_eq!(
            [-5, 0, 25, 100, 150].map(param_to_rate),
            [0.0, 0.0, 0.25, 1.0, 1.0]
        );
    }

    #[test]
    fn types_and_targets_cycle() {
        let mut config = AudioConfig::default();
        cycle_type(&mut config, None, 1, false);
        assert_eq!(config.effect_type(1), EffectType::ALL.len() as i32 - 1);
        cycle_type(&mut config, None, 1, true);
        assert_eq!(config.effect_type(1), 0);
        cycle_target(&mut config, None, 2, true);
        assert_eq!(config.effect_target(2), 1);
        set_type(&mut config, None, 0, 99);
        toggle(&mut config, None, 7);
        toggle(&mut config, None, 0);
        set_param(&mut config, None, 0, 1, 130);
        assert_eq!((config.effect_type(0), config.effect_param(0, 1)), (0, 100));
        assert!(config.is_effect_enabled(0));
    }
}

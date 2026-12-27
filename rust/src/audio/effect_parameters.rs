//! FX パラメータ(0.0 - 1.0 に正規化した p0, p1)と実際の値の対応。エフェクト本体と表示の両方から使う。

use super::{EffectSettings, EffectType};
use crate::java_math::{format_fixed, round_half_up};

const DELAY_MIN_MS: f64 = 10.0;
pub(crate) const DELAY_MAX_MS: f64 = 1000.0;
const DELAY_MAX_FEEDBACK: f64 = 0.9;
const DISTORTION_MAX_DRIVE_DB: f64 = 30.0;
pub(crate) const FLANGER_DEPTH_MS: f64 = 5.0;
pub(crate) const CHORUS_DEPTH_MS: f64 = 10.0;

/// REVERB p0: Freeverb のルームサイズ(コムフィルタのフィードバック)
pub fn reverb_room_size(p0: f64) -> f64 {
    0.7 + 0.28 * p0
}

/// DELAY p0: ディレイ時間(ms)
pub fn delay_ms(p0: f64) -> f64 {
    DELAY_MIN_MS + (DELAY_MAX_MS - DELAY_MIN_MS) * p0
}

/// DELAY p1: フィードバック(0 - 0.9)
pub fn delay_feedback(p1: f64) -> f64 {
    DELAY_MAX_FEEDBACK * p1
}

/// LOWPASS / HIGHPASS p0: カットオフ周波数(Hz)
pub fn cutoff_hz(effect: EffectType, p0: f64) -> f64 {
    match effect {
        EffectType::Highpass => log_scale(p0, 20.0, 10000.0),
        _ => log_scale(p0, 100.0, 20000.0),
    }
}

/// LOWPASS / HIGHPASS p1: Q(0.707 - 7.07)
pub fn resonance_q(p1: f64) -> f64 {
    0.707 * 10f64.powf(p1)
}

/// FLANGER / CHORUS p1: LFO 速度(Hz)
pub fn modulation_rate_hz(effect: EffectType, p1: f64) -> f64 {
    match effect {
        EffectType::Flanger => log_scale(p1, 0.05, 2.0),
        _ => log_scale(p1, 0.1, 4.0),
    }
}

/// DISTORTION p0: ドライブ(dB)
pub fn drive_db(p0: f64) -> f64 {
    DISTORTION_MAX_DRIVE_DB * p0
}

fn log_scale(p: f64, min: f64, max: f64) -> f64 {
    min * (max / min).powf(p)
}

/// パラメータの名前(英語、UI 表示用)
pub fn name(effect: EffectType, param: usize) -> &'static str {
    let (first, second) = match effect {
        EffectType::Reverb => ("Size", "Wet"),
        EffectType::Delay => ("Time", "Feedback"),
        EffectType::Lowpass | EffectType::Highpass => ("Cutoff", "Resonance"),
        EffectType::Flanger | EffectType::Chorus => ("Depth", "Rate"),
        EffectType::Distortion => ("Drive", "Mix"),
        EffectType::None => ("P0", "P1"),
    };
    if param == 0 { first } else { second }
}

/// パラメータ値(0 - 100)を実際の値の文字列にする(UI 表示用)
pub fn format(effect: EffectType, param: usize, value: i32) -> String {
    let max = EffectSettings::PARAM_MAX;
    let p = f64::from(value.clamp(0, max)) / f64::from(max);
    let first = param == 0;
    match effect {
        EffectType::Delay if first => format!("{}ms", round_half_up(delay_ms(p))),
        EffectType::Delay => format!("{}%", round_half_up(delay_feedback(p) * 100.0)),
        EffectType::Lowpass | EffectType::Highpass if first => format_hz(cutoff_hz(effect, p)),
        EffectType::Lowpass | EffectType::Highpass => {
            format!("Q{}", format_fixed(resonance_q(p), 1))
        }
        EffectType::Flanger | EffectType::Chorus if !first => {
            format!("{}Hz", format_fixed(modulation_rate_hz(effect, p), 2))
        }
        EffectType::Distortion if first => format!("+{}dB", round_half_up(drive_db(p))),
        EffectType::Flanger | EffectType::Chorus | EffectType::Distortion | EffectType::Reverb => {
            format!("{value}%")
        }
        EffectType::None => value.to_string(),
    }
}

fn format_hz(hz: f64) -> String {
    if hz >= 1000.0 {
        format!("{}kHz", format_fixed(hz / 1000.0, 1))
    } else {
        format!("{}Hz", round_half_up(hz))
    }
}

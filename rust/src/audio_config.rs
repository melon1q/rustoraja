use serde::{Deserialize, Serialize};

use crate::Validatable;
use crate::audio::{EffectSettings, EqualizerSettings};
use crate::gdx_json::serde_by_name;

/// オーディオコンフィグ
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioConfig {
    /// オーディオドライバー
    pub driver: DriverType,
    /// オーディオドライバー名
    pub driver_name: Option<String>,
    /// オーディオバッファサイズ。大きすぎると音声遅延が発生し、少なすぎるとノイズが発生する
    pub device_buffer_size: i32,
    /// オーディオ同時発音数
    pub device_simultaneous_sources: i32,
    /// オーディオサンプリングレート(0:指定なし)
    pub sample_rate: i32,
    /// PracticeモードのFREQUENCYオプションに対する音声処理方法
    pub freq_option: FrequencyType,
    /// 早送り再生に対する音声処理方法
    pub fast_forward: FrequencyType,
    /// システム音ボリューム
    pub systemvolume: f32,
    /// キー音のボリューム
    pub keyvolume: f32,
    /// BGノート音のボリューム
    pub bgvolume: f32,
    /// MASTERイコライザーを有効にするか(PortAudio / AudioDevice のみ)
    pub equalizer_enabled: bool,
    /// MASTERイコライザーの各バンドのゲイン(dB, -12 - +12)。
    /// 62Hz, 160Hz, 400Hz, 1kHz, 2.5kHz, 6.25kHz, 16kHz の順
    equalizer: Vec<f32>,
    /// FXスロット(FX#0 - FX#2)ごとのON/OFF(PortAudio / AudioDevice のみ)
    effect_enabled: Vec<bool>,
    /// FXスロットごとの種類。0:なし 1:REVERB 2:DELAY 3:LPF 4:HPF 5:FLANGER 6:CHORUS 7:DISTORTION
    effect_type: Vec<i32>,
    /// FXスロットごとの対象。0:MASTER 1:KEY 2:BGM
    effect_target: Vec<i32>,
    /// FXスロットごとのパラメータ(0 - 100)。FX#0 p0, FX#0 p1, FX#1 p0, ... の順
    effect_param: Vec<i32>,
    /// リザルト画面のサウンドをループ再生するか
    #[serde(rename = "isLoopResultSound")]
    pub loop_result_sound: bool,
    /// コースリザルト画面のサウンドをループ再生するか
    #[serde(rename = "isLoopCourseResultSound")]
    pub loop_course_result_sound: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            driver: DriverType::OpenAl,
            driver_name: None,
            device_buffer_size: 384,
            device_simultaneous_sources: 256,
            sample_rate: 0,
            freq_option: FrequencyType::Frequency,
            fast_forward: FrequencyType::Frequency,
            systemvolume: 0.5,
            keyvolume: 0.5,
            bgvolume: 0.5,
            equalizer_enabled: false,
            equalizer: vec![0.0; EqualizerSettings::BANDS],
            effect_enabled: vec![false; EffectSettings::SLOTS],
            effect_type: vec![0; EffectSettings::SLOTS],
            effect_target: vec![0; EffectSettings::SLOTS],
            effect_param: EffectSettings::sanitize_params(&[]).to_vec(),
            loop_result_sound: false,
            loop_course_result_sound: false,
        }
    }
}

impl AudioConfig {
    pub const DEVICE_BUFFER_SIZE_MIN: i32 = 4;
    pub const DEVICE_BUFFER_SIZE_MAX: i32 = 4096;
    pub const DEVICE_SIMULTANEOUS_SOURCES_MIN: i32 = 16;
    pub const DEVICE_SIMULTANEOUS_SOURCES_MAX: i32 = 1024;

    pub fn equalizer(&self) -> &[f32] {
        &self.equalizer
    }

    pub fn set_equalizer(&mut self, gains: &[f32]) {
        self.equalizer = EqualizerSettings::sanitize(gains).to_vec();
    }

    /// ゲイン(dB)。範囲外のバンドは0
    pub fn equalizer_gain(&self, band: usize) -> f32 {
        self.equalizer.get(band).copied().unwrap_or(0.0)
    }

    /// 範囲外のバンドは無視し、範囲外のゲインは丸める
    pub fn set_equalizer_gain(&mut self, band: usize, gain: f32) {
        let mut gains = EqualizerSettings::sanitize(&self.equalizer);
        if let Some(value) = gains.get_mut(band) {
            *value = gain;
            self.set_equalizer(&gains);
        }
    }

    pub fn equalizer_settings(&self) -> EqualizerSettings {
        EqualizerSettings::new(self.equalizer_enabled, &self.equalizer)
    }

    pub fn effect_enabled(&self) -> &[bool] {
        &self.effect_enabled
    }

    pub fn set_effect_enabled(&mut self, enabled: &[bool]) {
        self.effect_enabled = EffectSettings::sanitize_enabled(enabled).to_vec();
    }

    pub fn effect_types(&self) -> &[i32] {
        &self.effect_type
    }

    pub fn set_effect_types(&mut self, types: &[i32]) {
        self.effect_type = EffectSettings::sanitize_types(types).to_vec();
    }

    pub fn effect_targets(&self) -> &[i32] {
        &self.effect_target
    }

    pub fn set_effect_targets(&mut self, targets: &[i32]) {
        self.effect_target = EffectSettings::sanitize_targets(targets).to_vec();
    }

    pub fn effect_params(&self) -> &[i32] {
        &self.effect_param
    }

    pub fn set_effect_params(&mut self, params: &[i32]) {
        self.effect_param = EffectSettings::sanitize_params(params).to_vec();
    }

    pub fn is_effect_enabled(&self, slot: usize) -> bool {
        slot < EffectSettings::SLOTS && self.effect_enabled.get(slot) == Some(&true)
    }

    pub fn set_effect_slot_enabled(&mut self, slot: usize, enabled: bool) {
        let mut next = EffectSettings::sanitize_enabled(&self.effect_enabled);
        if let Some(value) = next.get_mut(slot) {
            *value = enabled;
            self.set_effect_enabled(&next);
        }
    }

    /// 種類の番号。範囲外のスロットは0
    pub fn effect_type(&self, slot: usize) -> i32 {
        let types = EffectSettings::sanitize_types(&self.effect_type);
        types.get(slot).copied().unwrap_or(0)
    }

    pub fn set_effect_type(&mut self, slot: usize, effect_type: i32) {
        let mut next = EffectSettings::sanitize_types(&self.effect_type);
        if let Some(value) = next.get_mut(slot) {
            *value = effect_type;
            self.set_effect_types(&next);
        }
    }

    /// 対象の番号。範囲外のスロットは0
    pub fn effect_target(&self, slot: usize) -> i32 {
        let targets = EffectSettings::sanitize_targets(&self.effect_target);
        targets.get(slot).copied().unwrap_or(0)
    }

    pub fn set_effect_target(&mut self, slot: usize, target: i32) {
        let mut next = EffectSettings::sanitize_targets(&self.effect_target);
        if let Some(value) = next.get_mut(slot) {
            *value = target;
            self.set_effect_targets(&next);
        }
    }

    /// 0 - 100。範囲外のスロット・パラメータは既定値
    pub fn effect_param(&self, slot: usize, param: usize) -> i32 {
        if slot >= EffectSettings::SLOTS || param >= EffectSettings::PARAMS {
            return EffectSettings::DEFAULT_PARAM;
        }
        EffectSettings::sanitize_params(&self.effect_param)[slot * EffectSettings::PARAMS + param]
    }

    pub fn set_effect_param(&mut self, slot: usize, param: usize, value: i32) {
        if slot < EffectSettings::SLOTS && param < EffectSettings::PARAMS {
            let mut next = EffectSettings::sanitize_params(&self.effect_param);
            next[slot * EffectSettings::PARAMS + param] = value;
            self.set_effect_params(&next);
        }
    }

    pub fn effect_settings(&self) -> EffectSettings {
        EffectSettings::new(
            &self.effect_enabled,
            &self.effect_type,
            &self.effect_target,
            &self.effect_param,
        )
    }
}

impl Validatable for AudioConfig {
    fn validate(&mut self) -> bool {
        self.device_buffer_size = self
            .device_buffer_size
            .clamp(Self::DEVICE_BUFFER_SIZE_MIN, Self::DEVICE_BUFFER_SIZE_MAX);
        self.device_simultaneous_sources = self.device_simultaneous_sources.clamp(
            Self::DEVICE_SIMULTANEOUS_SOURCES_MIN,
            Self::DEVICE_SIMULTANEOUS_SOURCES_MAX,
        );
        if self.sample_rate != 0 {
            self.sample_rate = self.sample_rate.clamp(8000, 384_000);
        }
        for volume in [
            &mut self.systemvolume,
            &mut self.keyvolume,
            &mut self.bgvolume,
        ] {
            *volume = if volume.is_finite() {
                volume.clamp(0.0, 1.0)
            } else {
                0.5
            };
        }
        self.equalizer = EqualizerSettings::sanitize(&self.equalizer).to_vec();
        self.effect_enabled = EffectSettings::sanitize_enabled(&self.effect_enabled).to_vec();
        self.effect_type = EffectSettings::sanitize_types(&self.effect_type).to_vec();
        self.effect_target = EffectSettings::sanitize_targets(&self.effect_target).to_vec();
        self.effect_param = EffectSettings::sanitize_params(&self.effect_param).to_vec();
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DriverType {
    /// OpenAL
    OpenAl,
    PortAudio,
    AudioDevice,
}

impl DriverType {
    pub const ALL: [Self; 3] = [Self::OpenAl, Self::PortAudio, Self::AudioDevice];

    pub const fn name(self) -> &'static str {
        match self {
            Self::OpenAl => "OpenAL",
            Self::PortAudio => "PortAudio",
            Self::AudioDevice => "AudioDevice",
        }
    }
}

/// オーディオ再生速度変化の処理
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrequencyType {
    /// なし
    Unprocessed,
    /// 周波数を合わせる(速度に応じてピッチも変化)
    Frequency,
    /// ピッチ変化なしに速度を変更(Practiceのみ)
    Speed,
}

impl FrequencyType {
    pub const ALL: [Self; 3] = [Self::Unprocessed, Self::Frequency, Self::Speed];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Unprocessed => "UNPROCESSED",
            Self::Frequency => "FREQUENCY",
            Self::Speed => "SPEED",
        }
    }
}

serde_by_name!(DriverType, FrequencyType);

use std::f64::consts::PI;

use super::{AudioEffect, DelayLines};
use crate::audio::{EffectType, effect_parameters};

pub struct Config {
    /// Flanger か Chorus
    pub effect: EffectType,
    pub base_ms: f64,
    pub depth_ms: f64,
    pub feedback: f32,
    pub dry: f32,
    pub wet: f32,
}

/// フランジャー / コーラス(LFO で揺らすディレイ)。p0 = 深さ, p1 = 速さ(対数)
pub struct ModulatedDelay {
    config: Config,
    sample_rate: f64,
    lines: DelayLines,
    phase: f64,
    depth: f64,
    rate: f64,
}

impl ModulatedDelay {
    pub fn new(config: Config, sample_rate: f64, channels: usize) -> Self {
        let max_ms = config.base_ms + config.depth_ms;
        Self {
            config,
            sample_rate,
            lines: DelayLines::new(max_ms, sample_rate, channels),
            phase: 0.0,
            depth: 0.0,
            rate: 0.0,
        }
    }
}

impl AudioEffect for ModulatedDelay {
    fn set_params(&mut self, p0: f64, p1: f64) {
        self.depth = self.config.depth_ms * p0 / 1000.0 * self.sample_rate;
        self.rate = effect_parameters::modulation_rate_hz(self.config.effect, p1);
    }

    fn process(&mut self, buf: &mut [f32]) {
        let Config {
            base_ms,
            feedback,
            dry,
            wet,
            ..
        } = self.config;
        let base = (base_ms / 1000.0 * self.sample_rate).max(1.0);
        let increment = 2.0 * PI * self.rate / self.sample_rate;
        for frame in buf.chunks_exact_mut(self.lines.lines.len()) {
            for (channel, sample) in frame.iter_mut().enumerate() {
                // 右チャンネルは位相を 90 度ずらして広がりを出す
                let lfo = 0.5 + 0.5 * (self.phase + channel as f64 * (PI / 2.0)).sin();
                let x = *sample;
                let delayed = self.lines.read(channel, base + self.depth * lfo);
                self.lines.write(channel, x + delayed * feedback);
                *sample = x * dry + delayed * wet;
            }
            self.lines.advance();
            self.phase += increment;
        }
        self.phase %= 2.0 * PI;
    }

    fn reset(&mut self) {
        self.lines.reset();
        self.phase = 0.0;
    }
}

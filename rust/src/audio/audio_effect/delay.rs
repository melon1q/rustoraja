use super::{AudioEffect, DelayLines};
use crate::audio::effect_parameters;

const WET: f32 = 0.5;

/// ディレイ(エコー)。p0 = ディレイ時間(10 - 1000ms), p1 = フィードバック(0 - 90%)。
/// ウェットは -6dB 固定
pub struct Delay {
    sample_rate: f64,
    lines: DelayLines,
    /// 現在のディレイ(サンプル)。時間の変更はブロック内で直線的に追従させる
    delay: Option<f64>,
    target_delay: f64,
    feedback: f32,
}

impl Delay {
    pub fn new(sample_rate: f64, channels: usize) -> Self {
        Self {
            sample_rate,
            lines: DelayLines::new(effect_parameters::DELAY_MAX_MS, sample_rate, channels),
            delay: None,
            target_delay: 1.0,
            feedback: 0.0,
        }
    }
}

impl AudioEffect for Delay {
    fn set_params(&mut self, p0: f64, p1: f64) {
        let delay = effect_parameters::delay_ms(p0) / 1000.0 * self.sample_rate;
        self.target_delay = delay.max(1.0);
        self.feedback = effect_parameters::delay_feedback(p1) as f32;
    }

    fn process(&mut self, buf: &mut [f32]) {
        let channels = self.lines.lines.len();
        let frames = buf.len() / channels;
        let mut delay = self.delay.unwrap_or(self.target_delay);
        let step = (self.target_delay - delay) / frames as f64;
        for frame in buf.chunks_exact_mut(channels) {
            delay += step;
            for (channel, sample) in frame.iter_mut().enumerate() {
                let x = *sample;
                let echo = self.lines.read(channel, delay);
                self.lines.write(channel, x + echo * self.feedback);
                *sample = x + echo * WET;
            }
            self.lines.advance();
        }
        self.delay = Some(self.target_delay);
    }

    fn reset(&mut self) {
        self.lines.reset();
        self.delay = None;
    }
}

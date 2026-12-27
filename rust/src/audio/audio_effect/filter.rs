use std::f64::consts::PI;

use super::AudioEffect;
use crate::audio::{EffectType, effect_parameters};

/// LPF / HPF。p0 = カットオフ周波数(LPF 100Hz - 20kHz, HPF 20Hz - 10kHz, 対数),
/// p1 = レゾナンス(Q 0.7 - 7)
pub struct Filter {
    /// Lowpass か Highpass
    effect: EffectType,
    sample_rate: f64,
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    /// 転置直接形 II の状態(チャンネルごと)
    state: Vec<[f64; 2]>,
    last_params: Option<(f64, f64)>,
}

impl Filter {
    pub fn new(effect: EffectType, sample_rate: f64, channels: usize) -> Self {
        Self {
            effect,
            sample_rate,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            state: vec![[0.0; 2]; channels],
            last_params: None,
        }
    }
}

impl AudioEffect for Filter {
    fn set_params(&mut self, p0: f64, p1: f64) {
        if self.last_params == Some((p0, p1)) {
            return;
        }
        self.last_params = Some((p0, p1));
        let freq = effect_parameters::cutoff_hz(self.effect, p0).min(self.sample_rate * 0.45);
        let w0 = 2.0 * PI * freq / self.sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * effect_parameters::resonance_q(p1));
        let a0 = 1.0 + alpha;
        if self.effect == EffectType::Highpass {
            self.b0 = (1.0 + cos) / 2.0 / a0;
            self.b1 = -(1.0 + cos) / a0;
        } else {
            self.b0 = (1.0 - cos) / 2.0 / a0;
            self.b1 = (1.0 - cos) / a0;
        }
        self.b2 = self.b0;
        self.a1 = -2.0 * cos / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn process(&mut self, buf: &mut [f32]) {
        let channels = self.state.len();
        for (channel, state) in self.state.iter_mut().enumerate() {
            let [mut z1, mut z2] = *state;
            for sample in buf.iter_mut().skip(channel).step_by(channels) {
                let x = f64::from(*sample);
                let y = self.b0 * x + z1;
                z1 = self.b1 * x - self.a1 * y + z2;
                z2 = self.b2 * x - self.a2 * y;
                *sample = y as f32;
            }
            *state = [z1, z2].map(|z| if z.abs() < 1e-15 { 0.0 } else { z });
        }
    }

    fn reset(&mut self) {
        self.state.fill([0.0; 2]);
    }
}

use super::AudioEffect;
use crate::audio::effect_parameters;

/// ディストーション(tanh ソフトクリップ)。p0 = ドライブ(0 - 30dB), p1 = ミックス(0 - 100%)
pub struct Distortion {
    drive: f64,
    norm: f64,
    mix: f32,
}

impl Default for Distortion {
    fn default() -> Self {
        Self {
            drive: 1.0,
            norm: 1.0,
            mix: 0.0,
        }
    }
}

impl AudioEffect for Distortion {
    fn set_params(&mut self, p0: f64, p1: f64) {
        self.drive = 10f64.powf(effect_parameters::drive_db(p0) / 20.0);
        self.norm = 1.0 / self.drive.tanh();
        self.mix = p1 as f32;
    }

    fn process(&mut self, buf: &mut [f32]) {
        for sample in buf {
            let x = *sample;
            let shaped = ((self.drive * f64::from(x)).tanh() * self.norm) as f32;
            *sample = x + (shaped - x) * self.mix;
        }
    }

    fn reset(&mut self) {}
}

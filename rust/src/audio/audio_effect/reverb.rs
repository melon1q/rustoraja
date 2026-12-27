use super::{AudioEffect, flush};
use crate::audio::effect_parameters;
use crate::java_math::round_half_up;

/// 44.1kHz でのディレイラインの長さ
const COMB_TUNING: [u32; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [u32; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: u32 = 23;
const FIXED_GAIN: f32 = 0.015;
const DAMP: f32 = 0.2;
const ALLPASS_FEEDBACK: f32 = 0.5;

struct Line {
    samples: Vec<f32>,
    index: usize,
}

impl Line {
    /// 最も古いサンプルを `next` の結果で置き換え、元の値を返す
    fn step(&mut self, next: impl FnOnce(f32) -> f32) -> f32 {
        let slot = &mut self.samples[self.index];
        let output = *slot;
        *slot = next(output);
        self.index = (self.index + 1) % self.samples.len();
        output
    }

    fn reset(&mut self) {
        self.samples.fill(0.0);
        self.index = 0;
    }
}

struct Channel {
    /// コムフィルタとそのローパスの状態
    combs: [(Line, f32); COMB_TUNING.len()],
    allpasses: [Line; ALLPASS_TUNING.len()],
}

/// リバーブ(Freeverb: 8 コム + 4 オールパス)。p0 = 残響の長さ(ルームサイズ),
/// p1 = ウェット(0 - 100%)
pub struct Reverb {
    channels: Vec<Channel>,
    room_size: f32,
    wet: f32,
}

impl Reverb {
    pub fn new(sample_rate: f64, channels: usize) -> Self {
        let scale = sample_rate / 44100.0;
        let line = |channel: u32, tuning: u32| {
            let len = round_half_up(f64::from(tuning + channel * STEREO_SPREAD) * scale).max(1);
            Line {
                samples: vec![0.0; len as usize],
                index: 0,
            }
        };
        Self {
            channels: (0..channels as u32)
                .map(|channel| Channel {
                    combs: COMB_TUNING.map(|tuning| (line(channel, tuning), 0.0)),
                    allpasses: ALLPASS_TUNING.map(|tuning| line(channel, tuning)),
                })
                .collect(),
            room_size: 0.0,
            wet: 0.0,
        }
    }
}

impl AudioEffect for Reverb {
    fn set_params(&mut self, p0: f64, p1: f64) {
        self.room_size = effect_parameters::reverb_room_size(p0) as f32;
        self.wet = p1 as f32;
    }

    fn process(&mut self, buf: &mut [f32]) {
        let room_size = self.room_size;
        for frame in buf.chunks_exact_mut(self.channels.len()) {
            let mono = match *frame {
                [left, right] => left + right,
                _ => frame[0] * 2.0,
            };
            let input = mono * FIXED_GAIN;
            for (sample, channel) in frame.iter_mut().zip(&mut self.channels) {
                let mut out = 0.0;
                for (line, store) in &mut channel.combs {
                    out += line.step(|output| {
                        *store = flush(output * (1.0 - DAMP) + *store * DAMP);
                        input + *store * room_size
                    });
                }
                for line in &mut channel.allpasses {
                    out = line.step(|output| flush(out + output * ALLPASS_FEEDBACK)) - out;
                }
                *sample += out * self.wet;
            }
        }
    }

    fn reset(&mut self) {
        for channel in &mut self.channels {
            for (line, store) in &mut channel.combs {
                line.reset();
                *store = 0.0;
            }
            channel.allpasses.iter_mut().for_each(Line::reset);
        }
    }
}

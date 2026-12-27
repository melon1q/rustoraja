//! FX スロットで使うエフェクト本体。ミキサースレッドからのみ使う。

mod delay;
mod distortion;
mod filter;
mod modulated_delay;
mod reverb;

use super::{EffectType, effect_parameters};
use delay::Delay;
use distortion::Distortion;
use filter::Filter;
use modulated_delay::ModulatedDelay;
use reverb::Reverb;

/// これ以下の状態値は 0 とみなす(非正規化数対策)
const DENORMAL: f32 = 1e-25;

pub trait AudioEffect: Send {
    /// パラメータは 0.0 - 1.0 に正規化した値。[`AudioEffect::process`] の前に毎回
    /// (小さなブロックごとに)渡す
    fn set_params(&mut self, p0: f64, p1: f64);

    /// インターリーブされたバッファを、ドライ成分を含めた出力で書き換える
    fn process(&mut self, buf: &mut [f32]);

    /// 内部状態(ディレイライン・フィルタ状態)をクリアする
    fn reset(&mut self);
}

/// サンプルレートとチャンネル数(1 または 2)に合わせて内部バッファを確保する。
/// [`EffectType::None`] に本体は無い
pub fn create(
    effect: EffectType,
    sample_rate: u32,
    channels: usize,
) -> Option<Box<dyn AudioEffect>> {
    let rate = f64::from(sample_rate);
    Some(match effect {
        EffectType::None => return None,
        EffectType::Reverb => Box::new(Reverb::new(rate, channels)),
        EffectType::Delay => Box::new(Delay::new(rate, channels)),
        EffectType::Lowpass | EffectType::Highpass => Box::new(Filter::new(effect, rate, channels)),
        EffectType::Flanger => Box::new(ModulatedDelay::new(
            modulated_delay::Config {
                effect,
                base_ms: 0.5,
                depth_ms: effect_parameters::FLANGER_DEPTH_MS,
                feedback: 0.5,
                dry: 0.7,
                wet: 0.7,
            },
            rate,
            channels,
        )),
        EffectType::Chorus => Box::new(ModulatedDelay::new(
            modulated_delay::Config {
                effect,
                base_ms: 12.0,
                depth_ms: effect_parameters::CHORUS_DEPTH_MS,
                feedback: 0.0,
                dry: 0.8,
                wet: 0.6,
            },
            rate,
            channels,
        )),
        EffectType::Distortion => Box::new(Distortion::default()),
    })
}

fn flush(value: f32) -> f32 {
    if value.abs() < DENORMAL { 0.0 } else { value }
}

/// 全チャンネルで書き込み位置を共有するディレイライン
struct DelayLines {
    /// `[channel][sample]`
    lines: Vec<Vec<f32>>,
    write: usize,
}

impl DelayLines {
    /// `max_ms` までの遅れを読み出せる長さで確保する
    fn new(max_ms: f64, sample_rate: f64, channels: usize) -> Self {
        let len = (max_ms / 1000.0 * sample_rate).ceil() as usize + 4;
        Self {
            lines: vec![vec![0.0; len]; channels],
            write: 0,
        }
    }

    /// 線形補間付きの読み出し。`delay` はサンプル数(1 以上)
    fn read(&self, channel: usize, delay: f64) -> f32 {
        let line = &self.lines[channel];
        let mut pos = self.write as f64 - delay;
        while pos < 0.0 {
            pos += line.len() as f64;
        }
        let index = pos as usize;
        let frac = (pos - index as f64) as f32;
        // pos が丸めで長さちょうどになることがある(Java 版はここで範囲外アクセスになる)
        let current = line[index % line.len()];
        let next = line[(index + 1) % line.len()];
        current + (next - current) * frac
    }

    fn write(&mut self, channel: usize, value: f32) {
        self.lines[channel][self.write] = flush(value);
    }

    /// 全チャンネルに書き込んだ後、次のフレームへ進む
    fn advance(&mut self) {
        self.write = (self.write + 1) % self.lines[0].len();
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(|line| line.fill(0.0));
        self.write = 0;
    }
}

/// `EffectTest.java` のうち、エフェクト単体の部分の移植
#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::test_signal::{bits, noise};

    const RATE: u32 = 48000;

    fn impulse_response(p1: f64) -> (Vec<f32>, usize) {
        let mut fx = create(EffectType::Delay, RATE, 2).unwrap();
        fx.set_params(0.0, p1); // 10ms
        let mut buf = vec![0.0; 2 * 2048];
        buf[0] = 1.0;
        buf[1] = 1.0;
        fx.process(&mut buf);
        let delay = effect_parameters::delay_ms(0.0) / 1000.0 * f64::from(RATE);
        (buf, delay.round() as usize)
    }

    #[test]
    fn delay_echoes() {
        let (buf, delay) = impulse_response(0.0);
        assert_eq!(buf[0], 1.0, "keeps the dry impulse");
        assert!(
            (buf[delay * 2] - 0.5).abs() <= 1e-6,
            "echo after {delay} samples"
        );
        assert!(buf[delay * 4].abs() <= 1e-6, "no feedback, single echo");
        let (buf, delay) = impulse_response(1.0);
        assert!(
            (buf[delay * 4] - 0.45).abs() <= 1e-5,
            "feedback repeats the echo"
        );
    }

    #[test]
    fn zero_mix_is_dry() {
        for effect in [EffectType::Distortion, EffectType::Reverb] {
            let input = noise(7, 512 * 2);
            let mut fx = create(effect, RATE, 2).unwrap();
            fx.set_params(1.0, 0.0);
            let mut buf = input.clone();
            fx.process(&mut buf);
            assert_eq!(bits(&input), bits(&buf), "{effect:?}");
        }
    }

    #[test]
    fn reset_effects_behave_like_new_ones() {
        for effect in EffectType::ALL {
            let Some(mut used) = create(effect, RATE, 2) else {
                continue;
            };
            used.set_params(0.5, 0.8);
            used.process(&mut noise(1, RATE as usize * 2));
            used.reset();
            let mut new = create(effect, RATE, 2).unwrap();
            let [actual, expected] = [&mut used, &mut new].map(|fx| {
                let mut buf = noise(2, 4096 * 2);
                fx.set_params(0.0, 0.5);
                fx.process(&mut buf);
                bits(&buf)
            });
            assert!(actual == expected, "{effect:?}");
        }
    }

    #[test]
    fn delay_position_rounded_to_the_line_length_wraps() {
        let mut lines = DelayLines::new(1000.0, 48000.0, 1);
        lines.lines[0][0] = 0.25;
        lines.write = 1;
        let delay = 1.0 + f64::EPSILON;
        assert_eq!(
            lines.write as f64 - delay + lines.lines[0].len() as f64,
            48004.0
        );
        assert_eq!(lines.read(0, delay), 0.25);
    }
}

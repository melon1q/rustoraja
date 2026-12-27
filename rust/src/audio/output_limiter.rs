/// 出力段のピークリミッター(ステレオリンク、即時アタック)。ミキサースレッドからのみ使う。
///
/// EQ・FX でブーストした信号が [`OutputLimiter::CEILING`] を超えないようにゲインを下げ、
/// [`OutputLimiter::RELEASE_SECONDS`] で戻す。
/// ゲインが 1 のときは超えないサンプルに一切手を加えない(ビット単位でそのまま)。
#[derive(Debug)]
pub struct OutputLimiter {
    channels: usize,
    gain: f64,
}

impl OutputLimiter {
    pub const CEILING: f32 = 0.98;
    pub const RELEASE_SECONDS: f64 = 0.15;

    pub fn new(channels: usize) -> Self {
        Self {
            channels,
            gain: 1.0,
        }
    }

    /// ゲインが 1(何もしていない状態)か
    pub fn is_idle(&self) -> bool {
        self.gain == 1.0
    }

    pub fn gain(&self) -> f64 {
        self.gain
    }

    /// 2ch はステレオリンク、それ以外は先頭チャンネルだけを処理する
    pub fn process(&mut self, buf: &mut [f32], frames: usize, sample_rate: u32) {
        if sample_rate == 0 {
            return;
        }
        let release = 1.0 - (-1.0 / (Self::RELEASE_SECONDS * f64::from(sample_rate))).exp();
        let linked = if self.channels == 2 { 2 } else { 1 };
        for frame in buf[..frames * self.channels].chunks_exact_mut(self.channels) {
            let samples = &mut frame[..linked];
            // f32::max は NaN を無視するので、NaN を含むフレームは先に除く
            if samples.iter().any(|v| v.is_nan()) {
                continue;
            }
            let peak = samples.iter().fold(0f32, |peak, v| peak.max(v.abs()));
            if f64::from(peak) * self.gain > f64::from(Self::CEILING) {
                // f32 で割ってから広げる(Java と同じ丸め)
                self.gain = f64::from(Self::CEILING / peak);
            }
            if self.gain < 1.0 {
                let gain = self.gain as f32;
                samples.iter_mut().for_each(|v| *v *= gain);
                self.gain += (1.0 - self.gain) * release;
                if 1.0 - self.gain < 1e-6 {
                    self.gain = 1.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::test_signal::{bits, sine};

    const RATE: u32 = 48000;
    const BLOCK: usize = 512;

    /// `EffectTest.limiterBoundsAndReleases` の移植
    #[test]
    fn bounds_and_releases() {
        let mut limiter = OutputLimiter::new(2);
        let mut loud = sine(100.0, 2.0, BLOCK, RATE);
        limiter.process(&mut loud, BLOCK, RATE);
        assert!(
            loud.iter()
                .all(|v| v.abs() <= OutputLimiter::CEILING + 1e-6)
        );
        assert!(!limiter.is_idle(), "gain reduced");
        assert!(
            (0..200).any(|_| {
                limiter.process(&mut [0.0; BLOCK * 2], BLOCK, RATE);
                limiter.is_idle()
            }),
            "gain returns to exactly 1"
        );
        let quiet = sine(100.0, 0.5, BLOCK, RATE);
        let mut copy = quiet.clone();
        limiter.process(&mut copy, BLOCK, RATE);
        assert_eq!(bits(&quiet), bits(&copy), "transparent below ceiling");
    }

    #[test]
    fn nan_frames_are_skipped() {
        let mut limiter = OutputLimiter::new(2);
        let mut buf = [f32::NAN, 5.0, 5.0, f32::NAN];
        limiter.process(&mut buf, 2, RATE);
        assert_eq!((buf[1], buf[2]), (5.0, 5.0));
        assert!(limiter.is_idle());
    }
}

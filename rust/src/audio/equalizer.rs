use std::f64::consts::PI;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};

use super::EqualizerSettings;

const BANDS: usize = EqualizerSettings::BANDS;
/// これ以下の状態値は 0 とみなす(非正規化数対策・バイパス復帰判定)
const STATE_EPSILON: f64 = 1e-15;

/// 任意のスレッドから EQ の設定を差し替えるためのハンドル(Java の `volatile` フィールドに相当)
#[derive(Debug, Clone)]
pub struct EqualizerSettingsHandle(Arc<Mutex<EqualizerSettings>>);

impl EqualizerSettingsHandle {
    pub fn set(&self, settings: EqualizerSettings) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = settings;
    }

    pub fn get(&self) -> EqualizerSettings {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// ミキサースレッド用。書き込みと競合したら待たずに `None` を返す
    fn try_get(&self) -> Option<EqualizerSettings> {
        match self.0.try_lock() {
            Ok(settings) => Some(*settings),
            Err(TryLockError::Poisoned(error)) => Some(*error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

/// 正規化係数
#[derive(Debug, Clone, Copy)]
struct Coefficients {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// 7 バンドのグラフィックイコライザー(ピーキング biquad の直列)。
///
/// 設定は [`Equalizer::settings_handle`] を通じて任意のスレッドから変更できる。
/// [`Equalizer::process`] はミキサースレッドが所有して呼ぶ。
///
/// - 全バンドが 0dB で内部状態も空のときは何もしない(出力はビット単位で入力と同じ)
/// - ゲイン変更は [`Equalizer::SLEW_DB_PER_SECOND`] の速さで追従させ、ジッパーノイズを防ぐ
/// - フィルタ係数と状態は f64 で持つ(低域バンドの量子化誤差対策)
#[derive(Debug)]
pub struct Equalizer {
    channels: usize,
    settings: EqualizerSettingsHandle,
    /// 最後に読めた設定
    target: EqualizerSettings,
    sample_rate: u32,
    /// 現在適用中のゲイン(dB)
    current: [f64; BANDS],
    /// 帯域ごとの係数。`None` は恒等(0dB または ナイキスト超え)
    coefficients: [Option<Coefficients>; BANDS],
    /// 転置直接形 II の状態 `[band][channel]`
    state: [Vec<[f64; 2]>; BANDS],
}

impl Equalizer {
    /// バンド幅約 1.3 オクターブ(隣接バンドの周波数比 約 2.5)に相当する Q
    pub const Q: f64 = 1.05;
    /// ゲイン追従速度(dB/秒)
    pub const SLEW_DB_PER_SECOND: f64 = 240.0;
    /// ゲイン追従中に係数を再計算する間隔(フレーム)
    pub const RAMP_CHUNK_FRAMES: usize = 32;

    pub fn new(channels: usize) -> Self {
        let settings = EqualizerSettings::FLAT;
        Self {
            channels,
            settings: EqualizerSettingsHandle(Arc::new(Mutex::new(settings))),
            target: settings,
            sample_rate: 0,
            current: [0.0; BANDS],
            coefficients: [None; BANDS],
            state: std::array::from_fn(|_| vec![[0.0; 2]; channels]),
        }
    }

    pub fn settings_handle(&self) -> EqualizerSettingsHandle {
        self.settings.clone()
    }

    pub fn set_settings(&self, settings: EqualizerSettings) {
        self.settings.set(settings);
    }

    pub fn settings(&self) -> EqualizerSettings {
        self.settings.get()
    }

    /// インターリーブされたバッファに EQ をかける。バッファを書き換えた場合 `true` を返す。
    pub fn process(&mut self, buf: &mut [f32], frames: usize, sample_rate: u32) -> bool {
        if sample_rate == 0 || frames == 0 {
            return false;
        }
        if let Some(settings) = self.settings.try_get() {
            self.target = settings;
        }
        let target = self.target;
        if sample_rate != self.sample_rate {
            self.sample_rate = sample_rate;
            self.state.iter_mut().for_each(|z| z.fill([0.0; 2]));
            for band in 0..BANDS {
                // レート変更時は追従させず即座に反映する(ストリーム再オープン時のみ発生)
                self.current[band] = f64::from(target.effective_gain(band));
                self.update_coefficients(band);
            }
        }
        if self.is_idle(&target) {
            return false;
        }

        let max_step =
            Self::SLEW_DB_PER_SECOND * Self::RAMP_CHUNK_FRAMES as f64 / f64::from(sample_rate);
        let used = &mut buf[..frames * self.channels];
        for chunk in used.chunks_mut(Self::RAMP_CHUNK_FRAMES * self.channels) {
            for band in 0..BANDS {
                let goal = f64::from(target.effective_gain(band));
                if self.current[band] != goal {
                    let diff = goal - self.current[band];
                    self.current[band] = if diff.abs() <= max_step {
                        goal
                    } else {
                        self.current[band] + max_step.copysign(diff)
                    };
                    self.update_coefficients(band);
                }
            }
            for band in 0..BANDS {
                if self.coefficients[band].is_some() || self.has_state(band) {
                    self.process_band(band, chunk);
                }
            }
        }
        self.flush_denormals();
        true
    }

    /// 現在適用中のゲイン(dB)
    pub fn current_gain(&self, band: usize) -> f64 {
        self.current[band]
    }

    /// 全バンドが目標 0dB かつ現在 0dB、状態も空なら処理不要
    fn is_idle(&self, target: &EqualizerSettings) -> bool {
        (0..BANDS).all(|band| {
            target.effective_gain(band) == 0.0 && self.current[band] == 0.0 && !self.has_state(band)
        })
    }

    fn has_state(&self, band: usize) -> bool {
        self.state[band].iter().flatten().any(|&z| z != 0.0)
    }

    fn process_band(&mut self, band: usize, buf: &mut [f32]) {
        const IDENTITY: Coefficients = Coefficients {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        };
        let c = self.coefficients[band].unwrap_or(IDENTITY);
        for (channel, state) in self.state[band].iter_mut().enumerate() {
            let [mut z1, mut z2] = *state;
            for sample in buf.iter_mut().skip(channel).step_by(self.channels) {
                let x = f64::from(*sample);
                let y = c.b0 * x + z1;
                z1 = c.b1 * x - c.a1 * y + z2;
                z2 = c.b2 * x - c.a2 * y;
                *sample = y as f32;
            }
            *state = [z1, z2];
        }
    }

    /// RBJ Audio EQ Cookbook のピーキング EQ
    fn update_coefficients(&mut self, band: usize) {
        let freq = f64::from(EqualizerSettings::band_frequency(band));
        let sample_rate = f64::from(self.sample_rate);
        self.coefficients[band] = if self.current[band] == 0.0 || freq >= sample_rate * 0.45 {
            None
        } else {
            let a = 10f64.powf(self.current[band] / 40.0);
            let w0 = 2.0 * PI * freq / sample_rate;
            let alpha = w0.sin() / (2.0 * Self::Q);
            let cos = w0.cos();
            let a0 = 1.0 + alpha / a;
            Some(Coefficients {
                b0: (1.0 + alpha * a) / a0,
                b1: (-2.0 * cos) / a0,
                b2: (1.0 - alpha * a) / a0,
                a1: (-2.0 * cos) / a0,
                a2: (1.0 - alpha / a) / a0,
            })
        };
    }

    fn flush_denormals(&mut self) {
        for z in self.state.iter_mut().flatten().flatten() {
            if z.abs() < STATE_EPSILON {
                *z = 0.0;
            }
        }
    }
}

/// `EqualizerTest.java` のうち、ミキサーと設定ファイルに依存しない部分の移植
#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::test_signal::{bits, noise, sine};

    const RATE: u32 = 48000;

    fn boosted(gains: &[(usize, f32)]) -> EqualizerSettings {
        let mut all = [0.0; BANDS];
        for &(band, gain) in gains {
            all[band] = gain;
        }
        EqualizerSettings::new(true, &all)
    }

    #[track_caller]
    fn near(actual: f64, expected: f64, tolerance: f64, label: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{label}: expected {expected} ±{tolerance} but was {actual}"
        );
    }

    fn rms(buf: &[f32], skip_frames: usize) -> f64 {
        let used = &buf[skip_frames * 2..];
        let sum: f64 = used.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
        (sum / used.len() as f64).sqrt()
    }

    fn measure_gain_db(settings: EqualizerSettings, freq: f32) -> f64 {
        let mut eq = Equalizer::new(2);
        eq.set_settings(settings);
        let frames = RATE as usize / 2;
        let input = sine(f64::from(freq), 0.25, frames, RATE);
        let mut buf = input.clone();
        eq.process(&mut buf, frames, RATE);
        let skip = RATE as usize / 4; // 過渡応答を除く
        20.0 * (rms(&buf, skip) / rms(&input, skip)).log10()
    }

    #[test]
    fn flat_is_bit_exact_bypass() {
        let mut eq = Equalizer::new(2);
        let input = noise(1, 4096);
        let mut buf = input.clone();
        assert!(!eq.process(&mut buf, 2048, RATE), "FLAT is idle");
        assert_eq!(bits(&input), bits(&buf));

        eq.set_settings(EqualizerSettings::new(false, &[0.0, 0.0, 0.0, 6.0]));
        assert!(!eq.process(&mut buf, 2048, RATE), "disabled EQ is idle");
        assert_eq!(bits(&input), bits(&buf));
    }

    /// 単一バンドを変えたとき、中心周波数のゲインと離れた周波数への影響を測る
    #[test]
    fn band_response() {
        for band in 0..BANDS {
            for db in [12.0, -12.0, 6.0] {
                let settings = boosted(&[(band, db)]);
                let center = EqualizerSettings::band_frequency(band);
                let label = format!("band {band} {db}dB");
                near(measure_gain_db(settings, center), db.into(), 0.5, &label);
                // 3 バンド以上離れた周波数はほぼ影響を受けない
                let far = if band < 3 { band + 3 } else { band - 3 };
                let far = EqualizerSettings::band_frequency(far);
                near(
                    measure_gain_db(settings, far),
                    0.0,
                    1.0,
                    &format!("{label} at {far}Hz"),
                );
            }
        }
    }

    #[test]
    fn gain_ramp_is_gradual() {
        let mut eq = Equalizer::new(2);
        let mut buf = [0.0; 512];
        eq.process(&mut buf, 256, RATE);
        eq.set_settings(boosted(&[(0, 12.0)]));
        let max_step =
            Equalizer::SLEW_DB_PER_SECOND * Equalizer::RAMP_CHUNK_FRAMES as f64 / f64::from(RATE);

        eq.process(&mut buf, Equalizer::RAMP_CHUNK_FRAMES, RATE);
        near(
            eq.current_gain(0),
            max_step,
            1e-9,
            "one chunk moves one step",
        );
        let seconds = 12.0 / Equalizer::SLEW_DB_PER_SECOND;
        let frames = (seconds * f64::from(RATE)).ceil() as usize + Equalizer::RAMP_CHUNK_FRAMES;
        eq.process(&mut vec![0.0; frames * 2], frames, RATE);
        assert_eq!(eq.current_gain(0), 12.0);
    }

    #[test]
    fn returns_to_bypass_after_disable() {
        let mut eq = Equalizer::new(2);
        eq.set_settings(boosted(&[(2, -9.0), (5, 9.0)]));
        eq.process(&mut noise(3, 4096), 2048, RATE);
        eq.set_settings(EqualizerSettings::FLAT);
        // 追従(9dB / 240dB/s ≒ 38ms)と状態の減衰を待つ。入力は無音
        assert!(
            (0..200).any(|_| !eq.process(&mut [0.0; 1024], 512, RATE)),
            "EQ returns to bypass after being disabled"
        );
        let input = noise(4, 1024);
        let mut buf = input.clone();
        eq.process(&mut buf, 512, RATE);
        assert_eq!(bits(&input), bits(&buf));
    }

    #[test]
    fn bands_above_nyquist_are_ignored() {
        let mut eq = Equalizer::new(2);
        eq.set_settings(boosted(&[(6, 12.0)])); // 16kHz
        let input = noise(5, 2048);
        let mut buf = input.clone();
        eq.process(&mut buf, 1024, 22050);
        assert_eq!(bits(&input), bits(&buf));
    }

    #[test]
    fn settings_can_be_changed_from_another_thread() {
        let mut eq = Equalizer::new(2);
        let handle = eq.settings_handle();
        std::thread::spawn(move || handle.set(boosted(&[(3, 6.0)])))
            .join()
            .unwrap();
        assert!(eq.process(&mut noise(6, 512), 256, RATE));
        assert_eq!(eq.current_gain(3), 6.0);
    }
}

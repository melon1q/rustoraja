use crate::PlayerConfig;

/// 数えるずれの上限(μs)。これを超える打鍵は外れ値として数えない / Larger deviations are outliers
const MAX_DEVIATION_MICROS: i64 = 150_000;
/// 速い・標準・ゆっくりで 1 回に動かす上限(ms) / Largest single move while playing
const MAX_STEP: i32 = 5;
/// 曲の終わりにまとめてで 1 回に動かす上限(ms) / Largest move at the end of a song
const MAX_SONG_STEP: i64 = 10;
/// 曲の終わりにまとめてで、動かすのに要る打鍵数 / Hits a song needs before it moves the timing
const MIN_SONG_SAMPLES: usize = 20;

/// ノーツ表示タイミングの自動調整。打鍵のずれの逆向きにノーツ表示タイミングを動かす。
///
/// - 速い・標準・ゆっくりは、ずれの 1/N を毎ノーツ足し込み、1ms たまるごとにすぐ反映する(N = 10 / 30 / 100)。
///   小さなずれも少しずつ直る。
/// - 曲の終わりにまとめては、1 曲分のずれの中央値で、曲の終わりに 1 度だけ動かす。
/// - 1 回に動かす量に上限があり、値は [`PlayerConfig::JUDGETIMING_MIN`] から
///   [`PlayerConfig::JUDGETIMING_MAX`] に収める([`shift_timing`])。
///
/// Moves the notes display timing against the player's timing. Fast, standard and slow add 1/N of each deviation and
/// apply every whole millisecond at once (N = 10 / 30 / 100), so small deviations are corrected too. Once per song
/// moves by the median of the song at its end. Each move is limited, and the value stays in the allowed range.
#[derive(Debug, Clone)]
pub struct NotesDisplayTimingAutoAdjuster {
    speed: i32,
    /// まだ反映していない補正(ms) / Correction not applied yet
    pending: f64,
    samples: Vec<i64>,
}

/// 速さに対応するノーツ数 / The number of notes a speed follows
fn notes_for(speed: i32) -> f64 {
    match speed {
        PlayerConfig::AUTOADJUST_FAST => 10.0,
        PlayerConfig::AUTOADJUST_SLOW => 100.0,
        _ => 30.0,
    }
}

/// ノーツ表示タイミングを `step` ms 動かす / Moves the notes display timing by `step` ms
pub fn shift_timing(config: &mut PlayerConfig, step: i32) {
    config.judgetiming = (config.judgetiming + step)
        .clamp(PlayerConfig::JUDGETIMING_MIN, PlayerConfig::JUDGETIMING_MAX);
}

impl NotesDisplayTimingAutoAdjuster {
    /// `speed`: [`PlayerConfig::AUTOADJUST_FAST`] から [`PlayerConfig::AUTOADJUST_SONG`]
    pub fn new(speed: i32) -> Self {
        Self {
            speed,
            pending: 0.0,
            samples: Vec::new(),
        }
    }

    /// 押したときの判定を 1 つ数える。すぐに動かすなら、その量(ms)を返す
    ///
    /// - `judge`: 判定(0 = PG から)。GD より下は数えない
    /// - `deviation_micros`: 判定のずれ(μs)。正は早い / positive is early
    pub fn add(&mut self, judge: usize, deviation_micros: i64) -> Option<i32> {
        if judge > 2 || deviation_micros.abs() > MAX_DEVIATION_MICROS {
            return None;
        }
        if self.speed == PlayerConfig::AUTOADJUST_SONG {
            self.samples.push(deviation_micros);
            return None;
        }
        let correction = deviation_micros as f64 / 1000.0 / notes_for(self.speed);
        let limit = f64::from(MAX_STEP);
        self.pending = (self.pending - correction).clamp(-limit, limit);
        let step = self.pending as i32;
        self.pending -= f64::from(step);
        (step != 0).then_some(step)
    }

    /// 曲が終わったときに呼ぶ。曲の終わりにまとめてなら、動かす量(ms)を返す / Call when the song ends
    pub fn finish(&mut self) -> Option<i32> {
        let mut samples = std::mem::take(&mut self.samples);
        if self.speed != PlayerConfig::AUTOADJUST_SONG || samples.len() < MIN_SONG_SAMPLES {
            return None;
        }
        samples.sort_unstable();
        let middle = samples.len() / 2;
        let median = if samples.len() % 2 == 1 {
            samples[middle]
        } else {
            (samples[middle - 1] + samples[middle]) / 2
        };
        let step = crate::java_math::round_half_up(-median as f64 / 1000.0);
        Some(step.clamp(-MAX_SONG_STEP, MAX_SONG_STEP) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_deviations_add_up() {
        let mut adjuster = NotesDisplayTimingAutoAdjuster::new(PlayerConfig::AUTOADJUST_FAST);
        let steps: Vec<_> = (0..10).map(|_| adjuster.add(1, 4_000)).collect();
        let expected = [None, None, Some(-1), None, Some(-1)];
        assert_eq!(steps[..5], expected);
        assert_eq!(adjuster.add(3, 4_000), None);
        assert_eq!(adjuster.add(0, 150_001), None);
        assert_eq!(adjuster.add(0, -150_000), Some(5));
        assert_eq!(adjuster.finish(), None);
    }

    #[test]
    fn a_song_moves_by_its_median() {
        let mut adjuster = NotesDisplayTimingAutoAdjuster::new(PlayerConfig::AUTOADJUST_SONG);
        let mut song = |samples: &[i64]| {
            for &sample in samples {
                assert_eq!(adjuster.add(0, sample), None);
            }
            adjuster.finish()
        };
        assert_eq!(song(&[3_000; 19]), None);
        assert_eq!(song(&[3_000; 20]), Some(-3));
        assert_eq!(song(&[-2_500; 21]), Some(3));
        assert_eq!(song(&[90_000; 21]), Some(-10));
        assert_eq!(song(&[]), None);
    }

    #[test]
    fn the_timing_stays_in_range() {
        let mut config = PlayerConfig::default();
        config.judgetiming = 498;
        shift_timing(&mut config, 5);
        assert_eq!(config.judgetiming, 500);
        shift_timing(&mut config, -2);
        assert_eq!(config.judgetiming, 498);
    }
}

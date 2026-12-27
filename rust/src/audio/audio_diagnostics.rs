//! Opt-in application-side observations. No audio data, native error consumption or playback
//! control.

use std::env;
use std::fmt;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use log::info;

use crate::AudioConfig;

/// Set to `true` to log diagnostics
pub const ENABLED_VARIABLE: &str = "BEATORAJA_AUDIO_DIAGNOSTICS";
pub const INTERVAL_VARIABLE: &str = "BEATORAJA_AUDIO_DIAGNOSTICS_INTERVAL_MILLIS";

/// How a write to the audio device ended
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    Returned,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default)]
struct Timing {
    buckets: [u64; 32],
    count: u64,
    total: i64,
    max: i64,
}

/// Summary of durations
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    pub count: u64,
    pub mean_us: f64,
    pub max_us: i64,
    /// Upper bound of the bucket with the 95th percentile
    pub p95_upper_us: i64,
}

impl Timing {
    fn add(&mut self, nanos: i64) {
        self.count += 1;
        self.total += nanos;
        self.max = self.max.max(nanos);
        let micros = nanos / 1000 + i64::from(nanos % 1000 != 0);
        let bucket = if micros <= 1 {
            0
        } else {
            (64 - (micros - 1).leading_zeros()).min(31)
        };
        self.buckets[bucket as usize] += 1;
    }

    fn snapshot(&self) -> Times {
        if self.count == 0 {
            return Times::default();
        }
        let rank = (self.count as f64 * 0.95).ceil() as u64;
        let mut seen = 0;
        let bucket = self.buckets.iter().position(|&count| {
            seen += count;
            seen >= rank
        });
        Times {
            count: self.count,
            mean_us: self.total as f64 / self.count as f64 / 1000.0,
            max_us: self.max / 1000,
            p95_upper_us: match bucket {
                Some(bucket) if bucket < 31 => 1 << bucket,
                _ => i64::MAX,
            },
        }
    }
}

/// Counters since the start
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapshot {
    pub writes: u64,
    pub returned: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub returned_frames: u64,
    pub submitted_seconds: f64,
    pub producer_elapsed_seconds: f64,
    pub submission_ratio: f64,
    pub mix_over_budget: u64,
    pub producer_gap_over_budget: u64,
    pub play_attempts: u64,
    pub play_rejected: u64,
    pub play_exceptions: u64,
    pub last_pitch: f32,
    pub mix: Times,
    pub write: Times,
    pub producer_gap: Times,
    pub play: Times,
}

struct Counters {
    mix: Timing,
    write: Timing,
    producer_gap: Timing,
    play: Timing,
    completed: u64,
    failed: u64,
    cancelled: u64,
    frames: u64,
    /// Start of the first write and end of the last one
    period: Option<(i64, i64)>,
    mix_over_budget: u64,
    producer_gap_over_budget: u64,
    play_rejected: u64,
    play_exceptions: u64,
    last_pitch: f32,
    is_closed: bool,
}

struct State {
    description: String,
    sample_rate: i32,
    frames_per_write: usize,
    counters: Mutex<Counters>,
}

impl State {
    fn counters(&self) -> MutexGuard<'_, Counters> {
        self.counters.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn snapshot(&self) -> Snapshot {
        let counters = self.counters();
        let submitted_seconds = if self.sample_rate > 0 {
            counters.frames as f64 / f64::from(self.sample_rate)
        } else {
            0.0
        };
        let producer_elapsed_seconds = counters
            .period
            .map_or(0.0, |(start, end)| (end - start).max(0) as f64 / 1e9);
        Snapshot {
            writes: counters.mix.count,
            returned: counters.completed,
            failed: counters.failed,
            cancelled: counters.cancelled,
            returned_frames: counters.frames,
            submitted_seconds,
            producer_elapsed_seconds,
            submission_ratio: if producer_elapsed_seconds > 0.0 {
                submitted_seconds / producer_elapsed_seconds
            } else {
                0.0
            },
            mix_over_budget: counters.mix_over_budget,
            producer_gap_over_budget: counters.producer_gap_over_budget,
            play_attempts: counters.play.count,
            play_rejected: counters.play_rejected,
            play_exceptions: counters.play_exceptions,
            last_pitch: counters.last_pitch,
            mix: counters.mix.snapshot(),
            write: counters.write.snapshot(),
            producer_gap: counters.producer_gap.snapshot(),
            play: counters.play.snapshot(),
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        // Formatting and logging never hold the producer's lock.
        let snapshot = self.snapshot();
        write!(f, "{} {snapshot:?}", self.description)
    }
}

/// Collects how long mixing and writing take, and logs it regularly once started.
pub struct AudioDiagnostics {
    state: Arc<State>,
    /// Dropped to end the reporting thread
    reporter: Mutex<Option<Sender<()>>>,
}

impl AudioDiagnostics {
    /// Returns running diagnostics if [`ENABLED_VARIABLE`] is `true`.
    pub fn create_if_enabled(
        backend: &str,
        config: &AudioConfig,
        sample_rate: i32,
        channels: usize,
        frames_per_write: usize,
    ) -> Option<Self> {
        let is_enabled =
            env::var(ENABLED_VARIABLE).is_ok_and(|value| value.eq_ignore_ascii_case("true"));
        if !is_enabled {
            return None;
        }
        let description = format!(
            "{backend}, configuredRate={}, configuredBuffer={}, sources={}, pcmRate={sample_rate}, \
             channels={channels}, framesPerWrite={frames_per_write}",
            config.sample_rate, config.device_buffer_size, config.device_simultaneous_sources
        );
        let diagnostics = Self::new(description, sample_rate, frames_per_write);
        let interval = env::var(INTERVAL_VARIABLE).ok();
        diagnostics.start(report_interval(interval.as_deref()));
        Some(diagnostics)
    }

    pub fn new(description: String, sample_rate: i32, frames_per_write: usize) -> Self {
        Self {
            state: Arc::new(State {
                description,
                sample_rate,
                frames_per_write,
                counters: Mutex::new(Counters {
                    mix: Timing::default(),
                    write: Timing::default(),
                    producer_gap: Timing::default(),
                    play: Timing::default(),
                    completed: 0,
                    failed: 0,
                    cancelled: 0,
                    frames: 0,
                    period: None,
                    mix_over_budget: 0,
                    producer_gap_over_budget: 0,
                    play_rejected: 0,
                    play_exceptions: 0,
                    last_pitch: 1.0,
                    is_closed: false,
                }),
            }),
            reporter: Mutex::default(),
        }
    }

    /// Logs a report at every interval, and one at the end.
    pub fn start(&self, interval: Duration) {
        let mut reporter = self.reporter.lock().unwrap_or_else(PoisonError::into_inner);
        if reporter.is_some() || self.state.counters().is_closed {
            return;
        }
        let (sender, receiver) = mpsc::channel::<()>();
        let state = self.state.clone();
        let thread = thread::Builder::new().name("Audio diagnostics".into());
        let spawned = thread.spawn(move || {
            info!(
                "Audio diagnostics enabled [hardwareLatencyMeasured=false, \
                 underrunsMeasured=false, PCMNotLogged=true] {}",
                state.description
            );
            loop {
                let result = receiver.recv_timeout(interval);
                let is_final = result != Err(RecvTimeoutError::Timeout);
                info!(
                    "Audio diagnostics [cumulative, writeReturnNotAudible=true, final={is_final}] \
                     {state}"
                );
                if is_final {
                    return;
                }
            }
        });
        if spawned.is_ok() {
            *reporter = Some(sender);
        }
    }

    /// Records a block: when mixing started, when writing started, and when that ended (ns).
    pub fn stream(
        &self,
        [started, write_started, ended]: [i64; 3],
        submitted_frames: usize,
        outcome: WriteOutcome,
        pitch: f32,
    ) {
        let mut counters = self.state.counters();
        let counters = &mut *counters;
        if counters.is_closed {
            return;
        }
        let budget = match i64::from(self.state.sample_rate) {
            rate if rate > 0 => self.state.frames_per_write as i64 * 1_000_000_000 / rate,
            _ => i64::MAX,
        };
        let budget = if budget > 0 { budget } else { i64::MAX };
        if let Some((_, last_end)) = counters.period {
            let gap = (started - last_end).max(0);
            counters.producer_gap.add(gap);
            counters.producer_gap_over_budget += u64::from(gap > budget);
        }
        let mixing = (write_started - started).max(0);
        counters.mix.add(mixing);
        counters.mix_over_budget += u64::from(mixing > budget);
        counters.write.add((ended - write_started).max(0));
        let first_start = counters.period.map_or(started, |(start, _)| start);
        counters.period = Some((first_start, ended));
        match outcome {
            WriteOutcome::Returned => {
                counters.completed += 1;
                counters.frames += submitted_frames as u64;
            }
            WriteOutcome::Cancelled => counters.cancelled += 1,
            WriteOutcome::Failed => counters.failed += 1,
        }
        counters.last_pitch = pitch;
    }

    /// Records that a sound was played: `Ok(false)` if the device refused it, an error if the
    /// call failed.
    pub fn sound<E>(&self, started: i64, ended: i64, result: Result<bool, E>, pitch: f32) {
        let mut counters = self.state.counters();
        if counters.is_closed {
            return;
        }
        match result {
            Ok(is_played) => counters.play_rejected += u64::from(!is_played),
            Err(_) => counters.play_exceptions += 1,
        }
        counters.last_pitch = pitch;
        counters.play.add((ended - started).max(0));
    }

    pub fn snapshot(&self) -> Snapshot {
        self.state.snapshot()
    }

    pub fn close(&self) {
        self.state.counters().is_closed = true;
        *self.reporter.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl Drop for AudioDiagnostics {
    fn drop(&mut self) {
        self.close();
    }
}

/// The interval between reports, 5 seconds unless a number of milliseconds is given.
pub fn report_interval(millis: Option<&str>) -> Duration {
    let millis = millis
        .and_then(|millis| millis.parse().ok())
        .unwrap_or(5000);
    Duration::from_millis(millis.clamp(1000, 60000))
}

/// The latency in ms, or `None` if the rate is unknown
pub fn latency_millis(frames: usize, rate: i32) -> Option<f64> {
    (rate > 0).then(|| frames as f64 * 1000.0 / f64::from(rate))
}

/// Port of the parts of `AudioDiagnosticsTest.java` that need no device.
#[cfg(test)]
mod tests {
    use super::*;

    const MILLI: i64 = 1_000_000;

    fn assert_near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} {expected}");
    }

    #[test]
    fn intervals() {
        for (text, millis) in [
            ("1", 1000),
            ("999999", 60000),
            ("bad", 5000),
            ("7000", 7000),
        ] {
            assert_eq!(report_interval(Some(text)), Duration::from_millis(millis));
        }
        assert_eq!(report_interval(None), Duration::from_millis(5000));
        assert_near(latency_millis(9216, 44100).unwrap(), 208.979_591_836_734_7);
        assert_eq!(latency_millis(10, 0), None);
    }

    #[test]
    fn accounting() {
        let d = AudioDiagnostics::new("test".into(), 48000, 480);
        d.stream([0, 2 * MILLI, 10 * MILLI], 480, WriteOutcome::Returned, 1.0);
        d.stream(
            [30 * MILLI, 42 * MILLI, 45 * MILLI],
            480,
            WriteOutcome::Failed,
            0.5,
        );
        d.stream(
            [45 * MILLI, 46 * MILLI, 50 * MILLI],
            480,
            WriteOutcome::Cancelled,
            1.0,
        );
        let before = d.snapshot();
        let outcomes = [
            before.writes,
            before.returned,
            before.failed,
            before.cancelled,
        ];
        assert_eq!(outcomes, [3, 1, 1, 1]);
        assert_eq!(before.returned_frames, 480);
        assert_near(before.submitted_seconds, 0.01);
        assert_near(before.producer_elapsed_seconds, 0.05);
        assert_near(before.submission_ratio, 0.2);
        assert_eq!(
            (before.mix_over_budget, before.producer_gap_over_budget),
            (1, 1)
        );
        assert_near(before.write.mean_us, 5000.0);
        assert_eq!(
            (before.write.max_us, before.write.p95_upper_us),
            (8000, 8192)
        );
        assert_eq!(before.last_pitch, 1.0);

        d.sound::<()>(0, 1900, Ok(true), 1.0);
        d.sound::<()>(0, 1000, Ok(false), 1.0);
        d.sound(0, 1000, Err(()), 1.0);
        let s = d.snapshot();
        assert_eq!(
            (s.play_attempts, s.play_rejected, s.play_exceptions),
            (3, 1, 1)
        );
        assert_eq!(s.play.p95_upper_us, 2);

        d.close();
        d.stream([0, 0, 1], 480, WriteOutcome::Returned, 1.0);
        assert_eq!(d.snapshot().writes, 3);
    }

    #[test]
    fn the_reporter_ends_without_waiting_for_the_interval() {
        let d = AudioDiagnostics::new("test".into(), 48000, 480);
        thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| (0..1000).for_each(|_| d.sound::<()>(0, 1000, Ok(true), 1.0)));
            }
        });
        assert_eq!(d.snapshot().play_attempts, 2000);
        d.start(Duration::from_secs(60));
        d.start(Duration::from_secs(60));
        let state = Arc::downgrade(&d.state);
        drop(d);
        for _ in 0..2000 {
            if state.strong_count() == 0 {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("The reporter is still running");
    }
}

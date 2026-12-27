//! BGレーンの音を、描画とは別のスレッドで鳴らす

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::TimerManager;
use crate::bms::model::{BmsModel, Note};
use crate::skin::skin_property::TIMER_PLAY;

/// 次の音までの待ちの上限(us)。再生速度の変更や停止にこの間隔で追従する /
/// Longest single wait; speed changes and stops are noticed this often
const MAX_WAIT_MICROS: i64 = 10_000;

/// いまの譜面上の時刻(us)
///
/// プレイタイマーは描画のたびにしか進まないので、前の描画からの経過を時計で足す。
/// 再生速度が 100% でないときは、前の描画からの経過にだけ速度を掛ける(それまでの分はプレイタイマーに反映済み)。
///
/// The chart time now: the play timer only moves once per frame, so the time since that frame is
/// added from the clock, scaled by the play speed (earlier frames already carry the speed in the
/// play timer).
///
/// - `clock`: 時計から読んだ今の時刻
/// - `frame`: 前の描画の時刻
/// - `play_start`: プレイタイマーの開始時刻
/// - `speed`: 再生速度(%)
pub fn chart_time(clock: i64, frame: i64, play_start: i64, speed: i32) -> i64 {
    (clock - play_start) + (clock - frame) * i64::from(speed - 100) / 100
}

/// 譜面上の時間を、再生速度での実時間(us)に直す /
/// Converts a chart-time span to real time at the play speed
pub fn real_micros(chart_micros: i64, speed: i32) -> i64 {
    chart_micros * 100 / i64::from(speed.max(1))
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    /// `clock` を読んだとき
    read_at: Instant,
    clock: i64,
    now: i64,
    play_start: Option<i64>,
    speed: i32,
}

/// 描画スレッドのタイマーを、音を鳴らすスレッドへ伝える
#[derive(Debug, Clone, Default)]
pub struct PlayClock(Arc<Mutex<Option<Frame>>>);

impl PlayClock {
    fn frame(&self) -> MutexGuard<'_, Option<Frame>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 描画のたびに、タイマーを更新した後に呼ぶ
    ///
    /// `speed`: 再生速度(%)
    pub fn update(&self, timers: &TimerManager, speed: i32) {
        *self.frame() = Some(Frame {
            read_at: Instant::now(),
            clock: timers.clock_micro_time(),
            now: timers.now_micro_time(),
            play_start: timers.get(TIMER_PLAY),
            speed: speed.max(1),
        });
    }

    /// 譜面上の時刻(us)と再生速度(%)。演奏が始まっていなければ `None`
    fn chart_time(&self) -> Option<(i64, i32)> {
        let frame = (*self.frame())?;
        let clock = frame.clock + frame.read_at.elapsed().as_micros() as i64;
        let time = chart_time(clock, frame.now, frame.play_start?, frame.speed);
        Some((time, frame.speed))
    }
}

/// BGレーン再生用スレッド
#[derive(Debug)]
pub struct BackgroundPlayer {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl BackgroundPlayer {
    /// `start_time`(us) からの BG レーンの音を `play` で鳴らす。最後の音を鳴らしたら終わる
    pub fn start(
        model: &BmsModel,
        start_time: i64,
        clock: PlayClock,
        mut play: impl FnMut(&Note) + Send + 'static,
    ) -> io::Result<Self> {
        let timelines = model.timelines.iter();
        let timelines = timelines.filter(|timeline| timeline.micro_time() >= start_time);
        let sounds = timelines.flat_map(|timeline| {
            let notes = timeline.background_notes().iter();
            notes.map(|&note| (timeline.micro_time(), model.notes[note].clone()))
        });
        let sounds: Vec<_> = sounds.collect();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::Builder::new().name("BG lane".into());
        let thread = thread.spawn(move || {
            let mut sounds = sounds.iter().peekable();
            while !stopped.load(Ordering::Relaxed) && sounds.peek().is_some() {
                let mut wait = MAX_WAIT_MICROS;
                if let Some((now, speed)) = clock.chart_time() {
                    while let Some((_, note)) = sounds.next_if(|(time, _)| *time <= now) {
                        play(note);
                    }
                    if let Some((time, _)) = sounds.peek() {
                        wait = real_micros(time - now, speed).clamp(1, MAX_WAIT_MICROS);
                    }
                }
                thread::park_timeout(Duration::from_micros(wait as u64));
            }
        })?;
        Ok(Self { stop, thread })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.thread().unpark();
    }

    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }
}

impl Drop for BackgroundPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Port of `KeySoundProcessorTest.java`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bms::model::{Mode, TimeLine};

    #[test]
    fn the_time_since_the_last_frame_follows_the_play_speed() {
        for (play_start, speed, expected) in [
            (0, 100, 1_016_000),
            (200_000, 100, 816_000),
            (0, 300, 1_048_000),
            (0, 25, 1_004_000),
        ] {
            assert_eq!(
                chart_time(1_016_000, 1_000_000, play_start, speed),
                expected
            );
        }
        let waits = [100, 300, 25].map(|speed| real_micros(2_000_000, speed));
        assert_eq!(waits, [2_000_000, 666_666, 8_000_000]);
    }

    #[test]
    fn sounds_are_played_on_time() {
        let mut model = BmsModel::new(Mode::Beat7K);
        for (i, time) in [0, 100_000, 250_000, 300_000].into_iter().enumerate() {
            let mut timeline = TimeLine::new(i as f64, time, 8);
            let note = model.notes.add(Note::normal(i as i32));
            timeline.add_background_note(&mut model.notes, note);
            model.timelines.push(timeline);
        }
        for (speed, start_time, expected) in [(100, 0, 0..4), (300, 100_000, 1..4)] {
            let clock = PlayClock::default();
            let played = Arc::new(Mutex::new(Vec::new()));
            let (mut timers, log) = (TimerManager::new(), Arc::clone(&played));
            let start = Instant::now();
            let player = BackgroundPlayer::start(&model, start_time, clock.clone(), move |note| {
                let time = start.elapsed().as_micros() as i64 * i64::from(speed) / 100;
                log.lock().unwrap().push((note.wav, time - note.micro_time));
            });
            let player = player.unwrap();
            timers.start(TIMER_PLAY);
            // The play timer runs at the play speed, as `BMSPlayer` moves its start every frame.
            let mut previous = timers.now_micro_time();
            while !player.is_finished() {
                timers.update();
                let now = timers.now_micro_time();
                let extra = (now - previous) * i64::from(speed - 100) / 100;
                timers.set(
                    TIMER_PLAY,
                    timers.get(TIMER_PLAY).map(|start| start - extra),
                );
                previous = now;
                clock.update(&timers, speed);
                thread::sleep(Duration::from_millis(16));
            }
            let played = played.lock().unwrap();
            assert!(
                played.iter().map(|sound| sound.0).eq(expected),
                "{played:?}"
            );
            let is_on_time = |&(_, late): &(i32, i64)| (-20_000..150_000).contains(&late);
            assert!(played.iter().all(is_on_time), "{played:?}");
        }
    }
}

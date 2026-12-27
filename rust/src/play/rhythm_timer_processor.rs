use crate::TimerManager;
use crate::bms::model::{BmsModel, TimeLine};
use crate::skin::skin_property::{TIMER_PLAY, TIMER_RHYTHM};

/// 小節線と4分のタイミングに合わせるタイマー
#[derive(Debug, Clone)]
pub struct RhythmTimerProcessor {
    section_times: Vec<i64>,
    sections: usize,
    rhythm_timer: i64,
    /// 4分のタイミングの時間。PMSのリズムに合わせたノート拡大用
    quarter_note_times: Vec<i64>,
    quarter_note: usize,
    now_quarter_note_time: i64,
}

/// `i` 番目の小節線から次の小節線までの、4分のタイミング
fn quarter_notes(timelines: &[TimeLine], i: usize, times: &mut Vec<i64>) {
    times.push(timelines[i].micro_time());
    let start = timelines[i].section();
    let rest = &timelines[i + 1..];
    let next = rest.iter().find(|timeline| timeline.section_line);
    let Some(end) = next.or(rest.last()) else {
        return;
    };
    let length = end.section() - start;
    let mut current = i;
    for quarter in 1.. {
        let position = f64::from(quarter) * 0.25;
        if position > length || (next.is_some() && position == length) {
            break;
        }
        while timelines[current + 1].section() - start < position {
            current += 1;
        }
        let timeline = &timelines[current];
        let since = position + start - timeline.section();
        let time = (timeline.micro_time() + timeline.micro_stop) as f64;
        times.push((time + since * 240_000_000.0 / timeline.bpm) as i64);
    }
}

impl RhythmTimerProcessor {
    pub fn new(model: &BmsModel, use_quarter_note_time: bool) -> Self {
        let (mut section_times, mut quarter_note_times) = (Vec::new(), Vec::new());
        for (i, timeline) in model.timelines.iter().enumerate() {
            if timeline.section_line {
                section_times.push(timeline.micro_time());
                if use_quarter_note_time {
                    quarter_notes(&model.timelines, i, &mut quarter_note_times);
                }
            }
        }
        Self {
            section_times,
            sections: 0,
            rhythm_timer: 0,
            quarter_note_times,
            quarter_note: 0,
            now_quarter_note_time: 0,
        }
    }

    /// 最後の4分のタイミング(ms)
    pub fn now_quarter_note_time(&self) -> i64 {
        self.now_quarter_note_time
    }

    pub fn quarter_note_times(&self) -> &[i64] {
        &self.quarter_note_times
    }

    /// - `delta_time`: 前回からの時間(us)
    /// - `play_speed`: 再生速度(%)
    /// - `freq`: プラクティスの再生速度(%)
    pub fn update(
        &mut self,
        timers: &mut TimerManager,
        delta_time: i64,
        now_bpm: f64,
        play_speed: i32,
        freq: i32,
    ) {
        let now = timers.now_time();
        let slowdown = 100.0 - now_bpm * f64::from(play_speed) / 60.0;
        let advanced = self.rhythm_timer as f64 + delta_time as f64 * slowdown / 100.0;
        self.rhythm_timer = advanced as i64;
        timers.set(TIMER_RHYTHM, Some(self.rhythm_timer));

        let play_time = timers.elapsed_micros(TIMER_PLAY).unwrap_or(0);
        let has_passed = |times: &[i64], index: usize| {
            let time = times.get(index);
            time.is_some_and(|time| time * 100 / i64::from(freq) <= play_time)
        };
        if has_passed(&self.section_times, self.sections) {
            self.sections += 1;
            timers.start(TIMER_RHYTHM);
            self.rhythm_timer = timers.now_micro_time();
        }
        if has_passed(&self.quarter_note_times, self.quarter_note) {
            self.quarter_note += 1;
            self.now_quarter_note_time = now;
        } else if !self.quarter_note_times.is_empty()
            && self.quarter_note == self.quarter_note_times.len()
            && self.now_quarter_note_time as f64 + 60000.0 / now_bpm <= now as f64
        {
            self.now_quarter_note_time = now;
        }
    }
}

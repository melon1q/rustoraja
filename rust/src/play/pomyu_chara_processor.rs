use crate::TimerManager;
use crate::skin::skin_property::{
    TIMER_PM_CHARA_1P_BAD, TIMER_PM_CHARA_1P_FEVER, TIMER_PM_CHARA_1P_GOOD,
    TIMER_PM_CHARA_1P_GREAT, TIMER_PM_CHARA_1P_NEUTRAL, TIMER_PM_CHARA_2P_BAD,
    TIMER_PM_CHARA_2P_GREAT, TIMER_PM_CHARA_2P_NEUTRAL, TIMER_PM_CHARA_DANCE,
};

/// ぽみゅキャラのモーションの切り替え
#[derive(Debug, Clone)]
pub struct PomyuCharaProcessor {
    /// 各モーションの1周期の時間(ms)
    ///
    /// 0:1P_NEUTRAL 1:1P_FEVER 2:1P_GREAT 3:1P_GOOD 4:1P_BAD 5:2P_NEUTRAL 6:2P_GREAT 7:2P_BAD
    times: [i64; 8],
    /// ニュートラルモーション開始時の処理済ノート数{1P,2P}
    /// (ニュートラルモーション一周時に変化がなければニュートラルモーションを継続するため)
    last_notes: [i32; 2],
    /// 最後の判定。まだなければ0、PGREATが1
    pub judge: i32,
}

impl Default for PomyuCharaProcessor {
    fn default() -> Self {
        Self {
            times: [1; 8],
            last_notes: [0; 2],
            judge: 0,
        }
    }
}

impl PomyuCharaProcessor {
    pub fn init(&mut self) {
        self.last_notes = [0; 2];
        self.judge = 0;
    }

    /// `index` 番目のモーションの1周期の時間を設定する。不正な値は無視する
    pub fn set_time(&mut self, index: usize, time: i32) {
        if let Some(current) = self.times.get_mut(index).filter(|_| time >= 1) {
            *current = time.into();
        }
    }

    pub fn time(&self, index: usize) -> i64 {
        self.times.get(index).copied().unwrap_or(1)
    }

    fn timer_time(&self, timer: i32) -> i64 {
        self.times[(timer - TIMER_PM_CHARA_1P_NEUTRAL) as usize]
    }

    /// `gauge_max`: ゲージが最大か
    pub fn update_timers(&mut self, timers: &mut TimerManager, past_notes: i32, gauge_max: bool) {
        let first = match self.judge {
            1 | 2 if gauge_max => TIMER_PM_CHARA_1P_FEVER,
            1 | 2 => TIMER_PM_CHARA_1P_GREAT,
            3 => TIMER_PM_CHARA_1P_GOOD,
            _ => TIMER_PM_CHARA_1P_BAD,
        };
        let second = match self.judge {
            1..=3 => TIMER_PM_CHARA_2P_BAD,
            _ => TIMER_PM_CHARA_2P_GREAT,
        };
        let neutral = [
            (TIMER_PM_CHARA_1P_NEUTRAL, first),
            (TIMER_PM_CHARA_2P_NEUTRAL, second),
        ];
        for (side, (timer, reaction)) in neutral.into_iter().enumerate() {
            let cycle = self.timer_time(timer);
            let elapsed = timers.elapsed(timer);
            let is_at_end = elapsed.is_some_and(|time| time >= cycle && time % cycle < 17);
            if is_at_end && self.last_notes[side] != past_notes && self.judge > 0 {
                timers.start(reaction);
                timers.stop(timer);
            }
        }
        for timer in TIMER_PM_CHARA_1P_FEVER..=TIMER_PM_CHARA_2P_BAD {
            let elapsed = timers.elapsed(timer);
            let is_over = elapsed.is_some_and(|time| time >= self.timer_time(timer));
            if timer != TIMER_PM_CHARA_2P_NEUTRAL && is_over {
                let side = usize::from(timer > TIMER_PM_CHARA_1P_BAD);
                timers.start(neutral[side].0);
                self.last_notes[side] = past_notes;
                timers.stop(timer);
            }
        }
        timers.switch(TIMER_PM_CHARA_DANCE, true);
    }
}

#[test]
fn motions_follow_the_judgements() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};
    let clock = Arc::new(AtomicI64::new(0));
    let nanos = Arc::clone(&clock);
    let mut timers = TimerManager::with_clock(move || nanos.load(Ordering::Relaxed));
    let mut chara = PomyuCharaProcessor::default();
    for motion in 0..8 {
        chara.set_time(motion, 100);
        chara.set_time(motion, 0);
    }
    timers.start(TIMER_PM_CHARA_1P_NEUTRAL);
    timers.start(TIMER_PM_CHARA_2P_NEUTRAL);
    let mut at = |time: i64, judge: i32, notes: i32, gauge_max: bool| -> Vec<i32> {
        clock.store(time * 1_000_000, Ordering::Relaxed);
        timers.update();
        chara.judge = judge;
        chara.update_timers(&mut timers, notes, gauge_max);
        let motions = TIMER_PM_CHARA_1P_NEUTRAL..=TIMER_PM_CHARA_2P_BAD;
        motions.filter(|&timer| timers.is_on(timer)).collect()
    };
    let neutral = [TIMER_PM_CHARA_1P_NEUTRAL, TIMER_PM_CHARA_2P_NEUTRAL];
    assert_eq!(at(50, 1, 1, false), neutral);
    assert_eq!(at(100, 0, 1, false), neutral);
    let great = [TIMER_PM_CHARA_1P_GREAT, TIMER_PM_CHARA_2P_BAD];
    assert_eq!(at(210, 2, 1, false), great);
    assert_eq!(at(310, 2, 1, false), neutral);
    assert_eq!(at(410, 2, 1, true), neutral, "no new notes");
    let fever = [TIMER_PM_CHARA_1P_FEVER, TIMER_PM_CHARA_2P_BAD];
    assert_eq!(at(510, 1, 2, true), fever);
    at(610, 1, 2, true);
    let bad = [TIMER_PM_CHARA_1P_BAD, TIMER_PM_CHARA_2P_GREAT];
    assert_eq!(at(710, 4, 3, true), bad);
}

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use crate::skin::skin_property::TIMER_MAX;
use crate::skin::skin_property_mapper::is_custom_timer_id;

/// ナノ秒の時計
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// 組み込みタイマーの管理。時間は状態の開始からの μs で、止まっているタイマーは `None`
///
/// スキンが定義したタイマーの値も持つ。知らない番号は無視する。
pub struct TimerManager {
    /// 状態の開始時間(ns)
    start_time: i64,
    now_micros: i64,
    timers: Box<[Option<i64>; Self::COUNT]>,
    /// スキンの値を読む関数からも変えられる
    custom_timers: RefCell<HashMap<i32, CustomTimer>>,
    /// ナノ秒の時計。スキンプレビューでは専用の時計を使う
    clock: Clock,
}

/// スキンが定義したタイマー
#[derive(Debug, Clone, Copy, Default)]
struct CustomTimer {
    time: Option<i64>,
    /// スキンの関数が値を決める。他からは変えられない
    is_active: bool,
}

impl fmt::Debug for TimerManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TimerManager")
            .field("start_time", &self.start_time)
            .field("now_micros", &self.now_micros)
            .finish_non_exhaustive()
    }
}

impl Default for TimerManager {
    fn default() -> Self {
        let origin = Instant::now();
        Self::with_clock(move || origin.elapsed().as_nanos() as i64)
    }
}

impl TimerManager {
    pub const COUNT: usize = TIMER_MAX as usize + 1;

    pub fn new() -> Self {
        Self::default()
    }

    /// `clock`: ナノ秒の時計
    pub fn with_clock(clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        let mut timers = Self {
            start_time: 0,
            now_micros: 0,
            timers: Box::new([None; Self::COUNT]),
            custom_timers: RefCell::default(),
            clock: Arc::new(clock),
        };
        timers.restart();
        timers
    }

    /// 元の時計。スキンプレビューの時計はこれを基に動く
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// 新しい状態に移る。全てのタイマーを止める
    pub fn restart(&mut self) {
        self.timers.fill(None);
        self.start_time = (self.clock)();
        self.update();
    }

    /// 現在の時刻を時計に合わせる
    pub fn update(&mut self) {
        self.now_micros = self.clock_micro_time();
    }

    /// 状態の開始からの時刻(μs)を、画面の更新を待たずに時計から直接読む。描画スレッド以外で正確な時刻が要るときに使う。
    /// The time since the state started, read from the clock now rather than at the last frame; for other threads.
    pub fn clock_micro_time(&self) -> i64 {
        ((self.clock)() - self.start_time) / 1000
    }

    /// 状態の開始時間(ms)
    pub fn start_time(&self) -> i64 {
        self.start_time / 1_000_000
    }

    /// 状態の開始時間(μs)
    pub fn start_micro_time(&self) -> i64 {
        self.start_time / 1000
    }

    /// 現在の時刻(ms)
    pub fn now_time(&self) -> i64 {
        self.now_micros / 1000
    }

    /// 現在の時刻(μs)
    pub fn now_micro_time(&self) -> i64 {
        self.now_micros
    }

    /// タイマーを開始してからの時間(ms)
    pub fn elapsed(&self, id: i32) -> Option<i64> {
        Some(self.elapsed_micros(id)? / 1000)
    }

    /// タイマーを開始してからの時間(μs)
    pub fn elapsed_micros(&self, id: i32) -> Option<i64> {
        Some(self.now_micros - self.get(id)?)
    }

    /// タイマーを開始した時刻(μs)
    pub fn get(&self, id: i32) -> Option<i64> {
        if is_custom_timer_id(id) {
            return self.custom_timers.borrow().get(&id)?.time;
        }
        *self.timers.get(usize::try_from(id).ok()?)?
    }

    pub fn is_on(&self, id: i32) -> bool {
        self.get(id).is_some()
    }

    /// スキンが定義したタイマーに入れ替える。番号と、関数が値を決めるか
    pub fn set_custom_timers(&mut self, timers: impl Iterator<Item = (i32, bool)>) {
        let time = None;
        let timers = timers.map(|(id, is_active)| (id, CustomTimer { time, is_active }));
        self.custom_timers = RefCell::new(timers.collect());
    }

    /// スキンの関数が決めた値にする
    pub fn update_custom_timer(&self, id: i32, micros: Option<i64>) {
        if let Some(timer) = self.custom_timers.borrow_mut().get_mut(&id) {
            timer.time = micros;
        }
    }

    /// スキンが値を決めるもの以外のタイマーを変える。無ければ加える
    pub fn set_custom_timer(&self, id: i32, micros: Option<i64>) {
        let mut timers = self.custom_timers.borrow_mut();
        let timer = timers.entry(id).or_default();
        if !timer.is_active {
            timer.time = micros;
        }
    }

    pub fn stop_custom_timers(&mut self) {
        let timers = self.custom_timers.get_mut().values_mut();
        for timer in timers.filter(|timer| !timer.is_active) {
            timer.time = None;
        }
    }

    pub fn set(&mut self, id: i32, micros: Option<i64>) {
        if is_custom_timer_id(id) {
            self.set_custom_timer(id, micros);
            return;
        }
        let index = usize::try_from(id).ok();
        if let Some(timer) = index.and_then(|index| self.timers.get_mut(index)) {
            *timer = micros;
        }
    }

    /// タイマーを現在の時刻から始める。動いていれば始め直す
    pub fn start(&mut self, id: i32) {
        self.set(id, Some(self.now_micros));
    }

    pub fn stop(&mut self, id: i32) {
        self.set(id, None);
    }

    /// 止まっているときだけ始める。または止める
    pub fn switch(&mut self, id: i32, on: bool) {
        if !on {
            self.stop(id);
        } else if !self.is_on(id) {
            self.start(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;

    #[test]
    fn timers_follow_the_clock() {
        let nanos = Arc::new(AtomicI64::new(5_000_000));
        let clock = Arc::clone(&nanos);
        let mut timers = TimerManager::with_clock(move || clock.load(Ordering::Relaxed));
        assert_eq!((timers.start_time(), timers.now_time()), (5, 0));

        nanos.store(7_500_999, Ordering::Relaxed);
        assert_eq!(timers.now_micro_time(), 0);
        assert_eq!(timers.clock_micro_time(), 2500);
        timers.update();
        timers.switch(40, true);
        assert_eq!(timers.get(40), Some(2500));

        nanos.store(9_000_000, Ordering::Relaxed);
        timers.update();
        timers.switch(40, true);
        timers.start(41);
        assert_eq!(timers.elapsed_micros(40), Some(1500));
        assert_eq!(timers.elapsed(40), Some(1));
        assert_eq!(timers.elapsed(41), Some(0));
        timers.switch(40, false);
        assert!(!timers.is_on(40));

        timers.start(-1);
        timers.start(i32::MAX);
        assert_eq!(timers.get(-1), None);
        timers.restart();
        assert!(!timers.is_on(41));
        assert_eq!(timers.now_time(), 0);
    }
}

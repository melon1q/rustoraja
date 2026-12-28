use super::property::{BooleanProperty, Event, TimerProperty};
use crate::main_state::StateMut;

/// スキンが定義したイベント
pub struct CustomEvent {
    pub id: i32,
    action: Event,
    /// 自動で実行する条件。無ければ、番号で呼ばれたときだけ実行する
    condition: Option<BooleanProperty>,
    /// 自動で実行する間隔の下限(ミリ秒)
    min_interval: i32,
    /// 最後に実行した時刻(マイクロ秒)
    last_time: Option<i64>,
}

impl CustomEvent {
    pub fn new(
        id: i32,
        action: Event,
        condition: Option<BooleanProperty>,
        min_interval: i32,
    ) -> Self {
        Self {
            id,
            action,
            condition,
            min_interval,
            last_time: None,
        }
    }

    pub fn execute(&mut self, state: &mut StateMut, arg1: i32, arg2: i32) {
        self.action.exec(state, arg1, arg2);
        self.last_time = Some(state.main.timer.now_micro_time());
    }

    /// 時刻が 0 に戻るとき、最後に実行した時刻を忘れる
    pub fn reset(&mut self) {
        self.last_time = None;
    }

    pub fn update(&mut self, state: &mut StateMut) {
        let Some(condition) = &self.condition else {
            return;
        };
        let is_on = condition.get(state.as_ref());
        let now = state.main.timer.now_micro_time();
        let interval = i64::from(self.min_interval);
        if is_on
            && self
                .last_time
                .is_none_or(|last| (now - last) / 1000 >= interval)
        {
            self.execute(state, 0, 0);
        }
    }
}

/// IDで参照可能なユーザー定義タイマー。値は [`TimerManager`](crate::TimerManager) が持つ
///
/// 挙動をスクリプトで記述した能動的なものと、外部からON/OFFを切り替える想定の受動的なものが存在する
pub struct CustomTimer {
    pub id: i32,
    /// 受動的なタイマーなら `None`
    pub function: Option<TimerProperty>,
}

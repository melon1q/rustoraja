use std::rc::Rc;

use crate::main_state::StateRef;

/// スキンが参照するタイマー
#[derive(Clone)]
pub enum TimerProperty {
    Id(i32),
    /// タイマーを開始した時刻(マイクロ秒)を計算する。動いていなければ `None`
    Function(Rc<dyn Fn(StateRef) -> Option<i64>>),
}

impl TimerProperty {
    pub fn from_id(id: i32) -> Option<Self> {
        (id >= 0).then_some(Self::Id(id))
    }

    /// 開始した時刻(マイクロ秒)
    pub fn micros(&self, state: StateRef) -> Option<i64> {
        match self {
            Self::Id(id) => state.main.timer.get(*id),
            Self::Function(get) => get(state),
        }
    }

    /// 開始した時刻(ミリ秒)
    pub fn millis(&self, state: StateRef) -> Option<i64> {
        self.micros(state).map(|time| time / 1000)
    }

    /// 開始してからの時間(ミリ秒)
    pub fn elapsed(&self, state: StateRef) -> Option<i64> {
        match self {
            Self::Id(id) => state.main.timer.elapsed(*id),
            Self::Function(_) => {
                let time = self.millis(state)?;
                Some(state.main.timer.now_time() - time)
            }
        }
    }

    pub fn is_on(&self, state: StateRef) -> bool {
        self.micros(state).is_some()
    }

    /// 関数を呼ばずに、止まっていると分かるか
    pub fn is_definitely_off(&self, state: StateRef) -> bool {
        matches!(self, Self::Id(_)) && !self.is_on(state)
    }
}

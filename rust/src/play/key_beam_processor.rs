use super::LaneProperty;
use crate::TimerManager;
use crate::input::KeyStates;
use crate::skin::skin_property_mapper::{key_off_timer_id, key_on_timer_id};

/// 1回転の時間(ms)
const ROTATION: i64 = 2160;

/// キービームのタイマーと、スクラッチの角度
///
/// `KeyInputProccessor` のうち、描画スレッドで動く部分
#[derive(Debug, Clone)]
pub struct KeyBeamProcessor {
    previous_time: Option<i64>,
    scratch: Vec<i64>,
    /// 各スクラッチの、最後に押したキー
    scratch_keys: Vec<usize>,
    /// 判定を始めたか。その後のキービームは判定に合わせて [`Self::key_on`] で付ける
    pub judge_started: bool,
    /// キービームを消す
    pub stopped: bool,
}

struct LaneTimers {
    on: i32,
    off: i32,
}

fn lane_timers(lanes: &LaneProperty, lane: usize) -> Option<LaneTimers> {
    let (player, offset) = (
        lanes.lane_to_player()[lane],
        lanes.lane_to_skin_offset()[lane],
    );
    Some(LaneTimers {
        on: key_on_timer_id(player, offset)?,
        off: key_off_timer_id(player, offset)?,
    })
}

impl KeyBeamProcessor {
    pub fn new(lanes: &LaneProperty) -> Self {
        let scratches = lanes.scratch_to_key().len();
        Self {
            previous_time: None,
            scratch: vec![0; scratches],
            scratch_keys: vec![0; scratches],
            judge_started: false,
            stopped: false,
        }
    }

    /// 各フレームで呼ぶ。スクラッチの角度(度)が変わったら返す
    ///
    /// - `keys`: オートプレイなら `None`。自動で押したキーだけを見る
    /// - `auto_press_times`: 自動で押しているキーの時刻
    pub fn update(
        &mut self,
        timers: &mut TimerManager,
        lanes: &LaneProperty,
        keys: Option<&KeyStates>,
        auto_press_times: &[Option<i64>],
    ) -> Vec<i64> {
        let is_pressed = |key: usize| {
            keys.is_some_and(|keys| keys.is_pressed(key))
                || auto_press_times.get(key).is_some_and(Option::is_some)
        };
        for (lane, lane_keys) in lanes.lane_to_key().iter().enumerate() {
            let (mut pressed, mut turned) = (false, false);
            let mut lane_keys = lane_keys.iter().filter(|_| !self.stopped);
            while let Some(&key) = lane_keys.by_ref().find(|&&key| is_pressed(key)) {
                pressed = true;
                if let Some(scratch) = lanes.lane_to_scratch()[lane]
                    && self.scratch_keys[scratch] != key
                {
                    turned = true;
                    self.scratch_keys[scratch] = key;
                }
            }
            let Some(LaneTimers { on, off }) = lane_timers(lanes, lane) else {
                continue;
            };
            if pressed {
                let is_shown_here = !self.judge_started || keys.is_none();
                if is_shown_here && (!timers.is_on(on) || turned) {
                    timers.start(on);
                    timers.stop(off);
                }
            } else if timers.is_on(on) {
                timers.start(off);
                timers.stop(on);
            }
        }
        let now = timers.now_time();
        let previous = self.previous_time.replace(now);
        let Some(delta) = previous.map(|previous| now - previous) else {
            return Vec::new();
        };
        for (i, angle) in self.scratch.iter_mut().enumerate() {
            *angle += if i % 2 == 0 { ROTATION - delta } else { delta };
            let [down, up] = lanes.scratch_to_key()[i];
            if is_pressed(up) {
                *angle += delta * 2;
            } else if is_pressed(down) {
                *angle += ROTATION - delta * 2;
            }
            *angle %= ROTATION;
        }
        self.scratch.iter().map(|angle| angle / 6).collect()
    }

    /// キービームを判定と同時に付ける
    pub fn key_on(&self, timers: &mut TimerManager, lanes: &LaneProperty, lane: usize) {
        let timer_ids = lane_timers(lanes, lane).filter(|_| !self.stopped);
        if let Some(LaneTimers { on, off }) = timer_ids
            && (!timers.is_on(on) || lanes.lane_to_scratch()[lane].is_some())
        {
            timers.start(on);
            timers.stop(off);
        }
    }
}

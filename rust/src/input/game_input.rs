use std::collections::BTreeSet;
use std::sync::Arc;

use super::KeyStates;
use super::controller::{bm_keys, compute_analog_diff};
use super::keyboard::{ControlKey, ShortcutInput};
use crate::input::{InputDeviceType, KeyInputLog};
use crate::{PlayModeConfig, ReplayData};

#[derive(Debug, Clone, Copy, Default)]
struct AnalogKey {
    is_analog: bool,
    value: f32,
    last_value: f32,
    /// 最後にリセットした時刻(ms)
    reset_time: i64,
}

#[derive(Debug, Clone, Copy, Default)]
struct ControlState {
    pressed: bool,
    /// 押したことをまだ処理していない
    is_new: bool,
    /// 押したときの修飾キー
    modifiers: i32,
}

/// START または SELECT の状態
#[derive(Debug, Clone, Copy, Default)]
struct SharedButton {
    /// キーボードなど、1P/2P を区別しない機器
    shared: bool,
    /// 1P側/2P側のコントローラー
    sides: [bool; 2],
}

impl SharedButton {
    fn is_pressed(&self, side: Option<usize>) -> bool {
        self.shared
            || match side {
                Some(side) => self.sides[side],
                None => self.sides != [false; 2],
            }
    }
}

/// 判定のキューを通した、機器ごとのキー。リプレイに記録する
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueuedKeys {
    pub keyboard: Vec<i32>,
    pub controller: Vec<i32>,
    pub mouse_scratch: Vec<i32>,
}

/// 画面が使う入力の状態。鍵盤、アナログ入力、START/SELECT と操作用のキー
///
/// `BMSPlayerInputProcessor` のうち、機器やウィンドウに依存しない部分。時刻は `now_ms` で渡す
#[derive(Debug, Clone)]
pub struct GameInput {
    pub keys: KeyStates,
    pub shortcuts: ShortcutInput,
    /// 機器のキーと鍵盤の対応。機器はこれが置き換わったら設定し直す
    pub bindings: Option<Arc<PlayModeConfig>>,
    /// 一番多くのキーを割り当てた機器
    pub device_type: InputDeviceType,
    /// 入力の時刻の始点(us)。機器はここからの時間を渡す
    pub start_time: i64,
    /// 判定中のプレイのキー
    pub queued_keys: QueuedKeys,
    /// 押されている修飾キー
    pub modifiers: i32,
    /// アナログ入力のままスクロールに使うか
    pub analog_scroll: bool,
    analog: [AnalogKey; KeyStates::KEYS],
    controls: [ControlState; ControlKey::COUNT],
    start: SharedButton,
    select: SharedButton,
    scroll: (f32, f32),
}

impl Default for GameInput {
    fn default() -> Self {
        Self {
            keys: KeyStates::new(),
            shortcuts: ShortcutInput::default(),
            bindings: None,
            device_type: InputDeviceType::Keyboard,
            start_time: 0,
            queued_keys: QueuedKeys::default(),
            modifiers: 0,
            analog_scroll: true,
            analog: [AnalogKey::default(); KeyStates::KEYS],
            controls: [ControlState::default(); ControlKey::COUNT],
            start: SharedButton::default(),
            select: SharedButton::default(),
            scroll: (0.0, 0.0),
        }
    }
}

/// 使えるキーだけを、重複なく番号の順に並べる
fn event_keys<'a>(keys: impl IntoIterator<Item = &'a i32>) -> Vec<i32> {
    let keys = keys.into_iter().copied();
    let keys: BTreeSet<_> = keys
        .filter(|&key| (0..KeyStates::KEYS as i32).contains(&key))
        .collect();
    keys.into_iter().collect()
}

/// 機器が押した順にキューへ入れるキー
fn queued_keys(bindings: &PlayModeConfig) -> QueuedKeys {
    let assigned = |keys: &[i32], end: i32| {
        let keys = (0..).zip(keys);
        let keys = keys.filter(move |(_, key)| (0..end).contains(*key));
        keys.map(|(i, _)| i).collect::<Vec<i32>>()
    };
    let controllers = bindings.controller().iter();
    let controllers =
        controllers.flat_map(|controller| assigned(&controller.keys, bm_keys::MAX_ID));
    let mouse = &bindings.keyboard.mouse_scratch_config;
    let mouse_scratch = if mouse.mouse_scratch_enabled {
        assigned(&mouse.keys, 4)
    } else {
        Vec::new()
    };
    // マウス皿に割り当てた鍵盤は、キーボードのキューに入れない
    let mut keyboard = assigned(&bindings.keyboard.keys, i32::MAX);
    if mouse.mouse_scratch_enabled {
        keyboard.retain(|&i| mouse.keys.get(i as usize).is_none_or(|&key| key < 0));
    }
    QueuedKeys {
        keyboard,
        controller: event_keys(&controllers.collect::<Vec<_>>()),
        mouse_scratch,
    }
}

impl GameInput {
    /// プレイするモードの設定にする。複数の機器に割り当てたキーは、キーボード、コントローラー、MIDI の順に
    /// 最初のものだけを使う。設定からも、残りの割り当てを消す
    pub fn set_play_config(&mut self, config: &mut PlayModeConfig) {
        let mut used = vec![false; config.keyboard.keys.len()];
        self.keys.release_from(used.len());
        let mut count = |keys: &mut [i32]| {
            let mut count = 0;
            for (key, used) in keys.iter_mut().zip(&mut used) {
                if *used {
                    *key = -1;
                } else if *key != -1 {
                    *used = true;
                    count += 1;
                }
            }
            count
        };
        let keyboard = count(&mut config.keyboard.keys);
        let controllers = config.controller_mut().iter_mut();
        let controller: i32 = controllers
            .map(|controller| count(&mut controller.keys))
            .sum();
        let mut midi = 0;
        for (key, used) in config.midi.keys.iter_mut().zip(used) {
            if used {
                *key = None;
            } else {
                midi += 1;
            }
        }
        self.device_type = if keyboard >= controller && keyboard >= midi {
            InputDeviceType::Keyboard
        } else if controller >= midi {
            InputDeviceType::BmController
        } else {
            InputDeviceType::Midi
        };
        self.bindings = Some(Arc::new(config.clone()));
    }

    /// 判定を始める。リプレイなら、記録したキーをキューに通す
    pub fn begin_judge(&mut self, replay: Option<&ReplayData>) {
        self.queued_keys = match (replay, &self.bindings) {
            (Some(replay), _) => QueuedKeys {
                keyboard: event_keys(replay.keyboard_event_keys.iter().flatten()),
                controller: event_keys(replay.controller_event_keys.iter().flatten()),
                mouse_scratch: event_keys(replay.mouse_scratch_event_keys.iter().flatten()),
            },
            (None, Some(bindings)) if self.keys.is_enabled() => queued_keys(bindings),
            _ => QueuedKeys::default(),
        };
        let keys = &self.queued_keys;
        let keys = [&keys.keyboard, &keys.controller, &keys.mouse_scratch];
        let keys = keys.into_iter().flatten().map(|&key| key as usize);
        self.keys.begin_judge(keys, replay.is_some());
    }

    /// 記録したキー入力
    pub fn key_log(&self) -> Vec<Option<KeyInputLog>> {
        self.keys.log().iter().cloned().map(Some).collect()
    }

    pub fn is_pressed(&self, key: usize) -> bool {
        self.keys.is_pressed(key)
    }

    /// コントローラーのアナログ入力の値を設定する
    pub fn set_analog(&mut self, key: usize, is_analog: bool, value: f32) {
        let enabled = self.analog_scroll;
        let analog = &mut self.analog[key];
        analog.is_analog = enabled && is_analog;
        analog.value = if enabled { value } else { 0.0 };
    }

    pub fn is_analog(&self, key: usize) -> bool {
        self.analog[key].is_analog
    }

    pub fn reset_analog(&mut self, key: usize, now_ms: i64) {
        let analog = &mut self.analog[key];
        analog.last_value = analog.value;
        analog.reset_time = now_ms;
    }

    /// 前回からアナログ入力がこのキーの向きに動いた量。`tolerance_ms` より前からの動きは無視する
    pub fn take_analog_diff(&mut self, key: usize, tolerance_ms: i64, now_ms: i64) -> i32 {
        let analog = self.analog[key];
        self.reset_analog(key, now_ms);
        if now_ms - analog.reset_time <= tolerance_ms {
            compute_analog_diff(analog.last_value, analog.value).max(0)
        } else {
            0
        }
    }

    pub fn set_control(&mut self, key: ControlKey, pressed: bool) {
        let state = &mut self.controls[key.id()];
        if state.pressed != pressed {
            *state = ControlState {
                pressed,
                is_new: true,
                modifiers: self.modifiers,
            };
        }
    }

    pub fn is_control_pressed(&self, key: ControlKey) -> bool {
        self.controls[key.id()].pressed
    }

    /// 前に呼んだときより後に押されたか
    pub fn take_control_press(&mut self, key: ControlKey) -> bool {
        let state = &mut self.controls[key.id()];
        state.pressed && std::mem::take(&mut state.is_new)
    }

    /// 修飾キーを押しながらの操作
    pub fn take_control_press_with(&mut self, key: ControlKey, modifiers: i32) -> bool {
        self.controls[key.id()].modifiers & modifiers == modifiers && self.take_control_press(key)
    }

    /// 押したままの操作用のキーを、押し直すまで操作とみなさない
    pub fn suppress_held_controls(&mut self, is_down: impl Fn(i32) -> bool) {
        for state in &mut self.controls {
            state.is_new = false;
        }
        self.shortcuts.reset(is_down);
    }

    /// `side`: コントローラーなら、1P側(0)か2P側(1)
    pub fn set_start(&mut self, side: Option<usize>, pressed: bool) {
        match side {
            Some(side) => self.start.sides[side] = pressed,
            None => self.start.shared = pressed,
        }
    }

    pub fn set_select(&mut self, side: Option<usize>, pressed: bool) {
        match side {
            Some(side) => self.select.sides[side] = pressed,
            None => self.select.shared = pressed,
        }
    }

    /// `side` を指定しなければ、どちら側でもよい
    pub fn is_start_pressed(&self, side: Option<usize>) -> bool {
        self.start.is_pressed(side)
    }

    pub fn is_select_pressed(&self, side: Option<usize>) -> bool {
        self.select.is_pressed(side)
    }

    /// Consume both controls when leaving play, including controller sources.
    pub fn reset_start_select(&mut self) {
        self.start = SharedButton::default();
        self.select = SharedButton::default();
    }

    pub fn add_scroll(&mut self, x: f32, y: f32) {
        self.scroll.0 += x;
        self.scroll.1 += y;
    }

    pub fn scroll(&self) -> (f32, f32) {
        self.scroll
    }

    /// 縦のスクロール量。上が正
    pub fn vertical_scroll(&self) -> i32 {
        -self.scroll.1 as i32
    }

    pub fn reset_scroll(&mut self) {
        self.scroll = (0.0, 0.0);
    }

    /// Change menu bindings at a polling boundary; a held button is not a new menu press.
    pub fn reset(&mut self) {
        self.keys.reset();
        self.reset_start_select();
        self.release_analog();
    }

    fn release_analog(&mut self) {
        for analog in &mut self.analog {
            analog.is_analog = false;
            analog.value = 0.0;
            analog.last_value = 0.0;
        }
    }

    /// ウィンドウが入力を受け取らなくなったとき、全てを離した状態にする
    pub fn release_all(&mut self, time: i64) {
        self.keys.release_all(time);
        self.reset_start_select();
        self.reset_scroll();
        self.controls = [ControlState::default(); ControlKey::COUNT];
        self.release_analog();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_of_the_mouse_scratch_is_not_recorded_as_a_keyboard_lane() {
        let mut bindings = PlayModeConfig::default();
        bindings.keyboard.keys = vec![10, 11, 12];
        let mouse = &mut bindings.keyboard.mouse_scratch_config;
        mouse.keys = vec![-1, 0];
        let keys = queued_keys(&bindings);
        assert_eq!(keys.keyboard, [0, 1, 2]);
        assert!(keys.mouse_scratch.is_empty());

        bindings.keyboard.mouse_scratch_config.mouse_scratch_enabled = true;
        let keys = queued_keys(&bindings);
        assert_eq!((keys.keyboard, keys.mouse_scratch), (vec![0, 2], vec![1]));
    }
}

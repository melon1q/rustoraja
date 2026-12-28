use std::sync::Arc;

use super::KeyStates;
use super::controller::compute_analog_diff;
use super::keyboard::{ControlKey, ShortcutInput};
use crate::PlayModeConfig;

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

/// 画面が使う入力の状態。鍵盤、アナログ入力、START/SELECT と操作用のキー
///
/// `BMSPlayerInputProcessor` のうち、機器やウィンドウに依存しない部分。時刻は `now_ms` で渡す
#[derive(Debug, Clone)]
pub struct GameInput {
    pub keys: KeyStates,
    pub shortcuts: ShortcutInput,
    /// 機器のキーと鍵盤の対応。機器はこれが置き換わったら設定し直す
    pub bindings: Option<Arc<PlayModeConfig>>,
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

impl GameInput {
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

use std::collections::BTreeSet;

use crate::play_mode_config::MidiInput;

/// 毎フレーム、入力機器から読んだままの状態。スキンのスクリプトが直接見る
#[derive(Debug, Clone, Default)]
pub struct DeviceState {
    /// 押されているキー(`keys` のコード)
    pub keys: BTreeSet<i32>,
    /// このフレームで押されたキー
    pub just_pressed_keys: BTreeSet<i32>,
    /// 押されているマウスのボタン。左、右、中、戻る、進むの順
    pub buttons: [bool; 5],
    /// このフレームで押されたマウスのボタン
    pub just_pressed_buttons: [bool; 5],
    /// 画面の左上からのマウスの位置
    pub cursor: (i32, i32),
    /// 前のフレームからのマウスの動き
    pub cursor_delta: (i32, i32),
    pub controllers: Vec<ControllerState>,
    /// このフレームで押された MIDI の入力
    pub just_pressed_midi: Vec<MidiInput>,
    /// このフレームでマウス皿として動いた向き
    pub just_moved_mouse_scratch: Vec<i32>,
    /// 画面の大きさ
    pub screen: (i32, i32),
    /// スキンの上に出した設定画面などが入力を使っている
    pub is_overlay: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ControllerState {
    pub name: String,
    /// 押されているボタン
    pub buttons: BTreeSet<i32>,
    /// このフレームで、機器の設定に従って押されたとみなしたボタン。押した順
    pub just_pressed_buttons: Vec<i32>,
}

impl DeviceState {
    pub fn is_key_pressed(&self, key: i32) -> bool {
        self.keys.contains(&key)
    }

    pub fn is_key_just_pressed(&self, key: i32) -> bool {
        self.just_pressed_keys.contains(&key)
    }
}

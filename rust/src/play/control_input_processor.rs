use super::LaneRenderer;
use crate::PlayConfig;
use crate::bms::model::Mode;
use crate::bms_player_mode::{BmsPlayerMode, Mode as PlayMode};
use crate::input::keyboard::ControlKey;
use crate::input::{GameInput, KeyStates};

/// START/SELECT と同時に押したときの、キーの役割
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRole {
    /// 白鍵 / 黒鍵
    Step(bool),
    /// スクラッチ
    Scratch(bool),
}

fn key_roles(mode: Mode) -> Vec<KeyRole> {
    let roles = |keys: &[i32], sides: usize| {
        let role = |key: &i32| match key {
            1 | -1 => KeyRole::Step(*key > 0),
            _ => KeyRole::Scratch(*key > 0),
        };
        keys.repeat(sides).iter().map(role).collect()
    };
    const KEYBOARD: [i32; 26] = [
        -1, 1, -1, 1, -1, -1, 1, -1, 1, -1, 1, -1, -1, 1, -1, 1, -1, -1, 1, -1, 1, -1, 1, -1, -2, 2,
    ];
    match mode {
        Mode::Beat5K | Mode::Beat10K => roles(&[-1, 1, -1, 1, -1, 2, -2], 2),
        Mode::Popn5K | Mode::Popn9K => roles(&[-1, 1, -1, 1, -1, 1, -1, 2, -2], 1),
        Mode::Beat7K | Mode::Beat14K => roles(&[-1, 1, -1, 1, -1, 1, -1, 2, -2], 2),
        Mode::Keyboard24K | Mode::Keyboard24KDouble => roles(&KEYBOARD, 2),
    }
}

/// プレイの状態
#[derive(Debug, Clone, Copy)]
pub struct ControlContext {
    /// 演奏中か([`TIMER_PLAY`](crate::skin::skin_property::TIMER_PLAY) が動いているか)
    pub playing: bool,
    /// 全てのノートを処理したか
    pub note_end: bool,
    /// START を押さなくてもハイスピードなどを変えられるようにする設定
    pub window_hold: bool,
    pub now_ms: i64,
}

/// 操作の結果
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ControlActions {
    /// プレイを終了する
    pub stop: bool,
    /// 再生速度(%)。オートプレイとリプレイのみ
    pub play_speed: Option<i32>,
}

/// BMSPlayerの制御系の入力処理を行うクラス
///
/// BATTLE では 1P 側と 2P 側にそれぞれ作り、2P 側を先に処理する
#[derive(Debug, Clone)]
pub struct ControlInputProcessor {
    /// BATTLE ならプレイヤーの番号
    side: Option<usize>,
    roles: Vec<KeyRole>,
    first_key: usize,
    mode: PlayMode,
    exit_press_duration: i64,
    pub enable_control: bool,
    pub enable_cursor: bool,
    key_changed: [bool; KeyStates::KEYS],
    start_pressed_time: i64,
    start_pressed: bool,
    select_pressed: bool,
    start_and_select_pressed: bool,
    cursor_pressed: bool,
    lane_cover_time: i64,
    lane_cover_start: Option<i64>,
    exit_pressed_time: i64,
    changes_lift: bool,
    margin_low: f32,
    margin_high: f32,
    speed_switch_duration: i64,
    hispeed_auto_adjust: bool,
    analog_scratch_hispeed: bool,
}

impl ControlInputProcessor {
    /// - `config`: モードの保存した設定
    /// - `battle_side`: BATTLE ならプレイヤーの番号
    pub fn new(
        mode: Mode,
        player_mode: BmsPlayerMode,
        config: &PlayConfig,
        exit_press_duration: i32,
        battle_side: Option<usize>,
    ) -> Self {
        let mut roles = key_roles(mode);
        let mut first_key = 0;
        if let Some(side) = battle_side {
            let half = roles.len() / 2;
            first_key = side * half;
            roles = roles[first_key..first_key + half].to_vec();
        }
        Self {
            side: battle_side,
            roles,
            first_key,
            mode: player_mode.mode,
            exit_press_duration: exit_press_duration.into(),
            enable_control: true,
            enable_cursor: true,
            key_changed: [true; KeyStates::KEYS],
            start_pressed_time: 0,
            start_pressed: false,
            select_pressed: false,
            start_and_select_pressed: false,
            cursor_pressed: false,
            lane_cover_time: 0,
            lane_cover_start: None,
            exit_pressed_time: 0,
            changes_lift: true,
            margin_low: config.lanecovermarginlow,
            margin_high: config.lanecovermarginhigh,
            speed_switch_duration: config.lanecoverswitchduration.into(),
            hispeed_auto_adjust: config.hispeedautoadjust,
            analog_scratch_hispeed: config.analog_scratch_hispeed,
        }
    }

    pub fn input(
        &mut self,
        input: &mut GameInput,
        lanes: &mut LaneRenderer,
        context: &ControlContext,
    ) -> ControlActions {
        let ControlContext {
            playing,
            note_end,
            window_hold,
            now_ms,
        } = *context;
        let start = input.is_start_pressed(self.side);
        let select = input.is_select_pressed(self.side);
        let is_first = self.side != Some(1);
        // 各種コントロール入力判定
        if self.enable_control {
            if self.enable_cursor && is_first {
                let up = input.is_control_pressed(ControlKey::Up);
                let pressed = up || input.is_control_pressed(ControlKey::Down);
                if pressed && !self.cursor_pressed {
                    self.set_cover_value(lanes, if up { -0.01 } else { 0.01 });
                }
                self.cursor_pressed = pressed;
            }
            // move lane cover by mouse wheel
            let scroll = input.vertical_scroll();
            if is_first && scroll != 0 {
                self.set_cover_value(lanes, -scroll as f32 * 0.005);
                input.reset_scroll();
            }
            let is_played = matches!(self.mode, PlayMode::Play | PlayMode::Practice);
            let holds = (start && !select) || (window_hold && playing && !note_end);
            if holds {
                if is_played && self.start_pressed {
                    self.process_keys(input, lanes, now_ms, true);
                } else if is_played {
                    self.key_changed.fill(true);
                }
                // show-hide lane cover by double-press START
                if !self.start_pressed {
                    if now_ms < self.start_pressed_time + 500 {
                        lanes.config.enablelanecover = !lanes.config.enablelanecover;
                        self.start_pressed_time = 0;
                    } else {
                        self.start_pressed_time = now_ms;
                    }
                }
            }
            self.start_pressed = holds;
            let holds = select && !start;
            if holds && is_played {
                if self.select_pressed {
                    self.process_keys(input, lanes, now_ms, false);
                } else {
                    self.key_changed.fill(true);
                }
            }
            self.select_pressed = holds;
            let both = start && select;
            if both && !self.start_and_select_pressed {
                self.changes_lift = !self.changes_lift;
            }
            self.start_and_select_pressed = both;
        }
        let mut actions = ControlActions::default();
        let is_held = start && select && now_ms - self.exit_pressed_time > self.exit_press_duration;
        if is_held || (note_end && (start || select)) {
            input.reset_start_select();
            actions.stop = true;
        } else if !(start && select) {
            self.exit_pressed_time = now_ms;
        }
        // stop playing
        actions.stop |= input.take_control_press(ControlKey::Escape);
        // play speed change (autoplay or replay only)
        if matches!(self.mode, PlayMode::Autoplay | PlayMode::Replay) {
            let speeds = [(1, 25), (2, 50), (3, 200), (4, 300)];
            let mut speeds = speeds.into_iter();
            let speed = speeds.find(|&(key, _)| input.is_control_pressed(ControlKey::Num(key)));
            actions.play_speed = Some(speed.map_or(100, |(_, speed)| speed));
        }
        actions
    }

    /// `changes_hispeed`: ハイスピードとレーンカバー(START)か、表示時間(SELECT)か
    fn process_keys(
        &mut self,
        input: &mut GameInput,
        lanes: &mut LaneRenderer,
        now_ms: i64,
        changes_hispeed: bool,
    ) {
        for i in 0..self.roles.len() {
            let key = self.first_key + i;
            let pressed = input.is_pressed(key);
            match self.roles[i] {
                KeyRole::Step(up) => {
                    if pressed && !self.key_changed[key] {
                        if changes_hispeed {
                            lanes.change_hispeed(up);
                        } else {
                            change_duration(lanes, if up { 1 } else { -1 });
                        }
                    }
                }
                KeyRole::Scratch(up) if changes_hispeed => {
                    self.change_cover_value(input, lanes, key, up, now_ms);
                }
                KeyRole::Scratch(up) => {
                    self.change_duration_by_scratch(input, lanes, key, up, now_ms);
                }
            }
            self.key_changed[key] = pressed;
        }
    }

    /// 状況に応じてレーンカバー/リフト/HIDDENの表示量を変える
    ///
    /// - レーンカバー: 「レーンカバーがオン」もしくは「リフトとHIDDENが共にオフ」
    /// - リフト: 「レーンカバーがオフ」
    /// - HIDDEN: 「レーンカバーがオフ」かつ「リフトがオフ」
    ///
    /// 「レーンカバーがオフ」で「リフトとHIDDENが共にオン」の時は「START+SELECT短押し」で切り替え
    fn set_cover_value(&self, lanes: &mut LaneRenderer, value: f32) {
        let config = &lanes.config;
        let (lift, hidden) = (config.enablelift, config.enablehidden);
        if config.enablelanecover || (!lift && !hidden) {
            lanes.set_lane_cover(config.lanecover + value);
        } else if lift && (!hidden || self.changes_lift) {
            lanes.set_lift(config.lift - value);
        } else {
            lanes.set_hidden(config.hidden - value);
        }
        if self.hispeed_auto_adjust && lanes.now_bpm > 0.0 {
            lanes.reset_hispeed(lanes.now_bpm);
        }
    }

    /// move lane cover by START + Scratch
    fn change_cover_value(
        &mut self,
        input: &mut GameInput,
        lanes: &mut LaneRenderer,
        key: usize,
        up: bool,
        now_ms: i64,
    ) {
        let sign = if up { 1 } else { -1 };
        if input.is_analog(key) {
            let ticks = input.take_analog_diff(key, 200, now_ms) * sign;
            if ticks == 0 {
                return;
            }
            let config = &lanes.config;
            let has_cover = config.enablelanecover || config.enablelift || config.enablehidden;
            if self.analog_scratch_hispeed && !self.hispeed_auto_adjust && !has_cover {
                lanes.add_hispeed(-ticks as f32 * 0.01);
            } else {
                self.set_cover_value(lanes, ticks as f32 * self.margin_low);
            }
        } else if input.is_pressed(key) {
            let start = *self.lane_cover_start.get_or_insert(now_ms);
            if now_ms - self.lane_cover_time > 50 {
                let margin = if now_ms - start > self.speed_switch_duration {
                    self.margin_high
                } else {
                    self.margin_low
                };
                self.set_cover_value(lanes, sign as f32 * margin);
                self.lane_cover_time = now_ms;
            }
        } else {
            self.lane_cover_start = None;
        }
    }

    /// change duration by SELECT + Scratch
    fn change_duration_by_scratch(
        &mut self,
        input: &mut GameInput,
        lanes: &mut LaneRenderer,
        key: usize,
        up: bool,
        now_ms: i64,
    ) {
        let sign = if up { 1 } else { -1 };
        if input.is_analog(key) {
            let ticks = input.take_analog_diff(key, 200, now_ms) * sign;
            if ticks != 0 {
                change_duration(lanes, ticks);
            }
        } else if input.is_pressed(key) && now_ms - self.lane_cover_time > 50 {
            change_duration(lanes, sign);
            self.lane_cover_time = now_ms;
        }
    }
}

fn change_duration(lanes: &mut LaneRenderer, change: i32) {
    lanes.set_duration(lanes.config.duration + change);
}

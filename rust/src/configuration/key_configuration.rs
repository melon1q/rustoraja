use std::sync::Arc;

use super::key_assignment::{self as assignment, Pressed};
use super::key_layout::{KeyLayout, Target};
use super::shortcut_editor::{ShortcutEditor, binding_text};
use crate::graphics::Color;
use crate::input::controller::{assign_devices, bm_keys};
use crate::input::keyboard::{
    ControlKey, KeyboardShortcut, ShortcutInput, keyboard_shortcut, keys,
};
use crate::main_context::Request;
use crate::main_state::key_config::{
    KEY_ROWS, LIST_ROWS, SHORTCUT_VISIBLE_ROWS, SLOT_CONTROLLER1, SLOT_CONTROLLER2, SLOT_KEYBOARD,
    SLOT_MIDI,
};
use crate::main_state::{KeyConfigAction, KeyConfigFlag, KeyConfigText, KeyConfigView, Screen};
use crate::play::LaneProperty;
use crate::skin::SkinType;
use crate::skin::object::Canvas;
use crate::skin::skin_property::{
    BUTTON_KEYCONFIG_CURSOR_5KEY, BUTTON_KEYCONFIG_CURSOR_7KEY, BUTTON_KEYCONFIG_MODE,
    BUTTON_KEYCONFIG_SLOT1, BUTTON_KEYCONFIG_SLOT8, TIMER_PANEL1_OFF, TIMER_PANEL1_ON,
};
use crate::skin::skin_property_mapper::{key_off_timer_id, key_on_timer_id};
use crate::{MainContext, MainStateType, PlayModeConfig, ScoreData, ScoreDataProperty};

/// 選曲画面の操作に使うモードの表示名
const SELECT_INPUTS: [&str; 3] = ["7 KEYS", "9 KEYS", "14 KEYS"];
const SLOT_NAMES: [&str; 4] = ["Keyboard", "Controller 1", "Controller 2", "MIDI"];
/// LR2 のスキンの BUTTON 1 - 7 で開くパネルの数
const PANELS: i32 = 7;
/// 描かないときの画像の番号
const HIDDEN: i32 = i32::MIN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    None,
    /// 選択中の対象に割り当てる入力。機器を指定していなければ、どの機器でもよい
    Assignment(Option<usize>),
    /// コントローラー 1 か 2 として使う機器のボタン
    Device(usize),
}

/// キーコンフィグ画面
pub struct KeyConfiguration {
    score: ScoreDataProperty,
    /// 編集中のモードの、切り替える順での番号
    slot: usize,
    layout: KeyLayout,
    cursor: usize,
    /// 一覧の先頭の行
    scroll: usize,
    /// LR2 のスキンで最後に選んだボタン。START と SELECT のように、同じ対象のボタンが複数あるときの表示に使う
    lr2_button: i32,
    waiting: Waiting,
    /// 最後に入力した機器と、その結果
    input_device: String,
    result: String,
    shortcuts: ShortcutEditor,
    /// 開いているパネル。なければ 0
    panel: i32,
    /// パネルを開いている間、押したキーをスキンに伝えるレーン
    test_lanes: Option<LaneProperty>,
}

impl Default for KeyConfiguration {
    fn default() -> Self {
        Self {
            score: ScoreDataProperty::default(),
            slot: 0,
            layout: KeyLayout::at(0, false),
            cursor: 0,
            scroll: 0,
            lr2_button: 0,
            waiting: Waiting::None,
            input_device: String::new(),
            result: String::new(),
            shortcuts: ShortcutEditor::default(),
            panel: 0,
            test_lanes: None,
        }
    }
}

fn step(value: usize, direction: i32, count: usize) -> usize {
    (value + if direction >= 0 { 1 } else { count - 1 }) % count
}

fn suppress_held_controls(main: &mut MainContext) {
    let keys = &main.devices.keys;
    main.input.suppress_held_controls(|key| keys.contains(&key));
}

fn device_name(name: &str) -> String {
    name.replace(['\r', '\n'], " ")
}

fn status_of(slot: Option<usize>) -> String {
    match slot {
        Some(slot) => format!("Waiting for {} input (Esc to cancel)", SLOT_NAMES[slot]),
        None => "Waiting for input (Esc to cancel)".into(),
    }
}

impl KeyConfiguration {
    pub fn new() -> Self {
        Self::default()
    }

    /// 選択中の対象の番号
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    fn config<'a>(&self, main: &'a MainContext) -> &'a PlayModeConfig {
        main.player
            .play_input(self.layout.mode(), self.layout.side())
    }

    fn config_mut<'a>(&self, main: &'a mut MainContext) -> &'a mut PlayModeConfig {
        main.player
            .play_input_config(self.layout.mode(), self.layout.side())
    }

    fn target(&self) -> Target {
        let target = self.layout.target(self.cursor);
        target.expect("the cursor stays within the mode's rows")
    }

    /// 他の操作の途中ではないか
    fn is_idle(&self) -> bool {
        self.waiting == Waiting::None && !self.shortcuts.is_open && self.panel == 0
    }

    fn set_mode(&mut self, main: &mut MainContext, slot: usize) {
        self.slot = slot;
        self.layout = KeyLayout::at(slot, main.player.is_independent_play_sides());
        let mode = self.layout.mode();
        self.config_mut(main).validate_inputs(mode);
        self.name_controllers(main);
        if self.cursor >= self.layout.rows() {
            self.cursor = 0;
        }
    }

    /// 名前のないコントローラーの設定に、割り当てを受け付ける機器の名前を付ける
    fn name_controllers(&self, main: &mut MainContext) {
        let names: Vec<_> = { main.devices.controllers.iter() }
            .map(|device| device.name.clone())
            .collect();
        let configs = self.config_mut(main).controller_mut();
        let assigned = assign_devices(names.iter().map(String::as_str), configs);
        for (config, device) in configs.iter_mut().zip(assigned) {
            if let Some(device) = device {
                config.name.clone_from(&names[device]);
            }
        }
    }

    fn change_mode(&mut self, main: &mut MainContext, direction: i32) {
        let is_independent = main.player.is_independent_play_sides();
        let is_lr2 = main.skin.key_config.is_some_and(|skin| skin.is_lr2_layout);
        let count = KeyLayout::count(is_independent);
        let mut slot = self.slot;
        for _ in 0..count {
            slot = step(slot, direction, count);
            // LR2 には 24KEYS 系のページがない
            if !is_lr2 || KeyLayout::at(slot, is_independent).lr2_page().is_some() {
                break;
            }
        }
        self.set_mode(main, slot);
    }

    /// 機器があるか。0 はキーボード、1 と 2 はコントローラー、3 は MIDI
    fn has_slot(&self, slot: usize) -> bool {
        match slot {
            SLOT_KEYBOARD | SLOT_CONTROLLER1 | SLOT_MIDI => true,
            SLOT_CONTROLLER2 => self.layout.mode().player() > 1,
            _ => false,
        }
    }

    fn row_text(&self, main: &MainContext, row: Option<usize>, slot: usize) -> String {
        let target = row.and_then(|row| self.layout.target(row));
        target
            .filter(|_| self.has_slot(slot))
            .map_or_else(String::new, |target| {
                assignment::text(self.config(main), target, slot)
            })
    }

    fn row_label(&self, row: Option<usize>) -> String {
        row.map_or_else(String::new, |row| self.layout.label(row))
    }

    /// 一覧の行が指す対象
    fn list_row(&self, line: usize) -> Option<usize> {
        let row = self.scroll + line;
        (line < LIST_ROWS && row < self.layout.rows()).then_some(row)
    }

    /// スクロールしない表示での、キーの対象
    fn key_row(&self, key: usize) -> Option<usize> {
        (key < KEY_ROWS && key < self.layout.rows()).then_some(key)
    }

    /// 選択中の対象が一覧に入るように動かす
    fn update_scroll(&mut self) {
        let scroll =
            { self.scroll }.clamp((self.cursor + 1).saturating_sub(LIST_ROWS), self.cursor);
        self.scroll = scroll.min(self.layout.rows().saturating_sub(LIST_ROWS));
    }

    fn current_lr2_button(&self) -> Option<i32> {
        let selects_cursor = |&button: &i32| self.layout.lr2_row(button) == Some(self.cursor);
        Some(self.lr2_button).filter(selects_cursor).or_else(|| {
            self.layout
                .lr2_buttons()
                .iter()
                .copied()
                .find(selects_cursor)
        })
    }

    fn select_lr2_button(&mut self, button: i32) {
        if let Some(row) = self.layout.lr2_row(button) {
            self.cursor = row;
            self.lr2_button = button;
        }
    }

    /// LR2 のページのコマ順に動かす。ページがなければ対象の順
    fn move_lr2_cursor(&mut self, direction: i32) {
        let buttons = self.layout.lr2_buttons();
        if buttons.is_empty() {
            self.cursor = step(self.cursor, direction, self.layout.rows());
            return;
        }
        let current = self.current_lr2_button();
        let current = buttons.iter().position(|&button| Some(button) == current);
        let mut index = current.unwrap_or(if direction >= 0 { buttons.len() - 1 } else { 0 });
        for _ in 0..buttons.len() {
            index = step(index, direction, buttons.len());
            if self.layout.lr2_row(buttons[index]).is_some() {
                self.select_lr2_button(buttons[index]);
                return;
            }
        }
    }

    fn select_row(&mut self, row: Option<usize>) {
        match row {
            Some(row) if row == self.cursor => self.wait_for_input(None),
            Some(row) => {
                self.cursor = row;
                self.lr2_button = 0;
            }
            None => {}
        }
    }

    fn assign_row(&mut self, row: Option<usize>, slot: usize) {
        if let Some(row) = row.filter(|_| self.has_slot(slot)) {
            self.cursor = row;
            self.lr2_button = 0;
            self.wait_for_input(Some(slot));
        }
    }

    fn wait_for_input(&mut self, slot: Option<usize>) {
        self.waiting = Waiting::Assignment(slot);
        self.input_device = slot.map_or_else(String::new, |slot| SLOT_NAMES[slot].into());
        self.result.clear();
    }

    fn wait_for_device(&mut self, device: usize) {
        self.waiting = Waiting::Device(device);
        self.input_device = format!("Controller {}", device + 1);
        self.result = "Press a controller button (Esc to cancel)".into();
    }

    fn stop_waiting(&mut self, main: &mut MainContext) {
        self.waiting = Waiting::None;
        suppress_held_controls(main);
    }

    fn cancel(&mut self, main: &mut MainContext) {
        if self.shortcuts.is_capturing {
            self.shortcuts.cancel_capture();
            suppress_held_controls(main);
            return;
        }
        self.result = match self.waiting {
            Waiting::None => return,
            Waiting::Assignment(_) => "Assignment cancelled",
            Waiting::Device(_) => "Device selection cancelled",
        }
        .into();
        self.stop_waiting(main);
    }

    /// 接続中の機器から順に選ぶ
    fn cycle_controller(&self, main: &mut MainContext, device: usize) {
        let names: Vec<_> = { main.devices.controllers.iter() }
            .map(|device| device.name.clone())
            .collect();
        let Some(config) = self.config_mut(main).controller_mut().get_mut(device) else {
            return;
        };
        if let Some(name) = names.first() {
            let current = names.iter().position(|name| *name == config.name);
            let next = current.map(|index| &names[(index + 1) % names.len()]);
            config.name.clone_from(next.unwrap_or(name));
        }
    }

    /// 押されたボタンの機器を、待っているコントローラーにする
    fn select_pressed_device(&mut self, main: &mut MainContext, device: usize) {
        let mut devices = main.devices.controllers.iter();
        let pressed = devices.find(|device| !device.just_pressed_buttons.is_empty());
        let Some(name) = pressed.map(|device| device.name.clone()) else {
            return;
        };
        self.input_device = device_name(&name);
        self.result = format!("Selected as Controller {}", device + 1);
        if let Some(config) = self.config_mut(main).controller_mut().get_mut(device) {
            config.name = name;
        }
        self.stop_waiting(main);
    }

    /// このフレームの入力から、割り当てられるものを選ぶ
    fn pressed_input(&mut self, main: &MainContext, slot: Option<usize>) -> Option<Pressed> {
        let accepts = |device: usize| slot.is_none_or(|slot| slot == device);
        if accepts(SLOT_KEYBOARD) {
            if let Some(&key) = main.devices.just_pressed_keys.first() {
                let target = self.target();
                match assignment::keyboard_rejection(&main.player, self.layout, target, key) {
                    Some(reason) => self.result = reason,
                    None => return Some(Pressed::Keyboard(key)),
                }
            }
            if let Some(&axis) = main.devices.just_moved_mouse_scratch.first() {
                return Some(Pressed::MouseScratch(axis));
            }
        }
        if accepts(SLOT_CONTROLLER1) || accepts(SLOT_CONTROLLER2) {
            let configs = self.config(main).controller();
            for device in &main.devices.controllers {
                let Some(&button) = device.just_pressed_buttons.first() else {
                    continue;
                };
                let config = (0..configs.len()).find(|&index| {
                    configs[index].name == device.name && accepts(SLOT_CONTROLLER1 + index)
                });
                let result = match (config, slot) {
                    (Some(index), _) => format!("Assigned to Controller {}", index + 1),
                    (None, Some(slot)) => format!("Not {}", SLOT_NAMES[slot]),
                    (None, None) => "Device not selected".into(),
                };
                self.input_device = device_name(&device.name);
                self.result = format!("#{button} {} - {result}", bm_keys::name(button));
                if let Some(index) = config {
                    return Some(Pressed::Controller(index, button));
                }
            }
        }
        let midi = main.devices.just_pressed_midi.first();
        midi.filter(|_| accepts(SLOT_MIDI))
            .map(|&input| Pressed::Midi(input))
    }

    fn capture(&mut self, main: &mut MainContext, slot: Option<usize>) {
        // 画面に入った後で接続した機器も使えるようにする
        self.name_controllers(main);
        if let Some(pressed) = self.pressed_input(main, slot) {
            let target = self.target();
            assignment::assign(self.config_mut(main), target, pressed);
            self.stop_waiting(main);
        } else if !main.devices.just_pressed_keys.is_empty() {
            // 割り当てられなかったキーを、入力待ちの後で操作とみなさない
            suppress_held_controls(main);
        }
    }

    fn open_shortcuts(&mut self, main: &mut MainContext) {
        self.shortcuts.is_open = true;
        // 編集中のキーで、ショートカットの操作をしない
        main.input.shortcuts = ShortcutInput::default();
        suppress_held_controls(main);
    }

    fn close_shortcuts(&mut self, main: &mut MainContext) {
        self.shortcuts.is_open = false;
        self.shortcuts.status.clear();
        let keys = &main.devices.keys;
        let is_down = |key| keys.contains(&key);
        main.input
            .shortcuts
            .configure(&main.player, MainStateType::Config, |_| true, is_down);
        suppress_held_controls(main);
    }

    fn assign_shortcut(&mut self, main: &mut MainContext, binding: i32) {
        if self.shortcuts.assign(&mut main.player, binding) {
            suppress_held_controls(main);
        }
    }

    fn edit_shortcuts(&mut self, main: &mut MainContext) {
        if self.shortcuts.is_capturing {
            let keys = &main.devices.just_pressed_keys;
            if keys.contains(&keys::ESCAPE) {
                self.cancel(main);
                return;
            }
            let key = { keys.iter() }
                .copied()
                .find(|&key| !keyboard_shortcut::is_modifier(key));
            if let Some(key) = key {
                let binding = keyboard_shortcut::chord(key, main.input.modifiers);
                self.assign_shortcut(main, binding);
                suppress_held_controls(main);
            }
            return;
        }
        let actions = [
            (ControlKey::Escape, KeyConfigAction::CloseShortcuts),
            (ControlKey::Up, KeyConfigAction::MoveShortcutCursor(-1)),
            (ControlKey::Down, KeyConfigAction::MoveShortcutCursor(1)),
            (ControlKey::Enter, KeyConfigAction::CaptureShortcut),
            (ControlKey::Del, KeyConfigAction::DisableShortcut),
            (ControlKey::Left, KeyConfigAction::RestoreShortcutDefault),
            (ControlKey::Right, KeyConfigAction::ResetAllShortcuts),
        ];
        self.perform_first(main, &actions);
    }

    fn navigate(&mut self, main: &mut MainContext) {
        use KeyConfigAction::*;
        let actions = [
            (ControlKey::Escape, Back),
            (ControlKey::Num(0), OpenShortcuts),
            (ControlKey::Left, ChangeMode(-1)),
            (ControlKey::Right, ChangeMode(1)),
            (ControlKey::Up, MoveCursor(-1)),
            (ControlKey::Down, MoveCursor(1)),
            (ControlKey::Num(1), ChangeMusicSelectInput(1)),
            (ControlKey::Num(2), CycleController(0)),
            (ControlKey::Num(3), CycleController(1)),
            (ControlKey::Num(7), RestoreDefault(SLOT_KEYBOARD)),
            (ControlKey::Num(8), RestoreDefault(SLOT_CONTROLLER1)),
            (ControlKey::Num(9), RestoreDefault(SLOT_MIDI)),
            (ControlKey::Num(4), SelectControllerByPress(0)),
            (ControlKey::Num(5), SelectControllerByPress(1)),
            (ControlKey::Enter, Assign),
            (ControlKey::Del, Delete),
        ];
        self.perform_first(main, &actions);
    }

    fn perform_first(&mut self, main: &mut MainContext, actions: &[(ControlKey, KeyConfigAction)]) {
        let pressed = { actions.iter() }.find(|(key, _)| main.input.take_control_press(*key));
        if let Some(&(_, action)) = pressed {
            self.perform(main, action);
        }
    }

    fn open_panel(&mut self, main: &mut MainContext, panel: i32) {
        self.panel = panel;
        main.timer.start(TIMER_PANEL1_ON + panel - 1);
        main.timer.stop(TIMER_PANEL1_OFF + panel - 1);
        self.test_lanes = Some(LaneProperty::new(self.layout.mode()));
        main.input.bindings = Some(Arc::new(self.config(main).clone()));
        main.input.reset();
        suppress_held_controls(main);
    }

    fn close_panel(&mut self, main: &mut MainContext) {
        main.timer.stop(TIMER_PANEL1_ON + self.panel - 1);
        main.timer.start(TIMER_PANEL1_OFF + self.panel - 1);
        self.panel = 0;
        main.input.reset();
        self.update_key_test(main);
        self.test_lanes = None;
        suppress_held_controls(main);
    }

    /// 押しているキーに合わせて、キーオンとキーオフのタイマーを動かす
    fn update_key_test(&self, main: &mut MainContext) {
        let Some(lanes) = &self.test_lanes else {
            return;
        };
        for (lane, &offset) in lanes.lane_to_skin_offset().iter().enumerate() {
            let is_pressed =
                { lanes.lane_to_key()[lane].iter() }.any(|&key| main.input.is_pressed(key));
            let player = if self.layout.is_right_side {
                1
            } else {
                lanes.lane_to_player()[lane]
            };
            let on = key_on_timer_id(player, offset);
            let off = key_off_timer_id(player, offset);
            if let (Some(on), Some(off)) = (on, off)
                && is_pressed != main.timer.is_on(on)
            {
                let (started, stopped) = if is_pressed { (on, off) } else { (off, on) };
                main.timer.start(started);
                main.timer.stop(stopped);
            }
        }
    }

    fn perform_shortcut_action(&mut self, main: &mut MainContext, action: KeyConfigAction) {
        if !self.shortcuts.is_idle() {
            return;
        }
        match action {
            KeyConfigAction::SelectShortcutRow(line) => self.shortcuts.select_row(line),
            KeyConfigAction::MoveShortcutCursor(direction) => self.shortcuts.move_cursor(direction),
            KeyConfigAction::CaptureShortcut => self.shortcuts.start_capture(),
            KeyConfigAction::DisableShortcut => {
                self.assign_shortcut(main, KeyboardShortcut::DISABLED)
            }
            KeyConfigAction::RestoreShortcutDefault => {
                let binding = self.shortcuts.selected().default_binding();
                self.assign_shortcut(main, binding);
            }
            KeyConfigAction::ResetAllShortcuts => {
                main.player.reset_shortcuts();
                self.shortcuts.status = "All shortcuts restored".into();
            }
            KeyConfigAction::CloseShortcuts => self.close_shortcuts(main),
            _ => {}
        }
    }
}

impl KeyConfigView for KeyConfiguration {
    fn text(&self, main: &MainContext, text: KeyConfigText) -> String {
        let shortcut = |line| self.shortcuts.row(line);
        match text {
            KeyConfigText::Slot(slot) => self.row_text(main, Some(self.cursor), slot),
            KeyConfigText::ShortcutLabel(line) => {
                shortcut(line).map_or("", |action| action.label()).into()
            }
            KeyConfigText::ShortcutBinding(line) => shortcut(line)
                .map_or_else(String::new, |action| {
                    binding_text(main.player.shortcut_binding(action))
                }),
            KeyConfigText::ShortcutScope(line) => shortcut(line)
                .map_or("", |action| action.scope_label())
                .into(),
            KeyConfigText::KeyLabel(key) => self.row_label(self.key_row(key)),
            KeyConfigText::Key(key, slot) => self.row_text(main, self.key_row(key), slot),
            KeyConfigText::RowLabel(line) => self.row_label(self.list_row(line)),
            KeyConfigText::Row(line, slot) => self.row_text(main, self.list_row(line), slot),
            KeyConfigText::KeyAssign(key) => match self.layout.target(key) {
                Some(target) => assignment::first_text(self.config(main), target),
                None => "!!!".into(),
            },
            KeyConfigText::Mode => self.layout.name(),
            KeyConfigText::Target => self.layout.label(self.cursor),
            KeyConfigText::Controller(device) => {
                let config = self.config(main).controller().get(device);
                config.map_or_else(String::new, |config| config.name.clone())
            }
            KeyConfigText::InputDevice => self.input_device.clone(),
            KeyConfigText::Status => match self.waiting {
                Waiting::Assignment(slot) if self.result.is_empty() => status_of(slot),
                _ => self.result.clone(),
            },
            KeyConfigText::MusicSelectInput => {
                let index = usize::try_from(main.player.musicselectinput).unwrap_or(0);
                SELECT_INPUTS.get(index).copied().unwrap_or_default().into()
            }
            KeyConfigText::Position => format!("{} / {}", self.cursor + 1, self.layout.rows()),
            KeyConfigText::ShortcutStatus => self.shortcuts.status.clone(),
            KeyConfigText::ShortcutPosition => self.shortcuts.position(),
        }
    }

    fn is(&self, _main: &MainContext, flag: KeyConfigFlag) -> bool {
        let is_waiting = matches!(self.waiting, Waiting::Assignment(_));
        let is_selected = |row: Option<usize>| row == Some(self.cursor);
        match flag {
            KeyConfigFlag::Capturing(slot) => self.waiting == Waiting::Assignment(Some(slot)),
            KeyConfigFlag::ShortcutRow(line) => self.shortcuts.row(line).is_some(),
            KeyConfigFlag::ShortcutRowSelected(line) => {
                self.shortcuts.row(line) == Some(self.shortcuts.selected())
            }
            KeyConfigFlag::Key(key) => self.key_row(key).is_some(),
            KeyConfigFlag::KeySelected(key) => is_selected(self.key_row(key)),
            KeyConfigFlag::KeyWaiting(key) => is_waiting && is_selected(self.key_row(key)),
            KeyConfigFlag::Row(line) => self.list_row(line).is_some(),
            KeyConfigFlag::RowSelected(line) => is_selected(self.list_row(line)),
            KeyConfigFlag::RightSide => self.layout.is_right_side,
            KeyConfigFlag::WaitingInput => is_waiting,
            KeyConfigFlag::SelectingDevice => matches!(self.waiting, Waiting::Device(_)),
            KeyConfigFlag::EditingShortcuts => self.shortcuts.is_open,
            KeyConfigFlag::CapturingShortcut => self.shortcuts.is_capturing,
            KeyConfigFlag::Controller2 => self.has_slot(SLOT_CONTROLLER2),
        }
    }

    fn perform(&mut self, main: &mut MainContext, action: KeyConfigAction) {
        use KeyConfigAction::*;
        if action == Cancel {
            self.cancel(main);
            return;
        }
        if !self.is_idle() {
            self.perform_shortcut_action(main, action);
            return;
        }
        match action {
            AssignKey(key) => {
                if key < self.layout.rows() {
                    self.cursor = key;
                    self.wait_for_input(None);
                }
            }
            SelectLr2Button(button) => self.select_lr2_button(button),
            AssignSlot(slot) => {
                if self.has_slot(slot) {
                    self.wait_for_input(Some(slot));
                }
            }
            SelectKey(key) => self.select_row(self.key_row(key)),
            AssignKeySlot(key, slot) => self.assign_row(self.key_row(key), slot),
            SelectRow(line) => self.select_row(self.list_row(line)),
            AssignRow(line, slot) => self.assign_row(self.list_row(line), slot),
            MoveLr2Cursor(direction) => self.move_lr2_cursor(direction),
            ChangeMode(direction) => self.change_mode(main, direction),
            MoveCursor(direction) => {
                self.cursor = step(self.cursor, direction, self.layout.rows());
            }
            Assign => self.wait_for_input(None),
            Delete => assignment::clear(self.config_mut(main), self.target()),
            CycleController(device) => self.cycle_controller(main, device),
            SelectControllerByPress(device) => {
                if self.has_slot(SLOT_CONTROLLER1 + device) {
                    self.wait_for_device(device);
                }
            }
            RestoreDefault(slot) => {
                assignment::restore_default(self.config_mut(main), self.layout, slot);
            }
            ChangeMusicSelectInput(direction) => {
                let current = usize::try_from(main.player.musicselectinput).unwrap_or(0);
                let next = step(current, direction, SELECT_INPUTS.len());
                main.player.musicselectinput = next as i32;
            }
            OpenShortcuts => self.open_shortcuts(main),
            Back => {
                main.save_config();
                main.request(Request::ChangeState(MainStateType::MusicSelect));
            }
            _ => {}
        }
        self.update_scroll();
    }

    fn mode_index(&self) -> usize {
        self.layout.index
    }

    fn lr2_page(&self) -> i32 {
        self.layout.lr2_page().map_or(-1, |page| page as i32)
    }

    fn lr2_image_index(&self, id: i32) -> i32 {
        let page = self.lr2_page();
        match id {
            BUTTON_KEYCONFIG_SLOT1..=BUTTON_KEYCONFIG_SLOT8 => {
                let slot = (id - BUTTON_KEYCONFIG_SLOT1) as usize;
                if self.has_slot(slot) {
                    i32::from(self.waiting == Waiting::Assignment(Some(slot)))
                } else {
                    HIDDEN
                }
            }
            BUTTON_KEYCONFIG_MODE if page >= 0 => page,
            BUTTON_KEYCONFIG_CURSOR_7KEY..=BUTTON_KEYCONFIG_CURSOR_5KEY
                if page == id - BUTTON_KEYCONFIG_CURSOR_7KEY =>
            {
                let current = self.current_lr2_button();
                let mut buttons = self.layout.lr2_buttons().iter();
                let index = buttons.position(|&button| Some(button) == current);
                index.map_or(0, |index| index as i32 + 1)
            }
            _ if self.layout.lr2_row(id).is_some() => {
                i32::from(self.current_lr2_button() == Some(id))
            }
            _ => HIDDEN,
        }
    }
}

/// 文字だけの画面を描くもの。位置は 1280x720 の左下から
struct TextView<'a> {
    main: &'a MainContext,
    canvas: &'a mut dyn Canvas,
    scale: (f32, f32),
}

impl TextView<'_> {
    fn draw(&mut self, text: &str, x: f32, y: f32, color: Color) {
        let main = self.main;
        let size = (20.0 * self.scale.1) as i32;
        if let Some(font) = main.fonts.system(&main.config.systemfontpath, size) {
            let position = (x * self.scale.0, y * self.scale.1);
            font.draw(self.canvas, text, position, color);
        }
    }
}

impl KeyConfiguration {
    fn draw_shortcuts(&self, view: &mut TextView) {
        let text = |text| self.text(view.main, text);
        let rows: Vec<_> = (0..SHORTCUT_VISIBLE_ROWS)
            .filter(|&line| self.shortcuts.row(line).is_some())
            .map(|line| {
                let is_selected = self.is(view.main, KeyConfigFlag::ShortcutRowSelected(line));
                let texts = [
                    text(KeyConfigText::ShortcutLabel(line)),
                    text(KeyConfigText::ShortcutBinding(line)),
                    text(KeyConfigText::ShortcutScope(line)),
                ];
                (is_selected, texts)
            })
            .collect();
        view.draw("Shortcut Keys", 80.0, 650.0, Color::CYAN);
        view.draw(&self.shortcuts.position(), 1010.0, 650.0, Color::CYAN);
        for (line, (is_selected, texts)) in rows.iter().enumerate() {
            let y = 590.0 - line as f32 * 39.0;
            let color = if *is_selected {
                Color::YELLOW
            } else {
                Color::WHITE
            };
            if *is_selected {
                view.draw(">", 60.0, y, color);
            }
            for (text, x) in texts.iter().zip([80.0, 570.0, 855.0]) {
                view.draw(text, x, y, color);
            }
        }
        let help =
            "[Enter] Assign   [Delete] Disable   [Left] Default   [Right] Reset all   [Esc] Back";
        view.draw(&self.shortcuts.status, 80.0, 175.0, Color::WHITE);
        view.draw(help, 80.0, 112.0, Color::WHITE);
        view.draw(
            "Open KeyConfig: Ctrl+6 (fixed fallback)",
            80.0,
            78.0,
            Color::WHITE,
        );
    }

    fn draw_keys(&self, view: &mut TextView) {
        let main = view.main;
        let text = |text| self.text(main, text);
        let mode = format!("<-- {} -->", self.layout.name());
        view.draw(&mode, 80.0, 650.0, Color::CYAN);
        let columns = [
            (SLOT_KEYBOARD, 200.0),
            (SLOT_CONTROLLER1, 350.0),
            (SLOT_CONTROLLER2, 500.0),
            (SLOT_MIDI, 650.0),
        ];
        for (slot, x) in columns {
            if self.has_slot(slot) {
                view.draw(SLOT_NAMES[slot], x, 620.0, Color::YELLOW);
            }
        }
        for line in 0..LIST_ROWS {
            let Some(row) = self.list_row(line) else {
                break;
            };
            let y = 590.0 - line as f32 * 32.0;
            let color = match (row == self.cursor, self.waiting) {
                (true, Waiting::Assignment(_)) => Color::RED,
                (true, _) => Color::YELLOW,
                _ => Color::WHITE,
            };
            view.draw(&self.layout.label(row), 50.0, y, color);
            for (slot, x) in columns.into_iter().filter(|&(slot, _)| self.has_slot(slot)) {
                let assigned = self.row_text(main, Some(row), slot);
                let assigned = if assigned.is_empty() {
                    "----"
                } else {
                    &assigned
                };
                view.draw(assigned, x, y, color);
            }
        }
        let mut lines = vec![
            "[1] Music Select Input".to_owned(),
            format!("    {}", text(KeyConfigText::MusicSelectInput)),
            "[2] Next / [4] Select by press: Controller 1".into(),
            format!("    {}", text(KeyConfigText::Controller(0))),
        ];
        if self.has_slot(SLOT_CONTROLLER2) {
            lines.extend([
                "[3] Next / [5] Select by press: Controller 2".into(),
                format!("    {}", text(KeyConfigText::Controller(1))),
            ]);
        }
        lines.extend([
            "[7] Restore to Default (Keyboard)".into(),
            "[8] Restore to Default (Controller)".into(),
            "[9] Restore to Default (MIDI)".into(),
            "[0] Shortcut Keys".into(),
            "[Enter] Assign   [Delete] Delete   [Esc] Back".into(),
            String::new(),
            self.input_device.clone(),
            text(KeyConfigText::Status),
        ]);
        for (index, line) in lines.iter().enumerate() {
            view.draw(line, 800.0, 620.0 - index as f32 * 36.0, Color::ORANGE);
        }
    }
}

impl Screen for KeyConfiguration {
    fn kind(&self) -> MainStateType {
        MainStateType::Config
    }

    fn score(&self) -> &ScoreDataProperty {
        &self.score
    }

    fn score_data(&self) -> Option<&ScoreData> {
        None
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        Some(SkinType::KeyConfig)
    }

    fn key_config(&self) -> Option<&dyn KeyConfigView> {
        Some(self)
    }

    fn key_config_mut(&mut self) -> Option<&mut dyn KeyConfigView> {
        Some(self)
    }

    fn panel_state(&self) -> i32 {
        self.panel
    }

    /// 開いている間は割り当てを変えられず、今の割り当てで押したキーのタイマーが動く
    fn toggle_panel(&mut self, main: &mut MainContext, panel: i32) {
        if !(1..=PANELS).contains(&panel) {
            return;
        }
        let previous = self.panel;
        if previous != 0 {
            self.close_panel(main);
        }
        if previous != panel && self.is_idle() {
            self.open_panel(main, panel);
        }
    }

    fn create(&mut self, main: &mut MainContext) {
        *self = Self {
            cursor: self.cursor,
            scroll: self.scroll,
            ..Self::default()
        };
        self.set_mode(main, 0);
        self.update_scroll();
    }

    fn render(&mut self, main: &mut MainContext) {
        let is_cancelled = main.devices.is_key_just_pressed(keys::ESCAPE);
        if self.shortcuts.is_open {
            self.edit_shortcuts(main);
        } else if self.panel != 0 {
            if main.input.take_control_press(ControlKey::Escape) {
                self.close_panel(main);
            } else {
                self.update_key_test(main);
            }
        } else {
            match self.waiting {
                Waiting::None => self.navigate(main),
                _ if is_cancelled => self.cancel(main),
                Waiting::Device(device) => self.select_pressed_device(main, device),
                Waiting::Assignment(slot) => self.capture(main, slot),
            }
        }
    }

    fn draws_skin(&self, main: &MainContext) -> bool {
        !self.shortcuts.is_open
            || main
                .skin
                .key_config
                .is_some_and(|skin| skin.draws_shortcuts)
    }

    fn draw_fallback(&mut self, main: &mut MainContext, canvas: &mut dyn Canvas) {
        let skin = main.skin.key_config.unwrap_or_default();
        let resolution = main.config.resolution;
        let mut view = TextView {
            main,
            canvas,
            scale: (
                resolution.width() as f32 / 1280.0,
                resolution.height() as f32 / 720.0,
            ),
        };
        if self.shortcuts.is_open {
            if !skin.draws_shortcuts {
                self.draw_shortcuts(&mut view);
            }
        } else if !skin.draws_screen {
            self.draw_keys(&mut view);
        }
    }
}

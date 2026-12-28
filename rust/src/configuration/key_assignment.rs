//! 一つのモードの、機器ごとのキーの割り当て

use super::key_layout::{KeyLayout, Target};
use crate::input::controller::bm_keys;
use crate::input::keyboard::keyboard_shortcut::{self, KeyboardShortcut};
use crate::input::keyboard::{ControlKey, keys, windows_keyboard_mapping};
use crate::main_state::key_config::{SLOT_CONTROLLER1, SLOT_CONTROLLER2, SLOT_KEYBOARD, SLOT_MIDI};
use crate::play_mode_config::{MidiInput, MouseScratchConfig};
use crate::{MainStateType, PlayModeConfig, PlaySide, PlayerConfig};

const NONE: i32 = -1;
/// キーのコードの最大値
const MAX_KEYCODE: i32 = 255;

/// 押された入力
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pressed {
    Keyboard(i32),
    MouseScratch(i32),
    /// コントローラーの番号とボタン
    Controller(usize, i32),
    Midi(MidiInput),
}

pub fn keyboard_key_name(key: i32) -> &'static str {
    windows_keyboard_mapping::key_name(cfg!(windows), key).unwrap_or("Unknown")
}

fn get(keys: &[i32], start: i32, select: i32, target: Target) -> i32 {
    match target {
        Target::Key(key) => keys.get(key).copied().unwrap_or(NONE),
        Target::Start => start,
        Target::Select => select,
    }
}

fn set(keys: &mut [i32], start: &mut i32, select: &mut i32, target: Target, value: i32) {
    match target {
        Target::Key(key) => {
            if let Some(key) = keys.get_mut(key) {
                *key = value;
            }
        }
        Target::Start => *start = value,
        Target::Select => *select = value,
    }
}

fn keyboard(config: &PlayModeConfig, target: Target) -> i32 {
    let config = &config.keyboard;
    get(&config.keys, config.start, config.select, target)
}

fn set_keyboard(config: &mut PlayModeConfig, target: Target, value: i32) {
    let config = &mut config.keyboard;
    let (start, select) = (&mut config.start, &mut config.select);
    set(&mut config.keys, start, select, target, value);
}

fn mouse_scratch(config: &PlayModeConfig, target: Target) -> Option<&'static str> {
    let config = &config.keyboard.mouse_scratch_config;
    MouseScratchConfig::key_name(get(&config.keys, config.start, config.select, target))
}

fn set_mouse_scratch(config: &mut PlayModeConfig, target: Target, value: i32) {
    let config = &mut config.keyboard.mouse_scratch_config;
    let (start, select) = (&mut config.start, &mut config.select);
    set(&mut config.keys, start, select, target, value);
}

fn controller(config: &PlayModeConfig, device: usize, target: Target) -> i32 {
    config.controller().get(device).map_or(NONE, |config| {
        get(&config.keys, config.start, config.select, target)
    })
}

fn set_controller(config: &mut PlayModeConfig, device: usize, target: Target, value: i32) {
    if let Some(config) = config.controller_mut().get_mut(device) {
        let (start, select) = (&mut config.start, &mut config.select);
        set(&mut config.keys, start, select, target, value);
    }
}

fn midi(config: &PlayModeConfig, target: Target) -> Option<MidiInput> {
    let config = &config.midi;
    match target {
        Target::Key(key) => config.keys.get(key).copied().flatten(),
        Target::Start => config.start,
        Target::Select => config.select,
    }
}

fn set_midi(config: &mut PlayModeConfig, target: Target, value: Option<MidiInput>) {
    let config = &mut config.midi;
    match target {
        Target::Key(key) => {
            if let Some(key) = config.keys.get_mut(key) {
                *key = value;
            }
        }
        Target::Start => config.start = value,
        Target::Select => config.select = value,
    }
}

/// 機器の割り当ての表示名。なければ空
pub fn text(config: &PlayModeConfig, target: Target, slot: usize) -> String {
    match slot {
        SLOT_KEYBOARD => match (mouse_scratch(config, target), keyboard(config, target)) {
            (Some(name), _) => name.into(),
            (None, NONE) => String::new(),
            (None, key) => keyboard_key_name(key).into(),
        },
        SLOT_CONTROLLER1 | SLOT_CONTROLLER2 => {
            match controller(config, slot - SLOT_CONTROLLER1, target) {
                NONE => String::new(),
                button => bm_keys::name(button).into(),
            }
        }
        SLOT_MIDI => midi(config, target).map_or_else(String::new, |input| input.to_string()),
        _ => String::new(),
    }
}

/// キーボード、マウス皿、コントローラー、MIDI の順で、最初にある割り当ての表示名
pub fn first_text(config: &PlayModeConfig, target: Target) -> String {
    let key = keyboard(config, target);
    if key != NONE {
        return keyboard_key_name(key).into();
    }
    (SLOT_KEYBOARD..=SLOT_MIDI)
        .map(|slot| text(config, target, slot))
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| "---".into())
}

/// 全ての機器の割り当てを消す。START と SELECT のキーボードの割り当ては消せない
pub fn clear(config: &mut PlayModeConfig, target: Target) {
    if matches!(target, Target::Key(_)) {
        set_keyboard(config, target, NONE);
    }
    set_mouse_scratch(config, target, NONE);
    for device in 0..config.controller().len() {
        set_controller(config, device, target, NONE);
    }
    set_midi(config, target, None);
}

/// 押された入力を割り当てる。鍵盤は一つの機器にしか割り当てられないので、他の割り当てを消す
pub fn assign(config: &mut PlayModeConfig, target: Target, pressed: Pressed) {
    if matches!(target, Target::Key(_)) {
        clear(config, target);
    }
    match pressed {
        Pressed::Keyboard(key) => set_keyboard(config, target, key),
        Pressed::MouseScratch(key) => set_mouse_scratch(config, target, key),
        Pressed::Controller(device, button) => set_controller(config, device, target, button),
        Pressed::Midi(input) => set_midi(config, target, Some(input)),
    }
}

/// 指定した機器を初期設定に戻し、他の機器の鍵盤の割り当てを消す
pub fn restore_default(config: &mut PlayModeConfig, layout: KeyLayout, slot: usize) {
    let mode = layout.mode();
    let keyboard = &mut config.keyboard;
    keyboard.set_key_assign(mode, slot == SLOT_KEYBOARD);
    keyboard.mouse_scratch_config.set_key_assign(mode);
    let is_controller = matches!(slot, SLOT_CONTROLLER1 | SLOT_CONTROLLER2);
    for (player, controller) in config.controller_mut().iter_mut().enumerate() {
        controller.set_key_assign(mode, player, is_controller);
    }
    config.midi.set_key_assign(mode, slot == SLOT_MIDI);
}

const PLAY_SCREENS: [MainStateType; 3] = [
    MainStateType::Play,
    MainStateType::Result,
    MainStateType::CourseResult,
];

/// キーボードのキーを割り当てられなければ、その理由
pub fn keyboard_rejection(
    player: &PlayerConfig,
    layout: KeyLayout,
    target: Target,
    key: i32,
) -> Option<String> {
    if !(keys::UNKNOWN + 1..=MAX_KEYCODE).contains(&key) {
        return Some("Unrecognized key".into());
    }
    let is_digit = keyboard_shortcut::is_digit(key);
    let is_select_layout = layout.mode() == player.music_select_mode();
    let conflict = KeyboardShortcut::ALL.into_iter().find(|&shortcut| {
        let binding = player.shortcut_binding(shortcut);
        binding >= 0
            && keyboard_shortcut::key(binding) == key
            && ({ PLAY_SCREENS }
                .into_iter()
                .any(|screen| shortcut.active_in(screen))
                || (!is_digit
                    && is_select_layout
                    && shortcut.active_in(MainStateType::MusicSelect)))
    });
    if let Some(shortcut) = conflict {
        return Some(format!("Already used by a shortcut: {}", shortcut.label()));
    }
    if is_digit {
        let keyboard = &player.play_input(layout.mode(), layout.side()).keyboard;
        let mut lanes = keyboard.keys.iter().enumerate();
        if lanes.any(|(lane, &other)| other == key && target != Target::Key(lane)) {
            return Some("This number is already assigned to another lane".into());
        }
        if (target != Target::Start && keyboard.start == key)
            || (target != Target::Select && keyboard.select == key)
        {
            return Some("This number is already assigned to START / SELECT".into());
        }
    } else if !(keys::F1..=keys::F12).contains(&key)
        && let Some(control) = ControlKey::all().find(|control| control.keycode() == key)
    {
        let name = format!("{control:?}").to_uppercase();
        return Some(format!("This key is reserved: {name}"));
    }
    None
}

fn uses_keyboard_key(config: &PlayModeConfig, key: i32) -> bool {
    let keyboard = &config.keyboard;
    keyboard.start == key || keyboard.select == key || keyboard.keys.contains(&key)
}

/// ショートカットのキーが、その画面で使う鍵盤と重なるか
pub fn conflicts_with_layout(player: &PlayerConfig, action: KeyboardShortcut, key: i32) -> bool {
    let is_used = |mode| {
        [PlaySide::P1, PlaySide::P2]
            .into_iter()
            .any(|side| uses_keyboard_key(player.play_input(mode, side), key))
    };
    (action.active_in(MainStateType::MusicSelect)
        && !keyboard_shortcut::is_digit(key)
        && is_used(player.music_select_mode()))
        || ({ PLAY_SCREENS }
            .into_iter()
            .any(|screen| action.active_in(screen))
            && KeyLayout::modes().any(is_used))
}

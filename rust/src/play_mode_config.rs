use std::fmt;

use log::warn;
use serde::{Deserialize, Serialize};

use crate::PlayConfig;
use crate::bms::model::Mode;
use crate::gdx_json::serde_by_name;
use crate::input::controller::{ControllerBackend, bm_keys};
use crate::input::keyboard::keys;

/// プレイコンフィグ。モード毎に保持するべき値についてはこちらに格納する
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayModeConfig {
    pub playconfig: PlayConfig,
    /// BATTLE 2P speed/cover settings. Initialized from 1P for older profiles.
    #[serde(rename = "battle2PPlayconfig")]
    battle_2p_playconfig: Option<PlayConfig>,
    /// キーボード設定
    pub keyboard: KeyboardConfig,
    /// コントローラー設定
    controller: Vec<ControllerConfig>,
    sdl_controller: Option<Vec<ControllerConfig>>,
    sdl_raw_controller: Option<Vec<ControllerConfig>>,
    #[serde(skip)]
    controller_backend: ControllerBackend,
    /// MIDI設定
    pub midi: MidiConfig,
    version: i32,
}

impl Default for PlayModeConfig {
    fn default() -> Self {
        Self::new(Mode::Beat7K)
    }
}

/// 24K 系のモードは MIDI で演奏する
fn is_midi_mode(mode: Mode) -> bool {
    matches!(mode, Mode::Keyboard24K | Mode::Keyboard24KDouble)
}

fn key_count(mode: Mode) -> usize {
    match mode {
        Mode::Beat5K => 7,
        Mode::Beat7K | Mode::Popn5K | Mode::Popn9K => 9,
        Mode::Beat10K => 14,
        Mode::Beat14K => 18,
        Mode::Keyboard24K => 26,
        Mode::Keyboard24KDouble => 52,
    }
}

impl PlayModeConfig {
    pub const INPUT_DURATION_MIN: i32 = 0;
    pub const INPUT_DURATION_MAX: i32 = 100;
    pub const MOUSE_SCRATCH_DISTANCE_MIN: i32 = 1;
    pub const MOUSE_SCRATCH_DISTANCE_MAX: i32 = 10_000;
    pub const MOUSE_SCRATCH_TIME_THRESHOLD_MIN: i32 = 1;
    pub const MOUSE_SCRATCH_TIME_THRESHOLD_MAX: i32 = 10_000;

    pub fn new(mode: Mode) -> Self {
        let midi = is_midi_mode(mode);
        let controllers =
            (0..mode.player()).map(|player| ControllerConfig::new(mode, player, false));
        Self::with_inputs(
            KeyboardConfig::new(mode, !midi),
            controllers.collect(),
            MidiConfig::new(mode, midi),
        )
    }

    pub fn with_inputs(
        keyboard: KeyboardConfig,
        controller: Vec<ControllerConfig>,
        midi: MidiConfig,
    ) -> Self {
        Self {
            playconfig: PlayConfig::default(),
            battle_2p_playconfig: None,
            keyboard,
            controller,
            sdl_controller: None,
            sdl_raw_controller: None,
            controller_backend: ControllerBackend::JInput,
            midi,
            version: 0,
        }
    }

    pub fn battle_2p_playconfig(&self) -> &PlayConfig {
        self.battle_2p_playconfig
            .as_ref()
            .unwrap_or(&self.playconfig)
    }

    pub fn battle_2p_playconfig_mut(&mut self) -> &mut PlayConfig {
        self.battle_2p_playconfig
            .get_or_insert_with(|| self.playconfig.clone())
    }

    /// 選択中のバックエンドのコントローラー設定
    pub fn controller(&self) -> &[ControllerConfig] {
        let bank = match self.controller_backend.binding_backend() {
            ControllerBackend::Sdl => self.sdl_controller.as_ref(),
            ControllerBackend::SdlRaw => self.sdl_raw_controller.as_ref(),
            _ => Some(&self.controller),
        };
        bank.map(Vec::as_slice).unwrap_or_default()
    }

    pub fn controller_mut(&mut self) -> &mut Vec<ControllerConfig> {
        match self.controller_backend.binding_backend() {
            ControllerBackend::Sdl => self.sdl_controller.get_or_insert_default(),
            ControllerBackend::SdlRaw => self.sdl_raw_controller.get_or_insert_default(),
            _ => &mut self.controller,
        }
    }

    pub fn select_controller_backend(&mut self, backend: ControllerBackend, mode: Mode) {
        self.controller_backend = backend;
        match backend.binding_backend() {
            ControllerBackend::Sdl if self.sdl_controller.is_none() => {
                let mut bank = Vec::new();
                repair_controllers(&mut bank, mode, true);
                self.sdl_controller = Some(bank);
            }
            ControllerBackend::SdlRaw if self.sdl_raw_controller.is_none() => {
                self.sdl_raw_controller = Some(self.copy_to_sdl_raw(mode));
            }
            _ => {}
        }
    }

    fn copy_to_sdl_raw(&self, mode: Mode) -> Vec<ControllerConfig> {
        let mut bank = self.controller.clone();
        repair_controllers(&mut bank, mode, true);
        for controller in &mut bank {
            if controller.name.is_empty() {
                controller.keys.fill(-1);
                controller.start = -1;
                controller.select = -1;
            }
            if self.version == 0 {
                convert_old_axes(&mut controller.keys);
            }
        }
        if bank.iter().any(|controller| !controller.name.is_empty()) {
            warn!(
                "SDL_RAW copied JInput bindings for {}; same-name devices activate automatically, but raw button/axis order may differ; verify assignments before play",
                mode.name()
            );
        }
        bank
    }

    pub fn validate(&mut self, mode: Mode) {
        self.playconfig.validate();
        if let Some(playconfig) = &mut self.battle_2p_playconfig {
            playconfig.validate();
        }
        self.validate_inputs(mode);
    }

    pub(crate) fn validate_inputs(&mut self, mode: Mode) {
        let keys = key_count(mode);
        self.keyboard.validate(keys);

        repair_controllers(&mut self.controller, mode, false);
        sanitize_controllers(&mut self.controller, keys);
        let backend = self.controller_backend.binding_backend();
        for (bank, bank_backend) in [
            (&mut self.sdl_controller, ControllerBackend::Sdl),
            (&mut self.sdl_raw_controller, ControllerBackend::SdlRaw),
        ] {
            if backend == bank_backend {
                bank.get_or_insert_default();
            }
            if let Some(bank) = bank {
                repair_controllers(bank, mode, true);
                sanitize_controllers(bank, keys);
            }
        }
        // ボタン数拡張(16->32)に伴う変換(0.8.1 -> 0.8.2)。あとで消す
        if self.version == 0 {
            for controller in &mut self.controller {
                convert_old_axes(&mut controller.keys);
            }
            self.version = 1;
        }

        self.midi.keys.resize(keys, None);

        // KB, コントローラー, Midiの各ボタンについて排他的処理を実施
        let mut used = vec![false; keys];
        make_exclusive(&mut self.keyboard.keys, &mut used);
        for controller in self.controller_mut() {
            make_exclusive(&mut controller.keys, &mut used);
        }
        for (key, used) in self.midi.keys.iter_mut().zip(used) {
            if used {
                *key = None;
            }
        }
        let inputs = self.midi.keys.iter_mut();
        for input in inputs
            .chain([&mut self.midi.start, &mut self.midi.select])
            .flatten()
        {
            input.validate();
        }
    }

    /// 入力の設定だけを写したもの
    pub(crate) fn copy_inputs(&self) -> Self {
        Self {
            playconfig: PlayConfig::default(),
            controller_backend: ControllerBackend::JInput,
            ..self.clone()
        }
    }

    pub(crate) fn clear_playconfig(&mut self) {
        self.playconfig = PlayConfig::default();
    }
}

/// ボタンが16個だった頃の軸の番号を今の番号に直す
fn convert_old_axes(keys: &mut [i32]) {
    for key in keys {
        if (bm_keys::BUTTON_17..=bm_keys::BUTTON_20).contains(key) {
            *key += bm_keys::AXIS1_PLUS - bm_keys::BUTTON_17;
        }
    }
}

/// すでに他の機器に割り当てたキーを外す
fn make_exclusive(keys: &mut [i32], used: &mut [bool]) {
    for (key, used) in keys.iter_mut().zip(used) {
        if *used {
            *key = -1;
        } else if *key != -1 {
            *used = true;
        }
    }
}

fn repair_controllers(bank: &mut Vec<ControllerConfig>, mode: Mode, sdl: bool) {
    bank.truncate(mode.player());
    for player in bank.len()..mode.player() {
        let mut controller = ControllerConfig::new(mode, player, false);
        if sdl {
            controller.start = -1;
            controller.select = -1;
        }
        bank.push(controller);
    }
}

fn sanitize_controllers(bank: &mut [ControllerConfig], keys: usize) {
    for controller in bank {
        controller.keys.resize(keys, -1);
        controller.duration = controller.duration.clamp(
            PlayModeConfig::INPUT_DURATION_MIN,
            PlayModeConfig::INPUT_DURATION_MAX,
        );
        controller.analog_scratch_mode = controller.analog_scratch_mode.clamp(0, 1);
        controller.set_analog_scratch_threshold(controller.analog_scratch_threshold);
        sanitize_raw_map(&mut controller.sdl_raw_button_map, 32);
        sanitize_raw_map(&mut controller.sdl_raw_axis_map, 8);
        if let Some(inverted) = &mut controller.sdl_raw_axis_inverted {
            inverted.truncate(8);
        }
    }
}

fn sanitize_raw_map(map: &mut Option<Vec<i32>>, max: usize) {
    let Some(map) = map else { return };
    map.truncate(max);
    for index in map {
        if !(-1..=255).contains(index) {
            *index = -1;
        }
    }
}

/// キーボード設定
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyboardConfig {
    /// マウス皿設定
    pub mouse_scratch_config: MouseScratchConfig,
    pub keys: Vec<i32>,
    pub start: i32,
    pub select: i32,
    pub duration: i32,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        Self::new(Mode::Beat14K, true)
    }
}

impl KeyboardConfig {
    pub fn new(mode: Mode, enable: bool) -> Self {
        let mut config = Self {
            mouse_scratch_config: MouseScratchConfig::new(mode),
            keys: Vec::new(),
            start: 0,
            select: 0,
            duration: 16,
        };
        config.set_key_assign(mode, enable);
        config
    }

    pub fn set_key_assign(&mut self, mode: Mode, enable: bool) {
        use keys::*;
        const LEFT_KEYS: [i32; 7] = [Z, S, X, D, C, F, V];
        const RIGHT_KEYS: [i32; 6] = [COMMA, L, PERIOD, SEMICOLON, SLASH, APOSTROPHE];
        const LEFT_SCRATCH: [i32; 2] = [SHIFT_LEFT, CONTROL_LEFT];
        const RIGHT_SCRATCH: [i32; 2] = [SHIFT_RIGHT, CONTROL_RIGHT];

        self.keys = match mode {
            Mode::Beat5K => [&LEFT_KEYS[..5], &LEFT_SCRATCH].concat(),
            Mode::Beat7K => [&LEFT_KEYS[..], &LEFT_SCRATCH].concat(),
            Mode::Beat10K => [
                &LEFT_KEYS[..5],
                &LEFT_SCRATCH,
                &RIGHT_KEYS[..5],
                &RIGHT_SCRATCH,
            ]
            .concat(),
            Mode::Popn5K | Mode::Popn9K => [&LEFT_KEYS[..], &[G, B]].concat(),
            Mode::Beat14K | Mode::Keyboard24K | Mode::Keyboard24KDouble => [
                &LEFT_KEYS[..],
                &LEFT_SCRATCH,
                &RIGHT_KEYS,
                &[UNKNOWN],
                &RIGHT_SCRATCH,
            ]
            .concat(),
        };
        self.keys.resize(key_count(mode), 0);
        if !enable {
            self.keys.fill(-1);
        }
        self.start = Q;
        self.select = W;
    }

    fn validate(&mut self, keys: usize) {
        self.keys.resize(keys, 0);
        self.duration = self.duration.clamp(
            PlayModeConfig::INPUT_DURATION_MIN,
            PlayModeConfig::INPUT_DURATION_MAX,
        );
        let mouse = &mut self.mouse_scratch_config;
        if mouse.keys.len() != keys {
            mouse.keys = vec![-1; keys];
        }
        mouse.mouse_scratch_distance = mouse.mouse_scratch_distance.clamp(
            PlayModeConfig::MOUSE_SCRATCH_DISTANCE_MIN,
            PlayModeConfig::MOUSE_SCRATCH_DISTANCE_MAX,
        );
        mouse.mouse_scratch_time_threshold = mouse.mouse_scratch_time_threshold.clamp(
            PlayModeConfig::MOUSE_SCRATCH_TIME_THRESHOLD_MIN,
            PlayModeConfig::MOUSE_SCRATCH_TIME_THRESHOLD_MAX,
        );
        mouse.mouse_scratch_mode = mouse.mouse_scratch_mode.clamp(0, 1);
        for key in mouse
            .keys
            .iter_mut()
            .chain([&mut mouse.start, &mut mouse.select])
        {
            if MouseScratchConfig::key_name(*key).is_none() {
                *key = -1;
            }
        }
    }
}

/// マウス皿設定
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MouseScratchConfig {
    pub keys: Vec<i32>,
    pub start: i32,
    pub select: i32,
    /// マウス皿を利用する
    pub mouse_scratch_enabled: bool,
    /// スクラッチ停止閾値 (ms)
    pub mouse_scratch_time_threshold: i32,
    /// スクラッチ距離
    pub mouse_scratch_distance: i32,
    /// マウス皿モード
    pub mouse_scratch_mode: i32,
}

impl Default for MouseScratchConfig {
    fn default() -> Self {
        Self::new(Mode::Beat7K)
    }
}

impl MouseScratchConfig {
    pub const MOUSE_SCRATCH_VER_2: i32 = 0;
    pub const MOUSE_SCRATCH_VER_1: i32 = 1;

    pub fn new(mode: Mode) -> Self {
        Self {
            keys: vec![-1; key_count(mode)],
            start: -1,
            select: -1,
            mouse_scratch_enabled: false,
            mouse_scratch_time_threshold: 150,
            mouse_scratch_distance: 12,
            mouse_scratch_mode: 0,
        }
    }

    pub fn set_key_assign(&mut self, mode: Mode) {
        self.keys = vec![-1; key_count(mode)];
        self.start = -1;
        self.select = -1;
    }

    /// 割り当てた値の表示名。割り当てなしは `None`
    pub fn key_name(key: i32) -> Option<&'static str> {
        const NAMES: [&str; 4] = ["MOUSE RIGHT", "MOUSE LEFT", "MOUSE DOWN", "MOUSE UP"];
        usize::try_from(key)
            .ok()
            .and_then(|key| NAMES.get(key))
            .copied()
    }
}

/// コントローラー設定
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ControllerConfig {
    pub name: String,
    pub keys: Vec<i32>,
    pub start: i32,
    pub select: i32,
    pub duration: i32,
    /// JKOC Hack
    #[serde(rename = "jkoc_hack")]
    pub jkoc_hack: bool,
    /// Logical JInput-compatible index -> physical SDL joystick index; `None` means identity.
    pub sdl_raw_button_map: Option<Vec<i32>>,
    pub sdl_raw_axis_map: Option<Vec<i32>>,
    pub sdl_raw_axis_inverted: Option<Vec<bool>>,
    /// アナログスクラッチを利用するか(INFINITASコントローラの場合true)
    pub analog_scratch: bool,
    /// アナログスクラッチモード
    pub analog_scratch_mode: i32,
    /// アナログスクラッチ停止閾値
    analog_scratch_threshold: i32,
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self::new(Mode::Beat7K, 0, true)
    }
}

impl ControllerConfig {
    pub const ANALOG_SCRATCH_VER_2: i32 = 0;
    pub const ANALOG_SCRATCH_VER_1: i32 = 1;

    pub fn new(mode: Mode, player: usize, enable: bool) -> Self {
        let mut config = Self::with_keys(Vec::new(), 0, 0);
        config.set_key_assign(mode, player, enable);
        config
    }

    pub fn with_keys(keys: Vec<i32>, start: i32, select: i32) -> Self {
        Self {
            name: String::new(),
            keys,
            start,
            select,
            duration: 16,
            jkoc_hack: false,
            sdl_raw_button_map: None,
            sdl_raw_axis_map: None,
            sdl_raw_axis_inverted: None,
            analog_scratch: false,
            analog_scratch_mode: 0,
            analog_scratch_threshold: 100,
        }
    }

    /// 初期設定は PS2 用の専用コントローラー
    pub fn set_key_assign(&mut self, mode: Mode, player: usize, enable: bool) {
        use bm_keys::*;
        const KEYS: [i32; 9] = [
            BUTTON_4,
            BUTTON_7,
            BUTTON_3,
            BUTTON_8,
            BUTTON_2,
            BUTTON_5,
            AXIS4_MINUS,
            AXIS3_MINUS,
            AXIS3_PLUS,
        ];
        const UNUSED: [i32; 9] = [-1; 9];

        let five_keys = [&KEYS[..5], &KEYS[7..]].concat();
        self.keys = match (mode, player) {
            (Mode::Beat5K, 0) => five_keys,
            (Mode::Beat7K | Mode::Popn5K | Mode::Popn9K, 0) => KEYS.into(),
            (Mode::Beat10K, 0) => [&five_keys[..], &UNUSED[..7]].concat(),
            (Mode::Beat14K, 0) => [KEYS, UNUSED].concat(),
            (Mode::Keyboard24K | Mode::Keyboard24KDouble, 0) => KEYS.into(),
            (Mode::Beat10K, _) => [&UNUSED[..7], &five_keys].concat(),
            (Mode::Beat14K | Mode::Keyboard24K | Mode::Keyboard24KDouble, _) => {
                [UNUSED, KEYS].concat()
            }
            (_, _) => UNUSED.into(),
        };
        if is_midi_mode(mode) {
            self.keys.resize(key_count(mode), 0);
        }
        if !enable {
            self.keys.fill(-1);
        }
        self.start = BUTTON_9;
        self.select = BUTTON_10;
    }

    pub fn analog_scratch_threshold(&self) -> i32 {
        self.analog_scratch_threshold
    }

    pub fn set_analog_scratch_threshold(&mut self, threshold: i32) {
        self.analog_scratch_threshold = threshold.clamp(1, 1000);
    }
}

/// MIDI設定
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiConfig {
    pub keys: Vec<Option<MidiInput>>,
    pub start: Option<MidiInput>,
    pub select: Option<MidiInput>,
}

impl Default for MidiConfig {
    fn default() -> Self {
        Self::new(Mode::Beat7K, true)
    }
}

impl MidiConfig {
    pub fn new(mode: Mode, enable: bool) -> Self {
        let mut config = Self {
            keys: Vec::new(),
            start: None,
            select: None,
        };
        config.set_key_assign(mode, enable);
        config
    }

    pub fn set_key_assign(&mut self, mode: Mode, enable: bool) {
        let notes = |notes: std::ops::Range<i32>| notes.map(MidiInput::note);
        let bends = [1, -1].map(|value| MidiInput::new(MidiInputType::PitchBend, value));
        let left_scratch = [49, 51].map(MidiInput::note);
        let right_scratch = [73, 75].map(MidiInput::note);
        let keys: Vec<_> = match mode {
            Mode::Beat5K => notes(53..58).chain(left_scratch).collect(),
            Mode::Beat7K => notes(53..60).chain(left_scratch).collect(),
            Mode::Beat10K => notes(53..58)
                .chain(left_scratch)
                .chain(notes(65..70))
                .chain(right_scratch)
                .collect(),
            Mode::Beat14K => notes(53..60)
                .chain(left_scratch)
                .chain(notes(65..72))
                .chain(right_scratch)
                .collect(),
            Mode::Popn5K | Mode::Popn9K => notes(52..61).collect(),
            Mode::Keyboard24K => notes(48..72).chain(bends).collect(),
            Mode::Keyboard24KDouble => notes(48..72)
                .chain(bends)
                .chain(notes(72..96))
                .chain([99, 97].map(MidiInput::note))
                .collect(),
        };
        self.keys = keys.into_iter().map(|key| enable.then_some(key)).collect();
        let (start, select) = if is_midi_mode(mode) {
            (44, 46)
        } else {
            (47, 48)
        };
        self.start = Some(MidiInput::note(start));
        self.select = Some(MidiInput::note(select));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiInput {
    #[serde(rename = "type")]
    pub input_type: MidiInputType,
    pub value: i32,
}

impl Default for MidiInput {
    fn default() -> Self {
        Self::note(0)
    }
}

impl MidiInput {
    pub const fn new(input_type: MidiInputType, value: i32) -> Self {
        Self { input_type, value }
    }

    pub const fn note(value: i32) -> Self {
        Self::new(MidiInputType::Note, value)
    }

    fn validate(&mut self) {
        self.value = match self.input_type {
            MidiInputType::Note | MidiInputType::ControlChange => self.value.clamp(0, 127),
            MidiInputType::PitchBend => self.value.signum(),
        };
    }
}

impl fmt::Display for MidiInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.input_type {
            MidiInputType::Note => write!(f, "NOTE {}", self.value),
            MidiInputType::PitchBend if self.value > 0 => f.write_str("PITCH +"),
            MidiInputType::PitchBend => f.write_str("PITCH -"),
            MidiInputType::ControlChange => write!(f, "CC {}", self.value),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MidiInputType {
    Note,
    PitchBend,
    ControlChange,
}

impl MidiInputType {
    pub const ALL: [Self; 3] = [Self::Note, Self::PitchBend, Self::ControlChange];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::PitchBend => "PITCH_BEND",
            Self::ControlChange => "CONTROL_CHANGE",
        }
    }
}

serde_by_name!(MidiInputType);

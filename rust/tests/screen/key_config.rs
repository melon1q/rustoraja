//! The key configuration screen, driven through the skin's properties and events.
//! Ported from ConfigurationSkinCompatibilityTest and KeyConfigurationControllerAssignmentTest.

use std::fs;

use beatoraja::bms::model::Mode;
use beatoraja::configuration::KeyConfiguration;
use beatoraja::input::ControllerState;
use beatoraja::input::keyboard::keyboard_shortcut::{MASK_CTRL, MASK_SHIFT, chord};
use beatoraja::input::keyboard::{ControlKey, KeyboardShortcut, keys};
use beatoraja::main_context::KeyConfigSkinState;
use beatoraja::main_state::{Screen, StateMut, StateRef};
use beatoraja::play_mode_config::{ControllerConfig, MidiInput};
use beatoraja::skin::property::{BooleanProperty, Event, integer, string};
use beatoraja::skin::skin_config::Property;
use beatoraja::skin::skin_property::*;
use beatoraja::skin::{self, SkinType};
use beatoraja::{MainStateType, PlaySide, Resolution};

use crate::world::World;

const HIDDEN: i32 = i32::MIN;

struct KeyConfig {
    world: World,
    screen: KeyConfiguration,
}

impl KeyConfig {
    fn new() -> Self {
        Self::enter(World::new())
    }

    fn enter(mut world: World) -> Self {
        let mut screen = KeyConfiguration::new();
        world.enter(&mut screen);
        Self { world, screen }
    }

    fn state(&self) -> StateRef<'_> {
        StateRef {
            main: &self.world.main,
            screen: &self.screen,
        }
    }

    fn exec(&mut self, event: Event, arg: i32) {
        let mut state = StateMut {
            main: &mut self.world.main,
            screen: &mut self.screen,
        };
        event.exec(&mut state, arg, 0);
    }

    fn event(&mut self, id: i32) {
        self.exec(Event::from_id(id), 0);
    }

    fn step(&mut self, id: i32, direction: i32) {
        self.exec(Event::from_id(id), direction);
    }

    fn named(&mut self, name: &str) {
        self.exec(Event::from_name(name).expect(name), 0);
    }

    fn is(&self, id: i32) -> bool {
        BooleanProperty::from_id(id).unwrap().get(self.state())
    }

    fn is_named(&self, name: &str) -> bool {
        BooleanProperty::from_name(name)
            .expect(name)
            .get(self.state())
    }

    fn text(&self, id: i32) -> String {
        string::by_id(id).unwrap()(self.state())
    }

    fn text_named(&self, name: &str) -> String {
        string::by_name(name).expect(name)(self.state())
    }

    fn image(&self, id: i32) -> i32 {
        integer::image_index_by_id(id).unwrap()(self.state()).unwrap()
    }

    /// Runs one frame, after which nothing counts as newly pressed.
    fn frame(&mut self) {
        self.world.frame(&mut self.screen, 16);
        let devices = &mut self.world.main.devices;
        devices.just_pressed_keys.clear();
        devices.just_pressed_midi.clear();
        devices.just_moved_mouse_scratch.clear();
        for controller in &mut devices.controllers {
            controller.just_pressed_buttons.clear();
        }
    }

    fn set_key(&mut self, key: i32, pressed: bool) {
        let main = &mut self.world.main;
        if pressed {
            main.devices.keys.insert(key);
            main.devices.just_pressed_keys.insert(key);
        } else {
            main.devices.keys.remove(&key);
        }
        for control in ControlKey::all().filter(|control| control.keycode() == key) {
            main.input.set_control(control, pressed);
        }
    }

    fn press(&mut self, key: i32) {
        self.set_key(key, true);
        self.frame();
        self.set_key(key, false);
        self.frame();
    }

    fn press_button(&mut self, device: usize, button: i32) {
        self.world.main.devices.controllers[device]
            .just_pressed_buttons
            .push(button);
        self.frame();
    }

    fn connect(&mut self, names: &[&str]) {
        let controllers = names.iter().map(|name| ControllerState {
            name: (*name).into(),
            ..ControllerState::default()
        });
        self.world.main.devices.controllers = controllers.collect();
    }

    /// Changes to the mode with the given number. Only for shared settings.
    fn mode(&mut self, index: usize) {
        while self.screen.key_config().unwrap().mode_index() != index {
            self.step(BUTTON_KEYCONFIG_MODE, 1);
        }
    }

    fn move_to(&mut self, row: usize) {
        while self.screen.cursor() != row {
            self.step(BUTTON_KEYCONFIG_CURSOR, 1);
        }
    }

    fn use_skin(&mut self, is_lr2_layout: bool, draws_shortcuts: bool) {
        self.world.main.skin.key_config = Some(KeyConfigSkinState {
            is_lr2_layout,
            draws_shortcuts,
            draws_screen: true,
        });
    }
}

#[test]
fn lr2_pages_targets_and_slots() {
    let mut view = KeyConfig::new();
    // The names keep the row meaning; the numbers 101- follow LR2 (select a target, no capture).
    view.mode(1);
    view.move_to(3);
    view.event(101);
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(view.screen.cursor(), 0);
    view.move_to(3);
    view.named("keyassign1");
    assert!(view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(view.screen.cursor(), 0);
    view.named("keyconfig_cancel");

    assert!(view.is(400) && !view.is(401) && !view.is(402));
    assert!(view.is_named("keyconfig_mode_7keys"));
    assert_eq!(view.text(STRING_KEYCONFIG_MODE), "7 KEYS");
    assert_eq!(view.text_named("keyconfig_target"), "1 KEY");
    assert_eq!(view.image(143), 0);
    assert_eq!((view.image(101), view.image(102)), (1, 0));
    assert_eq!(view.image(121), HIDDEN);
    assert_eq!((view.image(140), view.image(141)), (1, HIDDEN));
    view.step(140, 1);
    assert_eq!((view.screen.cursor(), view.image(140)), (1, 2));
    view.step(140, -1);
    view.step(140, -1);
    assert_eq!((view.screen.cursor(), view.image(140)), (10, 11));
    view.step(140, 1);
    assert_eq!(view.screen.cursor(), 0, "unused 2P targets are skipped");

    // 14 KEYS: both START buttons select the same row; the frame follows the clicked one.
    view.mode(4);
    view.event(132);
    assert_eq!((view.screen.cursor(), view.image(140)), (18, 21));
    assert_eq!((view.image(132), view.image(112)), (1, 0));
    view.named("keyconfig_target1");
    assert_eq!(view.screen.cursor(), 0);

    assert_eq!(view.text(40), "Z");
    assert_eq!(view.text(44), "");
    assert_eq!(view.text_named("keyconfig_slot5"), "");
    assert_eq!((view.image(150), view.image(152)), (0, 0));
    assert_eq!(view.image(154), HIDDEN);
    view.event(154);
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT), "unused slot");
    view.event(151);
    assert!(view.is(OPTION_KEYCONFIG_WAITING_KEYBOARD + 1));
    assert_eq!(view.image(151), 1);
    assert_eq!(
        view.text(STRING_KEYCONFIG_STATUS),
        "Waiting for Controller 1 input (Esc to cancel)"
    );
    view.step(140, 1);
    assert_eq!(view.screen.cursor(), 0, "cursor locked while waiting");
    view.event(BUTTON_KEYCONFIG_CANCEL);
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(view.text(STRING_KEYCONFIG_STATUS), "Assignment cancelled");

    view.mode(1);
    assert_eq!(view.image(152), HIDDEN);
    assert!(!view.is_named("keyconfig_controller2"));
    view.mode(2);
    assert!(view.is(401) && !view.is(400));
    assert_eq!(view.image(143), 1);
    view.mode(3);
    assert!(view.is(402));
    view.mode(5);
    assert_eq!(view.image(143), HIDDEN);

    // LR2 skins have no page for the 24 key modes.
    view.use_skin(true, false);
    view.mode(4);
    view.step(143, 1);
    assert_eq!(view.text(STRING_KEYCONFIG_MODE), "5 KEYS");
    view.step(143, -1);
    assert_eq!(view.text(STRING_KEYCONFIG_MODE), "14 KEYS");
}

#[test]
fn list_and_key_views() {
    let mut view = KeyConfig::new();
    view.mode(1);
    assert!(view.is(OPTION_KEYCONFIG_ROW1 + 10) && !view.is(OPTION_KEYCONFIG_ROW1 + 11));
    assert!(view.is_named("keyconfig_row1_selected"));
    assert_eq!(view.text_named("keyconfig_row8_label"), "F-SCR");
    assert_eq!(view.text(STRING_KEYCONFIG_ROW1_KEYBOARD + 2), "X");
    assert_eq!(view.text_named("keyconfig_row3_controller2"), "");
    assert_eq!(view.text(STRING_KEYCONFIG_POSITION), "1 / 11");
    view.event(BUTTON_KEYCONFIG_ROW1 + 4);
    assert_eq!(view.screen.cursor(), 4);
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    view.named("keyconfig_row5");
    assert!(view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    view.named("keyconfig_cancel");
    view.event(BUTTON_KEYCONFIG_ROW1_MIDI + 2);
    assert_eq!(view.screen.cursor(), 2);
    assert!(view.is(OPTION_KEYCONFIG_WAITING_KEYBOARD + 3));
    assert!(!view.is_named("keyconfig_waiting_slot1"));
    view.named("keyconfig_cancel");
    view.event(BUTTON_KEYCONFIG_ROW1_CONTROLLER2);
    view.event(BUTTON_KEYCONFIG_ROW1 + 12);
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(view.screen.cursor(), 2);

    // 24 KEYS DOUBLE has 54 rows and scrolls.
    view.mode(6);
    view.move_to(0);
    let first = |view: &KeyConfig| view.text(STRING_KEYCONFIG_ROW1_LABEL);
    for _ in 0..20 {
        view.step(BUTTON_KEYCONFIG_CURSOR, 1);
    }
    assert!(view.is(OPTION_KEYCONFIG_ROW1_SELECTED + 15));
    assert_eq!(first(&view), "1P-F1");
    view.step(BUTTON_KEYCONFIG_CURSOR, -1);
    view.step(BUTTON_KEYCONFIG_CURSOR, -1);
    assert_eq!(first(&view), "1P-F1", "the list keeps its position");
    assert!(view.is(OPTION_KEYCONFIG_ROW1_SELECTED + 13));
    view.move_to(53);
    assert_eq!(view.text(STRING_KEYCONFIG_ROW1_LABEL + 15), "SELECT");
    assert_eq!(view.text(STRING_KEYCONFIG_POSITION), "54 / 54");

    // The key view does not scroll.
    assert!(view.is(OPTION_KEYCONFIG_KEY1 + 53) && !view.is_named("keyconfig_key55"));
    assert!(view.is_named("keyconfig_key54_selected"));
    assert_eq!(view.text_named("keyconfig_key1_label"), "1P-C1");
    view.mode(1);
    assert_eq!(view.screen.cursor(), 0);
    assert_eq!(view.text_named("keyconfig_key3_keyboard"), "X");
    assert_eq!(view.text(STRING_KEYCONFIG_KEY1_LABEL + 11), "");
    view.event(BUTTON_KEYCONFIG_KEY1 + 7);
    view.event(BUTTON_KEYCONFIG_KEY1 + 11);
    assert_eq!(view.screen.cursor(), 7);
    view.named("keyconfig_key8");
    assert!(view.is(OPTION_KEYCONFIG_KEY1_WAITING + 7));
    view.event(BUTTON_KEYCONFIG_KEY1 + 2);
    assert_eq!(view.screen.cursor(), 7);
    view.event(BUTTON_KEYCONFIG_CANCEL);
    view.named("keyconfig_key2_controller1");
    assert!(view.is(OPTION_KEYCONFIG_WAITING_KEYBOARD + 1));
    assert_eq!(view.screen.cursor(), 1);
}

#[test]
fn keyboard_assignments() {
    let mut view = KeyConfig::new();
    view.world.main.player.id = Some("test".into());
    view.mode(1);
    let status = |view: &KeyConfig| view.text(STRING_KEYCONFIG_STATUS);
    // The key that started the capture is not assigned.
    view.press(keys::ENTER);
    assert!(view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    view.press(keys::F1);
    assert_eq!(
        status(&view),
        "Already used by a shortcut: Toggle FPS display"
    );
    view.press(keys::UP);
    assert_eq!(status(&view), "This key is reserved: UP");
    assert!(view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    view.press(keys::NUM_2);
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(view.text(40), "2");
    assert_eq!(view.screen.cursor(), 0, "a rejected Up does not move later");

    view.move_to(1);
    view.press(keys::ENTER);
    view.press(keys::NUM_2);
    assert_eq!(
        status(&view),
        "This number is already assigned to another lane"
    );
    view.press(keys::ESCAPE);
    assert_eq!(status(&view), "Assignment cancelled");
    assert_eq!(view.world.next_state(), None, "Esc only cancels");

    // START and SELECT keep a keyboard key, since the game cannot be left without them.
    view.move_to(9);
    view.press(keys::FORWARD_DEL);
    assert_eq!(view.text(40), "Q");
    view.move_to(1);
    view.press(keys::FORWARD_DEL);
    assert_eq!(view.text(40), "");
    view.press(keys::NUM_7);
    assert_eq!(view.text(40), "S");
    view.press(keys::NUM_1);
    assert_eq!(view.text(STRING_KEYCONFIG_MUSICSELECT_INPUT), "9 KEYS");

    view.press(keys::ESCAPE);
    assert_eq!(view.world.next_state(), Some(MainStateType::MusicSelect));
    let config = &view.world.main.config;
    let file = std::path::Path::new(&config.playerpath).join("test/config_player.json");
    assert!(file.is_file(), "leaving the screen saves the settings");
}

#[test]
fn other_devices_replace_the_keyboard_key() {
    let mut view = KeyConfig::new();
    view.mode(1);
    view.world.main.devices.just_moved_mouse_scratch.push(1);
    view.frame();
    assert_eq!(view.text(40), "Z", "nothing is captured yet");
    view.event(BUTTON_KEYCONFIG_ASSIGN);
    view.world.main.devices.just_moved_mouse_scratch.push(1);
    view.frame();
    assert_eq!(view.text(40), "MOUSE LEFT");
    view.event(153);
    view.press(keys::A);
    assert!(view.is(OPTION_KEYCONFIG_WAITING_INPUT), "only MIDI counts");
    view.world
        .main
        .devices
        .just_pressed_midi
        .push(MidiInput::note(60));
    view.frame();
    assert_eq!(
        (view.text(40), view.text(43)),
        ("".into(), "NOTE 60".into())
    );

    // A controller connected later is bound to the free side.
    view.connect(&["Pad"]);
    view.event(BUTTON_KEYCONFIG_ASSIGN);
    view.press_button(0, 6);
    assert_eq!(view.text(43), "");
    assert_eq!(view.text(STRING_KEYCONFIG_CONTROLLER1), "Pad");
    let assigned = |view: &KeyConfig| view.text(41);
    let first = assigned(&view);
    assert!(!first.is_empty());
    assert!(
        view.text(STRING_KEYCONFIG_STATUS)
            .ends_with("Assigned to Controller 1")
    );

    // Other devices must be selected first.
    view.connect(&["Pad", "Pad-2"]);
    view.event(BUTTON_KEYCONFIG_ASSIGN);
    view.press_button(1, 7);
    assert!(view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(assigned(&view), first);
    assert!(
        view.text(STRING_KEYCONFIG_STATUS)
            .ends_with("Device not selected")
    );
    view.press(keys::ESCAPE);
    view.press(keys::NUM_4);
    assert!(view.is(OPTION_KEYCONFIG_DEVICE_SELECTING));
    view.press_button(1, 7);
    assert_eq!(view.text(STRING_KEYCONFIG_CONTROLLER1), "Pad-2");
    assert_eq!(assigned(&view), first, "the button only selects the device");
    view.press(keys::NUM_2);
    assert_eq!(view.text(STRING_KEYCONFIG_CONTROLLER1), "Pad");
}

#[test]
fn controller_slots_of_double_play() {
    let mut view = KeyConfig::new();
    view.connect(&["A", "B"]);
    view.mode(4);
    assert_eq!(view.text(STRING_KEYCONFIG_CONTROLLER2), "B");
    view.event(152);
    view.press_button(0, 3);
    assert!(
        view.text(STRING_KEYCONFIG_STATUS)
            .ends_with("Not Controller 2")
    );
    view.press_button(1, 3);
    let config = view.world.main.player.play_config(Mode::Beat14K);
    let keys: Vec<_> = { config.controller().iter() }
        .map(|config: &ControllerConfig| config.keys[0])
        .collect();
    assert_eq!(keys, [-1, 3]);
    assert_eq!(config.keyboard.keys[0], -1);
}

#[test]
fn independent_sides_follow_their_mode() {
    let mut world = World::new();
    world.main.player.set_independent_play_sides(true);
    let mut view = KeyConfig::enter(world);
    let mut names = Vec::new();
    for _ in 0..10 {
        names.push(view.text(STRING_KEYCONFIG_MODE));
        view.press(keys::RIGHT);
    }
    let order = "5 KEYS,5 KEYS (2P),7 KEYS,7 KEYS (2P),9 KEYS,10 KEYS,14 KEYS,24 KEYS,24 KEYS (2P),24 KEYS DOUBLE";
    assert_eq!(names.join(","), order);
    for _ in 0..3 {
        view.press(keys::RIGHT);
    }
    assert!(view.is(OPTION_KEYCONFIG_2P_SIDE));
    assert_eq!((view.image(101), view.image(121)), (HIDDEN, 1));
    view.press(keys::ENTER);
    view.press(keys::A);
    let player = &view.world.main.player;
    let key = |side| player.play_input(Mode::Beat7K, side).keyboard.keys[0];
    assert_eq!((key(PlaySide::P1), key(PlaySide::P2)), (keys::Z, keys::A));
}

#[test]
fn edits_shortcuts() {
    let mut view = KeyConfig::new();
    let shortcuts = KeyboardShortcut::ALL;
    let binding = |view: &KeyConfig, action| view.world.main.player.shortcut_binding(action);
    assert!(!view.is(OPTION_KEYCONFIG_SHORTCUT_EDITOR));
    assert!(!view.is(OPTION_KEYCONFIG_SHORTCUT_ROW1));
    view.event(BUTTON_KEYCONFIG_SHORTCUT_ASSIGN);
    assert!(!view.is(OPTION_KEYCONFIG_SHORTCUT_CAPTURING));

    view.press(keys::NUM_0);
    assert!(view.is_named("keyconfig_shortcut_editor"));
    view.event(BUTTON_KEYCONFIG_ASSIGN);
    view.named("keyassign1");
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT));
    assert_eq!(
        view.text(STRING_KEYCONFIG_SHORTCUT_ROW1_LABEL),
        shortcuts[0].label()
    );
    assert_eq!(view.text_named("keyconfig_shortcut1_binding"), "0");
    assert_eq!(
        view.text(STRING_KEYCONFIG_SHORTCUT_ROW1_SCOPE + 1),
        "Music Select"
    );
    assert_eq!(view.text(STRING_KEYCONFIG_SHORTCUT_POSITION), "1 / 32");
    assert!(view.is(OPTION_KEYCONFIG_SHORTCUT_ROW1_SELECTED));
    view.event(BUTTON_KEYCONFIG_SHORTCUT_ROW1 + 2);
    assert!(!view.is(OPTION_KEYCONFIG_SHORTCUT_CAPTURING));
    view.event(BUTTON_KEYCONFIG_SHORTCUT_DISABLE);
    assert_eq!(binding(&view, shortcuts[2]), KeyboardShortcut::DISABLED);
    assert_eq!(view.text_named("keyconfig_shortcut3_binding"), "Disabled");
    view.event(BUTTON_KEYCONFIG_SHORTCUT_DEFAULT);
    assert_eq!(binding(&view, shortcuts[2]), shortcuts[2].default_binding());

    view.named("keyconfig_shortcut3");
    assert!(view.is(OPTION_KEYCONFIG_SHORTCUT_CAPTURING));
    view.step(BUTTON_KEYCONFIG_SHORTCUT_CURSOR, 1);
    assert_eq!(view.text(STRING_KEYCONFIG_SHORTCUT_POSITION), "3 / 32");
    let status = |view: &KeyConfig| view.text(STRING_KEYCONFIG_SHORTCUT_STATUS);
    view.press(keys::NUM_1);
    assert_eq!(status(&view), "Already assigned: Change mode filter");
    view.press(keys::Z);
    assert_eq!(
        status(&view),
        "Already used by a keyboard layout in this screen"
    );
    view.press(keys::ENTER);
    assert_eq!(status(&view), "This key is reserved");
    view.world.main.input.modifiers = MASK_CTRL | MASK_SHIFT;
    view.set_key(keys::CONTROL_LEFT, true);
    view.press(keys::P);
    view.set_key(keys::CONTROL_LEFT, false);
    view.world.main.input.modifiers = 0;
    assert_eq!(status(&view), "Shortcut updated");
    assert_eq!(
        binding(&view, shortcuts[2]),
        chord(keys::P, MASK_CTRL | MASK_SHIFT)
    );
    assert_eq!(
        view.text_named("keyconfig_shortcut3_binding"),
        "Ctrl+Shift+P"
    );

    // Closing cancels a capture first.
    view.named("keyconfig_shortcut3");
    view.event(BUTTON_KEYCONFIG_SHORTCUT_CLOSE);
    assert!(!view.is(OPTION_KEYCONFIG_SHORTCUT_CAPTURING));
    assert!(view.is(OPTION_KEYCONFIG_SHORTCUT_EDITOR));
    for _ in 0..12 {
        view.press(keys::DOWN);
    }
    assert_eq!(view.text(STRING_KEYCONFIG_SHORTCUT_POSITION), "15 / 32");
    assert!(view.is(OPTION_KEYCONFIG_SHORTCUT_ROW1_SELECTED + 9));
    assert_eq!(
        view.text(STRING_KEYCONFIG_SHORTCUT_ROW1_LABEL),
        shortcuts[5].label()
    );
    view.press(keys::RIGHT);
    assert_eq!(binding(&view, shortcuts[2]), shortcuts[2].default_binding());

    // Skins without the editor are hidden while the screen draws it itself.
    view.use_skin(false, false);
    assert!(!view.screen.draws_skin(&view.world.main));
    view.use_skin(false, true);
    assert!(view.screen.draws_skin(&view.world.main));

    // A shortcut remapped here works as soon as the editor is closed.
    let main = &mut view.world.main;
    assert!(!main.input.shortcuts.owns(keys::F1));
    view.press(keys::ESCAPE);
    assert!(!view.is(OPTION_KEYCONFIG_SHORTCUT_EDITOR));
    assert!(view.world.main.input.shortcuts.owns(keys::F1));
    assert_eq!(view.world.next_state(), None);
}

/// An LR2 CSV skin shaped like RED_BELT: keys shown only while panel 7 is closed (-27), a TEST PLAY
/// button made of overlapping buttons, and a panel-0 button that closes the panel.
#[test]
fn lr2_test_panel() {
    let theme = tempfile::tempdir().unwrap();
    image::RgbaImage::from_pixel(46, 4, image::Rgba([255; 4]))
        .save(theme.path().join("a.png"))
        .unwrap();
    let button = |kind: i32, frames: i32, panel: i32, plus: i32, x: i32, option: i32| {
        format!(
            "#SRC_BUTTON,0,0,0,0,46,4,{frames},1,0,0,{kind},1,{panel},{plus}\n\
             #DST_BUTTON,0,0,{x},0,46,20,0,255,255,255,255,0,0,0,0,0,0,{option},0,0\n"
        )
    };
    let csv = [
        "#INFORMATION,8,test,test\n#IMAGE,LR2files\\Theme\\a.png\n".to_owned(),
        button(101, 2, 0, 0, 0, -27),
        button(102, 2, 0, 0, 50, -27),
        button(140, 23, 0, 2, 100, 400),
        button(140, 23, 0, 1, 150, 400),
        button(7, 1, 0, 0, 200, -27),
        button(101, 1, 0, 0, 200, 0),
        button(140, 1, 0, 2, 200, 400),
        button(7, 1, 0, 0, 250, 0),
        button(102, 2, -1, 0, 300, 0),
    ];
    let path = theme.path().join("keyconfig.lr2skin");
    fs::write(&path, csv.concat()).unwrap();

    let mut view = KeyConfig::new();
    view.world.main.config.skinpath = theme.path().to_string_lossy().into_owned();
    view.world.main.config.resolution = Resolution::Sd;
    let mut skin = skin::load(
        &path,
        SkinType::KeyConfig,
        &Property::default(),
        view.state(),
    )
    .unwrap();
    assert_eq!(
        skin.state.key_config,
        Some(KeyConfigSkinState {
            is_lr2_layout: true,
            draws_screen: true,
            draws_shortcuts: false,
        })
    );
    view.world.main.skin = skin.state.clone();
    view.mode(1);
    view.move_to(4);
    skin.prepare(&mut StateMut {
        main: &mut view.world.main,
        screen: &mut view.screen,
    });
    assert_eq!(skin.objects().len(), 9, "objects with -27 survive loading");
    let mut click = |view: &mut KeyConfig, x: i32| {
        view.frame();
        let mut state = StateMut {
            main: &mut view.world.main,
            screen: &mut view.screen,
        };
        skin.prepare_objects(&mut state);
        skin.mouse_pressed(&mut state, 0, x + 3, 480 - 10);
    };

    click(&mut view, 100);
    assert_eq!(view.screen.cursor(), 3, "plus only 2 moves backwards");
    click(&mut view, 140);
    assert_eq!(
        view.screen.cursor(),
        2,
        "plus only 2 ignores the clicked half"
    );
    click(&mut view, 150);
    assert_eq!(view.screen.cursor(), 3, "plus only 1 moves forwards");
    click(&mut view, 0);
    assert_eq!(view.screen.cursor(), 0, "key button selects");
    view.move_to(3);

    click(&mut view, 200);
    assert_eq!(view.screen.panel_state(), 7, "the button below the others");
    assert_eq!(view.screen.cursor(), 3, "selection kept while it opens");
    let is_on = |view: &KeyConfig, id| view.world.main.timer.is_on(id);
    assert!(is_on(&view, TIMER_PANEL1_ON + 6));
    assert!(view.is(27) && !view.is(-27));
    click(&mut view, 300);
    view.event(BUTTON_KEYCONFIG_SLOT1);
    view.step(BUTTON_KEYCONFIG_MODE, 1);
    assert_eq!(
        view.screen.cursor(),
        3,
        "no editing while the panel is open"
    );
    assert!(!view.is(OPTION_KEYCONFIG_WAITING_INPUT) && view.is(400));

    let set = |view: &mut KeyConfig, key, pressed| {
        view.world.main.input.keys.set(beatoraja::input::KeyEvent {
            key,
            pressed,
            time: 1,
        });
    };
    set(&mut view, 0, true);
    set(&mut view, 8, true);
    view.frame();
    let (scratch, key1) = (TIMER_KEYON_1P_SCRATCH, TIMER_KEYON_1P_SCRATCH + 1);
    assert!(is_on(&view, scratch) && is_on(&view, key1) && !is_on(&view, key1 + 1));
    set(&mut view, 0, false);
    view.frame();
    assert!(!is_on(&view, key1) && is_on(&view, 121));

    click(&mut view, 250);
    assert_eq!(view.screen.panel_state(), 0, "panel-0 button closes it");
    assert!(is_on(&view, TIMER_PANEL1_OFF + 6) && !is_on(&view, TIMER_PANEL1_ON + 6));
    assert!(!is_on(&view, scratch));
    click(&mut view, 300);
    assert_eq!(view.screen.cursor(), 1, "panel -1 button works again");
}

#[test]
fn draws_text_without_a_skin() {
    #[derive(Default)]
    struct Count(usize);
    impl beatoraja::skin::object::Canvas for Count {
        fn draw(
            &mut self,
            _: &beatoraja::graphics::TextureRegion,
            _: beatoraja::graphics::Rectangle,
            _: Option<beatoraja::skin::object::Rotation>,
            _: &beatoraja::skin::object::Paint,
        ) {
            self.0 += 1;
        }
        fn push_clip(&mut self, _: beatoraja::graphics::Rectangle) -> bool {
            true
        }
        fn pop_clip(&mut self) {}
    }
    let mut view = KeyConfig::new();
    let font = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(&view.world.main.config.systemfontpath);
    view.world.main.config.systemfontpath = font.to_string_lossy().into_owned();
    let drawn = |view: &mut KeyConfig| {
        let mut canvas = Count::default();
        view.screen.draw_fallback(&mut view.world.main, &mut canvas);
        canvas.0
    };
    assert!(drawn(&mut view) > 100, "the keys");
    view.use_skin(false, false);
    assert_eq!(drawn(&mut view), 0);
    view.press(keys::NUM_0);
    assert!(drawn(&mut view) > 100, "the shortcuts");
    view.use_skin(false, true);
    assert_eq!(drawn(&mut view), 0);
}

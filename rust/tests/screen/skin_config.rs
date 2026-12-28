//! The skin configuration screen, driven through the skin's properties and events.
//! Ported from ConfigurationSkinCompatibilityTest and BrokenSkinHeaderTest.

use std::fs;
use std::path::{Path, PathBuf};

use beatoraja::configuration::SkinConfiguration;
use beatoraja::input::keyboard::{ControlKey, KeyboardShortcut, keyboard_shortcut};
use beatoraja::main_context::ConfigurationSkinState;
use beatoraja::main_state::{StateMut, StateRef};
use beatoraja::skin::property::{Event, float, string};
use beatoraja::skin::skin_property::*;
use beatoraja::skin::skin_property_mapper::skin_select_type_id;
use beatoraja::skin::{SkinConfig, SkinType};
use beatoraja::{MainStateType, PlaySide};

use crate::world::World;

struct SkinSettings {
    world: World,
    screen: SkinConfiguration,
}

impl SkinSettings {
    fn enter(mut world: World, root: &Path) -> Self {
        world.main.config.skinpath = root.to_string_lossy().into_owned();
        world.main.skin.configuration = Some(ConfigurationSkinState {
            property_count: 3,
            ..ConfigurationSkinState::default()
        });
        let mut screen = SkinConfiguration::new();
        world.enter(&mut screen);
        Self { world, screen }
    }

    fn state(&self) -> StateRef<'_> {
        StateRef {
            main: &self.world.main,
            screen: &self.screen,
        }
    }

    fn event(&mut self, id: i32, direction: i32) {
        let mut state = StateMut {
            main: &mut self.world.main,
            screen: &mut self.screen,
        };
        Event::from_id(id).exec(&mut state, direction, 0);
    }

    fn select(&mut self, kind: SkinType) {
        self.event(skin_select_type_id(kind), 0);
    }

    fn text(&self, id: i32) -> String {
        string::by_id(id).unwrap()(self.state())
    }

    fn item(&self, index: i32) -> (String, String) {
        (
            self.text(STRING_SKIN_CUSTOMIZE_CATEGORY1 + index),
            self.text(STRING_SKIN_CUSTOMIZE_ITEM1 + index),
        )
    }

    fn position(&self) -> f32 {
        float::by_id(7).unwrap()(self.state()).unwrap()
    }

    fn scroll(&mut self, amount: f32) {
        self.world.main.input.add_scroll(0.0, amount);
        self.world.frame(&mut self.screen, 16);
    }

    fn config(&mut self, kind: SkinType, side: PlaySide) -> SkinConfig {
        let config = self.world.main.player.skin_config(kind, side);
        config.cloned().unwrap()
    }

    fn name(&self) -> String {
        self.text(STRING_SKIN_NAME)
    }

    /// The names of all skins for the selected type.
    fn names(&mut self) -> Vec<String> {
        let mut names = Vec::new();
        loop {
            self.event(BUTTON_CHANGE_SKIN, 1);
            let name = self.name();
            if name.is_empty() || names.contains(&name) {
                return names;
            }
            names.push(name);
        }
    }
}

fn write(root: &Path, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, content).unwrap();
    path
}

fn json(kind: SkinType, name: &str, more: &str) -> String {
    format!(
        r#"{{"type": {}, "name": "{name}", "author": "someone", "w": 1280, "h": 720{more}}}"#,
        kind.id()
    )
}

#[test]
fn edits_the_settings_of_a_skin() {
    let root = tempfile::tempdir().unwrap();
    let more = r#", "property": [
            {"name": "Graph", "item": [{"name": "Off", "op": 900}, {"name": "On", "op": 901}], "def": "On"}
        ],
        "filepath": [{"name": "Background", "path": "bg/*.png", "def": "blue"}],
        "offset": [{"name": "Notes", "id": 40, "x": true, "h": true}]"#;
    let first = write(root.path(), "a/a.json", json(SkinType::Decide, "A", more));
    write(root.path(), "a/bg/blue.png", "");
    write(root.path(), "a/bg/red.png", "");
    write(root.path(), "b.json", json(SkinType::Decide, "B", ""));

    let mut world = World::new();
    world.main.player.id = Some("test".into());
    let player = &mut world.main.player;
    player.set_skin_config(SkinType::Decide, PlaySide::P1, None);
    let mut view = SkinSettings::enter(world, root.path());
    view.select(SkinType::Decide);
    assert_eq!(view.name(), "", "nothing was chosen before");
    assert_eq!(view.item(0), (String::new(), String::new()));

    view.event(BUTTON_CHANGE_SKIN, 0);
    assert_eq!(view.name(), "A");
    assert_eq!(view.item(0), ("Graph".into(), "On".into()));
    assert_eq!(view.item(1), ("Background".into(), "blue".into()));
    assert_eq!(view.item(2), ("Notes - x".into(), "0".into()));
    let config = view.config(SkinType::Decide, PlaySide::P1);
    assert_eq!(config.path.map(PathBuf::from), Some(first));
    assert_eq!(config.properties.option[0].value, 901, "defaults are saved");

    let customize = BUTTON_SKIN_CUSTOMIZE1;
    view.event(customize, 1);
    assert_eq!(view.item(0).1, "Random");
    view.event(customize, 1);
    assert_eq!(view.item(0).1, "Off");
    view.event(customize, -1);
    view.event(customize, -1);
    assert_eq!(view.item(0).1, "On");
    view.event(customize + 1, 1);
    view.event(customize + 2, -1);

    // Four items, three of them visible.
    assert_eq!(view.position(), 0.0);
    view.scroll(1.0);
    assert_eq!(view.position(), 1.0);
    assert_eq!(view.item(2), ("Notes - h".into(), "0".into()));
    assert_eq!(view.item(3), (String::new(), String::new()));
    view.scroll(5.0);
    assert_eq!(view.position(), 1.0);
    view.event(customize + 2, 1);
    view.scroll(-5.0);
    assert_eq!(view.position(), 0.0);

    let edited = view.config(SkinType::Decide, PlaySide::P1);
    let property = &edited.properties;
    assert_eq!(property.option[0].value, 901);
    assert_eq!(property.file[0].path.as_deref(), Some("red.png"));
    let offset = &property.offset[0];
    assert_eq!((offset.x, offset.y, offset.h), (-1, 0, 1));

    // Another skin starts afresh; going back restores the settings.
    view.event(BUTTON_CHANGE_SKIN, -1);
    assert_eq!(view.name(), "B");
    assert_eq!(view.item(0), (String::new(), String::new()));
    assert_eq!(view.position(), 0.0);
    view.event(BUTTON_CHANGE_SKIN, 1);
    assert_eq!(view.name(), "A");
    assert_eq!(view.config(SkinType::Decide, PlaySide::P1), edited);

    view.select(SkinType::Result);
    view.select(SkinType::Decide);
    assert_eq!(view.name(), "A", "the saved skin is found again");
    assert_eq!(view.item(1).1, "red");

    view.world.main.input.set_control(ControlKey::Escape, true);
    view.world.frame(&mut view.screen, 16);
    assert_eq!(view.world.next_state(), Some(MainStateType::MusicSelect));
    let player = Path::new(&view.world.main.config.playerpath);
    assert!(player.join("test/config_player.json").is_file());
}

#[test]
fn sides_have_their_own_skins() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "a.json", json(SkinType::Play7Keys, "A", ""));
    write(root.path(), "b.json", json(SkinType::Play7Keys, "B", ""));
    let mut world = World::new();
    world.main.player.set_independent_play_sides(true);
    let mut view = SkinSettings::enter(world, root.path());
    let switch = |view: &mut SkinSettings| {
        let main = &mut view.world.main;
        let shortcut = KeyboardShortcut::SwitchSkinSide;
        main.input.shortcuts.configure(
            &main.player,
            MainStateType::SkinConfig,
            |_| true,
            |_| false,
        );
        let binding = main.player.shortcut_binding(shortcut);
        let key = keyboard_shortcut::key(binding);
        let modifiers = keyboard_shortcut::modifiers(binding);
        main.input.shortcuts.poll(|_| false, 0, false);
        main.input
            .shortcuts
            .poll(|down| down == key, modifiers, false);
        view.world.frame(&mut view.screen, 16);
    };
    view.event(BUTTON_CHANGE_SKIN, 0);
    assert_eq!(view.name(), "A");
    switch(&mut view);
    assert_eq!(view.screen.side(), PlaySide::P2);
    view.event(BUTTON_CHANGE_SKIN, 0);
    view.event(BUTTON_CHANGE_SKIN, 1);
    assert_eq!(view.name(), "B");
    switch(&mut view);
    assert_eq!(
        (view.screen.side(), view.name()),
        (PlaySide::P1, "A".into())
    );
}

#[test]
fn broken_skins_do_not_hide_the_others() {
    let root = tempfile::tempdir().unwrap();
    let shift_jis = |text: &str| encoding_rs::SHIFT_JIS.encode(text).0.into_owned();
    write(
        root.path(),
        "utf8/utf8.lr2skin",
        "#INFORMATION,0,テストスキン 七鍵盤 表示用,作者\r\n#CUSTOMOPTION,スコアグラフ,900,左側,右側\r\n",
    );
    write(root.path(), "broken.json", "{");
    write(root.path(), "broken.luaskin", "return nil +");
    write(root.path(), "note.txt", "");
    write(
        root.path(),
        "good/good.LR2SKIN",
        shift_jis("#INFORMATION,0,良いスキン,作者\r\n"),
    );
    write(
        root.path(),
        "good/seven.lr2skin",
        "#INFORMATION,0,My 7Keys,a\r\n",
    );
    write(root.path(), "14.lr2skin", "#INFORMATION,2,Double,a\r\n");
    write(root.path(), "z.json", json(SkinType::Play7Keys, "Z", ""));

    let mut view = SkinSettings::enter(World::new(), root.path());
    view.select(SkinType::Play7Keys);
    let names = view.names();
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names.contains(&"良いスキン".into()) && names.contains(&"Z".into()));
    view.select(SkinType::Play5Keys);
    let names = view.names();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names.contains(&"良いスキン (7KEYS) ".into()));
    assert!(names.contains(&"My 7Keys".into()));
    view.select(SkinType::Play10Keys);
    assert_eq!(view.names(), ["Double (14KEYS) "]);
    view.select(SkinType::Play14Keys);
    assert_eq!(view.names(), ["Double"]);
}

/// The launcher saves the absolute path of a skin, while the screen finds it below a relative folder.
#[test]
fn a_skin_chosen_in_the_launcher_is_selected() {
    let saved = std::path::absolute("../skin/default/graderesult.json").unwrap();
    let mut world = World::new();
    let config = SkinConfig {
        path: Some(saved.to_string_lossy().into_owned()),
        ..SkinConfig::default()
    };
    let kind = SkinType::CourseResult;
    let player = &mut world.main.player;
    player.set_skin_config(kind, PlaySide::P1, Some(config));
    let mut view = SkinSettings::enter(world, Path::new("../skin"));
    view.select(kind);
    assert_eq!(
        view.screen.header().unwrap().path.file_name(),
        saved.file_name()
    );
}

#[test]
fn lists_the_default_skins() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../skin");
    let mut view = SkinSettings::enter(World::new(), &root);
    for kind in [
        SkinType::Play7Keys,
        SkinType::Play14Keys,
        SkinType::MusicSelect,
        SkinType::Decide,
        SkinType::Result,
        SkinType::KeyConfig,
        SkinType::SkinSelect,
    ] {
        view.select(kind);
        assert!(!view.names().is_empty(), "{kind:?}");
    }
}

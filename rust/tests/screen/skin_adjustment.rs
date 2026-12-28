use std::fs;
use std::path::PathBuf;

use beatoraja::input::keyboard::ControlKey;
use beatoraja::main_context::Request;
use beatoraja::main_controller::{Host, Launch, MainController};
use beatoraja::main_state::{PlayState, PlayView, Screen, StateRef};
use beatoraja::play::BmsPlayer;
use beatoraja::play::skin_adjustment::{self, SkinAdjustment};
use beatoraja::select::BarManager;
use beatoraja::skin::skin_config::{Property, SkinOffset};
use beatoraja::skin::skin_property::{OFFSET_ALL, OFFSET_NOTES_1P, TIMER_PLAY};
use beatoraja::skin::{Skin, SkinConfig, SkinType, skin_loader};
use beatoraja::{BmsPlayerMode, MainContext, MainStateType, PlaySide, PlayerConfig};

use crate::play::select;
use crate::world::{World, wait};

const KIND: SkinType = SkinType::Play7Keys;
const NOTES: usize = OFFSET_NOTES_1P as usize;
const ALL: usize = OFFSET_ALL as usize;

/// A 7 key skin whose extra offset exists only in "Main".
fn play_skin(name: &str, more: &str) -> String {
    format!(
        r#"{{"type": 0, "name": "{name}", "w": 1280, "h": 720,
        "property": [{{"name": "Layout", "item": [{{"name": "Old", "op": 900}}, {{"name": "New", "op": 901}}]}}],
        "filepath": [{{"name": "Notes", "path": "{name}/*.txt", "def": "red"}}],
        {more} "note": {{"id": "notes"}}, "destination": [{{"id": "notes", "offset": 30}}]}}"#
    )
}

struct Play {
    world: World,
    player: BmsPlayer,
    skin: Skin,
    root: tempfile::TempDir,
}

impl Play {
    fn new(mode: BmsPlayerMode) -> Self {
        Self::with(mode, |_| {})
    }

    fn with(mode: BmsPlayerMode, change: impl FnOnce(&mut Property)) -> Self {
        let root = tempfile::tempdir().unwrap();
        for name in ["Main", "Other"] {
            fs::create_dir(root.path().join(name)).unwrap();
            for file in ["blue.txt", "red.txt"] {
                fs::write(root.path().join(name).join(file), "").unwrap();
            }
        }
        let more = r#""offset": [{"name": "Extra", "id": 41, "x": true}],"#;
        fs::write(root.path().join("main.json"), play_skin("Main", more)).unwrap();
        fs::write(root.path().join("other.json"), play_skin("Other", "")).unwrap();
        fs::write(
            root.path().join("result.json"),
            r#"{"type": 7, "name": "R"}"#,
        )
        .unwrap();

        let mut world = World::new();
        world.main.config.skinpath = root.path().to_string_lossy().into_owned();
        let mut config = SkinConfig {
            path: Some(root.path().join("main.json").to_string_lossy().into_owned()),
            ..SkinConfig::default()
        };
        change(&mut config.properties);
        world
            .main
            .player
            .set_skin_config(KIND, PlaySide::P1, Some(config));
        world.main.player.set_skin_history(PlaySide::P1, Vec::new());
        select(&mut world, "one", mode);
        let mut player = BmsPlayer::new();
        let skin = enter(&mut world, &mut player);
        Self {
            world,
            player,
            skin,
            root,
        }
    }

    fn restart(&mut self) {
        self.player.shutdown(&mut self.world.main);
        self.skin = enter(&mut self.world, &mut self.player);
    }

    fn open(&mut self) -> SkinAdjustment {
        SkinAdjustment::open(&mut self.world.main, &self.player, &self.skin).unwrap()
    }

    fn change(&mut self, edit: &mut SkinAdjustment, offset: usize, axis: usize, delta: i32) {
        edit.change_offset(&mut self.world.main, &mut self.skin, offset, axis, delta);
    }

    fn finish(&mut self, edit: SkinAdjustment, saves: bool) {
        edit.finish(&mut self.world.main, Some(&mut self.skin), saves);
    }

    fn preview(&mut self, edit: &mut SkinAdjustment) -> bool {
        edit.preview(&mut self.world.main, &mut self.player, &mut self.skin)
    }

    fn config(&mut self) -> &mut SkinConfig {
        let player = &mut self.world.main.player;
        player.skin_config(KIND, PlaySide::P1).unwrap()
    }

    fn property(&mut self) -> &mut Property {
        &mut self.config().properties
    }

    fn live(&self, id: usize) -> [f32; 4] {
        let offset = &self.world.main.offsets[id];
        [offset.x, offset.y, offset.w, offset.h]
    }

    fn chosen(&self) -> (i32, &str) {
        let header = &self.skin.header;
        let file = header.files[0].selected.as_deref();
        (header.options[0].selected_option(), file.unwrap_or(""))
    }
}

fn enter(world: &mut World, player: &mut BmsPlayer) -> Skin {
    let main = &mut world.main;
    main.timer.restart();
    player.create(main);
    let mut skin = skin_loader::load_for(main, player, KIND).unwrap();
    skin_loader::start(&mut skin, main, player);
    player.prepare(main);
    let resource = &main.resource;
    wait("the sounds", || resource.media_load_finished());
    skin
}

fn selection(property: &Property) -> Option<(Vec<i32>, Vec<String>)> {
    let pending = property.pending_selection()?;
    let options = pending.options.iter().map(|option| option.value);
    let files = pending.files.iter().map(|file| file.path.clone().unwrap());
    Some((options.collect(), files.collect()))
}

#[test]
fn only_practice_and_autoplay_can_be_adjusted() {
    for (mode, is_allowed) in [
        (BmsPlayerMode::PRACTICE, true),
        (BmsPlayerMode::AUTOPLAY, true),
        (BmsPlayerMode::PLAY, false),
        (BmsPlayerMode::REPLAY_1, false),
    ] {
        assert_eq!(skin_adjustment::allows(mode), is_allowed);
    }
    let mut play = Play::new(BmsPlayerMode::PLAY);
    assert!(!skin_adjustment::can_adjust(&play.world.main, &play.player));
    let mut play_mode = |mode| {
        play.world.main.resource.play_mode = Some(mode);
        let edit = SkinAdjustment::open(&mut play.world.main, &play.player, &play.skin);
        edit.map(|edit| edit.can_preview)
    };
    assert_eq!(play_mode(BmsPlayerMode::AUTOPLAY), Some(false));
    assert_eq!(play_mode(BmsPlayerMode::PLAY), None);

    // The settings of a default skin used instead are not those of the player.
    let mut play = Play::new(BmsPlayerMode::PRACTICE);
    play.world.main.skin.play.as_mut().unwrap().settings = None;
    assert!(!skin_adjustment::can_adjust(&play.world.main, &play.player));
}

#[test]
fn offsets_change_at_once_and_are_kept_only_when_saved() {
    let mut play = Play::new(BmsPlayerMode::PRACTICE);
    play.world.main.player.id = Some("test".into());
    let mut edit = play.open();
    assert_eq!(edit.offsets.len(), 2);
    let axes = |edit: &SkinAdjustment, index: usize| {
        let axes = edit.offsets[index].axes();
        axes.map(|(axis, _)| axis).collect::<Vec<_>>()
    };
    assert_eq!(
        (axes(&edit, 0), axes(&edit, 1)),
        (vec![3], vec![0, 1, 2, 3])
    );
    play.change(&mut edit, 0, 0, 10);
    play.change(&mut edit, 0, 3, -20);
    play.change(&mut edit, 1, 0, 8);
    edit.step_choice(0, 1);
    edit.step_choice(1, -1);
    assert_eq!(play.live(NOTES), [0.0, 0.0, 0.0, -20.0]);
    assert_eq!(play.live(ALL), [8.0, 0.0, 0.0, 0.0]);
    assert!(play.property().offset.is_empty());
    play.finish(edit, false);
    assert_eq!((play.live(NOTES), play.live(ALL)), ([0.0; 4], [0.0; 4]));
    assert_eq!(selection(play.property()), None);

    let mut edit = play.open();
    edit.step_choice(0, 1);
    edit.step_choice(1, -1);
    play.change(&mut edit, 0, 3, 15);
    play.change(&mut edit, 1, 2, 300);
    play.change(&mut edit, 1, 1, i32::MAX);
    play.finish(edit, true);
    let expected = Some((vec![901], vec!["blue.txt".to_owned()]));
    let path = play.world.main.config.playerpath.clone();
    let backend = play.world.main.config.controller_backend;
    let mut saved = PlayerConfig::read(&path, "test", backend).unwrap();
    let saved = &saved.skin_config(KIND, PlaySide::P1).unwrap().properties;
    let name = |offset: &SkinOffset| offset.name.clone().unwrap();
    assert_eq!(name(&saved.offset[0]), "Notes offset");
    assert_eq!(saved.offset[0].h, 15);
    assert_eq!(name(&saved.offset[1]), "All offset(%)");
    assert_eq!((saved.offset[1].w, saved.offset[1].y), (300, 9999));
    assert!(saved.option.is_empty() && saved.file.is_empty());
    assert_eq!(selection(saved), expected);

    // The next adjustment starts from the choices that wait for the next play.
    let mut edit = play.open();
    assert_eq!(edit.choices[0].value(), "New");
    assert_eq!(edit.choices[1].value(), "blue.txt");
    edit.step_choice(1, 1);
    play.finish(edit, false);
    assert_eq!(selection(play.property()), expected);
    assert_eq!(play.live(NOTES)[3], 15.0);
}

#[test]
fn the_whole_skin_moves_while_it_is_adjusted() {
    let mut play = Play::new(BmsPlayerMode::AUTOPLAY);
    let x = |play: &mut Play| {
        let main = &play.world.main;
        let screen = &play.player;
        play.skin.transform(StateRef { main, screen }).x
    };
    assert_eq!(x(&mut play), 0.0);
    let mut edit = play.open();
    play.change(&mut edit, 1, 0, 10);
    assert_eq!(x(&mut play), play.skin.width / 10.0);
    play.finish(edit, false);
    assert_eq!(x(&mut play), 0.0);
}

#[test]
fn saved_choices_are_used_by_the_next_play() {
    let mut play = Play::new(BmsPlayerMode::AUTOPLAY);
    assert_eq!(play.chosen(), (900, ""));
    let mut edit = play.open();
    edit.step_choice(0, 1);
    edit.step_choice(1, -1);
    play.finish(edit, true);
    assert_eq!(play.chosen(), (900, ""));
    // A normal play leaves them for later.
    play.world.main.resource.play_mode = Some(BmsPlayerMode::PLAY);
    play.restart();
    assert_eq!(play.chosen().0, 900);
    play.world.main.resource.play_mode = Some(BmsPlayerMode::AUTOPLAY);
    play.restart();
    assert_eq!(play.chosen(), (901, "blue.txt"));
    assert_eq!(selection(play.property()), None);
    assert_eq!(play.property().option[0].value, 901);

    // Choices that no longer exist are dropped, and the skin loads as before.
    let mut edit = play.open();
    edit.step_choice(1, 1);
    play.finish(edit, true);
    fs::remove_file(play.root.path().join("Main/red.txt")).unwrap();
    play.restart();
    assert_eq!(play.chosen(), (901, "blue.txt"));
    assert_eq!(selection(play.property()), None);
}

#[test]
fn practice_shows_the_changed_skin_at_once() {
    let mut play = Play::new(BmsPlayerMode::PRACTICE);
    play.world.frame(&mut play.player, 10);
    let mut edit = play.open();
    assert!(edit.can_preview);
    edit.step_choice(0, 1);
    play.change(&mut edit, 0, 3, 7);
    assert!(play.preview(&mut edit));
    assert_eq!(play.chosen().0, 901);
    assert_eq!(play.live(NOTES)[3], 7.0);
    assert_eq!(play.property().offset[0].h, 7);
    assert_eq!(play.property().option[0].value, 901);
    assert_eq!(play.property().required_selection, None);
    assert_eq!(selection(play.property()), None);

    // A broken skin changes nothing.
    let mut edit = play.open();
    edit.step_choice(0, 1);
    let config = play.config().clone();
    fs::write(play.root.path().join("main.json"), "{").unwrap();
    assert!(!play.preview(&mut edit));
    assert_eq!(edit.status, "Preview failed. Previous skin kept.");
    assert_eq!((play.config().clone(), play.chosen().0), (config, 901));
    play.finish(edit, false);

    // The practice still starts.
    play.world
        .main
        .input
        .keys
        .change(beatoraja::input::KeyEvent {
            key: 0,
            pressed: true,
            time: 0,
        });
    for _ in 0..200 {
        play.world.frame(&mut play.player, 10);
    }
    assert!(play.world.main.timer.is_on(TIMER_PLAY));
    let edit = play.open();
    assert!(!edit.can_preview);
}

#[test]
fn practice_switches_to_another_skin() {
    let extra = SkinOffset {
        name: Some("Extra".into()),
        x: 5,
        ..SkinOffset::default()
    };
    let mut play = Play::with(BmsPlayerMode::PRACTICE, |main| main.offset.push(extra));
    assert_eq!(play.live(41)[0], 5.0);
    let mut edit = play.open();
    assert_eq!(edit.skin_name(), "Main");
    edit.step_skin(&play.world.main, 1);
    assert_eq!(
        (&*edit.skin_name(), edit.is_current_skin()),
        ("Other", false)
    );
    edit.step_skin(&play.world.main, 1);
    assert_eq!((&*edit.skin_name(), edit.status), ("Main", ""));
    edit.step_skin(&play.world.main, -1);
    assert!(play.preview(&mut edit));
    assert_eq!(play.skin.header.name, "Other");
    assert_eq!(play.live(41)[0], 0.0);
    assert!(play.config().path.as_ref().unwrap().ends_with("other.json"));

    // The settings of the first skin come back with it.
    let history = play.world.main.player.skin_history(PlaySide::P1);
    let paths = history
        .iter()
        .map(|skin| PathBuf::from(skin.path.as_ref().unwrap()));
    let names: Vec<_> = paths
        .map(|path| path.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["other.json", "main.json"]);
    let mut edit = play.open();
    edit.step_skin(&play.world.main, 1);
    assert!(play.preview(&mut edit));
    assert_eq!((&*play.skin.header.name, play.live(41)[0]), ("Main", 5.0));
    assert_eq!(play.world.main.player.skin_history(PlaySide::P1).len(), 2);
}

#[test]
fn keys_for_the_panel_do_not_change_the_practice() {
    let mut play = Play::new(BmsPlayerMode::PRACTICE);
    play.world.frame(&mut play.player, 10);
    let before = play.player.practice().property.starttime;
    for (is_overlay, is_changed) in [(true, false), (false, true)] {
        play.world.main.devices.is_overlay = is_overlay;
        play.world.main.input.set_control(ControlKey::Right, true);
        play.world.frame(&mut play.player, 10);
        play.world.main.input.set_control(ControlKey::Right, false);
        play.world.frame(&mut play.player, 10);
        let time = play.player.practice().property.starttime;
        assert_eq!(time != before, is_changed);
    }
}

fn lr2_play(root: &std::path::Path, property: &mut Property) -> bool {
    let path = root.join("play.lr2skin");
    fs::write(
        &path,
        "#INFORMATION,0,Play,Test\n#DST_NOTE,0,0,0,440,12,10,0,255,255,255,255,0,0,0,0,0,0,0,0,0,\n",
    )
    .unwrap();
    let mut world = World::new();
    world.main.config.skinpath = root.to_string_lossy().into_owned();
    let player = BmsPlayer::new();
    let (main, screen) = (&world.main, &player);
    let state = StateRef { main, screen };
    let mut skin = beatoraja::skin::load(&path, KIND, property, state).unwrap();
    let is_moved = skin_adjustment::migrate_legacy(&mut skin, property, &path.to_string_lossy());
    if is_moved {
        assert_eq!(skin.offsets[&OFFSET_NOTES_1P], property.offset[0]);
    }
    is_moved
}

#[test]
fn an_old_note_adjustment_moves_to_the_offset_if_it_looks_the_same() {
    let root = tempfile::tempdir().unwrap();
    for (center, adjustment, is_moved) in [
        (5, [0, 0, 0, 6], true),
        (0, [0, 0, 0, 6], false),
        // The skin does not let the width change.
        (5, [0, 0, 3, 6], false),
        (5, [0, 0, 0, -200], false),
    ] {
        let mut property = Property::default();
        property.set_notes_offset_center(center);
        property.set_note_adjustment(Some(&adjustment));
        assert_eq!(
            lr2_play(root.path(), &mut property),
            is_moved,
            "{adjustment:?}"
        );
        assert_eq!(property.has_legacy_note_adjustment(), !is_moved);
        let height = property.offset.first().map(|offset| offset.h);
        assert_eq!(height, is_moved.then_some(6));
    }
}

#[derive(Default)]
struct PanelHost {
    skin: Option<Skin>,
    panel: Option<SkinAdjustment>,
    opens: bool,
    closes: bool,
}

impl Host for PanelHost {
    fn load_skin(&mut self, main: &mut MainContext, screen: &mut dyn Screen, kind: SkinType) {
        if let Some(panel) = self.panel.take() {
            panel.finish(main, None, false);
        }
        self.skin = skin_loader::load_for(main, &*screen, kind);
        if let Some(skin) = &mut self.skin {
            skin_loader::start(skin, main, screen);
        }
    }

    fn draw(&mut self, main: &mut MainContext, screen: &mut dyn Screen) {
        if std::mem::take(&mut self.opens) {
            self.panel = SkinAdjustment::open(main, &*screen, self.skin.as_ref().unwrap());
        }
        if std::mem::take(&mut self.closes) {
            let panel = self.panel.take().unwrap();
            panel.finish(main, self.skin.as_mut(), false);
        }
    }

    fn is_blocking_input(&self) -> bool {
        self.panel.is_some()
    }

    fn handle(&mut self, _: &mut MainContext, _: Request) {}
}

#[test]
fn escape_closes_the_panel_without_leaving_the_practice() {
    let play = Play::new(BmsPlayerMode::PRACTICE);
    let _root = play.root;
    let (main, _files, clock) = play.world.into_parts();
    let songs = main.database().songs_by("title", "one");
    let chart = PathBuf::from(songs[0].path().unwrap());
    let launch = Launch {
        chart: Some((chart, BmsPlayerMode::PRACTICE)),
        ..Launch::default()
    };
    let mut game = MainController::new(main, PanelHost::default(), BarManager::new(), &launch);
    let frame = |game: &mut MainController<PanelHost>| {
        clock.fetch_add(20_000_000, std::sync::atomic::Ordering::Relaxed);
        game.frame(game.main.now + 20);
    };
    let state = |game: &mut MainController<PanelHost>| {
        let (_, screen) = game.current().unwrap();
        screen.play().unwrap().state()
    };
    frame(&mut game);
    game.host.opens = true;
    frame(&mut game);
    assert!(game.host.is_blocking_input());
    game.host.closes = true;
    game.main.input.set_control(ControlKey::Escape, true);
    frame(&mut game);
    assert!(!game.host.is_blocking_input());
    assert_eq!(state(&mut game), PlayState::Practice);
    frame(&mut game);
    assert_eq!(state(&mut game), PlayState::Practice);
    game.main.input.set_control(ControlKey::Escape, false);
    game.main.input.set_control(ControlKey::Escape, true);
    frame(&mut game);
    assert_eq!(state(&mut game), PlayState::PracticeFinished);
    game.main.input.set_control(ControlKey::Escape, false);

    // Leaving with an open panel restores the offsets.
    game.change_state(MainStateType::Play);
    game.host.opens = true;
    frame(&mut game);
    let panel = game.host.panel.as_mut().unwrap();
    let skin = game.host.skin.as_mut().unwrap();
    panel.change_offset(&mut game.main, skin, 0, 3, 9);
    assert_eq!(game.main.offsets[NOTES].h, 9.0);
    game.change_state(MainStateType::Play);
    assert!(!game.host.is_blocking_input());
    assert_eq!(game.main.offsets[NOTES].h, 0.0);
}

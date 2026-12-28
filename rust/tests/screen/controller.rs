use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use beatoraja::input::KeyEvent;
use beatoraja::input::keyboard::{ControlKey, KeyboardShortcut, keyboard_shortcut};
use beatoraja::ir::review_editor::ReviewEditor;
use beatoraja::main_context::{PlaySkinState, Request, SkinState};
use beatoraja::main_controller::{Host, Launch, MainController};
use beatoraja::main_state::Screen;
use beatoraja::select::BarManager;
use beatoraja::select::bar::DirectoryBar;
use beatoraja::skin::SkinType;
use beatoraja::stream::SongRequests;
use beatoraja::system_sound_manager::SystemSoundManager;
use beatoraja::{BmsPlayerMode, MainContext, MainStateType};
use tempfile::TempDir;

use crate::preview_music::TrackedAudio;
use crate::world::{World, wait};

#[derive(Default)]
struct Recorder {
    skins: Vec<SkinType>,
    has_exited: bool,
    review: Option<ReviewEditor>,
}

impl Host for Recorder {
    fn load_skin(&mut self, main: &mut MainContext, _screen: &mut dyn Screen, kind: SkinType) {
        self.skins.push(kind);
        if self.review.take().is_some() {
            main.hold_input(false);
        }
        main.skin = SkinState {
            scene: 200,
            fadeout: 100,
            play: Some(PlaySkinState {
                judge_regions: 1,
                note_expansion_rate: [100, 100],
                ..PlaySkinState::default()
            }),
            ..SkinState::default()
        };
    }

    fn is_blocking_input(&self) -> bool {
        self.review.is_some()
    }

    fn open_review(&mut self, main: &mut MainContext, editor: ReviewEditor) {
        main.hold_input(true);
        self.review = Some(editor);
    }

    fn handle(&mut self, _main: &mut MainContext, request: Request) {
        self.has_exited |= matches!(request, Request::Exit);
    }
}

struct Game {
    controller: MainController<Recorder>,
    root: TempDir,
    clock: Arc<AtomicI64>,
}

impl Game {
    fn new(launch: &Launch, change: impl FnOnce(&mut MainContext)) -> Self {
        Self::with_world(World::new(), launch, change)
    }

    fn with_world(
        mut world: World,
        launch: &Launch,
        change: impl FnOnce(&mut MainContext),
    ) -> Self {
        change(&mut world.main);
        let mut bars = BarManager::new();
        let songs = world.main.database().songs_by("title", "one");
        let folder = DirectoryBar::hash("songs", songs);
        bars.set_append_directory("songs", folder.into());
        let (main, root, clock) = world.into_parts();
        let controller = MainController::new(main, Recorder::default(), bars, launch);
        Self {
            controller,
            root,
            clock,
        }
    }

    fn frame(&mut self, ms: i64) {
        let now = self.controller.main.now + ms;
        self.clock.fetch_add(ms * 1_000_000, Ordering::Relaxed);
        self.controller.frame(now);
    }

    fn run_until(&mut self, state: MainStateType) {
        for _ in 0..3000 {
            if self.controller.current_kind() == Some(state) {
                return;
            }
            self.frame(10);
        }
        panic!("{state:?} is not reached");
    }

    fn press(&mut self, key: ControlKey) {
        self.controller.main.input.set_control(key, true);
        self.frame(20);
        self.controller.main.input.set_control(key, false);
        self.frame(20);
    }

    fn messages(&self) -> Vec<String> {
        let main = &self.controller.main;
        let lines = main.messages.lines(main.now, true);
        lines.into_iter().map(|line| line.text).collect()
    }
}

#[test]
fn a_song_is_selected_played_and_shown() {
    let mut game = Game::new(&Launch::default(), |_| {});
    game.run_until(MainStateType::MusicSelect);
    game.frame(20);
    game.press(ControlKey::Right);
    game.press(ControlKey::Enter);
    game.run_until(MainStateType::Decide);
    game.run_until(MainStateType::Play);
    // One note is hit, so there is a result.
    while !game
        .controller
        .main
        .timer
        .elapsed(41)
        .is_some_and(|time| time >= 1990)
    {
        game.frame(10);
    }
    let keys = &mut game.controller.main.input.keys;
    for (pressed, time) in [(true, 2_000_000), (false, 2_050_000)] {
        for key in 0..7 {
            keys.change(KeyEvent { key, pressed, time });
        }
    }
    game.run_until(MainStateType::Result);
    assert!(
        game.controller
            .main
            .resource
            .score
            .as_ref()
            .unwrap()
            .exscore()
            > 0
    );
    game.frame(1000);
    game.press(ControlKey::Enter);
    game.run_until(MainStateType::MusicSelect);
    let skins = &game.controller.host.skins;
    let expected = [
        SkinType::MusicSelect,
        SkinType::Decide,
        SkinType::Play7Keys,
        SkinType::Result,
        SkinType::MusicSelect,
    ];
    assert_eq!(*skins, expected);
}

#[test]
fn the_selection_plays_music_and_previews() {
    let audio = Arc::new(TrackedAudio::default());
    let music = tempfile::tempdir().unwrap();
    fs::write(music.path().join("select.wav"), "").unwrap();
    let world = World::with_header("#PREVIEW preview.wav\n");
    let mut game = Game::with_world(world, &Launch::default(), |main| {
        main.audio = audio.clone();
        main.sounds = SystemSoundManager::new(&music.path().display().to_string(), "");
    });
    fs::write(game.root.path().join("songs/one/preview.wav"), "").unwrap();
    game.run_until(MainStateType::MusicSelect);
    audio.wait_for(&["select.wav"]);
    game.frame(20);
    game.press(ControlKey::Right);
    game.frame(400);
    let song = game.controller.main.resource.song.clone();
    assert_eq!(song.unwrap().preview, "preview.wav");
    audio.wait_for(&["preview.wav", "select.wav"]);
    game.press(ControlKey::Enter);
    game.run_until(MainStateType::Decide);
    audio.wait_for(&[]);
    game.controller.change_state(MainStateType::MusicSelect);
    audio.wait_for(&["select.wav"]);
    game.controller.close();
    audio.wait_for(&[]);
}

#[test]
fn unplayable_charts_lead_back_to_the_selection() {
    let launch = Launch {
        chart: Some((PathBuf::from("missing.bms"), BmsPlayerMode::PLAY)),
        ..Launch::default()
    };
    assert!(Game::new(&launch, |_| {}).controller.host.has_exited);

    let mut game = Game::new(&Launch::default(), |main| main.player.gauge = 5);
    game.controller.main.resource.original_gauge_option = 2;
    game.controller.change_state(MainStateType::Play);
    assert_eq!(
        game.controller.current_kind(),
        Some(MainStateType::MusicSelect)
    );
    assert_eq!(game.messages(), ["譜面ファイルを読み込めませんでした"]);
    assert_eq!(game.controller.main.player.gauge, 2);
}

#[test]
fn songs_are_updated_behind_the_screens() {
    let mut game = Game::new(&Launch::default(), |_| {});
    let folder = game.root.path().join("songs");
    let chart = fs::read_to_string(folder.join("one/a.bme")).unwrap();
    fs::create_dir(folder.join("three")).unwrap();
    fs::write(folder.join("three/d.bme"), chart.replace("one", "three")).unwrap();
    let songs = folder.display().to_string();
    game.controller.main.config.bmsroot = vec![songs.clone()];
    game.controller.update_song(&songs);
    wait("the update", || {
        game.frame(1);
        !game.controller.is_updating_songs()
    });
    let main = &game.controller.main;
    assert_eq!(main.database().songs_by("title", "three").len(), 1);
}

#[test]
fn requested_songs_appear_in_the_selection() {
    let mut game = Game::new(&Launch::default(), |main| main.player.notify_request = true);
    let main = &game.controller.main;
    let song = main.database().songs_by("title", "two").remove(0);
    let sha256 = song.sha256().to_owned();
    let lines = format!(
        "!!req {sha256}\n!!req short\nhello\n!!req {sha256}\n!!req {}\n",
        "0".repeat(64)
    );
    let requests = SongRequests::with_source(main, Cursor::new(lines));
    game.controller.set_song_requests(requests);
    wait("the messages", || {
        game.frame(1);
        game.messages().len() == 3
    });
    assert_eq!(
        game.messages(),
        [
            "リクエストされた譜面を所持していません",
            "two はリクエスト済です",
            "リクエスト追加: two"
        ]
    );
    let bars = game.controller.selector.bars.bars();
    let titles: Vec<_> = bars.iter().map(|bar| bar.title()).collect();
    assert!(titles.contains(&"Stream Request".to_owned()), "{titles:?}");
}

#[test]
fn reactions_are_opened_for_the_selected_and_the_played_chart() {
    let mut game = Game::new(&Launch::default(), |main| main.player.lnmode = 2);
    game.run_until(MainStateType::MusicSelect);
    game.frame(20);
    let open = |game: &mut Game| {
        let main = &mut game.controller.main;
        let kind = game.controller.selector.kind();
        let shortcut = main
            .player
            .shortcut_binding(KeyboardShortcut::OpenReviewReactions);
        let key = keyboard_shortcut::key(shortcut);
        let shortcuts = &mut main.input.shortcuts;
        shortcuts.configure(&main.player, kind, |_| true, |_| false);
        shortcuts.poll(
            |other| other == key,
            keyboard_shortcut::modifiers(shortcut),
            false,
        );
        assert!(shortcuts.is_held(KeyboardShortcut::OpenReviewReactions));
        game.frame(20);
        game.controller.host.review.take()
    };
    // A folder has no reactions, and the key is not remembered.
    assert!(open(&mut game).is_none());
    game.press(ControlKey::Right);
    assert!(game.controller.host.review.is_none());
    let editor = open(&mut game).expect("a chart is selected");
    assert_eq!(editor.title, "one  [LN]");
    assert!(!editor.can_refresh());

    // Nothing else happens while the panel is open.
    game.controller.host.review = Some(editor);
    game.controller.main.request(Request::OpenReviewReactions);
    game.press(ControlKey::Enter);
    game.press(ControlKey::Left);
    game.frame(1000);
    assert_eq!(
        game.controller.current_kind(),
        Some(MainStateType::MusicSelect)
    );
    let main = &mut game.controller.main;
    main.input.set_control(ControlKey::Escape, true);
    game.controller.host.review = None;
    main.hold_input(false);
    game.frame(20);
    assert!(!game.controller.host.has_exited);
    game.controller
        .main
        .input
        .set_control(ControlKey::Escape, false);
    assert!(open(&mut game).is_some(), "the chart is still selected");

    // While text is being edited, it does not open.
    game.controller.main.hold_input(false);
    game.controller.main.skin.is_editing_text = true;
    game.controller.main.request(Request::OpenReviewReactions);
    game.frame(20);
    assert!(game.controller.host.review.is_none());
    game.controller.main.skin.is_editing_text = false;

    // Another screen closes it.
    game.controller.main.request(Request::OpenReviewReactions);
    game.frame(20);
    assert!(game.controller.host.review.is_some());
    game.controller.change_state(MainStateType::Decide);
    assert!(!game.controller.host.is_blocking_input());
}

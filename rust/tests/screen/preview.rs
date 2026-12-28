//! The skin preview: a demo of each screen that touches nothing outside.
//! Ported from SkinPreviewSandboxTest.

use std::fs;
use std::path::Path;

use beatoraja::graphics::{Rectangle, TextureRegion};
use beatoraja::input::keyboard::{KeyboardShortcut, keyboard_shortcut};
use beatoraja::main_context::ConfigurationSkinState;
use beatoraja::main_state::{PlayState, ReplayStatus, Screen, SkinConfigView, StateRef};
use beatoraja::play::GrooveGauge;
use beatoraja::preview::{PreviewContext, supports};
use beatoraja::skin::object::{Canvas, Paint, Placement, Rotation};
use beatoraja::skin::property::Event;
use beatoraja::skin::skin_config::SkinOffset;
use beatoraja::skin::skin_property::*;
use beatoraja::skin::skin_property_mapper::{key_on_timer_id, skin_select_type_id};
use beatoraja::skin::text::Fonts;
use beatoraja::skin::{SkinConfig, SkinType, load_header};
use beatoraja::{ClearType, MainStateType};

use crate::world::World;

/// Keeps what was drawn, clipped or not.
#[derive(Default)]
struct Drawn {
    areas: Vec<(Rectangle, Paint)>,
    clips: Vec<Rectangle>,
    depth: usize,
}

impl Canvas for Drawn {
    fn draw(&mut self, _: &TextureRegion, area: Rectangle, _: Option<Rotation>, paint: &Paint) {
        assert!(self.depth > 0, "drawn outside the clip");
        self.areas.push((area, *paint));
    }

    fn push_clip(&mut self, area: Rectangle) -> bool {
        self.clips.push(area);
        self.depth += 1;
        true
    }

    fn pop_clip(&mut self) {
        self.depth -= 1;
    }
}

const TIMES: &str = r#""input": 500, "scene": 60000, "fadeout": 300"#;
const PLAY_TIMES: &str = r#""input": 500, "fadeout": 500, "loadend": 1000, "playstart": 1000,
    "finishmargin": 1000, "close": 900, "note": {"id": "notes"}, "destination": [{"id": "notes"}]"#;

/// Only LR2 skins show the new score some time after the input is accepted.
const LR2_RESULT: &str = "#INFORMATION,7,Test,Author
#RESOLUTION,1
#STARTINPUT,500,1000
#SCENETIME,60000
#FADEOUT,300
";

fn placement() -> Placement {
    let mut placement = Placement::default();
    placement.region = Rectangle::new(100.0, 50.0, 640.0, 360.0);
    placement
}

struct Preview {
    world: World,
    context: PreviewContext,
    _root: tempfile::TempDir,
}

impl Preview {
    fn load(kind: SkinType, more: &str) -> Self {
        Self::with(kind, more, SkinConfig::default())
    }

    fn with(kind: SkinType, more: &str, config: SkinConfig) -> Self {
        let id = kind.id();
        let text = format!(r#"{{"type": {id}, "name": "s", "w": 1280, "h": 720, {more}}}"#);
        Self::from_file(kind, "skin.json", &text, config)
    }

    fn from_file(kind: SkinType, name: &str, text: &str, mut config: SkinConfig) -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(name);
        fs::write(&path, text).unwrap();
        let world = World::new();
        let header = load_header(&path, "").unwrap();
        config.path = Some(path.to_string_lossy().into_owned());
        let fonts = Fonts::default();
        let context = PreviewContext::load(&world.main, kind, &header, &config, fonts);
        Self {
            context: context.unwrap(),
            world,
            _root: root,
        }
    }

    fn lr2_result() -> Self {
        let config = SkinConfig::default();
        Self::from_file(SkinType::Result, "skin.lr2skin", LR2_RESULT, config)
    }

    fn advance(&mut self, ms: i64) {
        self.world.advance(ms);
        let (main, canvas) = (&self.world.main, &mut Drawn::default());
        self.context.draw(main, canvas, &placement(), None);
    }

    fn state(&mut self) -> StateRef<'_> {
        self.context.state()
    }

    fn is_on(&mut self, timer: i32) -> bool {
        self.state().main.timer.is_on(timer)
    }

    fn on(&mut self, timers: &[i32]) -> Vec<bool> {
        timers.iter().map(|&timer| self.is_on(timer)).collect()
    }

    fn time(&self) -> i64 {
        self.context.time()
    }

    fn play_state(&mut self) -> PlayState {
        self.state().screen.play().unwrap().state()
    }

    /// Judged notes, their EX score, and the longest combo
    fn judged(&mut self, side: usize) -> (i32, i32, i32) {
        let judge = self.state().screen.play().unwrap().parts().unwrap().judge;
        let score = judge.score(side);
        (judge.past_notes(side), score.exscore(), score.maxcombo)
    }

    fn gauge(&mut self, side: usize) -> GrooveGauge {
        let play = self.state().screen.play().unwrap();
        play.parts().unwrap().gauge(side).clone()
    }

    fn play_to_the_end(&mut self) {
        while self.play_state() != PlayState::Play && self.time() < 5000 {
            self.advance(100);
        }
        while self.play_state() == PlayState::Play && self.time() < 60_000 {
            self.advance(20);
        }
    }

    fn total_notes(&mut self) -> i32 {
        let model = self.state().main.resource.model.clone().unwrap();
        model.total_notes() as i32
    }
}

#[test]
fn decide_loops_from_zero() {
    let more = r#""input": 500, "scene": 2000, "fadeout": 300,
        "offset": [{"name": "All", "id": 10, "x": true}]"#;
    let mut config = SkinConfig::default();
    config.properties.offset.push(SkinOffset {
        name: Some("All".into()),
        x: 7,
        ..SkinOffset::default()
    });
    let mut preview = Preview::with(SkinType::Decide, more, config);
    assert_eq!(preview.state().screen.kind(), MainStateType::Decide);
    assert_eq!(preview.state().main.offsets[OFFSET_ALL as usize].x, 7.0);
    assert_eq!(preview.world.main.offsets[OFFSET_ALL as usize].x, 0.0);
    assert_eq!(preview.time(), 0);
    let timers = [TIMER_STARTINPUT, TIMER_FADEOUT];
    preview.advance(400);
    assert_eq!(preview.on(&timers), [false, false]);
    preview.advance(200);
    assert_eq!(preview.on(&timers), [true, false]);
    preview.advance(1500);
    assert_eq!(preview.on(&timers), [true, true]);
    preview.advance(200);
    assert_eq!((preview.time(), preview.is_on(TIMER_FADEOUT)), (2300, true));
    preview.advance(200);
    assert_eq!(preview.time(), 0);
    assert_eq!(preview.on(&timers), [false, false]);
    assert!(preview.context.scenarios().is_empty());
}

#[test]
fn result_loops_without_saving() {
    let mut preview = Preview::lr2_result();
    let state = preview.state();
    let result = state.screen.result().unwrap();
    let (score, old) = (result.display_score().unwrap(), result.old_score());
    assert!(old.exscore() > 0 && old.exscore() < score.exscore());
    assert_eq!(state.screen.score().exscore(), score.exscore());
    assert!(result.is_offline());
    assert_eq!(result.replay_status(0), Some(ReplayStatus::NotExist));
    assert!(result.timing_distribution().standard_deviation() > 0.0);
    let model = state.main.resource.model.as_ref().unwrap();
    let judged = model.lane_notes().filter(|note| note.state >= 1).count();
    assert_eq!(judged, model.total_notes());

    let timers = [
        TIMER_RESULTGRAPH_BEGIN,
        TIMER_STARTINPUT,
        TIMER_RESULT_UPDATESCORE,
        TIMER_FADEOUT,
    ];
    preview.advance(100);
    assert_eq!(preview.on(&timers), [true, false, false, false]);
    preview.advance(500);
    assert_eq!(preview.on(&timers), [true, true, false, false]);
    preview.advance(1500);
    assert_eq!(preview.on(&timers), [true, true, true, false]);
    preview.advance(4000);
    assert_eq!(preview.on(&timers), [true, true, true, true]);
    preview.advance(400);
    assert_eq!(preview.time(), 0);
    assert_eq!(preview.on(&timers), [false; 4]);
}

#[test]
fn result_scenarios_change_the_score() {
    let mut preview = Preview::load(SkinType::Result, TIMES);
    assert_eq!(
        preview.context.scenarios(),
        ["CLEAR", "FULL COMBO", "FAILED"]
    );
    let mut seen = Vec::new();
    for scenario in [0, 1, 2, 0] {
        preview.advance(1000);
        preview.context.set_scenario(scenario);
        assert_eq!((preview.time(), preview.context.scenario()), (0, scenario));
        let screen = preview.state().screen;
        let score = screen.score_data().unwrap();
        assert_eq!(screen.score().exscore(), score.exscore());
        seen.push((score.clear, score.minbp));
    }
    let (failed, full_combo) = (ClearType::Failed.id(), ClearType::FullCombo.id());
    assert!(seen[0].0 > failed && seen[0].0 < full_combo && seen[0].1 > 0);
    assert!(seen[1].0 >= full_combo && seen[1].1 == 0);
    assert!(seen[2].0 == failed && seen[2].1 > 0);
    assert_eq!(seen[3], seen[0]);
    preview.context.set_scenario(3);
    assert_eq!(preview.context.scenario(), 0, "no such scenario");
}

#[test]
fn course_result_shows_the_whole_course() {
    let mut preview = Preview::load(SkinType::CourseResult, TIMES);
    let state = preview.state();
    let resource = &state.main.resource;
    let models = resource.course_models.as_ref().unwrap();
    let notes = models.iter().flatten().map(|model| model.total_notes());
    let notes = notes.sum::<usize>() as i32;
    assert_eq!((models.len(), resource.course_gauges.len()), (4, 4));
    assert_eq!(state.screen.score_data().unwrap().notes, notes);
    assert!(resource.groove_gauge.as_ref().unwrap().is_course_gauge());
    let result = state.screen.result().unwrap();
    assert!(result.timing_distribution().standard_deviation() > 0.0);
    assert_eq!(resource.course_title(), Some("Skin Preview Course"));
    let clear = state.screen.score_data().unwrap().clear;
    assert!(clear > ClearType::Failed.id());

    preview.context.set_scenario(1);
    let state = preview.state();
    let score = state.screen.score_data().unwrap();
    assert_eq!((score.clear, score.notes), (ClearType::Failed.id(), notes));
    let gauges = &state.main.resource.course_gauges;
    assert_eq!(gauges.len(), 4);
    assert!(gauges[3][0].iter().all(|&value| value == 0.0));

    preview.advance(100);
    assert!(preview.is_on(TIMER_RESULT_UPDATESCORE));
    preview.advance(4500);
    assert!(preview.is_on(TIMER_FADEOUT));
    preview.advance(400);
    assert_eq!((preview.time(), preview.context.scenario()), (0, 1));
}

#[test]
fn select_browses_its_own_bars() {
    let mut preview = Preview::load(SkinType::MusicSelect, r#""input": 500"#);
    let title = |preview: &mut Preview| {
        let select = preview.state().screen.select().unwrap();
        select.selected_bar().unwrap().title()
    };
    let players = |preview: &mut Preview| {
        let select = preview.state().screen.select().unwrap();
        select
            .ranking()
            .map(|ranking| (ranking.total_player(), ranking.rank))
    };
    let state = preview.state();
    let bar = state.screen.select().unwrap().selected_bar().unwrap();
    let song = bar.song().unwrap().song();
    assert!(bar.song().unwrap().exists_song() && song.information().is_some());
    assert_eq!(
        state.screen.score().exscore(),
        bar.score().unwrap().exscore()
    );
    let shown = state.main.resource.song.as_ref().unwrap();
    assert_eq!(shown.sha256(), song.sha256());
    let first = title(&mut preview);

    let ir = [TIMER_IR_CONNECT_BEGIN, TIMER_IR_CONNECT_SUCCESS];
    preview.advance(100);
    let timers = [TIMER_SONGBAR_CHANGE, TIMER_STARTINPUT];
    assert_eq!(preview.on(&timers), [true, false]);
    assert_eq!(players(&mut preview), None);
    preview.advance(500);
    assert_eq!(preview.on(&timers), [true, true]);
    assert_eq!(preview.on(&ir), [true, false]);
    preview.advance(800);
    assert_eq!(preview.on(&ir), [false, true]);
    assert_eq!(players(&mut preview), Some((41, 13)));

    // Moves at 3000, 4800, 6600 and 8400
    preview.advance(1700);
    assert_ne!(title(&mut preview), first);
    assert_eq!(players(&mut preview), None);
    preview.advance(5400);
    assert_eq!(title(&mut preview), "Skin Preview Folder");
    assert!(preview.state().main.resource.song.is_none());
    preview.advance(2500);
    assert_eq!(preview.state().screen.panel_state(), 1);
    assert!(preview.is_on(TIMER_PANEL1_ON));
    preview.advance(3000);
    assert_eq!(preview.state().screen.panel_state(), 0);
    assert!(preview.is_on(TIMER_PANEL1_OFF));
    preview.advance(1500);
    assert_eq!(preview.time(), 0);
    assert_eq!(title(&mut preview), first);
}

#[test]
fn play_runs_the_chart_silently() {
    let mut preview = Preview::load(SkinType::Play7Keys, PLAY_TIMES);
    let notes = preview.total_notes();
    assert!(notes > 100);
    preview.advance(100);
    assert_eq!(preview.play_state(), PlayState::Preload);
    preview.advance(1000);
    assert_eq!(preview.play_state(), PlayState::Ready);
    assert!(preview.is_on(TIMER_READY));
    preview.advance(1100);
    assert_eq!(preview.play_state(), PlayState::Play);

    let watched = [key_on_timer_id(0, 1).unwrap(), TIMER_BOMB_1P_KEY1];
    let mut seen = [false; 2];
    while preview.play_state() == PlayState::Play && preview.time() < 60_000 {
        preview.advance(20);
        for (seen, timer) in seen.iter_mut().zip(watched) {
            *seen |= preview.is_on(timer);
        }
    }
    assert_eq!(seen, [true; 2], "key beams and bombs");
    assert_eq!(preview.play_state(), PlayState::Finished);
    assert_eq!(preview.judged(0), (notes, notes * 2, notes));
    assert!(preview.gauge(0).gauge().is_max());
    let state = preview.state();
    assert_ne!(state.main.offsets[OFFSET_SCRATCHANGLE_1P as usize].r, 0.0);
    let score = state.screen.score();
    assert_eq!(score.exscore(), notes * 2);
    assert!(score.best().score > 0 && score.rival().score > 0);
    let offsets = &preview.world.main.offsets;
    assert_eq!(offsets[OFFSET_SCRATCHANGLE_1P as usize].r, 0.0);

    preview.advance(1100);
    assert!(preview.is_on(TIMER_FADEOUT));
    preview.advance(600);
    assert_eq!(preview.time(), 0);
    assert_eq!(preview.play_state(), PlayState::Preload);
    assert_eq!(preview.judged(0), (0, 0, 0));
    assert!(!preview.is_on(TIMER_PLAY));
    let model = preview.state().screen.play().unwrap().model().unwrap();
    assert!(model.lane_notes().all(|note| note.state == 0));
}

#[test]
fn play_scenarios_miss_notes() {
    let mut preview = Preview::load(SkinType::Play7Keys, PLAY_TIMES);
    let notes = preview.total_notes();
    assert_eq!(
        preview.context.scenarios(),
        ["AUTOPLAY", "MISSES", "FAILED"]
    );
    preview.context.set_scenario(1);
    assert_eq!(preview.play_state(), PlayState::Preload);
    preview.play_to_the_end();
    assert_eq!(preview.play_state(), PlayState::Finished);
    let screen = preview.state().screen;
    let poor = screen.score_data().unwrap().judge_count(4);
    assert!(poor > 0 && poor < notes / 4, "{poor}");
    assert!(preview.judged(0).2 < notes && !preview.gauge(0).is_failed());

    preview.context.set_scenario(2);
    assert_eq!(preview.gauge(0).gauge_type(), GrooveGauge::HARD);
    preview.play_to_the_end();
    assert_eq!(preview.play_state(), PlayState::Failed);
    assert!(preview.is_on(TIMER_FAILED));
    assert!(preview.judged(0).0 < notes);
    preview.advance(1000);
    assert_eq!((preview.time(), preview.context.scenario()), (0, 2));
}

#[test]
fn seeking_a_play_judges_the_same_notes() {
    let mut preview = Preview::load(SkinType::Play7Keys, PLAY_TIMES);
    preview.context.set_scenario(1);
    let mut seek = |ms| {
        preview.context.seek(ms);
        (preview.time(), preview.judged(0), preview.gauge(0).value())
    };
    let first = seek(20_000);
    assert_eq!(first.0, 20_000);
    assert!(first.1.0 > 0);
    let back = seek(-5000);
    assert!(back.0 == 15_000 && back.1.0 < first.1.0);
    assert_eq!(seek(5000), first);
}

#[test]
fn battle_plays_both_sides() {
    let mut preview = Preview::load(SkinType::Play7KeysBattle, PLAY_TIMES);
    let notes = preview.total_notes() / 2;
    let state = preview.state();
    assert_eq!(
        state.screen.skin_type(state.main),
        Some(SkinType::Play7KeysBattle)
    );
    assert!(state.screen.play().unwrap().is_battle());
    preview.play_to_the_end();
    assert_eq!(preview.play_state(), PlayState::Finished);
    for side in 0..2 {
        assert_eq!(preview.judged(side), (notes, notes * 2, notes));
        assert!(preview.gauge(side).gauge().is_max());
    }
    let score = preview.state().screen.score();
    let rival = score.rival();
    assert_eq!(score.exscore(), notes * 2);
    assert_eq!((rival.score, rival.now_score), (notes * 2, notes * 2));
    assert!(preview.is_on(TIMER_FULLCOMBO_2P));
}

#[test]
fn every_play_mode_finishes() {
    use SkinType::*;
    assert!(!supports(Play9KeysBattle) && !supports(KeyConfig));
    for kind in [
        Play5Keys,
        Play9Keys,
        Play10Keys,
        Play14Keys,
        Play24Keys,
        Play24KeysDouble,
    ] {
        assert!(supports(kind));
        let mut preview = Preview::load(kind, PLAY_TIMES);
        let notes = preview.total_notes();
        preview.play_to_the_end();
        assert_eq!(preview.play_state(), PlayState::Finished, "{kind:?}");
        assert_eq!(preview.judged(0), (notes, notes * 2, notes), "{kind:?}");
    }
}

#[test]
fn pauses_seeks_and_rewinds() {
    let mut preview = Preview::lr2_result();
    let timers = [TIMER_STARTINPUT, TIMER_RESULT_UPDATESCORE];
    preview.advance(300);
    preview.context.set_paused(true);
    preview.advance(5000);
    assert_eq!(preview.time(), 300);
    assert_eq!(preview.on(&timers), [false, false]);
    preview.context.seek(1900);
    preview.advance(1000);
    assert_eq!(preview.time(), 2200);
    assert_eq!(preview.on(&timers), [true, true]);
    assert_eq!(preview.context.status(), "PAUSED   0:02.2   [1/3] CLEAR");
    preview.context.set_paused(false);
    preview.advance(100);
    assert_eq!(preview.time(), 2300);
    preview.context.seek(-2000);
    assert_eq!(preview.time(), 300);
    assert_eq!(preview.on(&timers), [false, false]);
    preview.context.seek(-5000);
    assert_eq!(preview.time(), 0);
    preview.context.seek(1500);
    preview.context.rewind();
    assert_eq!(preview.time(), 0);
    preview.advance(600);
    assert_eq!(preview.on(&timers), [true, false]);
}

/// A skin that fills its whole area and runs an event every frame.
fn settings_with_preview(kind: SkinType, more: &str) -> (Settings, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let id = kind.id();
    let text = format!(
        r#"{{"type": {id}, "name": "A", "w": 1280, "h": 720, {more},
        "source": [{{"id": 0, "path": "a.png"}}],
        "image": [{{"id": "a", "src": 0, "x": 0, "y": 0, "w": 4, "h": 4}}],
        "customEvents": [{{"id": 1000, "action": 15, "condition": 33}}],
        "destination": [{{"id": "a", "dst": [{{"x": 0, "y": 0, "w": 1280, "h": 720}}]}}]}}"#
    );
    fs::write(root.path().join("a.json"), text).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255; 4]))
        .save(root.path().join("a.png"))
        .unwrap();
    let mut settings = Settings {
        world: World::new(),
        screen: beatoraja::configuration::SkinConfiguration::new(),
    };
    settings.world.main.config.skinpath = root.path().to_string_lossy().into_owned();
    settings.world.main.skin.configuration = Some(ConfigurationSkinState {
        property_count: 6,
        ..ConfigurationSkinState::default()
    });
    settings.world.enter(&mut settings.screen);
    settings.event(skin_select_type_id(kind), 0);
    settings.event(BUTTON_CHANGE_SKIN, 1);
    (settings, root)
}

struct Settings {
    world: World,
    screen: beatoraja::configuration::SkinConfiguration,
}

impl Settings {
    fn event(&mut self, id: i32, direction: i32) {
        let mut state = beatoraja::main_state::StateMut {
            main: &mut self.world.main,
            screen: &mut self.screen,
        };
        Event::from_id(id).exec(&mut state, direction, 0);
    }

    fn preview(&mut self) -> &mut PreviewContext {
        self.screen.preview().expect("a preview")
    }

    fn press(&mut self, action: KeyboardShortcut) {
        let main = &mut self.world.main;
        let kind = MainStateType::SkinConfig;
        let shortcuts = &mut main.input.shortcuts;
        shortcuts.configure(&main.player, kind, |_| true, |_| false);
        let binding = main.player.shortcut_binding(action);
        let key = keyboard_shortcut::key(binding);
        shortcuts.poll(|_| false, 0, false);
        shortcuts.poll(
            |down| down == key,
            keyboard_shortcut::modifiers(binding),
            false,
        );
        self.world.frame(&mut self.screen, 0);
    }

    fn draw(&mut self) -> Drawn {
        let mut canvas = Drawn::default();
        let mut placement = placement();
        placement.color.a = 0.5;
        self.screen
            .draw_preview(&mut self.world.main, &mut canvas, &placement);
        assert_eq!(canvas.depth, 0);
        canvas
    }
}

#[test]
fn settings_screen_draws_the_preview_in_place() {
    let more = r#""input": 500, "fadeout": 500, "loadend": 1000, "playstart": 1000"#;
    let (mut view, _root) = settings_with_preview(SkinType::Play7Keys, more);
    let config = view.world.main.config.clone();
    let drawn = view.draw();
    assert_eq!(drawn.clips[0], placement().region);
    let (area, paint) = drawn.areas[0];
    let near = |a: Rectangle, b: [f32; 4]| {
        let values = [a.x, a.y, a.width, a.height];
        assert!(
            values.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1),
            "{a:?} {b:?}"
        );
    };
    near(area, [100.0, 50.0, 640.0, 360.0]);
    assert_eq!(paint.color.a, 0.5);
    assert_eq!(
        drawn.areas.len(),
        1,
        "no overlay until something is pressed"
    );

    // The offset for the whole skin moves the preview, not the settings screen.
    let first = BUTTON_SKIN_CUSTOMIZE1;
    for _ in 0..10 {
        view.event(first, 1);
    }
    view.event(first + 3, -1);
    let (area, _) = view.draw().areas[0];
    near(area, [100.0 + 64.0, 50.0, 640.0, 360.0 * 0.99]);
    assert_eq!(view.world.main.offsets[OFFSET_ALL as usize].x, 0.0);

    // Nothing leaves the preview, including the event the skin runs.
    let preview = view.preview();
    let blocked = preview.sandbox().blocked_count(None);
    assert!(blocked > 0, "the skin's event is stopped");
    assert!(view.world.next_state().is_none());
    assert!(view.world.main.config == config);
}

#[test]
fn settings_screen_controls_the_preview() {
    let (mut view, _root) = settings_with_preview(SkinType::Play7Keys, TIMES);
    view.world.advance(1000);
    view.draw();
    assert_eq!(view.preview().time(), 1000);
    view.press(KeyboardShortcut::PreviewSeekForward);
    assert_eq!(view.preview().time(), 6000);
    assert!(view.draw().areas.len() > 1, "shows the state");
    view.world.advance(2600);
    view.press(KeyboardShortcut::PreviewScenario);
    assert_eq!((view.preview().time(), view.preview().scenario()), (0, 1));
    view.press(KeyboardShortcut::PreviewPause);
    view.press(KeyboardShortcut::PreviewSeekForward);
    view.press(KeyboardShortcut::PreviewSeekForward);
    view.press(KeyboardShortcut::PreviewSeekBack);
    view.press(KeyboardShortcut::PreviewRestart);
    view.press(KeyboardShortcut::PreviewSeekForward);
    view.world.advance(10_000);
    let drawn = view.draw().areas.len();
    assert!(drawn > 1, "the state stays while paused");
    let before = view.preview().playback();
    assert_eq!(
        (view.preview().time(), view.preview().is_paused()),
        (5000, true)
    );

    // The buttons of the skin
    view.event(BUTTON_PREVIEW_SEEK, 1);
    assert_eq!(view.preview().time(), 10_000);
    view.event(BUTTON_PREVIEW_SEEK, -1);
    view.event(BUTTON_PREVIEW_PAUSE, 1);
    assert!(!view.preview().is_paused());
    view.event(BUTTON_PREVIEW_SCENARIO, 1);
    assert_eq!((view.preview().time(), view.preview().scenario()), (0, 2));
    view.event(BUTTON_PREVIEW_SEEK, 1);
    view.event(BUTTON_PREVIEW_RESTART, 1);
    assert_eq!(view.preview().time(), 0);
    view.event(BUTTON_PREVIEW_SCENARIO, 1);
    view.event(BUTTON_PREVIEW_SCENARIO, 1);
    view.event(BUTTON_PREVIEW_SEEK, 1);
    view.event(BUTTON_PREVIEW_PAUSE, 1);
    assert_eq!(view.preview().playback(), before);

    // A changed option keeps the position; another type starts over.
    view.event(BUTTON_SKIN_CUSTOMIZE1, 1);
    assert_eq!(view.preview().playback(), before);
    view.event(skin_select_type_id(SkinType::Decide), 0);
    assert_eq!(SkinConfigView::skin_type(&view.screen), SkinType::Decide);
    assert!(view.screen.preview().is_none(), "no skin of that type");
    view.event(skin_select_type_id(SkinType::Play7Keys), 0);
    assert_eq!((view.preview().time(), view.preview().scenario()), (0, 0));
    view.screen.shutdown(&mut view.world.main);
    assert!(view.screen.preview().is_none());
}

#[test]
fn a_skin_that_cannot_be_read_has_no_preview() {
    let world = World::new();
    let config = SkinConfig {
        path: Some("no such skin.json".into()),
        ..SkinConfig::default()
    };
    let header = beatoraja::skin::SkinHeader::default();
    let load = |config: &SkinConfig| {
        let fonts = Fonts::default();
        PreviewContext::load(&world.main, SkinType::Decide, &header, config, fonts)
    };
    assert!(load(&config).is_none());
    assert!(load(&SkinConfig::default()).is_none());
}

#[test]
fn default_skins_run_in_the_preview() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let skins = root.join("skin/default");
    for (path, kind) in [
        ("select.json", SkinType::MusicSelect),
        ("decide/decide.luaskin", SkinType::Decide),
        ("play/play7.luaskin", SkinType::Play7Keys),
        ("play14.json", SkinType::Play14Keys),
        ("result/result.luaskin", SkinType::Result),
        ("graderesult.json", SkinType::CourseResult),
        ("keyconfig/keyconfig.luaskin", SkinType::KeyConfig),
    ] {
        let world = World::new();
        let path = skins.join(path);
        let header = load_header(&path, "").unwrap();
        let config = SkinConfig {
            path: Some(path.to_string_lossy().into_owned()),
            ..SkinConfig::default()
        };
        let fonts = Fonts::default();
        let context = PreviewContext::load(&world.main, kind, &header, &config, fonts);
        let mut context = context.unwrap_or_else(|| panic!("{}", path.display()));
        for _ in 0..12 {
            context.seek(1500);
            let mut canvas = Drawn::default();
            context.draw(&world.main, &mut canvas, &placement(), Some("hints"));
            assert!(!canvas.areas.is_empty(), "{}", path.display());
        }
    }
}

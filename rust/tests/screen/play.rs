use std::path::Path;

use beatoraja::bms::model::Mode as KeyMode;
use beatoraja::graphics::{Rectangle, TextureRegion};
use beatoraja::input::KeyEvent;
use beatoraja::input::keyboard::ControlKey;
use beatoraja::main_context::PlaySkinState;
use beatoraja::main_state::{
    PlayState, PlayView, ReplayStatus, ResultView, Screen, StateMut, StateRef,
};
use beatoraja::play::{BmsPlayer, GrooveGauge, LaneSource, SecondaryScoringRule, SkinNote};
use beatoraja::result::MusicResult;
use beatoraja::skin::object::{Canvas, Paint, Rotation, SkinObject};
use beatoraja::skin::skin_property::*;
use beatoraja::{BmsPlayerMode, ClearType, MainStateType};

use crate::world::{World, wait};

/// The notes of the 7 key charts: key and time in ms
const NOTES: [(usize, i64); 6] = [
    (0, 2000),
    (5, 2000),
    (0, 2500),
    (0, 3000),
    (0, 3500),
    (6, 4000),
];

pub fn select(world: &mut World, title: &str, mode: BmsPlayerMode) {
    let songs = world.main.database().songs_by("title", title);
    let song = songs.iter().min_by_key(|song| song.level).unwrap();
    let path = song.path().unwrap().to_owned();
    let (resource, environment) = world.main.resource_environment();
    assert!(resource.set_bms_file(environment, Path::new(&path), mode));
}

pub fn enter(world: &mut World, player: &mut BmsPlayer) {
    world.main.skin.fadeout = 100;
    world.main.skin.play = Some(PlaySkinState {
        load_start: 100,
        load_end: 100,
        play_start: 200,
        close: 300,
        finish_margin: 300,
        judge_regions: 1,
        note_expansion_rate: [100, 100],
        ..PlaySkinState::default()
    });
    world.enter(player);
    assert!(player.skin_type(&world.main).is_some());
    let resource = &world.main.resource;
    wait("the sounds", || resource.media_load_finished());
}

/// Plays with the given delays (ms) of the notes until the screen asks for another one.
/// `None` skips the note.
fn run(world: &mut World, player: &mut BmsPlayer, delays: &[Option<i64>]) -> MainStateType {
    let mut events = Vec::new();
    for ((key, time), delay) in NOTES.into_iter().zip(delays) {
        if let Some(delay) = delay {
            let time = (time + delay) * 1000;
            events.push((time, key, true));
            events.push((time + 100_000, key, false));
        }
    }
    events.sort();
    let mut events = events.into_iter().peekable();
    for _ in 0..3000 {
        let played = world.main.timer.elapsed_micros(TIMER_PLAY).unwrap_or(-1);
        while let Some((time, key, pressed)) = events.next_if(|event| event.0 <= played + 10_000) {
            let event = KeyEvent { key, pressed, time };
            world.main.input.keys.change(event);
        }
        world.frame(player, 10);
        if let Some(state) = world.next_state() {
            player.shutdown(&mut world.main);
            return state;
        }
    }
    panic!("still in {:?}", PlayView::state(player));
}

#[test]
fn a_play_is_judged_saved_and_replayed() {
    let mut world = World::new();
    let ids = [SecondaryScoringRule::Lr2.id().to_owned()];
    world.main.player.set_secondary_scoring_rule_ids(&ids);
    world.main.player.gauge = GrooveGauge::NORMAL as i32;
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::PLAY);
    enter(&mut world, &mut player);
    assert_eq!(PlayView::state(&player), PlayState::Preload);
    let delays = [Some(0), Some(5), Some(-3), Some(40), Some(0), None];
    assert_eq!(run(&mut world, &mut player, &delays), MainStateType::Result);
    assert!(world.main.timer.is_on(TIMER_MUSIC_END));
    let score = world.main.resource.score.clone().unwrap();
    assert_eq!((score.judge_count(0), score.judge_count(1)), (4, 1));
    assert_eq!((score.exscore(), score.minbp, score.maxcombo), (9, 1, 5));
    assert_eq!((score.notes, score.passnotes), (6, 6));
    assert_eq!(score.playtime, Some(4000));
    assert_eq!(score.clear, ClearType::Normal.id());
    let others = &world.main.resource.alternate_scores;
    assert_eq!(others.len(), 1);
    assert_eq!(
        (others[0].rule, others[0].completed),
        (SecondaryScoringRule::Lr2, true)
    );
    assert_eq!(others[0].score.exscore(), 9);

    let mut result = MusicResult::new();
    world.main.player.autosavereplay = vec![10, 0, 0, 0];
    world.enter(&mut result);
    assert_eq!(result.replay_status(0), Some(ReplayStatus::Saved));
    result.shutdown(&mut world.main);

    // The replay gives the same score without any input.
    select(&mut world, "one", BmsPlayerMode::REPLAY_1);
    enter(&mut world, &mut player);
    assert_eq!(run(&mut world, &mut player, &[]), MainStateType::Result);
    let replayed = world.main.resource.score.clone().unwrap();
    assert_eq!(replayed.exscore(), 9);
    assert_eq!(replayed.early, score.early);
    assert_eq!(replayed.ghost, score.ghost);
}

#[test]
fn perfect_plays_get_their_lamps() {
    for (delay, clear) in [
        (0, ClearType::Max),
        (40, ClearType::Perfect),
        (70, ClearType::FullCombo),
    ] {
        let mut world = World::new();
        let mut player = BmsPlayer::new();
        select(&mut world, "one", BmsPlayerMode::PLAY);
        enter(&mut world, &mut player);
        assert_eq!(
            run(&mut world, &mut player, &[Some(delay); 6]),
            MainStateType::Result
        );
        let score = world.main.resource.score.as_ref().unwrap();
        assert_eq!(score.clear, clear.id(), "{delay}");
        assert!(world.main.timer.is_on(TIMER_FULLCOMBO_1P));
        assert!(world.main.timer.is_on(TIMER_SCORE_BEST));
    }
}

#[test]
fn a_survival_gauge_closes_the_play() {
    let mut world = World::new();
    world.main.player.gauge = GrooveGauge::HAZARD as i32;
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::PLAY);
    enter(&mut world, &mut player);
    let delays = [Some(0), Some(0)];
    assert_eq!(run(&mut world, &mut player, &delays), MainStateType::Result);
    let resource = &world.main.resource;
    let score = resource.score.as_ref().unwrap();
    assert_eq!((score.clear, score.exscore()), (ClearType::Failed.id(), 4));
    assert_eq!(PlayView::state(&player), PlayState::Failed);
    let gauge = &resource.gauge.as_ref().unwrap()[GrooveGauge::HAZARD];
    assert_eq!(gauge.last(), Some(&0.0));
    // 6 samples until the play closed, then up to 0.5 s after the end at 9 s
    assert_eq!(gauge.len(), 20);

    // Nothing to show if nothing was hit
    world.main.resource.clear();
    select(&mut world, "one", BmsPlayerMode::PLAY);
    enter(&mut world, &mut player);
    assert_eq!(
        run(&mut world, &mut player, &[]),
        MainStateType::MusicSelect
    );
}

#[test]
fn autoplay_hits_everything_and_leaves() {
    let mut world = World::new();
    let mut player = BmsPlayer::new();
    select(&mut world, "two", BmsPlayerMode::AUTOPLAY);
    enter(&mut world, &mut player);
    assert_eq!(PlayView::mode(&player), Some(KeyMode::Beat14K));
    assert_eq!(
        run(&mut world, &mut player, &[]),
        MainStateType::MusicSelect
    );
    let score = player.score_data().unwrap();
    assert_eq!((score.exscore(), score.maxcombo), (12, 6));
    assert_eq!(player.score().rate(), 1.0);
    assert!(world.main.resource.score.is_none());
    assert!(world.main.input.keys.is_enabled());
}

/// The areas of everything drawn
#[derive(Debug, Default)]
struct Areas(Vec<Rectangle>);

impl Canvas for Areas {
    fn draw(&mut self, _: &TextureRegion, area: Rectangle, _: Option<Rotation>, _: &Paint) {
        self.0.push(area);
    }

    fn push_clip(&mut self, _: Rectangle) -> bool {
        true
    }

    fn pop_clip(&mut self) {}
}

#[test]
fn notes_fall_during_a_play() {
    let mut world = World::new();
    // The notes cross the lane, 500 pixels high, in 500 ms: a pixel is a millisecond.
    let config = &mut world
        .main
        .player
        .play_config_mut(KeyMode::Beat7K)
        .playconfig;
    config.duration = 500;
    config.enablelanecover = false;
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::AUTOPLAY);
    enter(&mut world, &mut player);
    let lanes = (0..8).map(|lane| LaneSource {
        region: Rectangle::new(lane as f32 * 10.0, 0.0, 10.0, 500.0),
        scale: 4.0,
        ..LaneSource::default()
    });
    let mut notes = SkinNote::new(lanes.collect(), 80.0);
    let mut seen = 0;
    while world.main.timer.elapsed(TIMER_PLAY).unwrap_or(0) < 3900 {
        world.frame(&mut player, 10);
        let main = &mut world.main;
        let screen = &mut player;
        notes.prepare(main.timer.now_time(), StateRef { main, screen });
        let mut areas = Areas::default();
        notes.draw(&mut areas, &mut StateMut { main, screen });
        let Some(played) = main.timer.elapsed(TIMER_PLAY) else {
            continue;
        };
        for (key, time) in NOTES {
            let height = time - played;
            if (10..=490).contains(&height) {
                let is_note = |area: &Rectangle| {
                    (area.x - key as f32 * 10.0).abs() < 1.0
                        && (area.y - height as f32).abs() <= 2.0
                };
                assert!(areas.0.iter().any(is_note), "{key} at {played}: {areas:?}");
                seen += 1;
            }
        }
    }
    assert!(seen > 200, "{seen}");
}

#[test]
fn modifiers_and_options_change_the_chart() {
    let mut world = World::new();
    let player_config = &mut world.main.player;
    player_config.random = 1;
    player_config.set_key_mode_convert(beatoraja::pattern::KeyModeConvert::Battle);
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::AUTOPLAY);
    enter(&mut world, &mut player);
    assert_eq!(PlayView::mode(&player), Some(KeyMode::Beat14K));
    assert!(player.is_battle());
    assert_eq!(
        run(&mut world, &mut player, &[]),
        MainStateType::MusicSelect
    );
    let parts = player.parts().unwrap();
    assert_eq!(
        (
            parts.judge.score(0).exscore(),
            parts.judge.score(1).exscore()
        ),
        (12, 12)
    );
    assert_eq!(
        world.main.resource.target_score.as_ref().unwrap().exscore(),
        12
    );
    let model = world.main.resource.model.as_ref().unwrap();
    let first = model
        .timelines
        .iter()
        .find(|line| line.has_notes())
        .unwrap();
    let lanes: Vec<_> = (0..16).filter(|&lane| first.note(lane).is_some()).collect();
    // The option of the 1P side mirrors only its own lanes.
    assert_eq!(lanes, [1, 6, 8, 13]);
    assert!(!world.main.resource.updates_score);
}

#[test]
fn practice_starts_again_after_the_range() {
    let mut world = World::new();
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::PRACTICE);
    enter(&mut world, &mut player);
    assert_eq!(PlayView::state(&player), PlayState::Practice);
    player.practice_mut().property.starttime = 2200;
    player.practice_mut().property.endtime = 3200;
    for _ in 0..2 {
        for _ in 0..150 {
            world.frame(&mut player, 10);
        }
        world.main.input.keys.change(KeyEvent {
            key: 0,
            pressed: true,
            time: 0,
        });
        world.frame(&mut player, 10);
        assert_eq!(PlayView::state(&player), PlayState::Ready);
        world.main.input.keys.change(KeyEvent {
            key: 0,
            pressed: false,
            time: 0,
        });
        let mut frames = 0;
        while PlayView::state(&player) != PlayState::Practice {
            world.frame(&mut player, 10);
            frames += 1;
            assert!(frames < 2000);
        }
        assert_eq!(player.score_data().unwrap().notes, 2);
        assert!(world.next_state().is_none());
    }
    world.main.input.set_control(ControlKey::Escape, true);
    world.frame(&mut player, 10);
    assert_eq!(PlayView::state(&player), PlayState::PracticeFinished);
}

#[test]
fn escape_stops_a_play() {
    let mut world = World::new();
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::PLAY);
    enter(&mut world, &mut player);
    while world.main.timer.elapsed(TIMER_PLAY).unwrap_or(0) < 1000 {
        world.frame(&mut player, 10);
    }
    world.main.input.set_control(ControlKey::Escape, true);
    world.frame(&mut player, 10);
    assert_eq!(PlayView::state(&player), PlayState::Failed);
    assert_eq!(
        run(&mut world, &mut player, &[]),
        MainStateType::MusicSelect
    );
}

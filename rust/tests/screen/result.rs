use std::path::Path;
use std::sync::{Arc, Mutex};

use beatoraja::input::KeyEvent;
use beatoraja::input::keyboard::ControlKey;
use beatoraja::ir::review_editor::ReviewEditor;
use beatoraja::ir::{IrPlayerData, IrScoreData, IrStatus};
use beatoraja::main_context::Request;
use beatoraja::main_state::{ReplayStatus, ResultView, Screen};
use beatoraja::play::primary_scoring_selection::PrimaryScoringSelection;
use beatoraja::play::{GaugeChart, GaugeProperty, GrooveGauge, SecondaryScoringRule};
use beatoraja::player_resource::{AlternateResultScore, GaugeHistory};
use beatoraja::result::{CourseResult, MusicResult};
use beatoraja::skin::skin_property::{TIMER_IR_CONNECT_FAIL, TIMER_IR_CONNECT_SUCCESS};
use beatoraja::{BmsPlayerMode, ClearType, CourseData, MainStateType, ReplayData, ScoreData};

use crate::common::FakeIr;
use crate::world::{World, wait};

/// The state after a play of a chart of the library.
fn play(world: &mut World, title: &str, score: ScoreData, gauge: f32) {
    let song = world.main.database().songs_by("title", title).remove(0);
    let path = song.path().unwrap().to_owned();
    let (resource, environment) = world.main.resource_environment();
    assert!(resource.set_bms_file(environment, Path::new(&path), BmsPlayerMode::PLAY));
    finish(world, score, gauge);
}

fn finish(world: &mut World, mut score: ScoreData, gauge: f32) {
    let resource = &mut world.main.resource;
    let model = resource.model.as_ref().unwrap();
    score.sha256.clone_from(&model.sha256);
    score.notes = model.total_notes() as i32;
    let chart = GaugeChart::from(&**model);
    let mut groove = GrooveGauge::standard(&chart, GrooveGauge::NORMAL, GaugeProperty::SevenKeys);
    groove.set_value(gauge);
    resource.gauge = Some(groove.gauges().iter().map(|_| vec![20.0, gauge]).collect());
    resource.groove_gauge = Some(groove);
    resource.score = Some(score);
    resource.replay = Some(ReplayData::default());
    resource.updates_score = true;
}

fn score(points: i32, clear: ClearType) -> ScoreData {
    let mut score = ScoreData::default();
    score.early[0] = points / 2;
    score.early[1] = points % 2;
    score.clear = clear.id();
    score.minbp = 3;
    score.maxcombo = 2;
    score.playtime = Some(1000);
    score
}

fn close(world: &mut World, result: &mut dyn Screen) -> Option<MainStateType> {
    world.main.skin.fadeout = 100;
    world.main.skin.scene = 1_000_000;
    world.frame(result, 20);
    world.main.input.set_control(ControlKey::Enter, true);
    world.frame(result, 20);
    world.main.input.set_control(ControlKey::Enter, false);
    world.frame(result, 50);
    assert!(world.next_state().is_none());
    world.frame(result, 100);
    let state = world.next_state();
    result.shutdown(&mut world.main);
    state
}

#[test]
fn a_result_is_saved_and_compared_with_the_best() {
    let mut world = World::new();
    world.main.player.autosavereplay = vec![1, 0, 10, 0];
    let mut result = MusicResult::new();
    play(&mut world, "two", score(5, ClearType::Normal), 80.0);
    world.enter(&mut result);
    assert_eq!(result.display_old_score().clear, 0);
    assert_eq!(result.score_data().unwrap().exscore(), 5);
    assert_eq!(result.display_gauge_value(&world.main), 80.0);
    let status = |result: &MusicResult| (0..4).map(|i| result.replay_status(i).unwrap()).collect();
    use ReplayStatus::{Exist, NotExist, Saved};
    let statuses: Vec<_> = status(&result);
    assert_eq!(statuses, [Saved, NotExist, Saved, NotExist]);
    assert_eq!(result.music(&world.main).unwrap().total_notes, Some(6));
    assert!(result.is_offline());
    let song = world.main.resource.song.clone().unwrap();
    let review = result
        .music(&world.main)
        .unwrap()
        .editable_level_review
        .unwrap();
    assert_eq!(review.0.sha256(), song.sha256());
    let editor = ReviewEditor::open(&world.main, &result, None).unwrap();
    assert_eq!(editor.title, format!("{}  [LN]", song.title));
    assert_eq!(
        close(&mut world, &mut result),
        Some(MainStateType::MusicSelect)
    );

    // A worse score neither replaces the best nor its replay.
    play(&mut world, "two", score(3, ClearType::Easy), 50.0);
    world.enter(&mut result);
    assert_eq!(result.display_old_score().exscore(), 5);
    let statuses: Vec<_> = status(&result);
    assert_eq!(statuses, [Exist, NotExist, Saved, NotExist]);
    let model = world.main.resource.model.clone().unwrap();
    let best = world
        .main
        .library
        .play_data
        .read_score_data(&model, 0)
        .unwrap();
    assert_eq!((best.exscore(), best.clear, best.playcount), (5, 5, 2));

    // Holding a replay key plays the same chart again.
    world.main.input.keys.change(KeyEvent {
        key: 6,
        pressed: true,
        time: 1,
    });
    world.main.input.keys.reset_all_changed_times();
    assert_eq!(close(&mut world, &mut result), Some(MainStateType::Play));
    assert!(world.main.resource.score.is_none());
    assert!(world.main.resource.model.is_some());
}

#[test]
fn gauge_graphs_cycle_within_the_rule() {
    use SecondaryScoringRule::*;
    for (rule, expected) in [
        (Lr2, &[3, 5, 1, 2][..]),
        (Pulsus, &[3, 1, 2]),
        (Angolmois, &[2]),
        (Beatoraja, &[3, 4, 5, 0, 1, 2]),
    ] {
        let mut world = World::new();
        let mut result = MusicResult::new();
        play(&mut world, "two", score(5, ClearType::Normal), 80.0);
        let selection = PrimaryScoringSelection {
            requested: rule,
            effective: rule,
            reason: String::new(),
        };
        let resource = &mut world.main.resource;
        resource.set_primary_scoring_selection(Some(selection));
        world.enter(&mut result);
        world.main.skin.scene = 1_000_000;
        world.frame(&mut result, 20);
        for (time, &gauge) in (1..).step_by(2).zip(expected) {
            for pressed in [true, false] {
                let time = time + i64::from(!pressed);
                let event = KeyEvent {
                    key: 5,
                    pressed,
                    time,
                };
                world.main.input.keys.change(event);
                world.frame(&mut result, 20);
            }
            assert_eq!(result.gauge_type(), gauge, "{rule:?}");
        }
        assert!(world.main.take_requests().is_empty());
    }
}

#[test]
fn scores_of_other_rules_can_be_shown() {
    let mut world = World::new();
    let mut result = MusicResult::new();
    play(&mut world, "two", score(5, ClearType::Normal), 80.0);
    let resource = &mut world.main.resource;
    let mut other = score(2, ClearType::Failed);
    other
        .sha256
        .clone_from(&resource.score.as_ref().unwrap().sha256);
    other.notes = 6;
    let gauge = resource.groove_gauge.clone().unwrap();
    resource.alternate_scores = vec![AlternateResultScore {
        rule: SecondaryScoringRule::Lr2,
        score: Arc::new(other),
        previous_best: None,
        gauge_history: Some(Arc::new(GaugeHistory {
            values: vec![vec![40.0]; gauge.gauges().len()],
            gauge,
            times_us: vec![0],
            duration_us: 1,
        })),
        completed: true,
    }];
    world.enter(&mut result);
    result.change_score_display(&mut world.main, 1);
    assert_eq!(
        result.display_score().unwrap().exscore(),
        5,
        "not before the input starts"
    );
    world.main.skin.scene = 1_000_000;
    world.frame(&mut result, 20);
    result.change_score_display(&mut world.main, 1);
    assert_eq!(result.display_score().unwrap().exscore(), 2);
    assert_eq!(result.score().exscore(), 2);
    assert_eq!(result.display_gauge_value(&world.main), 40.0);
    let view = result.music(&world.main).unwrap();
    assert!(view.can_switch_score_display && view.is_showing_secondary_score);
    assert!(
        view.scoring_summary
            .starts_with("Secondary: Lunatic Rave 2 / NORMAL"),
        "{}",
        view.scoring_summary
    );
    let lines = world.main.messages.lines(world.main.now, true);
    assert_eq!(
        lines.iter().map(|line| &line.text).collect::<Vec<_>>(),
        [&view.scoring_summary]
    );
    result.change_score_display(&mut world.main, -1);
    assert_eq!(result.display_score().unwrap().exscore(), 5);
}

#[test]
fn scores_are_sent_to_the_ir_and_retried() {
    let mut world = World::new();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let ir = Arc::new(FakeIr {
        play_data: Some(Box::new(|_| {
            let mut score = IrScoreData::from(&score(9, ClearType::Normal));
            score.id = "other".into();
            score.player = "other".into();
            let mut own = IrScoreData::from(&self::score(5, ClearType::Normal));
            own.id = "me".into();
            Ok(vec![own, score])
        })),
        send: Some(Box::new({
            let sent = sent.clone();
            move |score: IrScoreData| {
                let mut sent = sent.lock().unwrap();
                sent.push(score.exscore());
                if sent.len() == 1 {
                    Err(beatoraja::ir::IrError::failed("busy"))
                } else {
                    Ok(())
                }
            }
        })),
        ..FakeIr::default()
    });
    world.main.ir.push(IrStatus {
        slot: 0,
        name: "fake".into(),
        connection: ir,
        player: IrPlayerData {
            id: Some("me".into()),
            name: Some("me".into()),
            rank: None,
        },
    });
    let mut result = MusicResult::new();
    world.main.skin.scene = 1_000_000;
    for (points, timer, count) in [
        (5, TIMER_IR_CONNECT_FAIL, 1),
        (3, TIMER_IR_CONNECT_SUCCESS, 3),
    ] {
        play(&mut world, "two", score(points, ClearType::Normal), 80.0);
        world.enter(&mut result);
        assert!(!result.is_offline());
        assert!(
            result
                .music(&world.main)
                .unwrap()
                .editable_level_review
                .is_none()
        );
        wait("ranking", || {
            world.frame(&mut result, 1);
            result.ranking().unwrap().total_player() == 2
                && result
                    .music(&world.main)
                    .unwrap()
                    .editable_level_review
                    .is_some()
        });
        assert!(world.main.timer.is_on(timer));
        assert_eq!(result.ranking().unwrap().rank, 2);
        assert_eq!(sent.lock().unwrap().len(), count);
        result.shutdown(&mut world.main);
    }
    assert_eq!(*sent.lock().unwrap(), [5, 5, 3]);
}

#[test]
fn a_course_adds_up_its_stages() {
    let mut world = World::new();
    let songs = world.main.database().songs_by("mode", "7");
    let paths: Vec<_> = songs
        .iter()
        .map(|song| song.path().unwrap().into())
        .collect();
    let course = CourseData {
        name: "course".into(),
        songs: songs.into_iter().map(Some).collect(),
        ..Default::default()
    };
    let (resource, environment) = world.main.resource_environment();
    assert!(resource.set_course_files(environment, &paths));
    let (resource, environment) = world.main.resource_environment();
    assert!(resource.set_bms_file(environment, &paths[0], BmsPlayerMode::PLAY));
    world.main.resource.course = Some(Arc::new(course));

    let mut result = MusicResult::new();
    finish(&mut world, score(5, ClearType::Normal), 80.0);
    world.enter(&mut result);
    assert_eq!(close(&mut world, &mut result), Some(MainStateType::Play));
    assert_eq!(world.main.resource.course_index, 1);
    finish(&mut world, score(4, ClearType::Failed), 0.0);
    world.enter(&mut result);
    assert_eq!(
        close(&mut world, &mut result),
        Some(MainStateType::CourseResult)
    );

    let mut course_result = CourseResult::new();
    world.enter(&mut course_result);
    let total = course_result.display_score().unwrap();
    assert_eq!((total.exscore(), total.minbp, total.notes), (9, 6, 12));
    assert_eq!(
        (total.clear, total.playtime),
        (ClearType::Failed.id(), Some(2000))
    );
    assert_eq!(world.main.resource.course_gauges.len(), 2);
    assert_eq!(world.main.resource.course_replays.len(), 2);
    course_result.save_replay(&mut world.main, 1);
    assert_eq!(course_result.replay_status(1), Some(ReplayStatus::Saved));
    assert!(matches!(
        world.main.take_requests()[..],
        [Request::ReplaySaved]
    ));
    assert_eq!(
        close(&mut world, &mut course_result),
        Some(MainStateType::MusicSelect)
    );
    world.enter(&mut course_result);
    assert_eq!(course_result.replay_status(1), Some(ReplayStatus::Exist));
    assert_eq!(course_result.display_old_score().exscore(), 9);
}

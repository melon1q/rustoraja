use beatoraja::bms::model::Mode;
use beatoraja::play::primary_scoring_selection::{
    PlayConditions, PrimaryScoringSelection, scoring_info,
};
use beatoraja::play::{ChartParameters, SecondaryScoringRule};
use beatoraja::score_data_property::{ScoreDataProperty, percent};
use beatoraja::{BmsPlayerMode, ReplayData, ScoreData};

use crate::sample_chart::SampleChart;
use crate::{Line, b, bits32, join, replay};

fn score(line: &Line) -> Option<ScoreData> {
    if line.args[0] == "null" {
        return None;
    }
    let mut score = ScoreData::new(Mode::ALL[line.arg::<usize>(0)]);
    score.notes = line.arg(1);
    score.early = line.array(2);
    score.maxcombo = line.arg(3);
    score.native_score = line.arg(4);
    score.native_max_score = line.arg(5);
    score.rule_progress_maxima = line.optional(6, |_| line.list(6));
    score.clear = line.arg(7);
    score.minbp = line.arg(8);
    score.playcount = line.arg(9);
    score.clearcount = line.arg(10);
    Some(score)
}

fn state(p: &ScoreDataProperty) -> String {
    let parts = |rate| {
        let (integer, fraction) = percent(rate);
        format!("{integer} {fraction}")
    };
    let ranks = |qualifies: &dyn Fn(usize) -> bool| join(0..27, |i| b(qualifies(i)).to_string());
    // The numbers of a new object are 0 in Java even though its rates would give others.
    let (best, rival) = (p.best(), p.rival());
    let unknown = i32::MIN;
    let records = p.records().map_or([unknown; 5], |records| {
        [
            records.clear.id(),
            records.min_bp.unwrap_or(unknown),
            records.max_combo.unwrap_or(unknown),
            records.play_count,
            records.clear_count,
        ]
    });
    let records = records.map(|value| value.to_string()).join(" ");
    [
        p.point().to_string(),
        p.exscore().to_string(),
        best.now_score.to_string(),
        rival.now_score.to_string(),
        bits32(p.now_rate()),
        parts(p.now_rate()),
        parts(rival.rate),
        bits32(p.rate()),
        p.next_rank().to_string(),
        parts(p.rate()),
        best.score.to_string(),
        records,
        bits32(best.rate),
        parts(best.rate),
        bits32(best.now_rate),
        rival.score.to_string(),
        bits32(rival.rate),
        bits32(rival.now_rate),
        ranks(&|i| p.qualifies_rank(i)),
        ranks(&|i| p.qualifies_now_rank(i)),
        ranks(&|i| p.qualifies_best_rank(i)),
    ]
    .join(" ")
}

fn name(selection: &PrimaryScoringSelection) -> String {
    let (requested, effective) = (selection.requested.id(), selection.effective.id());
    format!("{requested}/{effective}/{}", selection.reason).replace(' ', "_")
}

fn play_mode(name: &str) -> BmsPlayerMode {
    let modes = [
        BmsPlayerMode::PLAY,
        BmsPlayerMode::PRACTICE,
        BmsPlayerMode::AUTOPLAY,
        BmsPlayerMode::REPLAY_1,
    ];
    let mut modes = modes.into_iter();
    modes
        .find(|mode| crate::java_name(mode.mode) == name)
        .unwrap()
}

#[test]
fn scores() {
    let mut property = ScoreDataProperty::new();
    let mut now = None;
    let mut rival = None;
    let mut chart = SampleChart::default();
    replay("scores", include_str!("../golden/scores.txt"), |line| {
        let p = &mut property;
        let rule = || SecondaryScoringRule::by_id(line.args[0]).unwrap();
        match line.name {
            "property" => *p = ScoreDataProperty::new(),
            "score" => now = score(line),
            "rival" => rival = score(line),
            "clear" => p.clear(),
            "result" => p.set_score(now.as_ref()),
            "scores" => p.set_scores(now.as_ref(), rival.as_ref()),
            "target" => p.update_target_score(line.arg(0)),
            "live" => p.update_live_rival_score(line.arg(0)),
            "targets" => {
                let ghost = |index| line.optional(index, |_| line.list::<i32>(index));
                p.set_target_score(
                    line.arg(0),
                    ghost(1).as_deref(),
                    line.arg(2),
                    ghost(3).as_deref(),
                    line.arg(4),
                    line.arg(5),
                );
            }
            "clear_records" => p.clear_chart_records(),
            "records" => p.set_chart_records(now.as_ref()),
            "update" => p.update(now.as_ref(), line.arg(0)),
            "state" => return Some(state(p)),
            "chart" => chart = SampleChart::new(line),
            "info" => {
                let info = scoring_info(rule(), &chart.decode());
                return Some(info.map_or("error".into(), |info| {
                    format!("{} {}", info.notes, info.maximum_score)
                }));
            }
            "preview" => {
                let model = chart.decode();
                let selection = PrimaryScoringSelection::preview(rule(), &model, line.arg(1));
                return Some(name(&selection));
            }
            "resolve" | "replay" => {
                let model = chart.decode();
                let parameters = ChartParameters::from_bms(&model);
                let first = if line.name == "resolve" { 1 } else { 5 };
                let conditions = PlayConditions {
                    original_mode: Mode::ALL[line.arg::<usize>(first)],
                    play_mode: play_mode(line.args[first + 1]),
                    is_course: line.flag(first + 2),
                    chart: line.flag(first + 3).then_some(&parameters),
                    gauge: line.arg(first + 4),
                };
                if line.name == "resolve" {
                    let selection = PrimaryScoringSelection::resolve(rule(), &model, &conditions);
                    return Some(name(&selection));
                }
                let mut replay = ReplayData::default();
                replay.primary_scoring_rule_id = line.optional(0, |text: &str| text.to_string());
                replay.requested_primary_scoring_rule_id =
                    line.optional(1, |text: &str| text.to_string());
                replay.primary_scoring_fallback_reason =
                    line.optional(2, |text: &str| text.to_string());
                replay.scoring_rule_version = line.arg(3);
                replay.scoring_frame_us = line.arg(4);
                replay.gauge = line.arg(9);
                let selection =
                    PrimaryScoringSelection::resolve_replay(&replay, &model, &conditions);
                return Some(name(&selection));
            }
            name => panic!("unknown line {name}"),
        }
        None
    });
}

//! The data sent to an IR in the worker protocol, and the ranking made from what an IR returns.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::course_data::TrophyData;
use beatoraja::input::InputDeviceType;
use beatoraja::ir::{
    IrChartData, IrCourseData, IrPlayerData, IrScoreData, IrTableData, RankingData,
};
use beatoraja::play::{BmsPlayerRule, JudgeAlgorithm};
use beatoraja::song::SongData;
use beatoraja::{ClearType, CourseData, CourseDataConstraint, ScoreData, TableData, TableFolder};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::sample_chart::SampleChart;
use crate::{Line, replay};

const IDS: [&str; 6] = ["a", "b", "c", "me", "", "rival"];

/// Java writes whole floating point numbers without a fraction.
fn normalize(value: Value) -> Value {
    match value {
        Value::Number(number) if number.is_f64() => {
            let number = number.as_f64().unwrap();
            if number.fract() == 0.0 {
                Value::from(number as i64)
            } else {
                Value::from(number)
            }
        }
        Value::Array(values) => values.into_iter().map(normalize).collect(),
        Value::Object(values) => {
            let values = values.into_iter();
            values
                .map(|(name, value)| (name, normalize(value)))
                .collect()
        }
        value => value,
    }
}

/// Both the written JSON and the data read from Java's JSON must be equal.
fn compare<T: Serialize + DeserializeOwned + PartialEq>(expected: &str, actual: &T) -> String {
    let java = String::from_utf8(BASE64_URL_SAFE_NO_PAD.decode(expected).unwrap()).unwrap();
    let rust = serde_json::to_string(actual).unwrap();
    let read: T = beatoraja::gdx_json::from_str(&java).unwrap();
    let value = |text: &str| normalize(serde_json::from_str(text).unwrap());
    if value(&java) == value(&rust) && read == *actual {
        expected.into()
    } else {
        format!("{rust}\n  read {java}")
    }
}

fn texts<const N: usize>(line: &Line, texts: [String; N]) -> String {
    debug_assert_eq!(line.expected.split(' ').count(), N);
    texts.join(" ")
}

fn text(text: &str) -> String {
    text.trim_matches('"').replace('_', " ")
}

fn score(line: &Line) -> ScoreData {
    let mut score = ScoreData::default();
    let counts: [i32; 12] = line.array(0);
    score.early.copy_from_slice(&counts[..6]);
    score.late.copy_from_slice(&counts[6..]);
    score.sha256 = line.args[1].into();
    score.player = text(line.args[2]);
    let numbers: [i32; 11] = line.array(3);
    score.mode = numbers[0];
    score.clear = numbers[1] % 12;
    score.maxcombo = numbers[2];
    score.notes = numbers[3];
    score.passnotes = numbers[4];
    score.minbp = numbers[5];
    score.avgjudge = numbers[6].into();
    score.option = numbers[7];
    score.assist = numbers[8];
    score.gauge = numbers[9];
    score.playtime = u32::try_from(numbers[10] - 50).ok().map(i64::from);
    score.date = line.arg(4);
    score.seed = line.arg(5);
    let index = |at: usize| line.arg::<usize>(at).checked_sub(1);
    score.device_type = index(6).map(|index| InputDeviceType::ALL[index]);
    score.judge_algorithm = index(7).map(|index| JudgeAlgorithm::ALL[index]);
    score.rule = index(8).map(|index| BmsPlayerRule::ALL[index]);
    score.skin = line.optional(9, str::to_owned);
    score
}

fn received_scores(line: &Line) -> Vec<IrScoreData> {
    let (ids, clears) = (line.list::<usize>(1), line.list::<i32>(2));
    let scores = line.list::<i32>(0).into_iter().zip(ids).zip(clears);
    let score = |(i, ((exscore, id), clear)): (usize, _)| {
        let id: usize = id;
        IrScoreData {
            id: IDS[id].into(),
            player: if i % 3 == 0 { IDS[id] } else { "someone" }.into(),
            egr: exscore,
            clear: ClearType::from_id(clear),
            ..IrScoreData::default()
        }
    };
    scores.enumerate().map(score).collect()
}

fn describe(ranking: &RankingData) -> String {
    let scores = ranking.scores().iter().map(|score| {
        let id = &score.score.id;
        format!("{id}:{}:{}", score.ranking, score.player_type as i32)
    });
    let lamps = ClearType::ALL.map(|clear| ranking.clear_count(clear).to_string());
    let list: String = scores.chain(lamps).map(|text| text + ",").collect();
    let state = ranking.state as i32;
    format!(
        "{} {} {} {state} {list}",
        ranking.rank, ranking.previous_rank, ranking.local_rank
    )
}

#[test]
fn ir_data() {
    let mut chart = SampleChart::default();
    let mut song = SongData::default();
    let mut ranking = RankingData::default();
    let mut player = IrPlayerData::default();
    let mut rivals = Vec::new();
    replay("ir_data", include_str!("../golden/ir_data.txt"), |line| {
        let expected: Vec<_> = line.expected.split(' ').collect();
        Some(match line.name {
            "chart" => {
                chart = SampleChart::new(line);
                return None;
            }
            "new_ranking" => {
                ranking = RankingData::default();
                player.id = Some(text(line.args[0]));
                rivals = vec![line.optional(1, text)];
                return None;
            }
            "song" => {
                song = SongData::from_model(chart.decode(), false);
                song.url = line.optional(0, str::to_owned);
                song.appendurl = line.optional(1, str::to_owned);
                texts(
                    line,
                    [
                        compare(expected[0], &IrChartData::new(&song)),
                        compare(expected[1], &IrChartData::with_ln_type(&song, line.arg(2))),
                    ],
                )
            }
            "course" => {
                let constraint = CourseDataConstraint::ALL
                    .into_iter()
                    .find(|constraint| constraint.name() == line.args[1]);
                let course = CourseData {
                    name: text(line.args[0]),
                    songs: vec![Some(song.clone())],
                    constraint: vec![constraint.unwrap()],
                    trophy: vec![Some(TrophyData {
                        name: Some("gold".into()),
                        missrate: line.f32(2),
                        scorerate: line.f32(3),
                    })],
                    ..CourseData::default()
                };
                let table = TableData {
                    name: "Table".into(),
                    folders: vec![TableFolder {
                        name: "Folder".into(),
                        songs: vec![song.clone()],
                    }],
                    courses: vec![course.clone()],
                    ..TableData::default()
                };
                texts(
                    line,
                    [
                        compare(expected[0], &IrCourseData::new(&course, line.arg(4))),
                        compare(expected[1], &IrTableData::from(&table)),
                    ],
                )
            }
            "score" => compare(expected[0], &IrScoreData::from(&score(line))),
            "ranking" => {
                let local: i32 = line.arg(3);
                let mut local_score = ScoreData::default();
                local_score.early[1] = local;
                let local_score = (local >= 0).then_some(&local_score);
                ranking.update_score(&player, &rivals, received_scores(line), local_score);
                describe(&ranking)
            }
            name => panic!("unknown line {name}"),
        })
    });
}

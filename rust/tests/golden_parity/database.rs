use std::fmt::Write;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::bms::model::{BmsModel, Mode};
use beatoraja::input::{InputDeviceType, KeyInputLog};
use beatoraja::play::{BmsPlayerRule, JudgeAlgorithm, SecondaryScoringRule};
use beatoraja::play_data_accessor::{PlayDataAccessor, ScoreAttempt, ScoreOutcome};
use beatoraja::score_database_accessor::KeyPressCount;
use beatoraja::song::SongData;
use beatoraja::{ClearType, Config, CourseDataConstraint, ReplayData, ScoreData};
use chrono::FixedOffset;
use flate2::read::GzDecoder;
use rusqlite::Connection;
use rusqlite::types::Value;

use crate::chart_dump::hash;
use crate::sample_chart::SampleChart;
use crate::{Line, b, join, replay};

const RECENT: i64 = 1_600_000_000;
const TABLES: [&str; 8] = [
    "info",
    "player",
    "keypress",
    "score",
    "scorelog",
    "scoredatalog",
    "native_score",
    "score_store_migration",
];

pub(crate) fn text_or_null(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Integer(value) => value.to_string(),
        Value::Real(value) => format!("r{}", value.to_bits()),
        Value::Text(value) => value.clone(),
        Value::Blob(_) => unreachable!(),
    }
}

fn dump_table(text: &mut String, connection: &Connection, table: &str) {
    let mut names = Vec::new();
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let column = |index| text_or_null(&row.get(index).unwrap());
        let _ = write!(
            text,
            "{} {} {} {} {},",
            column(1),
            column(2),
            column(3),
            column(4),
            column(5)
        );
        names.push(column(1));
    }
    if names.is_empty() {
        return;
    }
    text.push('\n');
    let date = names.iter().position(|name| name == "date");
    let mut statement = connection
        .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let is_now = date.is_some_and(|date| {
            row.get::<_, Option<i64>>(date)
                .unwrap()
                .is_some_and(|date| date > RECENT)
        });
        for (index, name) in names.iter().enumerate() {
            if is_now && (Some(index) == date || name == "scorehash") {
                text.push_str("now|");
            } else {
                text.push_str(&text_or_null(&row.get(index).unwrap()));
                text.push('|');
            }
        }
        text.push('\n');
    }
}

/// All columns and rows of the databases in the directory
fn dump(profile: &Path) -> String {
    let entries = fs::read_dir(profile).unwrap();
    let mut databases: Vec<PathBuf> = entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "db"))
        .collect();
    databases.sort();
    let mut text = String::new();
    for database in databases {
        let _ = writeln!(text, "== {}", database.file_name().unwrap().display());
        let connection = Connection::open(database).unwrap();
        for table in TABLES {
            dump_table(&mut text, &connection, table);
        }
    }
    hash(&text)
}

fn collect_files(root: &Path, directory: &Path, names: &mut Vec<String>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_files(root, &path, names);
        } else {
            let mut json = String::new();
            let mut decoder = GzDecoder::new(fs::File::open(&path).unwrap());
            decoder.read_to_string(&mut json).unwrap();
            let name = path.strip_prefix(root).unwrap().display().to_string();
            let json: serde_json::Value = serde_json::from_str(&json).unwrap();
            // The original leaves out what is null
            let replays = json
                .as_array()
                .map_or(std::slice::from_ref(&json), Vec::as_slice);
            let has_input = replays.iter().any(|replay| replay["keyinput"].is_string());
            names.push(format!("{name} {has_input}\n"));
        }
    }
}

/// The names of the files in the directory and whether they contain a key log
fn files(directory: &Path) -> String {
    if !directory.exists() {
        return "none".into();
    }
    let mut names = Vec::new();
    collect_files(directory, directory, &mut names);
    names.sort();
    hash(&names.concat())
}

fn score(line: &Line) -> ScoreData {
    let name = |index: usize| line.optional(index, |text: &str| text.to_string());
    let mut score = ScoreData::new(Mode::Beat7K);
    score.sha256 = line.args[0].replace('"', "");
    let counts: [i32; 12] = line.array(1);
    for (judge, count) in counts.into_iter().enumerate() {
        score.add_judge_count(judge / 2, judge % 2 == 0, count);
    }
    score.clear = line.arg(2);
    score.maxcombo = line.arg(3);
    score.notes = line.arg(4);
    score.passnotes = line.arg(5);
    score.minbp = line.arg(6);
    score.avgjudge = line.arg(7);
    score.total_duration = line.arg(8);
    score.playtime = Some(line.arg(9)).filter(|&time| time >= 0);
    score.option = line.arg(10);
    score.seed = line.arg(11);
    score.random = line.arg(12);
    score.assist = line.arg(13);
    score.gauge = line.arg(14);
    score.state = line.arg(15);
    score.native_score = line.arg(16);
    score.native_max_score = line.arg(17);
    let mut devices = InputDeviceType::ALL.into_iter();
    score.device_type = devices.find(|device| device.name() == line.args[18]);
    score.judge_algorithm = JudgeAlgorithm::from_name(line.args[19]);
    let mut rules = BmsPlayerRule::ALL.into_iter();
    score.rule = rules.find(|rule| rule.name() == line.args[20]);
    score.skin = name(21);
    score.ghost = name(22);
    score.replay_file = name(23);
    score
}

fn text(score: Option<&ScoreData>) -> String {
    let Some(s) = score else {
        return "null".into();
    };
    let date = if s.date > RECENT {
        "now".into()
    } else {
        format!("{}{}", s.date, s.scorehash)
    };
    hash(&format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{date}|{}|{}|{}|{}",
        s.sha256,
        s.mode,
        s.clear,
        s.exscore(),
        s.early[0],
        s.late[5],
        s.notes,
        s.maxcombo,
        s.minbp,
        s.avgjudge,
        s.playcount,
        s.clearcount,
        s.trophy,
        s.ghost.as_deref().unwrap_or(""),
        s.option,
        s.seed,
        s.random,
        s.state,
        s.native_score,
        s.native_max_score,
        s.rule.map_or("", BmsPlayerRule::name),
        s.playmode().name(),
    ))
}

fn key_log(text: &str) -> Vec<KeyInputLog> {
    let logs = text.split(',').filter(|log| log.contains(':'));
    logs.map(|log| {
        let parts: Vec<i64> = log.split(':').map(|part| part.parse().unwrap()).collect();
        KeyInputLog::new(parts[0], parts[1] as i32, parts[2] != 0)
    })
    .collect()
}

fn logs(replay: &ReplayData) -> String {
    if replay.keylog.is_empty() {
        return "-".into();
    }
    let logs = replay.keylog.iter().flatten();
    logs.map(|log| format!("{}:{}:{},", log.time(), log.keycode, b(log.pressed)))
        .collect()
}

fn replay_data(text: &str) -> ReplayData {
    ReplayData {
        keylog: key_log(text).into_iter().map(Some).collect(),
        ..ReplayData::default()
    }
}

fn constraint(line: &Line, index: usize) -> Vec<CourseDataConstraint> {
    let ordinals = line.list::<usize>(index);
    ordinals
        .iter()
        .map(|&ordinal| CourseDataConstraint::ALL[ordinal])
        .collect()
}

fn presses(counts: &[KeyPressCount]) -> String {
    let counts = join(0..counts.len(), |index| {
        let count = counts[index];
        format!("{}:{}:{};", count.side, count.offset, count.count)
    });
    format!("|{}", counts.replace([',', ' ', '-'], ""))
}

struct Player {
    _root: tempfile::TempDir,
    profile: PathBuf,
    config: Config,
    data: Option<PlayDataAccessor>,
    models: Vec<BmsModel>,
}

impl Player {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("p");
        fs::create_dir(&profile).unwrap();
        let mut config = Config::default();
        config.playerpath = root.path().to_str().unwrap().into();
        config.playername = "p".into();
        Self {
            _root: root,
            profile,
            config,
            data: None,
            models: Vec::new(),
        }
    }

    fn course(&self) -> (Vec<&str>, bool) {
        let hashes = self.models.iter().map(|model| model.sha256.as_str());
        let has_ln = |model: &BmsModel| model.contains_undefined_long_note();
        (hashes.collect(), self.models.iter().any(has_ln))
    }

    fn write(&mut self, line: &Line, score: &mut ScoreData) -> String {
        let slot: usize = line.arg(0);
        let is_judged = line.flag(3);
        let model = &mut self.models[slot];
        for time_line in 0..model.timelines.len() {
            for lane in 0..8 {
                if let Some(note) = model.timelines[time_line].note(lane) {
                    let hit = is_judged && model.timelines[time_line].micro_time() < 1_200_000;
                    model.notes[note].state = i32::from(hit);
                }
            }
        }
        let (data, model) = (self.data.as_ref().unwrap(), &self.models[slot]);
        let saved = data.write_score_data(Some(score), model, line.arg(1), line.flag(2));
        let dump = dump(&self.profile);
        format!("{} {} {dump}", b(saved), text(Some(score)))
    }

    fn write_attempt(&self, line: &Line, score: &ScoreData) -> String {
        let data = self.data.as_ref().unwrap();
        let rule = SecondaryScoringRule::by_id(line.args[0]).unwrap();
        let mut attempt = ScoreAttempt {
            sha256: score.sha256.clone(),
            mode: line.arg(10),
            outcome: ScoreOutcome::from_name(line.args[1]).unwrap(),
            notes: 250,
            passed: line.arg(2),
            combo: line.arg(3),
            minbp: line.arg(4),
            clear: ClearType::from_id(line.arg(5)),
            gauge: line.arg(6),
            gauge_value: line.f32(7),
            judge_counts: line.array(8),
            native_score: line.arg(9),
            native_max_score: 300_000,
            metadata: None,
        };
        if line.flag(11) {
            attempt = attempt.with_metadata(score);
        }
        let written = data.write_rule_attempt(rule, &attempt, line.flag(12));
        let best = data.read_rule_best(rule, &attempt.sha256, attempt.mode);
        format!(
            "{} {} {} {} {}",
            attempt.exscore(),
            text(Some(&attempt.to_score_data(None))),
            b(written),
            text(best.as_ref()),
            dump(&self.profile)
        )
    }

    fn find_scores(&self, lnmode: i32) -> String {
        let data = self.data.as_ref().unwrap();
        let mut songs: Vec<SongData> = self
            .models
            .iter()
            .map(|model| {
                let mut song = SongData::default();
                song.set_sha256(model.sha256.clone());
                if model.contains_undefined_long_note() {
                    song.feature = SongData::FEATURE_UNDEFINEDLN;
                }
                song
            })
            .collect();
        songs.push(SongData::default());
        songs[self.models.len()].set_sha256("x'y".into());
        let mut found = String::new();
        let collect = |song: &SongData, score: Option<&ScoreData>| {
            found.push_str(song.sha256());
            found.push_str(&text(score));
        };
        data.collect_score_data(collect, &songs, lnmode);
        hash(&found)
    }

    fn call(&self, line: &Line, score: &ScoreData) -> String {
        let data = self.data.as_ref().unwrap();
        let replays = self.profile.join("replay");
        match line.name {
            "course" => {
                let (hashes, has_ln) = self.course();
                let (lnmode, option) = (line.arg(0), line.arg(1));
                let constraint = constraint(line, 2);
                let saved = data.write_course_score_data(
                    Some(score),
                    &self.models,
                    lnmode,
                    option,
                    &constraint,
                    line.flag(3),
                );
                let best =
                    data.read_course_score_data(&hashes, has_ln, lnmode, option, &constraint);
                let found = data.find_course_score_data(&self.models, lnmode, option, &constraint);
                assert_eq!(found.unwrap(), best);
                let dump = dump(&self.profile);
                format!(
                    "{} {} {} {dump}",
                    b(saved),
                    text(Some(score)),
                    text(best.as_ref())
                )
            }
            "attempt" => self.write_attempt(line, score),
            "rule_best" => {
                let rule = SecondaryScoringRule::by_id(line.args[0]).unwrap();
                let hash = &self.models[line.arg::<usize>(1)].sha256;
                format!(
                    "{} {} {}",
                    text(data.read_rule_best(rule, hash, line.arg(2)).as_ref()),
                    text(data.read_lunatic_rave2_best(&"1".repeat(64), 0).as_ref()),
                    dump(&self.profile)
                )
            }
            "key_press" => {
                let numbers = line.list::<i64>(0);
                let counts = numbers.as_chunks().0.iter();
                let counts: Vec<_> = counts
                    .map(|&[side, offset, count]| KeyPressCount {
                        side: side as i32,
                        offset: offset as i32,
                        count,
                    })
                    .collect();
                data.add_key_press_counts(&counts);
                let read = |today| presses(&data.read_key_press_counts(today));
                format!("{} {} {}", dump(&self.profile), read(false), read(true))
            }
            "player" => {
                let today = data.read_today_player_data().unwrap();
                let all = data.read_player_data().unwrap();
                let numbers = [
                    today.playcount,
                    today.clear,
                    today.epg,
                    today.lms,
                    today.playtime,
                    all.playcount,
                    all.epg,
                    all.playtime,
                ];
                format!(
                    "{} {} {}",
                    numbers.map(|number| number.to_string()).join(" "),
                    data.read_score_data_where("clear > 3").unwrap().len(),
                    b(data.read_score_data_where("no such column = 1").is_none())
                )
            }
            "last_mode" => {
                // 秒の変わり目の前後に書いた記録の順が、時計で変わらないようにする
                let connection = Connection::open(self.profile.join("score.db")).unwrap();
                let sql = "UPDATE score SET date = ?1 + 1 WHERE date > ?1";
                connection.execute(sql, [RECENT]).unwrap();
                let hash = &self.models[line.arg::<usize>(0)].sha256;
                data.last_played_ln_mode(hash, line.arg(1)).to_string()
            }
            "scores" => self.find_scores(line.arg(0)),
            "replay" => {
                let mut replay = replay_data(line.args[4]);
                replay.gauge = line.arg(3);
                let model = &self.models[line.arg::<usize>(0)];
                let written = data.write_replay_data(&mut replay, model, line.arg(1), line.arg(2));
                format!("{} {}", b(written), files(&replays))
            }
            "read_replay" => {
                let (index, option) = (line.arg(2), line.arg(3));
                if line.flag(4) {
                    let model = &self.models[line.arg::<usize>(0)];
                    data.delete_replay_data(model, line.arg(1), index);
                }
                let model = &self.models[index];
                let has_ln = model.contains_undefined_long_note();
                let exists = data.exists_replay_data(&model.sha256, has_ln, option, index);
                let read = data.read_replay_data(model, option, index);
                let read = read.as_ref().map_or("null".into(), logs);
                format!("{} {read} {}", b(exists), files(&replays))
            }
            "replay_log" => {
                let mut replay = replay_data(line.args[1]);
                replay.gauge = line.arg(0);
                replay.date = line.arg(2);
                let seconds = match line.args[3] {
                    "UTC" => 0,
                    "+09:00" => 9 * 3600,
                    _ => -5 * 3600 - 1800,
                };
                let zone = FixedOffset::east_opt(seconds).unwrap();
                let path = data.write_replay_log_in(&mut replay, &zone);
                let path = path.unwrap_or_else(|| "null".into());
                format!("{path} {}", files(&self.profile.join("replaylog")))
            }
            "course_replay" => {
                let (hashes, has_ln) = self.course();
                let parts = line.args[3]
                    .split(';')
                    .filter(|part| !part.is_empty() && *part != "none");
                let mut data_of_course: Vec<_> = parts.map(replay_data).collect();
                let written = data.write_course_replay_data(
                    &mut data_of_course,
                    &hashes,
                    has_ln,
                    line.arg(0),
                    line.arg(1),
                    &constraint(line, 2),
                );
                format!("{} {}", b(written), files(&replays))
            }
            "read_course_replay" => {
                let (hashes, has_ln) = self.course();
                let (lnmode, index) = (line.arg(0), line.arg(1));
                let constraint = constraint(line, 2);
                let exists =
                    data.exists_course_replay_data(&hashes, has_ln, lnmode, index, &constraint);
                let read =
                    data.read_course_replay_data(&hashes, has_ln, lnmode, index, &constraint);
                let read = read.map_or("-1".into(), |read| read.len().to_string());
                format!("{} {read}", b(exists))
            }
            name => panic!("unknown line {name}"),
        }
    }
}

#[test]
fn database() {
    let mut player = Player::new();
    let mut score = ScoreData::default();
    let mut chart = SampleChart::default();
    replay("database", include_str!("../golden/database.txt"), |line| {
        match line.name {
            "new" => player = Player::new(),
            "sql" => {
                let sql = BASE64_URL_SAFE_NO_PAD.decode(line.args[1]).unwrap();
                let connection = Connection::open(player.profile.join(line.args[0])).unwrap();
                connection
                    .execute_batch(str::from_utf8(&sql).unwrap())
                    .unwrap();
            }
            "open" => {
                player.data = Some(PlayDataAccessor::new(&player.config));
                return Some(dump(&player.profile));
            }
            "chart" => chart = SampleChart::new(line),
            "model" => {
                let slot: usize = line.arg(0);
                player.models.truncate(player.models.len().max(slot));
                if slot == player.models.len() {
                    player.models.push(chart.decode());
                } else {
                    player.models[slot] = chart.decode();
                }
            }
            "score" => score = self::score(line),
            "write" => return Some(player.write(line, &mut score)),
            _ => return Some(player.call(line, &score)),
        }
        None
    });
}

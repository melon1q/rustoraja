use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use beatoraja::gdx_json::{self, JsonValue};
use beatoraja::input::InputDeviceType;
use beatoraja::input::controller::ControllerBackend;
use beatoraja::pattern::key_mode_convert::{self, ConvertSetting, KeyModeConvert};
use beatoraja::song::SongInformation;
use beatoraja::song::resource_check::{Missing, ResourceCheck, ResourceType};
use beatoraja::{Config, CourseData, PlayerConfig, ReplayData, ScoreData, SongTrophy, Validatable};
use serde::Serialize;

use crate::chart_dump::hash;
use crate::rules::mode;
use crate::{Line, b, bits64, join, replay};

type Leaves = BTreeMap<String, String>;

/// Replaces the escapes of `RandomJson.encode`
pub fn decode(word: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = word.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        if *first == b'%' {
            let digits = std::str::from_utf8(&tail[..2]).unwrap();
            bytes.push(u8::from_str_radix(digits, 16).unwrap());
            rest = &tail[2..];
        } else {
            bytes.push(*first);
        }
    }
    String::from_utf8(bytes).unwrap()
}

pub fn encode(text: &str) -> String {
    let mut word = String::new();
    for c in text.chars() {
        match c {
            '%' | ' ' | '=' | '\n' | '\r' | '\0' | '\t' => word += &format!("%{:02x}", c as u32),
            _ => word.push(c),
        }
    }
    word
}

/// The leaves of a document. Null, "" and [] are left out.
fn leaves(value: &impl Serialize) -> Leaves {
    let mut leaves = Leaves::new();
    let json = JsonValue::parse(&gdx_json::to_string(value)).unwrap();
    collect(&mut leaves, String::new(), &json);
    leaves
}

fn collect(leaves: &mut Leaves, path: String, value: &JsonValue) {
    match value {
        JsonValue::Null => {}
        JsonValue::Object(members) => {
            for (name, value) in members {
                collect(leaves, format!("{path}.{name}"), value);
            }
        }
        JsonValue::Array(values) => {
            for (i, value) in values.iter().enumerate() {
                collect(leaves, format!("{path}.{i}"), value);
            }
            if !values.is_empty() {
                leaves.insert(path + ".#", values.len().to_string());
            }
        }
        JsonValue::Bool(value) => {
            leaves.insert(path, value.to_string());
        }
        JsonValue::Long(value) => {
            leaves.insert(path, value.to_string());
        }
        JsonValue::Double(value) if value.fract() == 0.0 && value.abs() < 1e15 => {
            leaves.insert(path, (*value as i64).to_string());
        }
        JsonValue::Double(value) => {
            leaves.insert(path, bits64(*value));
        }
        JsonValue::String(value) if value.is_empty() => {}
        JsonValue::String(value) => {
            leaves.insert(path, value.clone());
        }
    }
}

/// Java orders strings by UTF-16 units; the paths are ASCII.
fn difference(base: &Leaves, value: &impl Serialize) -> String {
    let mut leaves = leaves(value);
    // Not used and null in Java
    leaves
        .retain(|path, _| !(path.starts_with(".rightSideInput.") && path.contains(".playconfig.")));
    let mut text = String::from("[");
    for (path, value) in &leaves {
        if base.get(path) != Some(value) {
            text += &format!("{path}={value};");
        }
    }
    for path in base.keys().filter(|path| !leaves.contains_key(*path)) {
        text += &format!("{path}=-;");
    }
    encode(&text)
}

/// The recorded text if both are the same, otherwise only the members that differ.
fn compare(line: &Line, actual: String) -> String {
    let java = line.expected.split(' ').next().unwrap();
    if java == actual {
        return actual;
    }
    let (java, rust) = (decode(java), decode(&actual));
    let set = |text: &str| -> Vec<String> {
        text.trim_start_matches('[')
            .split(';')
            .map(String::from)
            .collect()
    };
    let (java, rust) = (set(&java), set(&rust));
    let missing: Vec<_> = java.iter().filter(|item| !rust.contains(item)).collect();
    let extra: Vec<_> = rust.iter().filter(|item| !java.contains(item)).collect();
    format!("only java {missing:?} only rust {extra:?}")
}

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("golden-data-{}", std::process::id()));
        fs::create_dir_all(path.join("p")).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn data() {
    let directory = Directory::new();
    let player_file = directory.0.join("p/config_player.json");
    let read_player = |name: &str| {
        let backend = ControllerBackend::ALL
            .into_iter()
            .find(|backend| backend.name() == name);
        PlayerConfig::read(directory.0.to_str().unwrap(), "p", backend.unwrap()).unwrap()
    };
    let mut players = BTreeMap::new();
    let mut last = Leaves::new();
    let mut config_defaults = Leaves::new();
    let mut score: Option<ScoreData> = None;
    let mut other = ScoreData::default();
    replay("data", include_str!("../golden/data.txt"), |line| {
        Some(match line.name {
            "player_default" => {
                let player = read_player(line.args[0]);
                let difference = compare(line, difference(&last, &player));
                last = leaves(&player);
                players.insert(line.args[0].to_string(), last.clone());
                difference
            }
            "player" => {
                fs::write(&player_file, decode(line.args[1])).unwrap();
                let player = read_player(line.args[0]);
                compare(line, difference(&players[line.args[0]], &player))
            }
            "config_default" => {
                let mut config = Config::default();
                config.validate();
                config_defaults = leaves(&config);
                compare(line, difference(&Leaves::new(), &config))
            }
            "config" => match Config::parse(&decode(line.args[0])) {
                None => "null".into(),
                Some(mut config) => {
                    config.validate();
                    compare(line, difference(&config_defaults, &config))
                }
            },
            "replay" => {
                let Ok(mut replay) = gdx_json::from_str::<ReplayData>(&decode(line.args[0])) else {
                    return Some("null 0 null".into());
                };
                let unspecified = ConvertSetting::new(KeyModeConvert::Off, 3, 0, 0);
                let setting = ConvertSetting::from_replay(&replay, unspecified);
                let setting = format!(
                    "{},{},{},{},{},{}",
                    convert_name(setting.convert),
                    setting.seven_to_nine_pattern(),
                    setting.seven_to_nine_type(),
                    setting.double_mirror_scratch(),
                    key_mode_convert::is_battle(&replay),
                    key_mode_convert::normalize_double_option(replay.doubleoption)
                );
                let valid = replay.validate();
                let difference = compare(line, difference(&Leaves::new(), &replay));
                // What is compressed here can be read again, if the key fits into the byte that it has
                let logs = replay.keylog.clone();
                if valid && logs.iter().flatten().all(|log| log.keycode < 127) {
                    replay.shrink();
                    assert!(replay.keylog.is_empty() && replay.validate() && replay.keylog == logs);
                }
                format!("{difference} {} {setting}", b(valid))
            }
            "course" => {
                let Ok(mut course) = gdx_json::from_str::<CourseData>(&decode(line.args[0])) else {
                    return Some("null 0".into());
                };
                if !course.validate() {
                    return Some("invalid 0".into());
                }
                if line.flag(2) {
                    course.shrink();
                }
                let difference = compare(line, difference(&Leaves::new(), &course));
                format!("{difference} {}", b(course.is_class_course()))
            }
            "score" => {
                other = score_data(line);
                score.get_or_insert_with(|| other.clone());
                score_results(&mut other)
            }
            "score_update" => {
                let score = score.as_mut().unwrap();
                let updated = score.update(&other, line.flag(0));
                score.add_playtime(Some(line.arg(1)).filter(|&stage: &i64| stage >= 0));
                format!(
                    "{} {} {} {} {} {}",
                    b(updated),
                    hash(&score.to_string()),
                    score.native_score,
                    score.native_max_score,
                    score.seed,
                    score.playtime.unwrap_or(-1)
                )
            }
            "score_end" => {
                score = None;
                return None;
            }
            "trophy" => {
                let trophy = SongTrophy::ALL[line.arg::<usize>(0)];
                assert_eq!(SongTrophy::from_character(trophy.character()), Some(trophy));
                trophy.character().into()
            }
            "information" => {
                let text = |index: usize| {
                    if line.args[index] == "\"\"" {
                        ""
                    } else {
                        line.args[index]
                    }
                };
                let mut info = SongInformation::default();
                info.set_distribution(text(0));
                info.set_speedchange(text(1));
                info.set_lanenotes(text(2));
                [
                    format!("{:?}", info.distribution_values()),
                    format!("{:?}", info.speedchange_values()),
                    format!("{:?}", info.lanenotes_values()),
                ]
                .map(|text| text.replace(' ', ""))
                .join(" ")
            }
            "resources" => resources(line),
            name => panic!("unknown line {name}"),
        })
    });
}

fn convert_name(convert: KeyModeConvert) -> &'static str {
    match convert {
        KeyModeConvert::Off => "OFF",
        KeyModeConvert::SevenToNine => "SEVEN_TO_NINE",
        KeyModeConvert::DoubleMirror => "DOUBLE_MIRROR",
        KeyModeConvert::Battle => "BATTLE",
    }
}

fn score_data(line: &Line) -> ScoreData {
    let mut score = ScoreData::new(mode(line.args[25]));
    score.sha256 = line.args[0].into();
    score.mode = line.arg(1);
    score.clear = line.arg(2);
    score.date = line.arg(3);
    score.playtime = Some(line.arg(4)).filter(|&time| time >= 0);
    score.playcount = line.arg(5);
    score.clearcount = line.arg(6);
    score.early = line.array(7);
    score.late = line.array(8);
    score.maxcombo = line.arg(9);
    score.notes = line.arg(10);
    score.native_score = line.arg(11);
    score.native_max_score = line.arg(12);
    score.passnotes = line.arg(13);
    score.minbp = line.arg(14);
    score.avgjudge = line.arg(15);
    score.trophy = line.args[16].into();
    score.ghost = line.optional(17, |ghost| decode(ghost.trim_matches('"')));
    score.random = line.arg(18);
    score.option = line.arg(19);
    score.seed = line.arg(20);
    score.assist = line.arg(21);
    score.gauge = line.arg(22);
    score.state = line.arg(23);
    let device = |name: &str| {
        InputDeviceType::ALL
            .into_iter()
            .find(|device| device.name() == name)
    };
    score.device_type = line.optional(24, |name| device(name).unwrap());
    score
}

fn score_results(score: &mut ScoreData) -> String {
    let ghost = score.decode_ghost();
    if let Some(ghost) = &ghost {
        let mut copy = score.clone();
        copy.encode_ghost(ghost);
        assert!(copy.decode_ghost() == Some(ghost.clone()) || ghost.is_empty());
    }
    let ghost = ghost.map_or("null".into(), |ghost| {
        join(ghost, |judge| judge.to_string())
    });
    format!(
        "{} {} {} {} {} {} {ghost}",
        score.to_string().replace(' ', "_"),
        b(score.validate()),
        score.exscore(),
        score.rule_score(),
        score.rule_max_score(),
        bits64(score.rule_progress_maximum(37))
    )
}

fn resources(line: &Line) -> String {
    let text = decode(line.args[4]);
    let text = text.trim_matches('"');
    let missing: Vec<_> = text
        .split_terminator('/')
        .map(|entry| {
            let fields: Vec<_> = entry.split(':').collect();
            Missing {
                kind: ResourceType::ALL[fields[0].parse::<usize>().unwrap()],
                id: fields[1].parse().unwrap(),
                name: fields[2].into(),
                events: fields[3].parse().unwrap(),
                case_only: fields[4] == "1",
            }
        })
        .collect();
    let check = ResourceCheck {
        sound_events: line.arg(0),
        sound_missing_events: line.arg(1),
        bga_refs: line.arg(2),
        bga_missing: line.arg(3),
        missing,
    };
    let json = check.to_json();
    let parsed = ResourceCheck::parse_missing(&json);
    let found: i32 = line.arg(6);
    let exists = |name: &str| found == 2 || found == 1 && matches!(name, "a.wav" | "");
    let again = check.recheck(&|name: &str| Ok(exists(name))).unwrap();
    format!(
        "{} {} {} {} {} {} {} {}",
        encode(&json),
        b(parsed == check.missing),
        check.sound_rate_permille(),
        check.bga_rate_permille(),
        check.apply_content(line.arg(5)),
        again.sound_missing_events,
        again.bga_missing,
        again.missing.len()
    )
}

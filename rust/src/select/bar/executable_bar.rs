use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde::Deserialize;
use serde_json::Value;

use crate::ScoreData;
use crate::java_random::JavaRandom;
use crate::java_text;
use crate::song::SongData;

/// ランダム選曲のバー。選ぶたびに違う楽曲になる
#[derive(Debug)]
pub struct ExecutableBar {
    pub title: String,
    songs: Vec<Arc<SongData>>,
    draw: Mutex<Draw>,
}

#[derive(Debug)]
struct Draw {
    random: JavaRandom,
    current: Option<Arc<SongData>>,
}

impl ExecutableBar {
    /// `songs` は空であってはならない
    pub fn new(songs: Vec<Arc<SongData>>, title: impl Into<String>) -> Self {
        assert!(!songs.is_empty(), "ランダム選曲の候補がありません");
        Self {
            title: title.into(),
            songs,
            draw: Mutex::new(Draw {
                random: JavaRandom::from_entropy(),
                current: None,
            }),
        }
    }

    pub fn songs(&self) -> &[Arc<SongData>] {
        &self.songs
    }

    /// 楽曲を選ぶ。`redraw` が false なら、前に選んだ楽曲のまま
    pub fn song(&self, redraw: bool) -> Arc<SongData> {
        let mut draw = self.draw.lock().unwrap_or_else(PoisonError::into_inner);
        if !redraw && let Some(song) = &draw.current {
            return song.clone();
        }
        let index = (draw.random.next_double() * self.songs.len() as f64) as usize;
        let song = self.songs[index].clone();
        draw.current = Some(song.clone());
        song
    }
}

/// ランダム選曲のバーの設定 (`random/default.json`)
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RandomFolder {
    pub name: Option<String>,
    /// スコアの条件。項目名と、値または `>=1&&<5` のような式
    pub filter: Option<BTreeMap<String, Value>>,
}

enum Property {
    Integer(i32),
    /// 整数でない項目
    Other,
}

/// 項目名は Java の getter のもの。存在しなければ `None`
fn score_property(score: &ScoreData, key: &str) -> Option<Property> {
    let mut characters = key.chars();
    let first = characters.next()?.to_lowercase();
    let key: String = first.chain(characters).collect();
    let judge = |judge, fast| score.judge_count_side(judge, fast);
    let value = match key.as_str() {
        "nativeScore" => score.native_score,
        "nativeMaxScore" => score.native_max_score,
        "ruleScore" => score.rule_score(),
        "ruleMaxScore" => score.rule_max_score(),
        "playcount" => score.playcount,
        "clear" => score.clear,
        "epg" => judge(0, true),
        "lpg" => judge(0, false),
        "egr" => judge(1, true),
        "lgr" => judge(1, false),
        "egd" => judge(2, true),
        "lgd" => judge(2, false),
        "ebd" => judge(3, true),
        "lbd" => judge(3, false),
        "epr" => judge(4, true),
        "lpr" => judge(4, false),
        "ems" => judge(5, true),
        "lms" => judge(5, false),
        "combo" => score.maxcombo,
        "mode" => score.mode,
        "notes" => score.notes,
        "clearcount" => score.clearcount,
        "minbp" => score.minbp,
        "option" => score.option,
        "state" => score.state,
        "exscore" => score.exscore(),
        "random" => score.random,
        "assist" => score.assist,
        "gauge" => score.gauge,
        "passnotes" => score.passnotes,
        "ruleProgressMaxima" | "date" | "playtime" | "avgjudge" | "totalDuration" | "trophy"
        | "sha256" | "iD" | "player" | "seed" | "scorehash" | "deviceType" | "playmode"
        | "judgeAlgorithm" | "rule" | "skin" | "replayFile" | "ghost" | "class" => {
            return Some(Property::Other);
        }
        _ => return None,
    };
    Some(Property::Integer(value))
}

/// `>=10` のような式
fn compare(value: i32, expression: &str) -> Option<bool> {
    let operand = |length: usize| java_text::parse_int(&expression[length..]);
    Some(
        if expression.starts_with(">=") || expression.starts_with("=>") {
            value >= operand(2)?
        } else if expression.starts_with("<=") || expression.starts_with("=<") {
            value <= operand(2)?
        } else if ["<>", "><", "!="]
            .iter()
            .any(|not| expression.starts_with(not))
        {
            value != operand(2)?
        } else if expression.starts_with('>') {
            value > operand(1)?
        } else if expression.starts_with('<') {
            value < operand(1)?
        } else {
            // 数値を文字列として書いた条件には、何も一致しない
            false
        },
    )
}

impl RandomFolder {
    pub fn title(&self) -> String {
        format!("[RANDOM] {}", self.name.as_deref().unwrap_or("null"))
    }

    /// スコアが条件に合うか
    pub fn matches(&self, score: Option<&ScoreData>) -> bool {
        let mut filter = self.filter.iter().flatten();
        filter.all(|(key, value)| matches_property(score, key, value).unwrap_or(false))
    }
}

fn matches_property(score: Option<&ScoreData>, key: &str, value: &Value) -> Option<bool> {
    if let Some(value) = value.as_i64().and_then(|value| i32::try_from(value).ok()) {
        let Some(score) = score else {
            return Some(value == 0);
        };
        return Some(
            matches!(score_property(score, key)?, Property::Integer(property) if property == value),
        );
    }
    let mut expressions: Vec<_> = value.as_str()?.split("&&").collect();
    if expressions.len() > 1 {
        // 末尾の空の条件は無視する
        let count = expressions
            .iter()
            .rposition(|expression| !expression.is_empty());
        expressions.truncate(count.map_or(0, |last| last + 1));
    }
    for expression in expressions {
        let expression: String = expression
            .chars()
            .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r'))
            .collect();
        let is_match = match score {
            None => expression.is_empty() || expression.starts_with('<'),
            Some(score) => match score_property(score, key)? {
                Property::Integer(property) => compare(property, &expression)?,
                Property::Other => true,
            },
        };
        if !is_match {
            return Some(false);
        }
    }
    Some(true)
}

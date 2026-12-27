//! bmson の構造。Jackson の変換規則で読み込む

use crate::java_text::{parse_double, parse_int};
use crate::json::Json;

/// 変換できない値の説明
type Result<T> = std::result::Result<T, String>;

pub(super) struct Bmson {
    pub info: Option<BmsInfo>,
    /// 小節線の位置
    pub lines: Vec<Option<i32>>,
    pub bpm_events: Vec<Option<BpmEvent>>,
    pub stop_events: Vec<Option<StopEvent>>,
    pub scroll_events: Vec<Option<ScrollEvent>>,
    pub sound_channels: Vec<Option<SoundChannel>>,
    pub mine_channels: Vec<Option<MineChannel>>,
    pub key_channels: Vec<Option<MineChannel>>,
    pub bga: Option<Bga>,
}

pub(super) struct BmsInfo {
    pub title: String,
    pub subtitle: String,
    pub genre: String,
    pub artist: String,
    pub subartists: Vec<Option<String>>,
    pub mode_hint: Option<String>,
    pub chart_name: String,
    pub judge_rank: i32,
    /// 明示的に定義されている場合の `judge_rank`
    pub declared_judge_rank: Option<i32>,
    pub total: f64,
    pub init_bpm: f64,
    pub level: i32,
    pub back_image: String,
    pub eyecatch_image: String,
    pub banner_image: String,
    pub preview_music: String,
    pub resolution: i32,
    pub ln_type: i32,
}

/// 位置を持つイベント
pub(super) trait Event {
    fn y(&self) -> i32;
}

macro_rules! events {
    ($($name:ident),*) => {
        $(impl Event for $name {
            fn y(&self) -> i32 {
                self.y
            }
        })*
    };
}
events!(BpmEvent, StopEvent, ScrollEvent, Note, MineNote, BNote);

#[derive(Clone)]
pub(super) struct BpmEvent {
    pub y: i32,
    pub bpm: f64,
}

#[derive(Clone)]
pub(super) struct StopEvent {
    pub y: i32,
    pub duration: i64,
}

#[derive(Clone)]
pub(super) struct ScrollEvent {
    pub y: i32,
    pub rate: f64,
}

pub(super) struct SoundChannel {
    pub name: String,
    pub notes: Vec<Option<Note>>,
}

#[derive(Clone)]
pub(super) struct Note {
    pub x: i32,
    pub y: i32,
    /// ロングノートの長さ
    pub l: i32,
    /// 音源を前のノートから続けて鳴らすかどうか
    pub c: bool,
    /// ロングノートの種類
    pub t: i32,
    /// ロングノート終端の音源かどうか
    pub up: bool,
}

pub(super) struct MineChannel {
    pub name: String,
    pub notes: Vec<Option<MineNote>>,
}

#[derive(Clone)]
pub(super) struct MineNote {
    pub x: i32,
    pub y: i32,
    pub damage: f64,
}

pub(super) struct Bga {
    pub header: Option<Vec<Option<BgaHeader>>>,
    pub sequence: Vec<Option<BgaSequence>>,
    pub bga_events: Vec<Option<BNote>>,
    pub layer_events: Vec<Option<BNote>>,
    pub poor_events: Vec<Option<BNote>>,
}

pub(super) struct BgaHeader {
    pub id: i32,
    pub name: String,
}

pub(super) struct BgaSequence {
    pub id: i32,
    pub sequence: Option<Vec<Option<Sequence>>>,
}

pub(super) struct Sequence {
    pub time: i64,
    /// `None` の場合はシーケンスの終端
    pub id: Option<i32>,
}

#[derive(Clone)]
pub(super) struct BNote {
    pub y: i32,
    pub id: i32,
    pub id_set: Option<Vec<i32>>,
    pub condition: String,
    pub interval: i32,
}

/// オブジェクトのメンバー。同じ名前のメンバーは後のものが有効になる
struct Members<'a>(&'a [(String, Json)]);

/// 名前以外のメンバーがあるとエラーになるクラスのメンバー
fn strict<'a>(value: &'a Json, names: &[&str]) -> Result<Members<'a>> {
    let members = object(value)?;
    match members.0.iter().find(|(name, _)| !names.contains(&&**name)) {
        Some((name, _)) => Err(format!("Unrecognized field \"{name}\"")),
        None => Ok(members),
    }
}

fn object(value: &Json) -> Result<Members<'_>> {
    match value {
        Json::Object(members) => Ok(Members(members)),
        _ => Err(mismatch("Object", value)),
    }
}

fn mismatch(expected: &str, value: &Json) -> String {
    let actual = match value {
        Json::Null => "Null",
        Json::Bool(_) => "Boolean",
        Json::Number(_) => "Number",
        Json::String(_) => "String",
        Json::Array(_) => "Array",
        Json::Object(_) => "Object",
    };
    format!("Cannot deserialize value of type {expected} from {actual} value")
}

impl<'a> Members<'a> {
    fn get(&self, name: &str) -> Option<&'a Json> {
        self.0.iter().rfind(|member| member.0 == name).map(|m| &m.1)
    }

    /// メンバーを変換する。ない場合は `default`
    fn read<T>(&self, name: &str, default: T, convert: fn(&Json) -> Result<T>) -> Result<T> {
        self.get(name).map_or(Ok(default), convert)
    }

    /// 配列のメンバーを変換する。メンバーがない場合と `null` の場合は `None`
    fn array<T>(&self, name: &str, convert: fn(&Json) -> Result<T>) -> Result<Option<Vec<T>>> {
        match self.get(name) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Array(items)) => items.iter().map(convert).collect::<Result<_>>().map(Some),
            Some(value) => Err(mismatch("Array", value)),
        }
    }

    /// 要素がオブジェクトの配列。要素は `null` でもよい
    fn objects<T>(&self, name: &str, convert: fn(&Json) -> Result<T>) -> Result<Vec<Option<T>>> {
        match self.get(name) {
            None | Some(Json::Null) => Ok(Vec::new()),
            Some(Json::Array(items)) => items.iter().map(|item| nullable(item, convert)).collect(),
            Some(value) => Err(mismatch("Array", value)),
        }
    }
}

fn nullable<T>(value: &Json, convert: fn(&Json) -> Result<T>) -> Result<Option<T>> {
    match value {
        Json::Null => Ok(None),
        value => convert(value).map(Some),
    }
}

/// 数値としては `null` と同じ文字列
fn is_empty(text: &str) -> bool {
    matches!(text.trim(), "" | "null")
}

/// 小数点以下は切り捨てる
fn long(value: &Json) -> Result<i64> {
    let invalid = || mismatch("long", value);
    match value {
        Json::Null => Ok(0),
        Json::Number(text) => match text.parse::<i64>() {
            Ok(number) => Ok(number),
            Err(_) if text.contains(['.', 'e', 'E']) => {
                let number: f64 = text.parse().map_err(|_| invalid())?;
                let in_range = (i64::MIN as f64..=i64::MAX as f64).contains(&number);
                in_range.then_some(number as i64).ok_or_else(invalid)
            }
            Err(_) => Err(invalid()),
        },
        Json::String(text) => match text.trim() {
            "" | "null" => Ok(0),
            text => text.parse().map_err(|_| invalid()),
        },
        _ => Err(invalid()),
    }
}

fn int(value: &Json) -> Result<i32> {
    let invalid = || mismatch("int", value);
    match value {
        Json::String(text) if !is_empty(text) => parse_int(text.trim()).ok_or_else(invalid),
        value => long(value)?.try_into().map_err(|_| invalid()),
    }
}

fn double(value: &Json) -> Result<f64> {
    let invalid = || mismatch("double", value);
    match value {
        Json::Null => Ok(0.0),
        Json::Number(text) => text.parse().map_err(|_| invalid()),
        Json::String(text) => match text.trim() {
            "" | "null" => Ok(0.0),
            "INF" | "+INF" | "Infinity" | "+Infinity" => Ok(f64::INFINITY),
            "-INF" | "-Infinity" => Ok(f64::NEG_INFINITY),
            text => parse_double(text).ok_or_else(invalid),
        },
        _ => Err(invalid()),
    }
}

fn boolean(value: &Json) -> Result<bool> {
    let invalid = || mismatch("boolean", value);
    match value {
        Json::Null => Ok(false),
        &Json::Bool(value) => Ok(value),
        Json::Number(text) => match text.contains(['.', 'e', 'E']) {
            false => Ok(text.trim_start_matches('-') != "0"),
            true => Err(invalid()),
        },
        Json::String(text) => match text.trim() {
            "true" | "True" | "TRUE" => Ok(true),
            "" | "null" | "false" | "False" | "FALSE" => Ok(false),
            _ => Err(invalid()),
        },
        _ => Err(invalid()),
    }
}

fn nullable_string(value: &Json) -> Result<Option<String>> {
    match value {
        Json::Null => Ok(None),
        Json::Bool(value) => Ok(Some(value.to_string())),
        Json::Number(text) | Json::String(text) => Ok(Some(text.clone())),
        _ => Err(mismatch("String", value)),
    }
}

/// `null` は空文字列にする
fn string(value: &Json) -> Result<String> {
    nullable_string(value).map(Option::unwrap_or_default)
}

impl Bmson {
    pub fn new(value: &Json) -> Result<Self> {
        let m = object(value)?;
        Ok(Self {
            info: match m.get("info") {
                None => Some(BmsInfo::new(&Json::Object(Vec::new()))?),
                Some(info) => nullable(info, BmsInfo::new)?,
            },
            lines: m.objects("lines", |v| object(v)?.read("y", 0, int))?,
            bpm_events: m.objects("bpm_events", |v| {
                let m = object(v)?;
                Ok(BpmEvent {
                    y: m.read("y", 0, int)?,
                    bpm: m.read("bpm", 0.0, double)?,
                })
            })?,
            stop_events: m.objects("stop_events", |v| {
                let m = object(v)?;
                Ok(StopEvent {
                    y: m.read("y", 0, int)?,
                    duration: m.read("duration", 0, long)?,
                })
            })?,
            scroll_events: m.objects("scroll_events", |v| {
                let m = strict(v, &["y", "rate"])?;
                Ok(ScrollEvent {
                    y: m.read("y", 0, int)?,
                    rate: m.read("rate", 1.0, double)?,
                })
            })?,
            sound_channels: m.objects("sound_channels", SoundChannel::new)?,
            mine_channels: m.objects("mine_channels", MineChannel::new)?,
            key_channels: m.objects("key_channels", MineChannel::new)?,
            bga: match m.get("bga") {
                None => None,
                Some(bga) => nullable(bga, Bga::new)?,
            },
        })
    }
}

impl BmsInfo {
    fn new(value: &Json) -> Result<Self> {
        let m = object(value)?;
        let text = |name: &str| m.read(name, String::new(), string);
        Ok(Self {
            title: text("title")?,
            subtitle: text("subtitle")?,
            genre: text("genre")?,
            artist: text("artist")?,
            subartists: m.array("subartists", nullable_string)?.unwrap_or_default(),
            mode_hint: m.read("mode_hint", Some("beat-7k".into()), nullable_string)?,
            chart_name: text("chart_name")?,
            judge_rank: m.read("judge_rank", 100, int)?,
            declared_judge_rank: match m.get("judge_rank") {
                None => None,
                Some(Json::String(text)) if is_empty(text) => None,
                Some(rank) => nullable(rank, int)?,
            },
            total: m.read("total", 100.0, double)?,
            init_bpm: m.read("init_bpm", 0.0, double)?,
            level: m.read("level", 0, int)?,
            back_image: text("back_image")?,
            eyecatch_image: text("eyecatch_image")?,
            banner_image: text("banner_image")?,
            preview_music: text("preview_music")?,
            resolution: m.read("resolution", 240, int)?,
            ln_type: m.read("ln_type", 0, int)?,
        })
    }
}

impl SoundChannel {
    fn new(value: &Json) -> Result<Self> {
        let m = object(value)?;
        Ok(Self {
            name: m.read("name", String::new(), string)?,
            notes: m.objects("notes", |v| {
                let m = object(v)?;
                Ok(Note {
                    x: m.read("x", 0, int)?,
                    y: m.read("y", 0, int)?,
                    l: m.read("l", 0, int)?,
                    c: m.read("c", false, boolean)?,
                    t: m.read("t", 0, int)?,
                    up: m.read("up", false, boolean)?,
                })
            })?,
        })
    }
}

impl MineChannel {
    fn new(value: &Json) -> Result<Self> {
        let m = strict(value, &["name", "notes"])?;
        Ok(Self {
            name: m.read("name", String::new(), string)?,
            notes: m.objects("notes", |v| {
                let m = strict(v, &["x", "y", "damage"])?;
                Ok(MineNote {
                    x: m.read("x", 0, int)?,
                    y: m.read("y", 0, int)?,
                    damage: m.read("damage", 0.0, double)?,
                })
            })?,
        })
    }
}

impl Bga {
    fn new(value: &Json) -> Result<Self> {
        let m = object(value)?;
        let events = |name: &str| {
            m.objects(name, |v| {
                let m = object(v)?;
                Ok(BNote {
                    y: m.read("y", 0, int)?,
                    id: m.read("id", 0, int)?,
                    id_set: m.array("id_set", int)?,
                    condition: m.read("condition", String::new(), string)?,
                    interval: m.read("interval", 0, int)?,
                })
            })
        };
        Ok(Self {
            header: m.array("bga_header", |v| {
                nullable(v, |v| {
                    let m = object(v)?;
                    Ok(BgaHeader {
                        id: m.read("id", 0, int)?,
                        name: m.read("name", String::new(), string)?,
                    })
                })
            })?,
            sequence: m.objects("bga_sequence", |v| {
                let m = strict(v, &["id", "sequence"])?;
                Ok(BgaSequence {
                    id: m.read("id", 0, int)?,
                    sequence: m.array("sequence", |v| nullable(v, Sequence::new))?,
                })
            })?,
            bga_events: events("bga_events")?,
            layer_events: events("layer_events")?,
            poor_events: events("poor_events")?,
        })
    }
}

impl Sequence {
    fn new(value: &Json) -> Result<Self> {
        let m = strict(value, &["time", "id"])?;
        Ok(Self {
            time: m.read("time", 0, long)?,
            id: m
                .read("id", i32::MIN, int)
                .map(|id| (id != i32::MIN).then_some(id))?,
        })
    }
}

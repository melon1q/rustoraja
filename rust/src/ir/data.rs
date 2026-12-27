//! IR に送る、または IR から受け取るデータ。フィールドは IR worker との通信に使う JSON の名前で保存される

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::bms::model::{BmsModel, Mode, bms_model_utils};
use crate::course_data::TrophyData;
use crate::input::InputDeviceType;
use crate::play::{BmsPlayerRule, JudgeAlgorithm};
use crate::song::SongData;
use crate::{ClearType, CourseData, CourseDataConstraint, ScoreData, TableData};

/// IR用譜面データ
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IrChartData {
    /// 譜面のMD5
    pub md5: String,
    /// 譜面のSHA256
    pub sha256: String,
    /// 譜面タイトル
    pub title: String,
    /// 譜面サブタイトル
    pub subtitle: String,
    /// 譜面ジャンル
    pub genre: String,
    /// 譜面アーティスト名
    pub artist: String,
    /// 譜面サブアーティスト名
    pub subartist: String,
    /// 楽曲のダウンロードURL
    pub url: Option<String>,
    /// 差分譜面のダウンロードURL
    pub appendurl: Option<String>,
    /// レベル表記
    pub level: i32,
    /// TOTAL値
    pub total: i32,
    /// モード
    pub mode: Option<Mode>,
    /// LN TYPE(-1: 未指定, 0: LN, 1: CN, 2: HCN)
    pub lntype: i32,
    /// 判定幅(bmsonのjudgerank表記)
    pub judge: i32,
    /// 最小BPM
    pub minbpm: i32,
    /// 最大BPM
    pub maxbpm: i32,
    /// 総ノーツ数
    pub notes: i32,
    /// LN TYPE未定義ロングノーツが存在するかどうか
    #[serde(rename = "hasUndefinedLN")]
    pub has_undefined_ln: bool,
    /// LNが存在するかどうか
    #[serde(rename = "hasLN")]
    pub has_ln: bool,
    /// CNが存在するかどうか
    #[serde(rename = "hasCN")]
    pub has_cn: bool,
    /// HCNが存在するかどうか
    #[serde(rename = "hasHCN")]
    pub has_hcn: bool,
    /// 地雷ノーツが存在するかどうか
    #[serde(rename = "hasMine")]
    pub has_mine: bool,
    /// RANDOM定義が存在するかどうか
    #[serde(rename = "hasRandom")]
    pub has_random: bool,
    /// ストップシーケンスが存在するかどうか
    #[serde(rename = "hasStop")]
    pub has_stop: bool,
    /// 譜面の長さ(ms)
    pub length: i32,
    #[serde(rename = "normalNotes")]
    pub normal_notes: i32,
    #[serde(rename = "scratchNotes")]
    pub scratch_notes: i32,
    #[serde(rename = "longNotes")]
    pub long_notes: i32,
    #[serde(rename = "longScratchNotes")]
    pub long_scratch_notes: i32,
    #[serde(rename = "hasScroll")]
    pub has_scroll: bool,
    #[serde(rename = "hasSpeed")]
    pub has_speed: bool,
    #[serde(rename = "hasBga")]
    pub has_bga: bool,
    /// 譜面そのものから得た情報(`total` や `mode` など)があるか
    #[serde(rename = "hasChartInfo")]
    pub has_chart_info: bool,
    /// その他の BMS ヘッダー
    pub values: HashMap<String, String>,
}

/// Counts long notes by their start objects only, on key and scratch lanes. CN and HCN end objects
/// are intentionally excluded so each long note is represented once.
fn count_long_notes(model: &BmsModel) -> [i32; 2] {
    let mut counts = [0; 2];
    for timeline in &model.timelines {
        for lane in 0..model.mode().key() {
            let note = timeline.note(lane).map(|note| &model.notes[note]);
            if note.is_some_and(|note| note.is_long() && !note.is_long_end()) {
                counts[usize::from(model.mode().is_scratch_key(lane))] += 1;
            }
        }
    }
    counts
}

impl IrChartData {
    pub fn new(song: &SongData) -> Self {
        let model = song.model();
        Self::with_ln_type(song, model.map_or(0, |model| model.lntype()))
    }

    pub fn with_ln_type(song: &SongData, lntype: i32) -> Self {
        let model = song.model().map(|model| &**model);
        let notes = |note_type| {
            let count = |model| bms_model_utils::total_notes_of(model, note_type) as i32;
            model.map_or(0, count)
        };
        let [long_notes, long_scratch_notes] = model.map_or([0; 2], count_long_notes);
        Self {
            title: song.title.clone(),
            subtitle: song.subtitle.clone(),
            genre: song.genre.clone(),
            artist: song.artist.clone(),
            subartist: song.subartist.clone(),
            md5: song.md5.clone(),
            sha256: song.sha256().into(),
            url: song.url.clone(),
            appendurl: song.appendurl.clone(),
            level: song.level,
            total: model.map_or(0, |model| model.total as i32),
            mode: model.map(BmsModel::mode),
            judge: song.judge,
            minbpm: song.minbpm,
            maxbpm: song.maxbpm,
            notes: song.notes,
            has_undefined_ln: song.has_undefined_long_note(),
            has_ln: song.has_long_note(),
            has_cn: song.has_charge_note(),
            has_hcn: song.has_hell_charge_note(),
            has_mine: song.has_mine_note(),
            has_random: song.has_random_sequence(),
            has_stop: song.has_stop_sequence(),
            lntype,
            length: song.length,
            normal_notes: notes(bms_model_utils::TotalNotesType::Key),
            scratch_notes: notes(bms_model_utils::TotalNotesType::Scratch),
            long_notes,
            long_scratch_notes,
            has_scroll: song.has_scroll_change(),
            has_speed: song.minbpm != song.maxbpm,
            has_bga: song.has_bga(),
            has_chart_info: model.is_some(),
            values: model.map(|model| model.values.clone()).unwrap_or_default(),
        }
    }
}

/// IR用コースデータ
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IrCourseData {
    /// コース名
    pub name: String,
    /// 楽曲のハッシュ
    pub charts: Vec<IrChartData>,
    /// コースの制限
    pub constraint: Vec<CourseDataConstraint>,
    /// トロフィーデータ
    pub trophy: Vec<IrTrophyData>,
    /// LN TYPE(-1 : 未指定, 0: LN, 1: CN, 2: HCN)
    pub lntype: i32,
}

/// IR用トロフィーデータ
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IrTrophyData {
    /// トロフィー名称
    pub name: Option<String>,
    /// トロフィーのスコアレート条件
    pub scorerate: f32,
    /// トロフィーのミスレート条件
    pub smissrate: f32,
}

impl From<&TrophyData> for IrTrophyData {
    fn from(trophy: &TrophyData) -> Self {
        Self {
            name: trophy.name.clone(),
            scorerate: trophy.scorerate,
            smissrate: trophy.missrate,
        }
    }
}

impl IrCourseData {
    pub fn new(course: &CourseData, lntype: i32) -> Self {
        let charts = course.songs.iter().flatten();
        Self {
            name: course.name.clone(),
            charts: charts.map(IrChartData::new).collect(),
            constraint: course.constraint.clone(),
            trophy: course.trophy.iter().flatten().map(Into::into).collect(),
            lntype,
        }
    }
}

/// IR用譜面表データ
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IrTableData {
    /// 譜面表名
    pub name: String,
    /// 譜面フォルダデータ
    pub folders: Vec<IrTableFolder>,
    /// コースデータ
    pub courses: Vec<IrCourseData>,
}

/// 譜面フォルダデータ
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IrTableFolder {
    /// フォルダ名
    pub name: String,
    /// 譜面データ
    pub charts: Vec<IrChartData>,
}

impl From<&TableData> for IrTableData {
    fn from(table: &TableData) -> Self {
        let folders = table.folders.iter().map(|folder| IrTableFolder {
            name: folder.name.clone(),
            charts: folder.songs.iter().map(IrChartData::new).collect(),
        });
        let courses = table.courses.iter();
        Self {
            name: table.name.clone(),
            folders: folders.collect(),
            courses: courses
                .map(|course| IrCourseData::new(course, -1))
                .collect(),
        }
    }
}

/// IR用スコアデータ
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IrScoreData {
    /// 譜面のハッシュ値
    pub sha256: String,
    /// LN TYPE(0: LN, 1: CN, 2: HCN)
    pub lntype: i32,
    /// プレイヤーID
    pub id: String,
    /// プレイヤー名。自身のスコアの場合は空白
    pub player: String,
    /// クリアタイプ
    pub clear: ClearType,
    /// スコア最終取得日時(unixtime, 秒単位)
    pub date: i64,
    /// Real performance duration in milliseconds, excluding ending margin/animations; -1 if unknown.
    pub playtime: i64,
    /// 総PGREATノート数
    pub epg: i32,
    pub lpg: i32,
    /// 総GREATノート数
    pub egr: i32,
    pub lgr: i32,
    /// 総GOODノート数
    pub egd: i32,
    pub lgd: i32,
    /// 総BADノート数
    pub ebd: i32,
    pub lbd: i32,
    /// 総POORノート数
    pub epr: i32,
    pub lpr: i32,
    /// 総MISSノート数
    pub ems: i32,
    pub lms: i32,
    pub avgjudge: i64,
    /// 最大コンボ数
    pub maxcombo: i32,
    /// 総ノート数
    pub notes: i32,
    /// 処理済ノート数
    pub passnotes: i32,
    /// 最小ミスカウント
    pub minbp: i32,
    /// 更新時のオプション
    pub option: i32,
    pub seed: i64,
    /// アシストオプション
    pub assist: i32,
    /// プレイゲージ
    pub gauge: i32,
    /// 入力デバイス
    #[serde(rename = "deviceType")]
    pub device_type: Option<InputDeviceType>,
    /// 判定アルゴリズム
    #[serde(rename = "judgeAlgorithm")]
    pub judge_algorithm: Option<JudgeAlgorithm>,
    /// ルール
    pub rule: Option<BmsPlayerRule>,
    pub skin: Option<String>,
}

impl Default for IrScoreData {
    fn default() -> Self {
        Self {
            sha256: String::new(),
            lntype: 0,
            id: String::new(),
            player: String::new(),
            clear: ClearType::NoPlay,
            date: 0,
            playtime: -1,
            epg: 0,
            lpg: 0,
            egr: 0,
            lgr: 0,
            egd: 0,
            lgd: 0,
            ebd: 0,
            lbd: 0,
            epr: 0,
            lpr: 0,
            ems: 0,
            lms: 0,
            avgjudge: 0,
            maxcombo: 0,
            notes: 0,
            passnotes: 0,
            minbp: 0,
            option: 0,
            seed: 0,
            assist: 0,
            gauge: 0,
            device_type: None,
            judge_algorithm: None,
            rule: None,
            skin: None,
        }
    }
}

impl From<&ScoreData> for IrScoreData {
    fn from(score: &ScoreData) -> Self {
        let [epg, egr, egd, ebd, epr, ems] = score.early;
        let [lpg, lgr, lgd, lbd, lpr, lms] = score.late;
        Self {
            sha256: score.sha256.clone(),
            lntype: score.mode,
            id: score.id.clone(),
            player: score.player.clone(),
            clear: ClearType::from_id(score.clear),
            date: score.date,
            playtime: score.playtime.unwrap_or(-1).max(-1),
            epg,
            lpg,
            egr,
            lgr,
            egd,
            lgd,
            ebd,
            lbd,
            epr,
            lpr,
            ems,
            lms,
            avgjudge: score.avgjudge,
            maxcombo: score.maxcombo,
            notes: score.notes,
            passnotes: score.passnotes,
            minbp: score.minbp,
            option: score.option,
            seed: score.seed,
            assist: score.assist,
            gauge: score.gauge,
            device_type: score.device_type,
            judge_algorithm: score.judge_algorithm,
            rule: score.rule,
            skin: score.skin.clone(),
        }
    }
}

impl IrScoreData {
    pub fn exscore(&self) -> i32 {
        (self.epg + self.lpg) * 2 + self.egr + self.lgr
    }

    /// ローカルのデータベースに保存するスコア
    pub fn to_score_data(&self) -> ScoreData {
        let mut score = ScoreData::default();
        score.early = [self.epg, self.egr, self.egd, self.ebd, self.epr, self.ems];
        score.late = [self.lpg, self.lgr, self.lgd, self.lbd, self.lpr, self.lms];
        score.sha256 = self.sha256.clone();
        score.player = self.player.clone();
        score.date = self.date;
        score.maxcombo = self.maxcombo;
        score.notes = self.notes;
        score.passnotes = self.passnotes;
        score.minbp = self.minbp;
        score.avgjudge = self.avgjudge;
        score.option = self.option;
        score.seed = self.seed;
        score.assist = self.assist;
        score.gauge = self.gauge;
        score.device_type = self.device_type;
        score.mode = self.lntype;
        score.clear = self.clear.id();
        score
    }
}

/// Score synchronization response with a server-issued revision cursor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IrScoreSync {
    pub scores: Vec<IrScoreData>,
    pub score_revision: i64,
    pub has_more: bool,
}

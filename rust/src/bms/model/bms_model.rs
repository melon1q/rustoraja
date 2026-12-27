use std::collections::HashMap;
use std::fmt::Write;

use super::{
    ChartInformation, DecodeLog, EventLane, Lane, LongNoteType, Mode, Note, NoteId, NoteKind,
    Notes, TimeLine, bms_model_utils,
};
use crate::java_text::double_to_string;

/// BMS モデル
#[derive(Debug, Clone)]
pub struct BmsModel {
    /// `#PLAYER` の値
    pub player: i32,
    mode: Mode,
    pub title: String,
    pub subtitle: String,
    pub genre: String,
    pub artist: String,
    pub subartist: String,
    /// バナー
    pub banner: String,
    /// ステージ画像
    pub stagefile: String,
    /// バックバナー
    pub backbmp: String,
    /// プレビュー音源
    pub preview: String,
    /// 標準 BPM
    pub bpm: f64,
    /// 表記レベル
    pub playlevel: String,
    /// 表記難易度 (0:UNKNOWN, 1:BEGINNER, 2:NORMAL, 3:HYPER, 4:ANOTHER, 5:INSANE)
    pub difficulty: i32,
    /// 判定ランク
    pub judgerank: i32,
    pub judgerank_type: JudgeRankType,
    pub judge_type: JudgeType,
    /// TOTAL 値
    pub total: f64,
    pub total_type: TotalType,
    /// 標準ボリューム
    pub volwav: i32,
    pub md5: String,
    pub sha256: String,
    /// WAV 定義の ID とファイル名のマップ
    pub wav_list: Vec<String>,
    /// BGA 定義の ID とファイル名のマップ
    pub bga_list: Vec<String>,
    base: i32,
    pub lnmode: LongNoteType,
    /// ロングノート終端を表す WAV 番号。ない場合は -1
    pub lnobj: i32,
    pub notes: Notes,
    /// 時間順のタイムライン
    pub timelines: Vec<TimeLine>,
    pub chart_information: Option<ChartInformation>,
    /// `%` または `@` で始まる行の値
    pub values: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JudgeRankType {
    BmsRank,
    BmsDefexRank,
    BmsonJudgeRank,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TotalType {
    Bms,
    Bmson,
}

/// 譜面で定義されている判定ランク
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JudgeType {
    pub bms_rank: Option<i32>,
    pub bms_defex_rank: Option<i32>,
    pub bmson_judge_rank: Option<i32>,
}

impl BmsModel {
    pub fn new(mode: Mode) -> Self {
        Self {
            player: 0,
            mode,
            title: String::new(),
            subtitle: String::new(),
            genre: String::new(),
            artist: String::new(),
            subartist: String::new(),
            banner: String::new(),
            stagefile: String::new(),
            backbmp: String::new(),
            preview: String::new(),
            bpm: 0.0,
            playlevel: String::new(),
            difficulty: 0,
            judgerank: 2,
            judgerank_type: JudgeRankType::BmsRank,
            judge_type: JudgeType::default(),
            total: 100.0,
            total_type: TotalType::Bmson,
            volwav: 0,
            md5: String::new(),
            sha256: String::new(),
            wav_list: Vec::new(),
            bga_list: Vec::new(),
            base: 36,
            lnmode: LongNoteType::Undefined,
            lnobj: -1,
            notes: Notes::default(),
            timelines: Vec::new(),
            chart_information: None,
            values: HashMap::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// モードを変更し、レーン数を合わせる
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        for timeline in &mut self.timelines {
            timeline.set_lane_count(mode.key());
        }
    }

    /// 番号の基数。36 または 62
    pub fn base(&self) -> i32 {
        self.base
    }

    pub fn set_base(&mut self, base: i32) {
        self.base = if base == 62 { 62 } else { 36 };
    }

    fn bpms(&self) -> impl Iterator<Item = f64> {
        self.timelines.iter().map(|timeline| timeline.bpm)
    }

    /// 最小の BPM
    pub fn min_bpm(&self) -> f64 {
        self.bpms()
            .fold(self.bpm, |min, bpm| if min <= bpm { min } else { bpm })
    }

    /// 最大の BPM
    pub fn max_bpm(&self) -> f64 {
        self.bpms()
            .fold(self.bpm, |max, bpm| if max >= bpm { max } else { bpm })
    }

    /// 最後のノートまたは BGA の時間(ms)
    pub fn last_milli_time(&self) -> i64 {
        let has_event = |timeline: &&TimeLine| {
            timeline.has_notes()
                || timeline.has_hidden_notes()
                || !timeline.background_notes().is_empty()
                || timeline.bga != -1
                || timeline.layer != -1
        };
        let last = self.timelines.iter().rev().find(has_event);
        last.map_or(0, TimeLine::milli_time)
    }

    pub fn last_time(&self) -> i32 {
        self.last_milli_time() as i32
    }

    /// 最後のノートの時間(ms)
    pub fn last_note_milli_time(&self) -> i64 {
        let last = self.timelines.iter().rev().find(|t| t.has_notes());
        last.map_or(0, TimeLine::milli_time)
    }

    pub fn last_note_time(&self) -> i32 {
        self.last_note_milli_time() as i32
    }

    pub fn full_title(&self) -> String {
        join_words(&self.title, &self.subtitle)
    }

    pub fn full_artist(&self) -> String {
        join_words(&self.artist, &self.subartist)
    }

    /// `#RANDOM` で選択された値
    pub fn random(&self) -> Option<&[i32]> {
        self.chart_information.as_ref()?.selected_randoms.as_deref()
    }

    /// 譜面の場所
    pub fn path(&self) -> Option<&str> {
        self.chart_information.as_ref()?.source.location()
    }

    /// 種類が未指定のロングノートの種類
    pub fn lntype(&self) -> i32 {
        self.chart_information
            .as_ref()
            .map_or(0, |info| info.lntype)
    }

    /// 総ノート数
    pub fn total_notes(&self) -> usize {
        bms_model_utils::total_notes(self)
    }

    /// 各レーンに配置されているノート。不可視ノートと BGM は含まない
    pub fn lane_notes(&self) -> impl Iterator<Item = &Note> {
        self.timelines
            .iter()
            .flat_map(|timeline| timeline.lane_notes().iter().flatten())
            .map(|&id| &self.notes[id])
    }

    /// 種類が未指定のロングノートがあるかどうか
    pub fn contains_undefined_long_note(&self) -> bool {
        self.lane_notes()
            .filter_map(Note::long_note)
            .any(|long| long.note_type == LongNoteType::Undefined)
    }

    pub fn contains_long_note(&self) -> bool {
        self.lane_notes().any(Note::is_long)
    }

    pub fn contains_mine_note(&self) -> bool {
        self.lane_notes().any(Note::is_mine)
    }

    pub fn event_lane(&self) -> EventLane {
        EventLane::new(self)
    }

    pub fn lanes(&self) -> Vec<Lane> {
        (0..self.mode.key())
            .map(|lane| Lane::new(self, lane))
            .collect()
    }

    /// `timeline` 番目のタイムラインのノートを変更する
    pub fn set_note(&mut self, timeline: usize, lane: usize, note: Option<NoteId>) {
        self.timelines[timeline].set_note(&mut self.notes, lane, note);
    }

    /// `timeline` 番目のタイムラインの不可視ノートを変更する
    pub fn set_hidden_note(&mut self, timeline: usize, lane: usize, note: Option<NoteId>) {
        self.timelines[timeline].set_hidden_note(&mut self.notes, lane, note);
    }

    /// `timeline` 番目のタイムラインに BGM を追加する
    pub fn add_background_note(&mut self, timeline: usize, note: NoteId) {
        self.timelines[timeline].add_background_note(&mut self.notes, note);
    }

    /// 譜面を表す文字列
    pub fn to_chart_string(&self) -> String {
        let mut text = format!(
            "JUDGERANK:{}\nTOTAL:{}\n",
            self.judgerank,
            double_to_string(self.total)
        );
        if self.lnmode != LongNoteType::Undefined {
            _ = writeln!(text, "LNMODE:{}", self.lnmode as i32);
        }
        let mut current_bpm = -f64::from_bits(1);
        for timeline in &self.timelines {
            let mut line = format!("{}:", timeline.time());
            let mut is_written = false;
            if current_bpm != timeline.bpm {
                current_bpm = timeline.bpm;
                line += &format!("B({})", double_to_string(current_bpm));
                is_written = true;
            }
            if timeline.stop() != 0 {
                line += &format!("S({})", timeline.stop());
                is_written = true;
            }
            if timeline.has_speed_object() {
                line += &format!("SP({})", double_to_string(timeline.speed));
                is_written = true;
            }
            if timeline.section_line {
                line.push('L');
                is_written = true;
            }
            let notes: Vec<_> = timeline
                .lane_notes()
                .iter()
                .map(|note| {
                    let Some(note) = note.map(|id| &self.notes[id]) else {
                        return "0".into();
                    };
                    is_written |= !note.is_long_end();
                    match note.kind {
                        NoteKind::Normal => "1".into(),
                        NoteKind::Long(long) if long.end => String::new(),
                        // The original adds the duration to the code of the letter.
                        NoteKind::Long(long) => {
                            let letter = b"lLCH"[long.note_type as usize];
                            (i64::from(letter) + note.milli_duration()).to_string()
                        }
                        NoteKind::Mine { damage } => format!("m{}", double_to_string(damage)),
                    }
                })
                .collect();
            if is_written {
                _ = writeln!(text, "{line}[{}]", notes.join(","));
            }
        }
        text
    }

    pub(super) fn set_bms_rank(&mut self, rank: i32) {
        self.judge_type.bms_rank = Some(rank);
        self.judgerank = rank;
        self.judgerank_type = JudgeRankType::BmsRank;
    }

    pub(super) fn set_bms_defex_rank(&mut self, rank: i32) {
        self.judge_type.bms_defex_rank = Some(rank);
        self.judgerank = rank;
        self.judgerank_type = JudgeRankType::BmsDefexRank;
    }
}

fn join_words(first: &str, second: &str) -> String {
    if second.is_empty() {
        first.into()
    } else {
        format!("{first} {second}")
    }
}

/// Writes the messages of a decoder to the application log.
pub(super) fn print_log(location: Option<&str>, log: &[DecodeLog]) {
    use super::DecodeLogState::{Error, Info, Warning};
    let location = location.unwrap_or("null");
    for DecodeLog { state, message } in log {
        match state {
            Info => log::info!("{location} : {message}"),
            Warning => log::warn!("{location} : {message}"),
            Error => log::error!("{location} : {message}"),
        }
    }
}

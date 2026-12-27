//! BMSModel 用のユーティリティ

use super::{BmsModel, Note, TimeLine};

/// 数えるノートの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TotalNotesType {
    All,
    Key,
    LongKey,
    Scratch,
    LongScratch,
    Mine,
}

impl TotalNotesType {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Key,
        Self::LongKey,
        Self::Scratch,
        Self::LongScratch,
        Self::Mine,
    ];
}

/// 数えるプレイヤーサイド
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Both,
    Player1,
    Player2,
}

/// 総ノート数
pub fn total_notes(model: &BmsModel) -> usize {
    total_notes_in(model, 0, i32::MAX, TotalNotesType::All, Side::Both)
}

/// 指定の種類の総ノート数
pub fn total_notes_of(model: &BmsModel, note_type: TotalNotesType) -> usize {
    total_notes_in(model, 0, i32::MAX, note_type, Side::Both)
}

/// `start` 以上 `end` 未満の時間(ms)にある指定の種類の総ノート数
pub fn total_notes_in(
    model: &BmsModel,
    start: i32,
    end: i32,
    note_type: TotalNotesType,
    side: Side,
) -> usize {
    let mode = model.mode();
    if mode.player() == 1 && side == Side::Player2 {
        return 0;
    }
    let players = if side == Side::Both { 1 } else { mode.player() };
    let scratches = mode.scratch_key().len() / players;
    let first_scratch = if side == Side::Player2 { scratches } else { 0 };
    let scratch_lanes = &mode.scratch_key()[first_scratch..][..scratches];
    // The original counts the keys of player 1 for either side.
    let keys = (mode.key() - mode.scratch_key().len()) / players;
    let key_lanes: Vec<_> = (0..mode.key())
        .filter(|&lane| !mode.is_scratch_key(lane))
        .take(keys)
        .collect();
    let lntype = model.lntype();
    let count = |timeline: &TimeLine, lanes: &[usize], is_counted: &dyn Fn(&Note) -> bool| {
        lanes
            .iter()
            .filter_map(|&lane| timeline.note(lane))
            .filter(|&note| is_counted(&model.notes[note]))
            .count()
    };
    let is_long = |note: &Note| note.is_counted_long_note(lntype);
    model
        .timelines
        .iter()
        .filter(|timeline| (start..end).contains(&timeline.time()))
        .map(|timeline| match note_type {
            TotalNotesType::All => timeline.total_notes(&model.notes, lntype),
            TotalNotesType::Key => count(timeline, &key_lanes, &Note::is_normal),
            TotalNotesType::LongKey => count(timeline, &key_lanes, &is_long),
            TotalNotesType::Scratch => count(timeline, scratch_lanes, &Note::is_normal),
            TotalNotesType::LongScratch => count(timeline, scratch_lanes, &is_long),
            TotalNotesType::Mine => {
                count(timeline, &key_lanes, &Note::is_mine)
                    + count(timeline, scratch_lanes, &Note::is_mine)
            }
        })
        .sum()
}

/// 1秒あたりの平均ノート数
pub fn average_notes_per_time(model: &BmsModel, start: i32, end: i32) -> f64 {
    let notes = total_notes_in(model, start, end, TotalNotesType::All, Side::Both);
    notes as f64 * 1000.0 / f64::from(end.wrapping_sub(start))
}

/// 譜面の再生速度を変更する
pub fn change_frequency(model: &mut BmsModel, freq: f32) {
    let scale = |micros: i64| (micros as f32 / freq) as i64;
    model.bpm *= f64::from(freq);
    for timeline in &mut model.timelines {
        timeline.bpm *= f64::from(freq);
        timeline.micro_stop = scale(timeline.micro_stop);
        timeline.set_micro_time(&mut model.notes, scale(timeline.micro_time()));
    }
}

/// `range` (ms) の間にあるノート数の最大値
pub fn max_notes_per_time(model: &BmsModel, range: i32) -> f64 {
    let lntype = model.lntype();
    let counts: Vec<_> = model
        .timelines
        .iter()
        .map(|timeline| (timeline.time(), timeline.total_notes(&model.notes, lntype)))
        .collect();
    let notes_from = |start: usize| -> usize {
        let end = counts[start].0.wrapping_add(range);
        let in_range = counts[start..].iter().take_while(|(time, _)| *time < end);
        in_range.map(|(_, notes)| notes).sum()
    };
    (0..counts.len()).map(notes_from).max().unwrap_or(0) as f64
}

/// 最初のノートが `start_time` (ms) 以降になるように譜面全体を遅らせ、遅らせた時間(ms)を返す
pub fn set_start_note_time(model: &mut BmsModel, start_time: i64) -> i64 {
    let first_note = model
        .timelines
        .iter()
        .take_while(|timeline| timeline.milli_time() < start_time)
        .find(|timeline| timeline.has_notes());
    let margin = first_note.map_or(0, |timeline| start_time - timeline.milli_time());
    if margin > 0 {
        let first = &model.timelines[0];
        let margin_section = margin as f64 * first.bpm / 240_000.0;
        let mut start = TimeLine::new(0.0, 0, model.mode().key());
        start.bpm = model.bpm;
        if first.has_speed_object() {
            start.set_speed_object(first.speed);
        } else {
            start.speed = first.speed;
        }
        for timeline in &mut model.timelines {
            timeline.set_section(&mut model.notes, timeline.section() + margin_section);
            // The time is saturated if the chart has no BPM.
            let micro_time = timeline.micro_time().wrapping_add(margin * 1000);
            timeline.set_micro_time(&mut model.notes, micro_time);
        }
        model.timelines.insert(0, start);
    }
    margin
}

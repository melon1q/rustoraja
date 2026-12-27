use std::collections::HashSet;

use super::{AssistLevel, PatternModifier};
use crate::bms::model::{BmsModel, LongNoteType, Note};
use crate::java_random::JavaRandom;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LongNoteChange {
    Remove,
    /// 指定した種類のロングノートを追加する
    Add(LongNoteType),
    /// ランダムな種類のロングノートを追加する
    AddAll,
}

impl LongNoteChange {
    /// 設定に記録されている順
    pub const ALL: [Self; 5] = [
        Self::Remove,
        Self::Add(LongNoteType::LongNote),
        Self::Add(LongNoteType::ChargeNote),
        Self::Add(LongNoteType::HellChargeNote),
        Self::AddAll,
    ];
}

/// ロングノーツを除去/追加する譜面オプション
#[derive(Debug, Clone)]
pub struct LongNoteModifier {
    change: LongNoteChange,
    /// 対象のノーツの割合
    rate: f64,
    random: JavaRandom,
}

impl LongNoteModifier {
    /// `mode` は [`LongNoteChange::ALL`] の番号。範囲外の場合は `None`
    pub fn new(mode: i32, rate: f64, random: JavaRandom) -> Option<Self> {
        let change = *LongNoteChange::ALL.get(usize::try_from(mode).ok()?)?;
        Some(Self {
            change,
            rate,
            random,
        })
    }

    fn is_hit(&mut self) -> bool {
        self.random.next_double() < self.rate
    }

    fn remove(&mut self, model: &mut BmsModel) -> AssistLevel {
        let mut assist = AssistLevel::None;
        // 始点だけ・終点だけが残ると、後の変換や判定が相手のいないLNを扱うことになる。終点は始点に合わせる。
        let mut removed = HashSet::new();
        for tl in &mut model.timelines {
            for lane in 0..tl.lane_count() {
                let Some(id) = tl.note(lane) else { continue };
                let Some(&long) = model.notes[id].long_note() else {
                    continue;
                };
                // 終点でも乱数を引く。リプレイの始点の結果が変わらないようにするため。
                let is_hit = self.is_hit();
                if long.end {
                    if removed.contains(&id) {
                        tl.set_note(&mut model.notes, lane, None);
                    }
                } else if is_hit {
                    removed.extend(long.pair);
                    let note = model.notes.add(Note::normal(model.notes[id].wav));
                    tl.set_note(&mut model.notes, lane, Some(note));
                    assist = AssistLevel::Assist;
                }
            }
        }
        assist
    }

    fn add(&mut self, model: &mut BmsModel) -> AssistLevel {
        let mut assist = AssistLevel::None;
        for i in 1..model.timelines.len() {
            for lane in 0..model.mode().key() {
                let note = model.timelines[i - 1].note(lane);
                let Some(note) = note
                    .map(|note| &model.notes[note])
                    .filter(|note| note.is_normal())
                else {
                    continue;
                };
                if model.timelines[i].note(lane).is_some() || !self.is_hit() {
                    continue;
                }
                let mut start =
                    Note::long_with_range(note.wav, note.micro_start_time, note.micro_duration);
                let note_type = match self.change {
                    LongNoteChange::Add(note_type) => note_type,
                    _ => LongNoteType::ALL[(self.random.next_double() * 3.0 + 1.0) as usize],
                };
                if note_type != LongNoteType::LongNote {
                    assist = AssistLevel::Assist;
                }
                start.long_note_mut().expect("a long note").note_type = note_type;
                let start = model.notes.add(start);
                let end = model.notes.add(Note::long(-2));
                model.set_note(i - 1, lane, Some(start));
                model.set_note(i, lane, Some(end));
                model.notes.set_pair(start, end);
            }
        }
        assist
    }
}

impl PatternModifier for LongNoteModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        match self.change {
            LongNoteChange::Remove => self.remove(model),
            _ => self.add(model),
        }
    }
}

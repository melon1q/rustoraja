use super::{AssistLevel, PatternModifier};
use crate::bms::model::{BmsModel, Note};
use crate::java_random::JavaRandom;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MineNoteChange {
    Remove,
    /// 空いているレーンにランダムに追加する
    AddRandom,
    /// ノーツの隣に追加する
    AddNear,
    /// 空いているレーン全てに追加する
    AddBlank,
}

impl MineNoteChange {
    /// 設定に記録されている順
    pub const ALL: [Self; 4] = [Self::Remove, Self::AddRandom, Self::AddNear, Self::AddBlank];
}

/// 地雷ノーツを除去/追加する譜面オプション
#[derive(Debug, Clone)]
pub struct MineNoteModifier {
    change: MineNoteChange,
    random: JavaRandom,
}

const DAMAGE: f64 = 10.0;

impl MineNoteModifier {
    /// `mode` は [`MineNoteChange::ALL`] の番号。範囲外の場合は `None`
    pub fn new(mode: i32, random: JavaRandom) -> Option<Self> {
        let change = *MineNoteChange::ALL.get(usize::try_from(mode).ok()?)?;
        Some(Self { change, random })
    }

    fn add(&mut self, model: &mut BmsModel) {
        let keys = model.mode().key();
        let mut is_held = vec![false; keys];
        for tl in &mut model.timelines {
            let mut is_blank = vec![false; keys];
            for lane in 0..keys {
                let note = tl.note(lane);
                if let Some(long) = note.and_then(|note| model.notes[note].long_note()) {
                    is_held[lane] = !long.end;
                }
                is_blank[lane] = !is_held[lane] && note.is_none();
            }
            for lane in (0..keys).filter(|&lane| is_blank[lane]) {
                let is_added = match self.change {
                    MineNoteChange::Remove => false,
                    MineNoteChange::AddRandom => self.random.next_double() > 0.9,
                    MineNoteChange::AddNear => {
                        lane > 0 && !is_blank[lane - 1] || lane + 1 < keys && !is_blank[lane + 1]
                    }
                    MineNoteChange::AddBlank => true,
                };
                if is_added {
                    let mine = model.notes.add(Note::mine(-1, DAMAGE));
                    tl.set_note(&mut model.notes, lane, Some(mine));
                }
            }
        }
    }
}

impl PatternModifier for MineNoteModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        if self.change != MineNoteChange::Remove {
            self.add(model);
            return AssistLevel::None;
        }
        let mut assist = AssistLevel::None;
        for tl in &mut model.timelines {
            for lane in 0..tl.lane_count() {
                if tl
                    .note(lane)
                    .is_some_and(|note| model.notes[note].is_mine())
                {
                    assist = AssistLevel::LightAssist;
                    tl.set_note(&mut model.notes, lane, None);
                }
            }
        }
        assist
    }
}

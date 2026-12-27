use super::{AssistLevel, PatternModifier};
use crate::bms::model::{BmsModel, NoteId};

/// BG レーンからノーツを追加する譜面オプション
#[derive(Debug, Clone)]
pub struct ExtraNoteModifier {
    /// 同一タイムラインへの最大ノーツ追加数
    depth: i32,
    /// スクラッチレーンを対象にするかどうか
    scratch: bool,
}

impl ExtraNoteModifier {
    pub fn new(depth: i32, scratch: bool) -> Self {
        Self { depth, scratch }
    }
}

impl PatternModifier for ExtraNoteModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let mut assist = AssistLevel::None;
        let mode = model.mode();
        let keys = mode.key();
        let mut is_held = vec![false; keys];
        let mut last_notes: Vec<Option<NoteId>> = vec![None; keys];
        let mut offset = 0;
        let notes = &mut model.notes;
        for tl in &mut model.timelines {
            let mut is_blank = vec![false; keys];
            for lane in 0..keys {
                let note = tl.note(lane);
                if let Some(long) = note.and_then(|note| notes[note].long_note()) {
                    is_held[lane] = !long.end;
                }
                let is_target = self.scratch || !mode.is_scratch_key(lane);
                is_blank[lane] = is_target && !is_held[lane] && note.is_none();
            }
            for _ in 0..self.depth {
                let Some(&note) = tl.background_notes().first() else {
                    break;
                };
                // 前に同じ音源を置いたレーンから探す
                for _ in 1..keys {
                    if last_notes[offset].is_some_and(|last| notes[last].wav == notes[note].wav) {
                        break;
                    }
                    offset = (offset + 1) % keys;
                }
                let blank = (0..keys)
                    .map(|i| (offset + i) % keys)
                    .find(|&lane| is_blank[lane]);
                if let Some(lane) = blank {
                    last_notes[lane] = Some(note);
                    tl.set_note(notes, lane, Some(note));
                    tl.remove_background_note(note);
                    assist = AssistLevel::Assist;
                }
            }
        }
        assist
    }
}

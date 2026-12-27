use super::pattern_modifier::move_to_background;
use super::{AssistLevel, PatternModifier};
use crate::bms::model::BmsModel;

/// 指定のレーンを自動演奏にするオプション
#[derive(Debug, Clone)]
pub struct AutoplayModifier {
    /// 自動演奏にするレーン
    lanes: Vec<usize>,
    /// 他のレーンのノーツが、この時間(ms)内にある場合だけ自動演奏にする。0 の場合は全て
    margin: i32,
}

impl AutoplayModifier {
    pub fn new(lanes: &[usize], margin: i32) -> Self {
        Self {
            lanes: lanes.to_vec(),
            margin,
        }
    }
}

impl PatternModifier for AutoplayModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let mut assist = AssistLevel::None;
        let keys = model.mode().key();
        let mut is_held = vec![false; keys];
        let mut start = 0;
        for i in 0..model.timelines.len() {
            let time = model.timelines[i].time();
            if self.margin > 0 {
                while model.timelines[start].time() < time - self.margin {
                    for (lane, is_held) in is_held.iter_mut().enumerate() {
                        let note = model.timelines[start].note(lane);
                        if let Some(long) = note.and_then(|note| model.notes[note].long_note()) {
                            *is_held = !long.end;
                        }
                    }
                    start += 1;
                }
                let long_note_ends = self.lanes.iter().filter_map(|&lane| {
                    let note = &model.notes[model.timelines[i].note(lane)?];
                    let pair = note.pair().filter(|_| !note.is_long_end())?;
                    Some(model.notes[pair].time())
                });
                let end = long_note_ends.fold(time, i32::max) + self.margin;
                let is_near = model.timelines[start..]
                    .iter()
                    .take_while(|tl| tl.time() < end)
                    .any(|tl| {
                        (0..keys)
                            .filter(|lane| !self.lanes.contains(lane))
                            .any(|lane| tl.note(lane).is_some() || is_held[lane])
                    });
                if !is_near {
                    continue;
                }
            }
            for &lane in &self.lanes {
                if model.timelines[i].note(lane).is_some() {
                    assist = AssistLevel::Assist;
                }
                move_to_background(model, i, lane);
            }
        }
        assist
    }
}

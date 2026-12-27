use std::ops::Range;

use super::pattern_modifier::move_to_background;
use super::{AssistLevel, PatternModifier};
use crate::bms::model::BmsModel;

/// プラクティス時に選択範囲以外の可視ノーツを BG ノーツに移動する
#[derive(Debug, Clone)]
pub struct PracticeModifier {
    /// 選択範囲(ms)
    range: Range<i64>,
    gauge_type: usize,
}

impl PracticeModifier {
    pub fn new(range: Range<i64>, gauge_type: usize) -> Self {
        Self { range, gauge_type }
    }
}

impl PatternModifier for PracticeModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let total_notes = model.total_notes();
        for i in 0..model.timelines.len() {
            if !self.range.contains(&model.timelines[i].time().into()) {
                for lane in 0..model.mode().key() {
                    move_to_background(model, i, lane);
                }
            }
        }
        // NORMALゲージ以下の時にTOTAL補正をかける
        if self.gauge_type < 3 {
            model.total = model.total * model.total_notes() as f64 / total_notes as f64;
        }
        AssistLevel::Assist
    }
}

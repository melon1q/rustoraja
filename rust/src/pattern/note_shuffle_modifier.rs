use super::pattern_modifier::{player_lanes, random_seed};
use super::randomizer::Randomizer;
use super::{AssistLevel, ChartOption, PatternModifier};
use crate::bms::model::BmsModel;

/// タイムライン単位でノーツを入れ替えるオプション
#[derive(Debug, Clone)]
pub struct NoteShuffleModifier {
    option: ChartOption,
    pub player: usize,
    hran_threshold_bpm: i32,
    pub(super) seed: i64,
}

impl NoteShuffleModifier {
    /// `option` はノーツ単位の譜面オプション。それ以外の場合は何もしない
    pub fn new(option: ChartOption, player: usize, hran_threshold_bpm: i32) -> Self {
        Self {
            option,
            player,
            hran_threshold_bpm,
            seed: random_seed(),
        }
    }
}

impl PatternModifier for NoteShuffleModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let mode = model.mode();
        let lanes = player_lanes(mode, self.player, self.option.modifies_scratch());
        let randomizer = Randomizer::new(
            self.option,
            self.player,
            mode,
            self.hran_threshold_bpm,
            lanes,
            self.seed,
        );
        let Some(mut randomizer) = randomizer else {
            return AssistLevel::None;
        };
        for tl in &mut model.timelines {
            if tl.has_notes() || tl.has_hidden_notes() {
                randomizer.permutate(tl, &mut model.notes);
            }
        }
        randomizer.assist_level()
    }
}

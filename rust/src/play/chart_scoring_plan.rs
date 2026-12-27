use crate::PlayerConfig;
use crate::bms::model::{BmsModel, ChartDecoder, ChartInformation};
use crate::java_random::JavaRandom;
use crate::pattern::{
    ExtraNoteModifier, LongNoteModifier, MineNoteModifier, PatternModifier, ScrollSpeedModifier,
};
use crate::replay_data::ChartModifiers;

/// One preview/play generation of BMS branches and probabilistic LN changes.
#[derive(Debug, Clone)]
pub struct ChartScoringPlan {
    seed: i64,
    selected_randoms: Option<Vec<i32>>,
}

impl Default for ChartScoringPlan {
    fn default() -> Self {
        Self::new(JavaRandom::from_entropy().next_long())
    }
}

impl ChartScoringPlan {
    pub fn new(seed: i64) -> Self {
        Self {
            seed,
            selected_randoms: None,
        }
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// The settings that change the chart at random
    pub fn snapshot(&self, config: &PlayerConfig) -> ChartModifiers {
        ChartModifiers {
            seed: self.seed,
            scroll_mode: config.scroll_mode,
            scroll_section: config.scroll_section,
            scroll_rate: config.scroll_rate,
            longnote_mode: config.longnote_mode,
            longnote_rate: config.longnote_rate,
            mine_mode: config.mine_mode,
            extranote_type: config.extranote_type,
            extranote_depth: config.extranote_depth,
            extranote_scratch: config.extranote_scratch,
        }
    }

    /// Decodes with the branches of #RANDOM that were chosen the first time.
    pub fn decode(
        &mut self,
        decoder: &mut dyn ChartDecoder,
        info: &ChartInformation,
    ) -> Option<BmsModel> {
        if info.selected_randoms.is_some() {
            return decoder.decode(info);
        }
        if let Some(randoms) = &self.selected_randoms {
            let info = ChartInformation {
                selected_randoms: Some(randoms.clone()),
                ..info.clone()
            };
            return decoder.decode(&info);
        }
        let model = decoder.decode(info)?;
        self.adopt(&model);
        Some(model)
    }

    /// Uses the branches of a model that was decoded elsewhere, unless some were chosen already.
    pub fn adopt(&mut self, model: &BmsModel) {
        let randoms = model.random().unwrap_or_default();
        self.selected_randoms
            .get_or_insert_with(|| randoms.to_vec());
    }
}

/// The modifiers for a snapshot of the settings, in the order in which they are applied
pub fn modifiers(settings: &ChartModifiers) -> Vec<Box<dyn PatternModifier>> {
    let random = |mask| JavaRandom::new(settings.seed ^ mask);
    let mut modifiers: Vec<Box<dyn PatternModifier>> = Vec::new();
    // 0 stands for no change
    if let Some(modifier) = ScrollSpeedModifier::new(
        settings.scroll_mode - 1,
        settings.scroll_section,
        settings.scroll_rate,
        random(0x5343_524f_4c4c),
    ) {
        modifiers.push(Box::new(modifier));
    }
    let long_note = LongNoteModifier::new(
        settings.longnote_mode - 1,
        settings.longnote_rate,
        random(0),
    );
    if let Some(modifier) = long_note {
        modifiers.push(Box::new(modifier));
    }
    if let Some(modifier) = MineNoteModifier::new(settings.mine_mode - 1, random(0x4d49_4e45)) {
        modifiers.push(Box::new(modifier));
    }
    if settings.extranote_depth > 0 {
        let modifier = ExtraNoteModifier::new(settings.extranote_depth, settings.extranote_scratch);
        modifiers.push(Box::new(modifier));
    }
    modifiers
}

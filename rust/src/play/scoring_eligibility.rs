use super::SecondaryScoringRule;
use crate::PlayerConfig;

/// Save eligibility and assist labels belong to the rule that actually uses an option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoringEligibility {
    pub update_score: bool,
    pub assist: i32,
}

impl ScoringEligibility {
    pub fn resolve(
        rule: SecondaryScoringRule,
        config: &PlayerConfig,
        common_allowed: bool,
        common_assist: i32,
        apply_custom_judge: bool,
    ) -> Self {
        let rates = [
            config.key_judge_window_rate_perfect_great,
            config.key_judge_window_rate_great,
            config.key_judge_window_rate_good,
            config.scratch_judge_window_rate_perfect_great,
            config.scratch_judge_window_rate_great,
            config.scratch_judge_window_rate_good,
            config.longnote_margin_rate,
        ];
        let expanded = apply_custom_judge
            && rule == SecondaryScoringRule::Beatoraja
            && config.custom_judge
            && rates.iter().any(|&rate| rate > 100);
        let assist = if expanded {
            common_assist.max(2)
        } else {
            common_assist
        };
        Self {
            update_score: common_allowed && assist == 0,
            assist,
        }
    }
}

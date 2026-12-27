use super::angolmois_engine::FRAME_US;
use super::bms_player_rule::is_ordinary_long_note;
use super::{
    AngolmoisChart, AngolmoisChartError, BmsPlayerRule, ChartParameters, GrooveGauge,
    SecondaryScoringRule,
};
use crate::bms::model::{BmsModel, Mode};
use crate::{BmsPlayerMode, ReplayData, bms_player_mode};

/// Frozen before play. The effective rule owns note consumption, sound, gauges and closure for the whole song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryScoringSelection {
    pub requested: SecondaryScoringRule,
    pub effective: SecondaryScoringRule,
    /// Why another rule than the requested one is used. Empty if there is no reason to give.
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoringInfo {
    pub notes: i32,
    pub maximum_score: i32,
}

/// Number of notes and the maximum score of a chart under a rule
pub fn scoring_info(
    effective: SecondaryScoringRule,
    model: &BmsModel,
) -> Result<ScoringInfo, AngolmoisChartError> {
    let notes = match effective {
        SecondaryScoringRule::Angolmois => {
            let engine = AngolmoisChart::new(model)?.engine;
            return Ok(ScoringInfo {
                notes: engine.notes(),
                maximum_score: engine.max_score(),
            });
        }
        SecondaryScoringRule::Pulsus => {
            let notes = model.lane_notes();
            notes.filter(|note| !note.is_mine()).count()
        }
        _ => model.total_notes(),
    };
    Ok(ScoringInfo {
        notes: notes as i32,
        maximum_score: notes as i32 * 2,
    })
}

/// What decides whether a rule can be used
#[derive(Clone, Copy)]
pub struct PlayConditions<'a> {
    /// The mode before the key mode was converted
    pub original_mode: Mode,
    pub play_mode: BmsPlayerMode,
    pub is_course: bool,
    pub gauge: usize,
    pub chart: Option<&'a ChartParameters>,
}

impl PrimaryScoringSelection {
    pub fn standard() -> Self {
        Self::selected(SecondaryScoringRule::Beatoraja)
    }

    fn selected(rule: SecondaryScoringRule) -> Self {
        Self {
            requested: rule,
            effective: rule,
            reason: String::new(),
        }
    }

    fn fallback(rule: SecondaryScoringRule, reason: &str) -> Self {
        Self {
            requested: rule,
            effective: SecondaryScoringRule::Beatoraja,
            reason: reason.into(),
        }
    }

    pub fn is_standard(&self) -> bool {
        self.effective == SecondaryScoringRule::Beatoraja
    }

    /// The rule a replay was recorded with
    pub fn resolve_replay(
        replay: &ReplayData,
        model: &BmsModel,
        conditions: &PlayConditions,
    ) -> Self {
        let by_id = |id: &Option<String>| id.as_deref().and_then(SecondaryScoringRule::by_id);
        let Some(rule) = by_id(&replay.primary_scoring_rule_id) else {
            return Self::standard();
        };
        if replay.scoring_rule_version != 1 {
            return Self::fallback(rule, "Unsupported replay rule version");
        }
        if rule == SecondaryScoringRule::Angolmois && replay.scoring_frame_us != FRAME_US {
            return Self::fallback(rule, "Unsupported replay frame period");
        }
        let requested = by_id(&replay.requested_primary_scoring_rule_id);
        if let Some(requested) = requested
            && rule == SecondaryScoringRule::Beatoraja
        {
            let reason = &replay.primary_scoring_fallback_reason;
            return Self::fallback(requested, reason.as_deref().unwrap_or(""));
        }
        let conditions = PlayConditions {
            gauge: replay.gauge as usize,
            ..*conditions
        };
        Self::resolve(rule, model, &conditions)
    }

    /// Selection preview uses the same eligibility checks as play, before chart normalization.
    pub fn preview(requested: SecondaryScoringRule, model: &BmsModel, gauge: usize) -> Self {
        let path = model.path().unwrap_or("").to_lowercase();
        let chart = (!path.ends_with(".bmson")).then(|| ChartParameters::from_bms(model));
        let conditions = PlayConditions {
            original_mode: model.mode(),
            play_mode: BmsPlayerMode::PLAY,
            is_course: false,
            gauge,
            chart: chart.as_ref(),
        };
        Self::resolve(requested, model, &conditions)
    }

    pub fn resolve(
        requested: SecondaryScoringRule,
        model: &BmsModel,
        conditions: &PlayConditions,
    ) -> Self {
        match unsupported_reason(requested, model, conditions) {
            Some(reason) => Self::fallback(requested, &reason),
            None => Self::selected(requested),
        }
    }
}

fn unsupported_reason(
    rule: SecondaryScoringRule,
    model: &BmsModel,
    conditions: &PlayConditions,
) -> Option<String> {
    use SecondaryScoringRule as Rule;

    let gauge = conditions.gauge;
    let is_single_play = !conditions.is_course
        && matches!(
            conditions.play_mode.mode,
            bms_player_mode::Mode::Play | bms_player_mode::Mode::Replay
        );
    let reason = match rule {
        Rule::Beatoraja => return None,
        _ if !is_single_play => "Single-song play only",
        _ if model.mode() != conditions.original_mode => "Converted key mode",
        Rule::Raindrop | Rule::Bemuse => {
            "Timing-only profile; dedicated gauge system is not implemented"
        }
        Rule::Lr2 => {
            let selected = BmsPlayerRule::select(
                BmsPlayerRule::LunaticRave2,
                model,
                conditions.original_mode,
                BmsPlayerMode::PLAY,
                false,
                gauge,
                conditions.chart,
            );
            if selected == BmsPlayerRule::LunaticRave2 {
                return None;
            }
            "Unsupported gauge, key mode or LN format"
        }
        _ if model.mode() != Mode::Beat7K => "7 KEY only",
        Rule::Angolmois => match gauge {
            GrooveGauge::NORMAL => match AngolmoisChart::new(model) {
                Ok(chart) if chart.engine.notes() == 0 => "Empty chart",
                Ok(_) => return None,
                Err(error) => return Some(format!("Unsupported chart: {error}")),
            },
            _ => "Unsupported gauge",
        },
        Rule::Pulsus => {
            let is_supported_gauge = matches!(
                gauge,
                GrooveGauge::NORMAL | GrooveGauge::EASY | GrooveGauge::HARD
            );
            let is_supported = |note: &crate::bms::model::Note| {
                note.long_note().is_none_or(|note| {
                    note.pair.is_some() && is_ordinary_long_note(model, note.note_type)
                })
            };
            if !is_supported_gauge {
                "Unsupported gauge"
            } else if model.lane_notes().all(is_supported) {
                return None;
            } else {
                "Unsupported LN format"
            }
        }
    };
    Some(reason.into())
}

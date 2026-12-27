use super::judge_manager::{JudgeContext, JudgeSettings};
use super::secondary_judging_group::{GaugeSamples, Judgment, Outcome};
use super::{BmsPlayerRule, GrooveGauge, JudgeManager, PulsusNoteRules};
use crate::bms::model::{BmsModel, Mode};
use crate::input::KeyEvent;
use crate::{ClearType, PlayerConfig};

/// In-memory, silent run.
pub(super) struct SecondaryJudging {
    judge: JudgeManager,
    model: BmsModel,
    gauge: GrooveGauge,
    config: PlayerConfig,
    end_us: i64,
    samples: GaugeSamples,
    last_processed_us: i64,
    outcome: Outcome,
}

impl SecondaryJudging {
    /// `rule`: `None` for the standard rule of the chart
    pub fn new(
        settings: &JudgeSettings,
        end_us: i64,
        start_gauge: usize,
        rule: Option<BmsPlayerRule>,
    ) -> Self {
        let model = settings.model.clone();
        let chart = settings.chart;
        let (judge, gauge) = match (rule, chart) {
            (Some(BmsPlayerRule::LunaticRave2), Some(chart)) => (
                JudgeManager::lunatic_rave2(settings, true),
                GrooveGauge::lunatic_rave2(&model, start_gauge, chart),
            ),
            _ => {
                let is_pulsus = rule == Some(BmsPlayerRule::Pulsus)
                    && model.mode() == Mode::Beat7K
                    && settings.original_mode == Mode::Beat7K;
                let rules = is_pulsus.then(|| PulsusNoteRules::for_rank(model.judge_type.bms_rank));
                let gauge = if is_pulsus {
                    GrooveGauge::pulsus(&model, start_gauge, chart, false)
                } else {
                    let property = BmsPlayerRule::for_mode(model.mode()).gauge();
                    GrooveGauge::standard(&(&model).into(), start_gauge, property)
                };
                (JudgeManager::standard(settings, rule, rules, true), gauge)
            }
        };
        Self {
            judge,
            model,
            gauge,
            config: settings.scoring_config.clone(),
            end_us,
            samples: GaugeSamples::default(),
            last_processed_us: 0,
            outcome: Outcome::Running,
        }
    }

    pub fn is_running(&self) -> bool {
        self.outcome == Outcome::Running
    }

    pub fn advance(
        &mut self,
        now_us: i64,
        events: &[KeyEvent],
        legacy: &[KeyEvent],
        overflow: bool,
    ) {
        if overflow {
            self.outcome = Outcome::InputLost;
            return;
        }
        if self.samples.is_empty() {
            self.sample_gauge(0);
        }
        let mut context = JudgeContext {
            model: &mut self.model,
            gauges: std::slice::from_mut(&mut self.gauge),
            timers: None,
            output: &mut (),
        };
        self.judge
            .update_captured(&mut context, now_us, events, legacy);
        let processed_us = self.judge.processed_through(now_us);
        let is_failed = self.gauge.is_failed();
        if self.gauge.update_auto_shift(&self.config, is_failed) {
            self.outcome = Outcome::Failed;
        } else if now_us >= self.end_us {
            self.outcome = Outcome::Finished;
        }
        self.last_processed_us = processed_us.max(self.last_processed_us).min(self.end_us);
        if !self.is_running() || self.samples.is_due(self.last_processed_us) {
            self.sample_gauge(self.last_processed_us);
        }
    }

    pub fn finish(mut self, primary_finished: bool) -> Judgment {
        self.judge.complete_score_statistics();
        let score = self.judge.score(0).clone();
        let passed = score.passnotes;
        if self.is_running() {
            // A manual exit can skip the post-song margin after all judgments are settled.
            self.outcome = if primary_finished && score.notes > 0 && passed == score.notes {
                Outcome::Finished
            } else {
                Outcome::Interrupted
            };
        }
        self.sample_gauge(self.last_processed_us);
        let min_bp = (3..6).map(|judge| score.judge_count(judge)).sum::<i32>();
        Judgment {
            outcome: self.outcome,
            passed,
            exscore: score.exscore(),
            max_combo: score.maxcombo,
            judge_counts: std::array::from_fn(|i| score.judge_count_side(i / 2, i % 2 == 0)),
            gauge_type: self.gauge.gauge_type(),
            gauge_value: self.gauge.value(),
            notes: score.notes,
            min_bp: min_bp + score.notes - passed,
            clear: self.clear_type(),
            native_score: None,
            gauge_changed: self.gauge.is_type_changed(),
            timing: self.judge.timing_data(),
            details: score,
            gauge_history: self.samples.into_history(self.gauge, self.end_us),
        }
    }

    fn sample_gauge(&mut self, time_us: i64) {
        let values = self.gauge.gauges().iter().map(|gauge| gauge.value());
        self.samples.add(time_us, values);
    }

    fn clear_type(&self) -> ClearType {
        if self.outcome != Outcome::Finished {
            return ClearType::Failed;
        }
        if let Some(clear) = self.judge.completed_combo_clear(&self.gauge) {
            return clear;
        }
        if !self.gauge.is_qualified() {
            return ClearType::Failed;
        }
        let score = self.judge.score(0);
        let passed = score.passnotes;
        let is_full_combo = passed > 0 && passed == self.judge.combo(0) && passed == score.notes;
        if !self.judge.is_standard() || !is_full_combo {
            self.gauge.clear_type()
        } else if score.judge_count(2) != 0 {
            ClearType::FullCombo
        } else if score.judge_count(1) == 0 {
            ClearType::Max
        } else {
            ClearType::Perfect
        }
    }
}

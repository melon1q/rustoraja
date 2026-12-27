use super::angolmois_engine::{AngolmoisError, Judgement, Listener};
use super::angolmois_judge::{engine_key, judge_area};
use super::judge_manager::{JudgeSettings, TimingData};
use super::secondary_judging_group::{GaugeSamples, Judgment, Outcome};
use super::{AngolmoisChart, AngolmoisEngine, BmsPlayerRule, GrooveGauge, JudgeAlgorithm};
use crate::bms::model::Mode;
use crate::input::KeyEvent;
use crate::{ClearType, ScoreData};

/// Silent single-song C Angolmois scoring, clocked independently of render/judge callback cadence.
pub(super) struct AngolmoisSecondary {
    engine: AngolmoisEngine,
    end_us: i64,
    offset_us: i64,
    key_to_lane: Vec<usize>,
    samples: GaugeSamples,
    outcome: Outcome,
    last_us: i64,
    statistics: Statistics,
}

#[derive(Debug, Default)]
struct Statistics {
    timings: Vec<i32>,
    total_duration: i64,
    timed_notes: i32,
}

impl Listener for Statistics {
    fn judge(&mut self, judgement: Judgement) {
        let is_hit = judgement.grade > 0;
        if is_hit {
            self.timings.push(judgement.signed_ms as i32);
        }
        if judgement.vanish {
            self.timed_notes += 1;
            self.total_duration += if is_hit {
                ((judgement.signed_ms * 1000.0) as i64).abs()
            } else {
                1_000_000
            };
        }
    }
}

impl AngolmoisSecondary {
    /// `None` if the chart is unsupported or has no notes
    pub fn new(settings: &JudgeSettings, end_us: i64) -> Option<Self> {
        let engine = AngolmoisChart::new(settings.model).ok()?.engine;
        if engine.notes() == 0 {
            return None;
        }
        let mut run = Self {
            end_us,
            offset_us: engine.origin_delay_us() - settings.margin_time * 1000,
            engine,
            key_to_lane: settings.lanes.key_to_lane().to_vec(),
            samples: GaugeSamples::default(),
            outcome: Outcome::Running,
            last_us: 0,
            statistics: Statistics::default(),
        };
        run.sample(0);
        Some(run)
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
    ) -> Result<(), AngolmoisError> {
        for event in legacy {
            self.offer(event)?;
        }
        if overflow {
            self.outcome = Outcome::InputLost;
            return Ok(());
        }
        for event in events {
            self.offer(event)?;
        }
        let limit = now_us.min(self.end_us);
        self.engine
            .advance(limit + self.offset_us, &mut self.statistics)?;
        self.last_us = self.last_us.max(limit);
        if self.engine.is_failed() {
            self.outcome = Outcome::Failed;
        } else if now_us >= self.end_us {
            self.outcome = self.settled_outcome();
        }
        if !self.is_running() || self.samples.is_due(self.last_us) {
            self.sample(self.last_us);
        }
        Ok(())
    }

    fn settled_outcome(&self) -> Outcome {
        if self.engine.is_settled() {
            Outcome::Finished
        } else {
            Outcome::Interrupted
        }
    }

    fn offer(&mut self, event: &KeyEvent) -> Result<(), AngolmoisError> {
        match engine_key(event.key, &self.key_to_lane) {
            Some(key) => self
                .engine
                .offer(key, event.pressed, event.time + self.offset_us),
            None => Ok(()),
        }
    }

    fn gauge_value(&self) -> f32 {
        self.engine.gauge() as f32 * 100.0 / 512.0
    }

    fn sample(&mut self, time_us: i64) {
        self.samples.add(time_us, [self.gauge_value(); 3]);
    }

    pub fn finish(mut self, primary_finished: bool) -> Judgment {
        if self.is_running() {
            self.outcome = if primary_finished {
                self.settled_outcome()
            } else {
                Outcome::Interrupted
            };
        }
        self.sample(self.last_us);
        let engine = &self.engine;
        let counts = *engine.counts();
        let notes = engine.notes();
        let is_cleared = self.outcome == Outcome::Finished && engine.gauge() >= 150;
        let mut gauge = GrooveGauge::angolmois();
        gauge.sync_angolmois(engine);
        let missing = i64::from((notes - self.statistics.timed_notes).max(0));
        let duration = self.statistics.total_duration + missing * 1_000_000;
        let mut details = ScoreData::new(Mode::Beat7K);
        details.total_duration = duration;
        details.avgjudge = duration.checked_div(notes.into()).unwrap_or(i64::MAX);
        details.rule = Some(BmsPlayerRule::Angolmois);
        details.rule_progress_maxima = Some(engine.progress_maxima().to_vec());
        details.judge_algorithm = Some(JudgeAlgorithm::Lowest);
        Judgment {
            outcome: self.outcome,
            passed: engine.passed(),
            exscore: (counts[0] + counts[1]) * 2 + counts[2] + counts[3],
            max_combo: engine.max_combo(),
            judge_counts: counts,
            gauge_type: GrooveGauge::NORMAL,
            gauge_value: self.gauge_value(),
            notes,
            min_bp: counts[6..10].iter().sum::<i32>() + notes - engine.passed(),
            clear: if is_cleared {
                ClearType::Normal
            } else {
                ClearType::Failed
            },
            native_score: Some((engine.score(), engine.max_score())),
            details,
            gauge_changed: false,
            timing: TimingData {
                timings: self.statistics.timings,
                judge_area: judge_area(),
            },
            gauge_history: self.samples.into_history(gauge, self.end_us),
        }
    }
}

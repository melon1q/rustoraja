use std::collections::HashSet;

use super::angolmois_engine::AngolmoisError;
use super::angolmois_secondary::AngolmoisSecondary;
use super::judge_manager::{JudgeSettings, TimingData};
use super::secondary_judging::SecondaryJudging;
use super::{BmsPlayerRule, GrooveGauge, PrimaryScoringSelection, SecondaryScoringRule};
use crate::bms::model::Mode;
use crate::input::KeyEvent;
use crate::{ClearType, ScoreData, bms_player_mode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    Running,
    Finished,
    Failed,
    Interrupted,
    InputLost,
}

/// Gauge samples for the result screen
#[derive(Debug, Clone, PartialEq)]
pub struct GaugeHistory {
    pub gauge: GrooveGauge,
    /// Values of each gauge at each of the times
    pub values: Vec<Vec<f32>>,
    pub times_us: Vec<i64>,
    pub duration_us: i64,
}

/// The result of one secondary rule
#[derive(Debug, Clone)]
pub struct Judgment {
    pub outcome: Outcome,
    pub passed: i32,
    pub exscore: i32,
    pub max_combo: i32,
    /// FAST and SLOW counts of PG, GR, GD, BD, PR and MS
    pub judge_counts: [i32; 12],
    pub gauge_type: usize,
    pub gauge_value: f32,
    pub notes: i32,
    pub min_bp: i32,
    pub clear: ClearType,
    pub gauge_history: GaugeHistory,
    /// The score of a rule that has its own points
    pub native_score: Option<(i32, i32)>,
    /// Judge difference, ghost, rule and the other details of the score
    pub details: ScoreData,
    pub gauge_changed: bool,
    pub timing: TimingData,
}

/// Gauge samples during the play
#[derive(Debug, Clone, Default)]
pub(super) struct GaugeSamples {
    values: Vec<Vec<f32>>,
    times_us: Vec<i64>,
}

impl GaugeSamples {
    const INTERVAL_US: i64 = 500_000;

    /// Samples the gauges, replacing the last sample if it has the same time
    pub fn add(&mut self, time_us: i64, values: impl IntoIterator<Item = f32>) {
        let is_same_time = self.times_us.last() == Some(&time_us);
        if !is_same_time {
            self.times_us.push(time_us);
        }
        for (i, value) in values.into_iter().enumerate() {
            if self.values.len() == i {
                self.values.push(Vec::new());
            }
            if is_same_time {
                self.values[i].pop();
            }
            self.values[i].push(value);
        }
    }

    pub fn is_due(&self, time_us: i64) -> bool {
        let last = self.times_us.last();
        last.is_none_or(|last| time_us - last >= Self::INTERVAL_US)
    }

    pub fn is_empty(&self) -> bool {
        self.times_us.is_empty()
    }

    pub fn into_history(self, gauge: GrooveGauge, duration_us: i64) -> GaugeHistory {
        GaugeHistory {
            gauge,
            values: self.values,
            times_us: self.times_us,
            duration_us,
        }
    }
}

enum Run {
    Judge(Box<SecondaryJudging>),
    Angolmois(Box<AngolmoisSecondary>),
}

struct Entry {
    rule: SecondaryScoringRule,
    run: Run,
    /// Why the rule was stopped. It has no result then.
    error: Option<AngolmoisError>,
}

impl Entry {
    fn is_running(&self) -> bool {
        self.error.is_none()
            && match &self.run {
                Run::Judge(run) => run.is_running(),
                Run::Angolmois(run) => run.is_running(),
            }
    }
}

/// Fan out a single input snapshot without sharing mutable charts, gauges or scores between rules.
pub struct SecondaryJudgingGroup {
    entries: Vec<Entry>,
}

impl SecondaryJudgingGroup {
    /// The rules to run besides the primary one, from the ids in the settings
    pub fn select_rules(
        ids: &[String],
        primary: &PrimaryScoringSelection,
    ) -> Vec<SecondaryScoringRule> {
        let mut rules: Vec<_> = ids.iter().map(String::as_str).collect();
        rules.retain(|&id| id != primary.requested.id() && id != primary.effective.id());
        if !primary.is_standard() {
            rules.push(SecondaryScoringRule::Beatoraja.id());
        }
        let mut seen = HashSet::new();
        rules.retain(|&id| seen.insert(id));
        rules
            .into_iter()
            .filter_map(SecondaryScoringRule::by_id)
            .collect()
    }

    /// `None` if no rule can judge the play. The settings are those of the primary judge.
    ///
    /// - `is_course`: whether the play is part of a course
    /// - `end_us`: end of the play
    /// - `beatoraja_gauge`: gauge of the standard rule
    pub fn new(
        settings: &JudgeSettings,
        rules: &[SecondaryScoringRule],
        is_course: bool,
        end_us: i64,
        beatoraja_gauge: usize,
    ) -> Option<Self> {
        let gauge = settings.scoring_config.gauge as usize;
        let is_single_play = settings.play_mode.mode == bms_player_mode::Mode::Play && !is_course;
        let run = |rule: SecondaryScoringRule| {
            let judge = |gauge, rule| {
                let judging = SecondaryJudging::new(settings, end_us, gauge, rule);
                Some(Run::Judge(Box::new(judging)))
            };
            match rule {
                SecondaryScoringRule::Beatoraja => judge(beatoraja_gauge, None),
                SecondaryScoringRule::Lr2 => {
                    let gauge = super::groove_gauge::map_beatoraja_gauge(gauge);
                    let requested = BmsPlayerRule::LunaticRave2;
                    let selected = BmsPlayerRule::select(
                        requested,
                        settings.model,
                        settings.original_mode,
                        settings.play_mode,
                        is_course,
                        gauge,
                        settings.chart,
                    );
                    if selected == requested {
                        judge(gauge, Some(requested))
                    } else {
                        None
                    }
                }
                _ if !is_single_play => None,
                SecondaryScoringRule::Angolmois => {
                    let is_7k = settings.model.mode() == Mode::Beat7K
                        && settings.original_mode == Mode::Beat7K;
                    let run = is_7k.then(|| AngolmoisSecondary::new(settings, end_us))??;
                    Some(Run::Angolmois(Box::new(run)))
                }
                SecondaryScoringRule::Pulsus
                | SecondaryScoringRule::Raindrop
                | SecondaryScoringRule::Bemuse => judge(gauge, Some(rule.score_rule())),
            }
        };
        let entries: Vec<_> = rules
            .iter()
            .filter_map(|&rule| {
                Some(Entry {
                    rule,
                    run: run(rule)?,
                    error: None,
                })
            })
            .collect();
        (!entries.is_empty()).then_some(Self { entries })
    }

    pub fn is_running(&self) -> bool {
        self.entries.iter().any(Entry::is_running)
    }

    /// Judges up to `now_us`.
    ///
    /// - `events`: events of the queued keys
    /// - `legacy`: last changes of the other keys
    /// - `overflow`: whether queued events were lost
    pub fn advance(
        &mut self,
        now_us: i64,
        events: &[KeyEvent],
        legacy: &[KeyEvent],
        overflow: bool,
    ) {
        for entry in self.entries.iter_mut().filter(|entry| entry.is_running()) {
            match &mut entry.run {
                Run::Judge(run) => run.advance(now_us, events, legacy, overflow),
                Run::Angolmois(run) => {
                    entry.error = run.advance(now_us, events, legacy, overflow).err();
                }
            }
        }
    }

    /// The results of the rules, without those that stopped because of an error.
    pub fn finish(self, primary_finished: bool) -> Vec<(SecondaryScoringRule, Judgment)> {
        let entries = self.entries.into_iter();
        entries
            .filter(|entry| entry.error.is_none())
            .map(|entry| {
                let judgment = match entry.run {
                    Run::Judge(run) => run.finish(primary_finished),
                    Run::Angolmois(run) => run.finish(primary_finished),
                };
                (entry.rule, judgment)
            })
            .collect()
    }
}

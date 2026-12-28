use std::collections::BTreeSet;
use std::sync::Arc;

use super::secondary_judging_group::{Judgment, Outcome};
use super::{BmsPlayer, BmsPlayerRule, SecondaryScoringRule, angolmois_engine};
use crate::bms::model::BmsModel;
use crate::main_state::PlayState;
use crate::pattern::key_mode_convert::ConvertSetting;
use crate::play_data_accessor::{ScoreAttempt, ScoreOutcome};
use crate::player_resource::AlternateResultScore;
use crate::{ClearType, MainContext, ReplayData, ScoreData, score_trophies};

fn has_judged_notes(score: &ScoreData) -> bool {
    (0..4).map(|judge| score.judge_count(judge)).sum::<i32>() > 0
}

/// 譜面のオプションを、スコアに記録する番号にする。10 の位から 2P、100 の位は DP のオプション
fn option_and_seed(options: &ReplayData, is_double: bool) -> (i32, i64) {
    let (mut option, mut seed) = (options.randomoption, options.randomoptionseed);
    if is_double {
        option += options.randomoption2 * 10 + options.doubleoption * 100;
        seed = seed.wrapping_add(options.randomoption2seed.wrapping_mul(65536 * 256));
    }
    (option, seed)
}

fn local_attempt(model: &BmsModel, judgment: &Judgment) -> Option<ScoreAttempt> {
    let mode = model.contains_undefined_long_note().then(|| model.lntype());
    let (native_score, native_max_score) = judgment.native_score.unwrap_or((-1, -1));
    Some(ScoreAttempt {
        sha256: model.sha256.clone(),
        mode: mode.unwrap_or(0),
        outcome: match judgment.outcome {
            Outcome::Finished => ScoreOutcome::Finished,
            Outcome::Failed => ScoreOutcome::Failed,
            Outcome::Interrupted => ScoreOutcome::Interrupted,
            Outcome::InputLost => ScoreOutcome::InputLost,
            Outcome::Running => return None,
        },
        notes: judgment.notes,
        passed: judgment.passed,
        combo: judgment.max_combo,
        minbp: judgment.min_bp,
        clear: judgment.clear,
        gauge: if judgment.gauge_changed {
            -1
        } else {
            judgment.gauge_type as i32
        },
        gauge_value: judgment.gauge_value,
        judge_counts: judgment.judge_counts,
        native_score,
        native_max_score,
        metadata: None,
    })
}

impl BmsPlayer {
    fn fill_shared_metadata(&self, main: &MainContext, score: &mut ScoreData, assist: i32) {
        let Some(setup) = self.setup() else {
            return;
        };
        score.playtime = self.play_time().playtime();
        let is_double = setup.model.mode().player() == 2;
        (score.option, score.seed) = option_and_seed(&setup.options, is_double);
        score.assist = assist;
        score.device_type = Some(main.input.device_type);
        score.skin = main.skin.credit.as_ref().map(|(name, _)| name.clone());
        if score.clear != ClearType::Failed.id() && assist > 0 {
            score.clear = assisted_clear(assist).id();
        }
    }

    fn clear_type(&mut self, is_course: bool) -> ClearType {
        let state = self.state();
        let assist = self.setup().map_or(0, |setup| setup.assist);
        let Some((judge, gauge)) = self.judge_and_gauge() else {
            return ClearType::Failed;
        };
        if state == PlayState::Finished
            && assist == 0
            && !is_course
            && let Some(clear) = judge.completed_combo_clear(gauge)
        {
            return clear;
        }
        if state == PlayState::Failed || !gauge.is_qualified() {
            return ClearType::Failed;
        }
        let score = judge.score(0);
        if assist > 0 {
            if is_course {
                ClearType::Failed
            } else {
                assisted_clear(assist)
            }
        } else if judge.past_notes(0) == judge.combo(0) {
            match (score.judge_count(1), score.judge_count(2)) {
                (0, 0) => ClearType::Max,
                (_, 0) => ClearType::Perfect,
                _ => ClearType::FullCombo,
            }
        } else if is_course {
            ClearType::Failed
        } else {
            gauge.clear_type()
        }
    }

    /// プレイの結果をまとめ、リプレイを用意する。一つも判定していなければ `None`
    pub(super) fn create_score(&mut self, main: &mut MainContext) -> Option<ScoreData> {
        let is_course = main.resource.course_models.is_some();
        let selection = main.resource.primary_scoring_selection();
        let timing = self.judge()?.timing_data();
        let resource = &mut main.resource;
        resource.set_scoring_timing(selection.effective, timing);
        let sha256 = self.setup()?.model.sha256.clone();
        // 標準でないルールで空でも、beatoraja の判定があれば残す
        let has_standard_judgments = !selection.is_standard()
            && resource.alternate_scores.iter().any(|other| {
                other.rule == SecondaryScoringRule::Beatoraja
                    && other.score.sha256 == sha256
                    && has_judged_notes(&other.score)
            });
        if !is_course && !has_judged_notes(self.judge()?.score(0)) && !has_standard_judgments {
            return None;
        }
        let clear = self.clear_type(is_course);
        let (judge, gauge) = self.judge_and_gauge()?;
        let past_notes = judge.past_notes(0);
        let ghost = judge.ghost(0).to_vec();
        let gauge = if gauge.is_type_changed() {
            -1
        } else {
            gauge.gauge_type() as i32
        };
        let score = judge.score_mut(0);
        score.clear = clear.id();
        score.gauge = gauge;
        score.encode_ghost(&ghost);
        score.passnotes = past_notes;
        let misses: i32 = (3..6).map(|judge| score.judge_count(judge)).sum();
        score.minbp = misses + score.notes - past_notes;
        judge.complete_score_statistics();
        let mut score = judge.score(0).clone();
        let assist = self.setup()?.assist;
        self.fill_shared_metadata(main, &mut score, assist);
        *self.judge_and_gauge()?.0.score_mut(0) = score.clone();
        self.create_replay(main);
        Some(score)
    }

    /// リプレイデータ保存。スコア保存されない場合はリプレイ保存しない
    fn create_replay(&self, main: &mut MainContext) {
        let Some(setup) = self.setup() else {
            return;
        };
        let selection = main.resource.primary_scoring_selection();
        let options = &setup.options;
        let gauge_2p = if self.judge().is_some_and(|judge| judge.is_battle()) {
            setup.gauge_option_2p(main)
        } else {
            -1
        };
        let keys = &main.input.queued_keys;
        let [config, config_2p] = self.replay_configs().clone();
        let is_angolmois = setup.rule == BmsPlayerRule::Angolmois;
        let saved = main.resource.replay.take().unwrap_or_default();
        let mut replay = ReplayData {
            player: Some(main.player.name.clone()),
            sha256: Some(setup.model.sha256.clone()),
            mode: main.player.lnmode,
            date: main.now / 1000,
            keylog: main.input.key_log(),
            keyinput: None,
            keyboard_event_keys: Some(keys.keyboard.clone()),
            controller_event_keys: Some(keys.controller.clone()),
            mouse_scratch_event_keys: Some(keys.mouse_scratch.clone()),
            lane_shuffle_pattern: options.lane_shuffle_pattern.clone(),
            rand: options.rand.clone(),
            gauge: main.player.gauge,
            gauge_2p,
            primary_scoring_rule_id: Some(selection.effective.id().into()),
            requested_primary_scoring_rule_id: Some(selection.requested.id().into()),
            primary_scoring_fallback_reason: Some(selection.reason),
            scoring_frame_us: if is_angolmois {
                angolmois_engine::FRAME_US
            } else {
                0
            },
            chart_modifiers: options.chart_modifiers.clone(),
            scoring_settings: options.scoring_settings.clone(),
            judge_algorithm: options.judge_algorithm.clone(),
            seven_to_nine_hran_threshold_bpm: options.seven_to_nine_hran_threshold_bpm,
            randomoption: options.randomoption,
            randomoptionseed: options.randomoptionseed,
            randomoption2: options.randomoption2,
            randomoption2seed: options.randomoption2seed,
            doubleoption: options.doubleoption,
            config,
            config_2p,
            ..saved
        };
        ConvertSetting::from_replay(options, ConvertSetting::default()).write_to(&mut replay);
        main.resource.replay = Some(replay);
    }

    /// 副判定の結果を保存し、リザルト画面で切り替えて見られるようにする
    pub(super) fn save_secondary_results(
        &self,
        main: &mut MainContext,
        results: Vec<(SecondaryScoringRule, Judgment)>,
    ) {
        let Some(setup) = self.setup() else {
            return;
        };
        let model = &setup.model;
        let mut display = Vec::new();
        for (rule, judgment) in results {
            let outcome = judgment.outcome;
            log::info!("{} secondary result: {outcome:?}", rule.display_name());
            let Some(attempt) = local_attempt(model, &judgment) else {
                continue;
            };
            let eligibility = main.resource.scoring_eligibility(rule);
            let mut score = attempt.to_score_data(Some(model.mode()));
            self.fill_shared_metadata(main, &mut score, eligibility.assist);
            let is_ended = matches!(outcome, Outcome::Finished | Outcome::Failed);
            let trophies = if eligibility.update_score && is_ended {
                score_trophies::for_attempt(&score)
            } else {
                BTreeSet::new()
            };
            score.trophy = score_trophies::merge("", &trophies);
            let attempt = attempt.with_metadata(&score);
            let play_data = &main.library.play_data;
            let is_standard = rule == SecondaryScoringRule::Beatoraja;
            if outcome != Outcome::InputLost {
                let previous = if is_standard {
                    play_data.read_score_data(model, main.player.lnmode)
                } else {
                    play_data.read_rule_best(rule, &attempt.sha256, attempt.mode)
                };
                let original_mode = main.resource.original_mode.unwrap_or(model.mode());
                score.rule = Some(if is_standard {
                    BmsPlayerRule::for_mode(original_mode)
                } else {
                    rule.score_rule()
                });
                display.push(AlternateResultScore {
                    rule,
                    score: Arc::new(score),
                    previous_best: previous.map(Arc::new),
                    gauge_history: Some(Arc::new(judgment.gauge_history)),
                    completed: outcome == Outcome::Finished,
                });
            }
            if !is_standard {
                play_data.write_rule_attempt(rule, &attempt, eligibility.update_score);
            }
        }
        main.resource.alternate_scores = display;
    }
}

fn assisted_clear(assist: i32) -> ClearType {
    if assist == 1 {
        ClearType::LightAssistEasy
    } else {
        ClearType::AssistEasy
    }
}

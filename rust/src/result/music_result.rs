use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use log::info;

use super::TimingDistribution;
use super::ir_submission::{RankingRequest, Submission, SubmissionQueue};
use super::result_base::{
    CloseSounds, IrState, REPLAYS, ResultBase, final_gauge, open_ir, show_not_saved, take_pressed,
};
use super::result_key::{ResultKey, result_keys};
use crate::bms::model::{BmsModel, LongNoteType};
use crate::graphics::Color;
use crate::input::keyboard::KeyboardShortcut;
use crate::ir::{IrChartData, IrScoreData, RankingData, RankingTarget, SharedRanking};
use crate::main_context::Request;
use crate::main_state::{MusicResultView, ReplayStatus, ResultView, Screen};
use crate::message_queue::{Message, MessageScope};
use crate::pattern::key_mode_convert::is_battle;
use crate::play::primary_scoring_selection::PrimaryScoringSelection;
use crate::play::{BmsPlayerRule, GrooveGauge, ScoringEligibility, SecondaryScoringRule};
use crate::play_data_accessor::{ScoreAttempt, ScoreOutcome};
use crate::player_resource::{AlternateResultScore, GaugeHistory, GaugeLog};
use crate::skin::SkinType;
use crate::skin::skin_property::{TIMER_FADEOUT, TIMER_STARTINPUT};
use crate::song::SongData;
use crate::system_sound_manager::SoundType;
use crate::{
    ClearType, IrConfig, MainContext, MainStateType, Mode, ScoreData, ScoreDataProperty,
    score_trophies,
};

const CLOSE_SOUNDS: CloseSounds = CloseSounds {
    stops: [SoundType::ResultClear, SoundType::ResultFail],
    close: SoundType::ResultClose,
};

/// 他のルールのスコアの表示
struct SecondaryScoreDisplay {
    result: AlternateResultScore,
    previous_best: ScoreData,
    property: ScoreDataProperty,
    gauge_type: usize,
}

impl SecondaryScoreDisplay {
    fn new(result: AlternateResultScore) -> Self {
        let score = &result.score;
        let gauge = result.gauge_history.as_ref();
        let gauge_type = gauge.map_or(score.gauge.max(0) as usize, |history| {
            history.gauge.gauge_type()
        });
        let previous_best = result.previous_best.as_deref().cloned().unwrap_or_default();
        let mut property = ScoreDataProperty::new();
        let best = previous_best.rule_score();
        property.set_target_score(best, None, 0, None, score.notes, score.rule_max_score());
        property.set_score(Some(score));
        Self {
            property,
            gauge_type,
            previous_best,
            result,
        }
    }

    fn gauge_history(&self) -> Option<&GaugeHistory> {
        self.result.gauge_history.as_deref()
    }
}

/// IR always uses the independently judged beatoraja result and its own previous best.
struct IrScore {
    score: Arc<ScoreData>,
    previous_best: ScoreData,
    is_completed: bool,
}

impl IrScore {
    fn should_send(&self, policy: i32) -> bool {
        let (new, old) = (&self.score, &self.previous_best);
        match policy {
            IrConfig::SEND_COMPLETE_SONG => self.is_completed,
            IrConfig::SEND_UPDATE_SCORE => {
                new.exscore() > old.exscore()
                    || new.clear > old.clear
                    || new.maxcombo > old.maxcombo
                    || new.minbp < old.minbp
            }
            _ => true,
        }
    }
}

/// リザルト
pub struct MusicResult {
    base: ResultBase,
    mode: crate::bms::model::Mode,
    selection: PrimaryScoringSelection,
    /// 難易度を評価できる曲と、そのロングノートの種類
    level_review: Option<(Arc<SongData>, i32)>,
    chart: Option<Arc<IrChartData>>,
    alternates: Vec<SecondaryScoreDisplay>,
    /// 表示中のスコア。0 は演奏したルールのもの
    display: usize,
    rule_notice: Option<Message>,
    /// ルールごとの判定タイミングの分布
    timings: HashMap<SecondaryScoringRule, TimingDistribution>,
    empty_timing: TimingDistribution,
    submissions: SubmissionQueue,
}

impl Default for MusicResult {
    fn default() -> Self {
        Self::new()
    }
}

impl MusicResult {
    pub fn new() -> Self {
        let base = ResultBase::new();
        let mut empty_timing = base.timing.clone();
        empty_timing.init();
        Self {
            base,
            mode: crate::bms::model::Mode::Beat7K,
            selection: PrimaryScoringSelection::standard(),
            level_review: None,
            chart: None,
            alternates: Vec::new(),
            display: 0,
            rule_notice: None,
            timings: HashMap::new(),
            empty_timing,
            submissions: SubmissionQueue::default(),
        }
    }

    fn secondary(&self) -> Option<&SecondaryScoreDisplay> {
        self.alternates.get(self.display.checked_sub(1)?)
    }

    /// `main.resource` に入っている結果を、保存せずに表示する(スキンプレビュー用)。`best` は前の自己ベスト
    pub(crate) fn show_demo(&mut self, main: &MainContext, best: ScoreData) {
        let resource = &main.resource;
        let target = resource.target_score.as_ref();
        let target = target.map_or(0, ScoreData::exscore);
        self.base
            .show_demo(main, resource.score.clone(), best, target);
        if let Some(model) = &resource.model {
            self.mode = model.mode();
            self.base.timing = timing_distribution(model, &self.empty_timing);
        }
    }

    /// 表示中のスコアのルール
    fn rule(&self) -> SecondaryScoringRule {
        let secondary = self.secondary().map(|display| display.result.rule);
        secondary.unwrap_or(self.selection.effective)
    }

    fn gauge_samples<'a>(&'a self, main: &'a MainContext) -> Option<&'a GaugeLog> {
        let history = self.display_gauge_history().map(|history| &history.values);
        history.or(main.resource.gauge.as_ref())
    }

    fn prepare_score_display(&mut self, main: &MainContext) {
        let resource = &main.resource;
        self.selection = resource.primary_scoring_selection();
        self.display = 0;
        self.alternates.clear();
        self.timings.clear();
        for rule in SecondaryScoringRule::ALL {
            if let Some(timing) = resource.scoring_timing(rule) {
                let mut distribution = self.empty_timing.clone();
                timing
                    .timings
                    .iter()
                    .for_each(|time| distribution.add(*time));
                distribution.update_statistics();
                self.timings.insert(rule, distribution);
            }
        }
        let Some(model) = resource.model.as_ref().filter(|_| {
            resource.score.is_some() && is_playing(main) && resource.course_models.is_none()
        }) else {
            return;
        };
        let results = resource.alternate_scores.iter().filter(|result| {
            result.score.sha256 == model.sha256 && result.rule != self.selection.effective
        });
        self.alternates = results.cloned().map(SecondaryScoreDisplay::new).collect();
    }

    fn scoring_summary(&self) -> String {
        const GAUGES: [&str; 9] = [
            "ASSIST EASY",
            "EASY",
            "NORMAL",
            "HARD",
            "EX-HARD",
            "HAZARD",
            "CLASS",
            "EX-CLASS",
            "EX-HARD CLASS",
        ];
        let rule = self.rule();
        let gauge = if rule == SecondaryScoringRule::Angolmois {
            "NORMAL"
        } else {
            GAUGES
                .get(self.gauge_type() as usize)
                .copied()
                .unwrap_or("GAUGE")
        };
        let kind = if self.display == 0 {
            "Primary"
        } else {
            "Secondary"
        };
        let mut summary = format!("{kind}: {} / {gauge}", rule.display_name());
        if let Some(score) = self.display_score().filter(|score| score.native_score >= 0) {
            let (score, maximum) = (score.native_score, score.native_max_score);
            summary += &format!(" / SCORE {score} / {maximum}");
        }
        summary
    }

    fn update_rule_notice(&mut self, main: &MainContext) {
        self.clear_rule_notice();
        let (summary, scope) = (self.scoring_summary(), MessageScope::MusicSelect);
        let messages = &main.messages;
        self.rule_notice = Some(messages.add_until_stopped(main.now, summary, Color::CYAN, scope));
    }

    fn clear_rule_notice(&mut self) {
        if let Some(notice) = self.rule_notice.take() {
            notice.stop();
        }
    }

    fn change_gauge_graph(&mut self, main: &MainContext) {
        let rule = self.rule();
        if rule == SecondaryScoringRule::Angolmois {
            return;
        }
        let count = self.gauge_samples(main).map_or(0, Vec::len);
        let is_supported = |gauge| gauge < count && rule.supports_gauge_graph(gauge);
        let mut next = self.gauge_type() as usize;
        for _ in 0..6 {
            next = if next <= GrooveGauge::HAZARD {
                (next + 1) % 6
            } else {
                (next - 5) % 3 + 6
            };
            if is_supported(next) {
                break;
            }
        }
        if !is_supported(next) {
            return;
        }
        match self.display.checked_sub(1) {
            Some(index) => {
                let display = &mut self.alternates[index];
                if display.gauge_history().is_some() {
                    display.gauge_type = next;
                }
            }
            None => self.base.gauge_type = next,
        }
        self.update_rule_notice(main);
    }

    fn prepare_level_review(&mut self, main: &mut MainContext) {
        self.level_review = None;
        let resource = &main.resource;
        let is_lunatic_rave2 = |score: &ScoreData| score.rule == Some(BmsPlayerRule::LunaticRave2);
        let score = resource.score.as_ref();
        if !is_playing(main)
            || resource.course_models.is_some()
            || score.is_none_or(is_lunatic_rave2)
        {
            return;
        }
        let (Some(song), Some(model), Some(chart)) = (&resource.song, &resource.model, &self.chart)
        else {
            return;
        };
        if song.sha256().is_empty() || song.sha256() != model.sha256 {
            return;
        }
        let ln_mode = if chart.has_undefined_ln {
            chart.lntype
        } else {
            0
        };
        if !(0..=2).contains(&ln_mode) {
            return;
        }
        let review = main.database().song_review(song.sha256());
        let mut song = song.clone();
        Arc::make_mut(&mut song).set_song_review(review);
        main.resource.song = Some(song.clone());
        self.level_review = Some((song, ln_mode));
    }

    fn select_ir_score(&self, main: &MainContext) -> Option<IrScore> {
        let resource = &main.resource;
        if is_battle_result(main) {
            return None;
        }
        let model = resource.model.as_ref()?;
        let is_alive = |gauges: Option<&GaugeLog>, gauge| final_gauge(gauges, gauge) > 0.0;
        if self.selection.is_standard() {
            let gauge = resource.groove_gauge.as_ref()?.gauge_type();
            return Some(IrScore {
                score: Arc::new(self.base.score.clone()?),
                previous_best: self.base.old_score.clone(),
                is_completed: is_alive(resource.gauge.as_ref(), gauge),
            });
        }
        let mut results = resource.alternate_scores.iter();
        let standard = results.find(|result| {
            result.rule == SecondaryScoringRule::Beatoraja && result.score.sha256 == model.sha256
        })?;
        let history = standard.gauge_history.as_deref();
        let is_alive = history
            .is_some_and(|history| is_alive(Some(&history.values), history.gauge.gauge_type()));
        Some(IrScore {
            score: standard.score.clone(),
            previous_best: standard
                .previous_best
                .as_deref()
                .cloned()
                .unwrap_or_default(),
            is_completed: standard.completed && is_alive,
        })
    }

    fn send_to_ir(&mut self, main: &MainContext) {
        let (Some(primary), Some(score), Some(chart)) =
            (main.ir.first(), self.select_ir_score(main), &self.chart)
        else {
            return;
        };
        if !is_playing(main) {
            return;
        }
        let standard = SecondaryScoringRule::Beatoraja;
        let is_allowed = main.resource.scoring_eligibility(standard).update_score;
        let ir_score = Arc::new(IrScoreData::from(&*score.score));
        for ir in &main.ir {
            let config = main.player.irconfig.get(ir.slot);
            let policy = config.map_or(IrConfig::SEND_ALWAYS, |config| config.irsend);
            if is_allowed && score.should_send(policy) {
                let submission = Submission::Song(chart.clone(), ir_score.clone());
                self.submissions.add(ir, submission);
            }
        }
        let (new, old) = (&*score.score, &score.previous_best);
        let local_score = if new.exscore() > old.exscore() {
            new
        } else {
            old
        };
        let request = RankingRequest {
            ir: primary.clone(),
            target: RankingTarget::Song(Box::new(IrChartData::clone(chart))),
            rivals: rival_ids(main),
            local_score: local_score.clone(),
            ranking: self.base.ranking.clone(),
        };
        let events = self.submissions.start(main.config.ir_send_count, request);
        self.base.ir = IrState::Processing(events);
    }

    fn save_replay_log(main: &mut MainContext) {
        if !is_playing(main) || is_battle_result(main) || !main.player.save_replay_log {
            return;
        }
        let resource = &mut main.resource;
        if let (Some(score), Some(replay)) = (&mut resource.score, &mut resource.replay) {
            score.replay_file = main.library.play_data.write_replay_log(replay);
        }
    }

    fn update_score_database(&mut self, main: &mut MainContext) {
        let resource = &mut main.resource;
        self.base.property.clear();
        self.base.set_previous_best(Ok(None));
        self.base.timing = TimingDistribution::new(self.empty_timing.center() as usize);
        self.base.ir = IrState::Offline;
        self.base.show_ranking(SharedRanking::default());
        let Some(model) = resource.model.clone() else {
            return;
        };
        let Some(score) = &resource.score else {
            self.display = 0;
            self.alternates.clear();
            if let Some(course) = &mut resource.course_score {
                course.minbp += model.total_notes() as i32;
                course.clear = ClearType::Failed.id();
            }
            return;
        };
        if !self.selection.is_standard() && resource.course_models.is_none() {
            self.update_rule_score(main, &model);
            return;
        }
        let lnmode = main.player.lnmode;
        let play_data = main.library.play_data.clone();
        self.base
            .set_previous_best(play_data.find_score_data(&model, lnmode));
        let is_battle = resource.replay.as_ref().is_some_and(is_battle);
        // BATTLE のターゲットは 2P。ノーツ数は片側の数
        let notes = if is_battle {
            score.notes
        } else {
            model.total_notes() as i32
        };
        let target = resource.target_score.as_ref().map_or(0, ScoreData::exscore);
        let best = self.base.old_score.exscore();
        let property = &mut self.base.property;
        property.set_target_score(best, None, target, None, notes, notes * 2);
        property.set_score(Some(score));
        self.base.timing = timing_distribution(&model, &self.empty_timing);

        // コースモードの場合はコーススコアに加算・累積する
        let is_playing = is_playing(main);
        let mut is_lunatic_rave2 = score_rule(main) == Some(BmsPlayerRule::LunaticRave2);
        if main.resource.course_models.is_some() {
            let counts = self.base.timing.counts().to_vec();
            main.resource.set_course_timing(counts);
            add_course_score(main);
            let course = main.resource.course_score.as_ref();
            is_lunatic_rave2 =
                course.is_some_and(|score| score.rule == Some(BmsPlayerRule::LunaticRave2));
        }
        if !is_playing {
            let mode = main.resource.play_mode.map(|mode| mode.mode);
            info!("プレイモードが{mode:?}のため、スコア登録はされません");
        } else if is_battle {
            // BATTLE は 1P/2P の対戦なので、SP 譜面のスコア(ランプ・プレイ回数を含む)には残さない
            info!("BATTLE のため、スコア登録はされません");
        } else if !is_lunatic_rave2 {
            let improves_best = main.resource.updates_score;
            let score = main.resource.score.as_mut();
            if !play_data.write_score_data(score, &model, lnmode, improves_best) {
                show_not_saved(main);
            }
        }
    }

    /// 標準でないルールのスコアを保存する。標準のルールのスコアも一緒に保存する
    fn update_rule_score(&mut self, main: &mut MainContext, model: &BmsModel) {
        let is_playing = is_playing(main);
        let resource = &mut main.resource;
        let play_data = &main.library.play_data;
        let mode = if model.contains_undefined_long_note() {
            model.lntype()
        } else {
            0
        };
        let rule = self.selection.effective;
        self.base
            .set_previous_best(play_data.find_rule_best(rule, &model.sha256, mode));
        let standard = SecondaryScoringRule::Beatoraja;
        let ScoringEligibility {
            assist,
            update_score,
        } = resource.scoring_eligibility(standard);
        let judge_algorithm = resource.scoring_judge_algorithm;
        let Some(score) = &mut resource.score else {
            return;
        };
        let target = resource.target_score.as_ref();
        let target = target.map_or(0, ScoreData::rule_score);
        let best = self.base.old_score.rule_score();
        let property = &mut self.base.property;
        property.set_target_score(
            best,
            None,
            target,
            None,
            score.notes,
            score.rule_max_score(),
        );
        property.set_score(Some(score));
        if !is_playing {
            return;
        }
        let trophies = if resource.updates_score {
            score_trophies::for_attempt(score)
        } else {
            BTreeSet::new()
        };
        score.trophy = score_trophies::merge("", &trophies);
        let judge = |i: usize| score.judge_count_side(i / 2, i.is_multiple_of(2));
        let gauge = resource.groove_gauge.as_ref();
        let attempt = ScoreAttempt {
            sha256: model.sha256.clone(),
            mode,
            outcome: if score.clear == ClearType::Failed.id() {
                ScoreOutcome::Failed
            } else {
                ScoreOutcome::Finished
            },
            notes: score.notes,
            passed: score.passnotes,
            combo: score.maxcombo,
            minbp: score.minbp,
            clear: ClearType::from_id(score.clear),
            gauge: score.gauge,
            gauge_value: gauge.map_or(0.0, GrooveGauge::value),
            judge_counts: std::array::from_fn(judge),
            native_score: score.native_score,
            native_max_score: score.native_max_score,
            metadata: None,
        };
        let attempt = attempt.with_metadata(score);
        let mut is_saved = play_data.write_rule_attempt(rule, &attempt, resource.updates_score);
        for alternate in &mut resource.alternate_scores {
            if alternate.rule != standard {
                continue;
            }
            let alternate = Arc::make_mut(&mut alternate.score);
            alternate.playtime = score.playtime;
            alternate.option = score.option;
            alternate.seed = score.seed;
            alternate.device_type = score.device_type;
            alternate.skin.clone_from(&score.skin);
            alternate.replay_file.clone_from(&score.replay_file);
            alternate.assist = assist;
            alternate.judge_algorithm = alternate.judge_algorithm.or(judge_algorithm);
            if alternate.clear != ClearType::Failed.id() && assist > 0 {
                alternate.clear = assist_clear(assist).id();
            }
            let lnmode = main.player.lnmode;
            is_saved &= play_data.write_score_data(Some(alternate), model, lnmode, update_score);
        }
        if !is_saved {
            show_not_saved(main);
        }
    }

    fn leave(&mut self, main: &mut MainContext) {
        main.audio.stop_all();
        main.input.keys.reset_all_changed_times();
        let next = if main.resource.course_models.is_some() {
            next_course_state(main)
        } else {
            self.next_song_state(main)
        };
        main.request(Request::ChangeState(next));
    }

    /// 続けてもう一度プレイするか、選曲画面に戻る
    fn next_song_state(&self, main: &mut MainContext) -> MainStateType {
        main.player.gauge = main.resource.original_gauge_option;
        let keys = result_keys(self.mode).filter(|(index, _)| main.input.is_pressed(*index));
        let is_replay = |key| matches!(key, ResultKey::ReplayDifferent | ResultKey::ReplaySame);
        let key = keys.map(|(_, key)| key).find(|key| is_replay(*key));
        let Some(key) = key.filter(|_| is_playing(main)) else {
            return MainStateType::MusicSelect;
        };
        // 同じ譜面でリプレイ。BATTLE はスコアを保存しないので、アシスト扱いでも同じ譜面でリプレイできる
        let keeps_chart = main.resource.updates_score || is_battle_result(main);
        let is_same = key == ResultKey::ReplaySame && keeps_chart;
        info!(
            "{}",
            match key {
                ResultKey::ReplaySame if is_same => "同じ譜面でリプレイ",
                ResultKey::ReplaySame => "アシストモード時は同じ譜面でリプレイできません",
                _ => "オプションを変更せずリプレイ",
            }
        );
        if !is_same && let Some(replay) = &mut main.resource.replay {
            replay.randomoptionseed = -1;
        }
        let (resource, environment) = main.resource_environment();
        resource.reload_bms_file(environment);
        MainStateType::Play
    }

    fn clear_type_failed(score: Option<&ScoreData>) -> bool {
        score.is_some_and(|score| score.clear == ClearType::Failed.id())
    }
}

pub(super) fn is_playing(main: &MainContext) -> bool {
    main.resource
        .play_mode
        .is_some_and(|mode| mode.mode == Mode::Play)
}

/// BATTLE(KEY MODE CONVERT)のプレイの結果か。
/// BATTLE のスコアは保存・IR 送信せず、リプレイは手動でだけ保存する
fn is_battle_result(main: &MainContext) -> bool {
    main.resource.replay.as_ref().is_some_and(is_battle)
}

fn score_rule(main: &MainContext) -> Option<BmsPlayerRule> {
    main.resource.score.as_ref()?.rule
}

fn assist_clear(assist: i32) -> ClearType {
    if assist == 1 {
        ClearType::LightAssistEasy
    } else {
        ClearType::AssistEasy
    }
}

pub(super) fn rival_ids(main: &MainContext) -> Vec<Option<String>> {
    let rivals = main.rivals.rivals();
    let ids = rivals.iter().map(|rival| rival.information.id.clone());
    ids.collect()
}

/// 判定したノートのずれを数える
fn timing_distribution(model: &BmsModel, empty: &TimingDistribution) -> TimingDistribution {
    let mut distribution = empty.clone();
    // ロングノートの終端は、判定しない種類なら数えない
    let has_no_end_judge = model.lnmode == LongNoteType::LongNote
        || (model.lnmode == LongNoteType::Undefined && model.lntype() == 0);
    for note in model.lane_notes() {
        if note.state >= 1 && !(has_no_end_judge && note.is_long_end()) {
            distribution.add(note.play_time());
        }
    }
    distribution.update_statistics();
    distribution
}

/// 今回のスコアをコースのスコアに足す
fn add_course_score(main: &mut MainContext) {
    let resource = &mut main.resource;
    let (Some(score), Some(models)) = (&mut resource.score, &resource.course_models) else {
        return;
    };
    if score.clear == ClearType::Failed.id() {
        score.clear = ClearType::NoPlay.id();
    }
    let notes = |models: &[Option<Arc<BmsModel>>]| -> i32 {
        let notes = models.iter().flatten().map(|model| model.total_notes());
        notes.sum::<usize>() as i32
    };
    let total_notes = notes(models);
    let course = resource.course_score.get_or_insert_with(|| {
        let mut course = ScoreData::default();
        course.minbp = 0;
        course.playtime = Some(0);
        course.notes = total_notes;
        course.device_type = score.device_type;
        course.option = score.option;
        course.judge_algorithm = score.judge_algorithm;
        course.rule = score.rule;
        course
    });
    course.passnotes += score.passnotes;
    for (total, stage) in [
        (&mut course.early, &score.early),
        (&mut course.late, &score.late),
    ] {
        for (total, stage) in total.iter_mut().zip(stage) {
            *total += stage;
        }
    }
    course.minbp = course.minbp.wrapping_add(score.minbp);
    course.total_duration = course.total_duration.wrapping_add(score.total_duration);
    course.add_playtime(score.playtime);

    let Some(gauge) = &resource.groove_gauge else {
        return;
    };
    if final_gauge(resource.gauge.as_ref(), gauge.gauge_type()) <= 0.0 {
        course.clear = ClearType::Failed.id();
        // 残りの曲がある場合はtotalnotesをBPに加算する
        let current = resource.model.as_ref();
        let mut stages = models.iter().flatten();
        let is_found = stages.any(|model| current.is_some_and(|m| Arc::ptr_eq(m, model)));
        if is_found {
            let rest = stages.map(|model| model.total_notes() as i32);
            course.minbp += rest.sum::<i32>();
        }
        return;
    }
    let is_assisted = [ClearType::LightAssistEasy, ClearType::AssistEasy]
        .iter()
        .any(|clear| course.clear == clear.id());
    if resource.assist > 0 {
        let is_light = resource.assist == 1 && course.clear != ClearType::AssistEasy.id();
        course.clear = assist_clear(if is_light { 1 } else { 2 }).id();
    } else if !is_assisted && resource.course_index + 1 == models.len() {
        let clear = if total_notes != resource.max_combo {
            gauge.clear_type()
        } else if course.judge_count(2) != 0 {
            ClearType::FullCombo
        } else if course.judge_count(1) != 0 {
            ClearType::Perfect
        } else {
            ClearType::Max
        };
        course.clear = clear.id();
    }
}

/// コースの次の画面
fn next_course_state(main: &mut MainContext) -> MainStateType {
    let resource = &mut main.resource;
    let gauge = resource.groove_gauge.as_ref();
    let gauge = gauge.map_or(0, GrooveGauge::gauge_type);
    if final_gauge(resource.gauge.as_ref(), gauge) <= 0.0 {
        let Some(score) = &mut resource.course_score else {
            // コーススコアがない場合は選曲画面へ
            return MainStateType::MusicSelect;
        };
        // 未達曲のノーツをPOORとして加算
        let models = resource.course_models.iter().flatten();
        for model in models.skip(resource.course_gauges.len()).flatten() {
            let notes = model.total_notes();
            score.minbp = score.minbp.wrapping_add(notes as i32);
            score.total_duration += 1_000_000 * notes as i64;
        }
        // 不合格リザルト
        return MainStateType::CourseResult;
    }
    let (resource, environment) = main.resource_environment();
    if !resource.next_course(environment) {
        // 合格リザルト
        return MainStateType::CourseResult;
    }
    let lnmode = main.player.lnmode;
    if let Some(song) = &main.resource.song {
        let mut ranking = main.rankings.song(song, lnmode).cloned();
        if !main.ir.is_empty() && ranking.is_none() {
            let new = SharedRanking::default();
            main.rankings.put_song(song, lnmode, new.clone());
            ranking = Some(new);
        }
        main.resource.ranking = ranking;
    }
    MainStateType::Play
}

impl Screen for MusicResult {
    fn kind(&self) -> MainStateType {
        MainStateType::Result
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        Some(SkinType::Result)
    }

    fn score(&self) -> &ScoreDataProperty {
        let secondary = self.secondary().map(|display| &display.property);
        secondary.unwrap_or(&self.base.property)
    }

    fn score_data(&self) -> Option<&ScoreData> {
        self.display_score()
    }

    fn create(&mut self, main: &mut MainContext) {
        self.prepare_score_display(main);
        let Some(model) = main.resource.model.clone() else {
            return;
        };
        self.mode = model.mode();
        let lnmode = main.player.lnmode;
        let has_ln = model.contains_undefined_long_note();
        let play_data = &main.library.play_data;
        self.base.replays = std::array::from_fn(|index| {
            if play_data.exists_replay_data(&model.sha256, has_ln, lnmode, index) {
                ReplayStatus::Exist
            } else {
                ReplayStatus::NotExist
            }
        });
        if main.resource.score.is_some() {
            Self::save_replay_log(main);
        }
        self.update_score_database(main);
        self.base.score.clone_from(&main.resource.score);

        // リプレイの自動保存。BATTLE は自己ベストと比べる条件が意味を持たず、
        // 通常のリプレイを上書きしうるので自動保存しない
        if is_playing(main) && !is_battle_result(main) {
            for index in self.base.auto_saved_replays(main) {
                self.save_replay(main, index);
            }
        }
        // コースモードの場合はリプレイデータをストックする
        let resource = &mut main.resource;
        if resource.course_models.is_some() {
            let is_replay = |mode: crate::BmsPlayerMode| mode.mode == Mode::Replay;
            if !resource.play_mode.is_some_and(is_replay) {
                // 再生中のコースリプレイに足すと、以降の曲が別の曲のリプレイを引く。
                // Appending while replaying would shift later songs.
                resource.course_replays.extend(resource.replay.clone());
            }
            resource.course_gauges.extend(resource.gauge.clone());
        }
        let gauge = resource.groove_gauge.as_ref();
        self.base.gauge_type = gauge.map_or(0, GrooveGauge::gauge_type);
        self.chart = resource.song.as_ref().map(|song| {
            // A random branch can replace the model in SongData for this play.
            let played = song.model().unwrap_or(&model);
            Arc::new(IrChartData::with_ln_type(song, played.lntype()))
        });
        self.prepare_level_review(main);
        self.update_rule_notice(main);
    }

    fn prepare(&mut self, main: &mut MainContext) {
        self.base.ir = IrState::Offline;
        let resource = &main.resource;
        let ranking = resource.ranking.clone();
        let ranking = ranking.filter(|_| resource.course_models.is_none());
        self.base.show_ranking(ranking.unwrap_or_default());
        // TODO スコアハッシュがあり、有効期限が切れていないものを送信する？
        self.send_to_ir(main);
        if self.base.score.is_some() {
            let is_failed = Self::clear_type_failed(self.base.score.as_ref())
                || Self::clear_type_failed(main.resource.course_score.as_ref());
            let sound = if is_failed {
                SoundType::ResultFail
            } else {
                SoundType::ResultClear
            };
            main.play_looped(sound, main.config.audio.loop_result_sound);
        }
    }

    fn render(&mut self, main: &mut MainContext) {
        self.base.update_ir(main);
        let shows_score = main.skin.rank_time == 0;
        if self.base.update_timers(main, shows_score, &CLOSE_SOUNDS) {
            self.leave(main);
        }
    }

    fn input(&mut self, main: &mut MainContext) {
        let is_switched = !self.alternates.is_empty()
            && main
                .input
                .shortcuts
                .take(KeyboardShortcut::SwitchResultScore);
        if main.skin.is_editing_text {
            return;
        }
        self.base.scroll_ranking(main);
        if main.timer.is_on(TIMER_FADEOUT)
            || !main.timer.is_on(TIMER_STARTINPUT)
            || main.timer.now_time() <= main.skin.input
        {
            return;
        }
        if is_switched {
            self.change_score_display(main, 1);
        }
        let pressed = take_pressed(main);
        for _ in 0..pressed.graph_changes {
            self.change_gauge_graph(main);
        }
        if main.resource.score.is_none() || pressed.ok {
            self.base.close(main, &CLOSE_SOUNDS);
        }
        if let Some(index) = pressed.replay {
            self.save_replay(main, index);
        }
        open_ir(self, main);
    }

    fn shutdown(&mut self, main: &mut MainContext) {
        CLOSE_SOUNDS
            .stops
            .iter()
            .for_each(|sound| main.stop(*sound));
        main.stop(CLOSE_SOUNDS.close);
        self.display = 0;
        self.alternates.clear();
        main.resource.alternate_scores.clear();
        self.clear_rule_notice();
    }

    fn result(&self) -> Option<&dyn ResultView> {
        Some(self)
    }

    fn result_mut(&mut self) -> Option<&mut dyn ResultView> {
        Some(self)
    }
}

impl ResultView for MusicResult {
    fn display_score(&self) -> Option<&ScoreData> {
        match self.secondary() {
            Some(display) => Some(&display.result.score),
            None => self.base.score.as_ref(),
        }
    }

    fn old_score(&self) -> &ScoreData {
        &self.base.old_score
    }

    fn display_old_score(&self) -> &ScoreData {
        let secondary = self.secondary().map(|display| &display.previous_best);
        secondary.unwrap_or(&self.base.old_score)
    }

    fn gauge_type(&self) -> i32 {
        let secondary = self.secondary();
        let secondary = secondary.filter(|display| display.gauge_history().is_some());
        let gauge = secondary.map_or(self.base.gauge_type, |display| display.gauge_type);
        gauge as i32
    }

    fn display_gauge_value(&self, main: &MainContext) -> f32 {
        final_gauge(self.gauge_samples(main), self.gauge_type() as usize)
    }

    fn display_gauge<'a>(&'a self, main: &'a MainContext) -> Option<&'a GrooveGauge> {
        let history = self.display_gauge_history().map(|history| &history.gauge);
        history.or(main.resource.groove_gauge.as_ref())
    }

    fn display_gauge_history(&self) -> Option<&GaugeHistory> {
        self.secondary()?.gauge_history()
    }

    fn display_timing_judge_area(&self, main: &MainContext) -> Option<[[i32; 2]; 5]> {
        let timing = main.resource.scoring_timing(self.rule());
        timing.map(|timing| timing.judge_area)
    }

    fn replay_status(&self, index: usize) -> Option<ReplayStatus> {
        self.base.replays.get(index).copied()
    }

    fn save_replay(&mut self, main: &mut MainContext, index: usize) {
        let resource = &main.resource;
        let is_saved = |status: &ReplayStatus| *status == ReplayStatus::Saved;
        // BATTLE はアシスト扱いだがスコアを残さないので、リプレイだけは保存できる
        if index >= REPLAYS
            || self.base.replays.get(index).is_some_and(is_saved)
            || !is_playing(main)
            || resource.course_models.is_some()
            || resource.score.is_none()
            || !(resource.updates_score || is_battle_result(main))
        {
            return;
        }
        let resource = &mut main.resource;
        let (Some(replay), Some(model)) = (&mut resource.replay, &resource.model) else {
            return;
        };
        let play_data = &main.library.play_data;
        if play_data.write_replay_data(replay, model, main.player.lnmode, index) {
            self.base.replays[index] = ReplayStatus::Saved;
            main.request(Request::ReplaySaved);
        }
    }

    fn is_offline(&self) -> bool {
        matches!(self.base.ir, IrState::Offline)
    }

    fn ranking(&self) -> Option<&RankingData> {
        Some(&self.base.ranking_view)
    }

    fn ranking_offset(&self) -> usize {
        self.base.ranking_offset
    }

    fn ranking_position(&self) -> f32 {
        self.base.ranking_position()
    }

    fn set_ranking_position(&mut self, position: f32) {
        self.base.set_ranking_position(position);
    }

    fn average_duration(&self) -> Option<i64> {
        let score = self.display_score()?;
        (score.avgjudge != i64::MAX).then_some(score.avgjudge)
    }

    fn timing_distribution(&self) -> &TimingDistribution {
        let fallback = if self.display != 0 || !self.selection.is_standard() {
            &self.empty_timing
        } else {
            &self.base.timing
        };
        self.timings.get(&self.rule()).unwrap_or(fallback)
    }

    fn music(&self, main: &MainContext) -> Option<MusicResultView<'_>> {
        let is_editable =
            !matches!(self.base.ir, IrState::Processing(_)) && !main.timer.is_on(TIMER_FADEOUT);
        let review = self.level_review.as_ref().filter(|_| is_editable);
        let model_notes = || {
            main.resource
                .model
                .as_ref()
                .map(|model| model.total_notes())
        };
        let selection = &self.selection;
        let mut details = format!(
            "{} → {}",
            selection.requested.display_name(),
            selection.effective.display_name()
        );
        if !selection.reason.is_empty() {
            details += &format!(" ({})", selection.reason);
        }
        Some(MusicResultView {
            total_notes: match self.display_score() {
                Some(score) => Some(score.notes),
                None => model_notes().map(|notes| notes as i32),
            },
            can_switch_score_display: !self.alternates.is_empty(),
            is_showing_secondary_score: self.display != 0,
            is_score_update_allowed: main.resource.scoring_eligibility(self.rule()).update_score,
            editable_level_review: review.map(|(song, ln_mode)| (song, *ln_mode)),
            scoring_rule_name: self.rule().display_name().into(),
            scoring_summary: self.scoring_summary(),
            primary_scoring_details: details,
        })
    }

    fn change_score_display(&mut self, main: &mut MainContext, direction: i32) {
        if self.alternates.is_empty()
            || main.skin.is_editing_text
            || main.timer.is_on(TIMER_FADEOUT)
            || !main.timer.is_on(TIMER_STARTINPUT)
            || main.timer.now_time() <= main.skin.input
        {
            return;
        }
        let count = self.alternates.len() + 1;
        let step = if direction >= 0 { 1 } else { count - 1 };
        self.display = (self.display + step) % count;
        self.update_rule_notice(main);
    }
}

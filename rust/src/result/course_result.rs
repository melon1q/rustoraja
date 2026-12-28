use std::sync::Arc;

use super::TimingDistribution;
use super::ir_submission::{RankingRequest, Submission, SubmissionQueue};
use super::music_result::{is_playing, rival_ids};
use super::result_base::{
    CloseSounds, IrState, REPLAYS, ResultBase, final_gauge, open_ir, show_not_saved, take_pressed,
};
use crate::bms::model::BmsModel;
use crate::ir::{IrCourseData, IrScoreData, RankingData, RankingTarget, SharedRanking};
use crate::main_context::Request;
use crate::main_state::{ReplayStatus, ResultView, Screen};
use crate::play::GrooveGauge;
use crate::skin::SkinType;
use crate::skin::skin_property::{TIMER_FADEOUT, TIMER_STARTINPUT};
use crate::system_sound_manager::SoundType;
use crate::{ClearType, MainContext, MainStateType, ScoreData, ScoreDataProperty};

/// コースリザルト
pub struct CourseResult {
    base: ResultBase,
    submissions: SubmissionQueue,
}

impl Default for CourseResult {
    fn default() -> Self {
        Self::new()
    }
}

/// コース用の音がなければ、曲のリザルトの音を使う
fn sound(main: &MainContext, course: SoundType, music: SoundType) -> SoundType {
    if main.sounds.sound(course).is_some() {
        course
    } else {
        music
    }
}

fn close_sounds(main: &MainContext) -> CloseSounds {
    CloseSounds {
        stops: [
            sound(main, SoundType::CourseClear, SoundType::ResultClear),
            sound(main, SoundType::CourseFail, SoundType::ResultFail),
        ],
        close: sound(main, SoundType::CourseClose, SoundType::ResultClose),
    }
}

fn models(main: &MainContext) -> Vec<Arc<BmsModel>> {
    let models = main.resource.course_models.iter().flatten().flatten();
    models.cloned().collect()
}

/// リプレイの保存に使う、譜面のハッシュと種類が未指定のロングノートの有無
fn identity(models: &[Arc<BmsModel>]) -> (Vec<&str>, bool) {
    let hashes = models.iter().map(|model| model.sha256.as_str());
    let mut models_iter = models.iter();
    let has_ln = models_iter.any(|model| model.contains_undefined_long_note());
    (hashes.collect(), has_ln)
}

impl CourseResult {
    pub fn new() -> Self {
        Self {
            base: ResultBase::new(),
            submissions: SubmissionQueue::default(),
        }
    }

    /// `main.resource` に入っている結果を、保存せずに表示する(スキンプレビュー用)。`best` は前の自己ベスト
    pub(crate) fn show_demo(&mut self, main: &MainContext, best: ScoreData) {
        let resource = &main.resource;
        let target = best.exscore();
        self.base
            .show_demo(main, resource.course_score.clone(), best, target);
        self.base.timing.init();
        if let Some(timing) = resource.course_timing() {
            self.base.timing.set_counts(&timing);
        }
        self.base.timing.update_statistics();
    }

    fn update_score_database(&mut self, main: &mut MainContext, models: &[Arc<BmsModel>]) {
        let base = &mut self.base;
        base.property.clear();
        base.set_previous_best(Ok(None));
        base.timing = TimingDistribution::new(base.timing.center() as usize);
        base.ir = IrState::Offline;
        base.show_ranking(SharedRanking::default());
        base.score = None;
        let resource = &mut main.resource;
        let timing = resource.course_timing();
        let max_combo = resource.max_combo;
        let Some(score) = &mut resource.course_score else {
            return;
        };
        score.maxcombo = max_combo;
        score.avgjudge = if score.notes > 0 {
            score.total_duration / i64::from(score.notes)
        } else {
            0
        };
        base.timing.init();
        if let Some(timing) = timing {
            base.timing.set_counts(&timing);
        }
        base.timing.update_statistics();

        let player = &main.player;
        let is_double = models.iter().any(|model| model.mode().player() == 2);
        let double_option = player.doubleoption();
        let is_mirror =
            player.random == 1 && (!is_double || (player.random2 == 1 && double_option == 1));
        let option = if is_mirror {
            1
        } else if player.random > 0 || (is_double && (player.random2 > 0 || double_option > 0)) {
            2
        } else {
            0
        };
        let score = score.clone();
        let constraint = main.resource.constraint();
        let play_data = &main.library.play_data;
        let lnmode = player.lnmode;
        base.set_previous_best(
            play_data.find_course_score_data(models, lnmode, option, constraint),
        );
        let best = base.old_score.exscore();
        let notes = score.notes;
        base.property
            .set_target_score(best, None, 0, None, notes, notes * 2);
        base.property.set_score(Some(&score));
        let improves_best = main.resource.updates_course_score;
        let is_saved = play_data.write_course_score_data(
            Some(&score),
            models,
            lnmode,
            option,
            constraint,
            improves_best,
        );
        base.score = Some(score);
        self.update_target(main);
        if !is_saved {
            show_not_saved(main);
        }
    }

    fn update_target(&mut self, main: &mut MainContext) {
        let ranking = main.resource.course.as_ref();
        let ranking = ranking.and_then(|course| main.rankings.course(course, main.player.lnmode));
        let ranking = ranking.map(SharedRanking::get);
        let target = main.course_target_score(&self.base.old_score, ranking.as_deref());
        self.base.property.update_target_score(target.exscore());
        main.resource.target_score = Some(target);
    }

    /// コースのランキング。なければ用意する
    fn ranking(main: &mut MainContext) -> SharedRanking {
        let Some(course) = &main.resource.course else {
            return SharedRanking::default();
        };
        let lnmode = main.player.lnmode;
        if let Some(ranking) = main.rankings.course(course, lnmode) {
            return ranking.clone();
        }
        let ranking = SharedRanking::default();
        main.rankings.put_course(course, lnmode, ranking.clone());
        ranking
    }

    fn send_to_ir(&mut self, main: &MainContext) {
        let (Some(primary), Some(score), Some(course)) =
            (main.ir.first(), &self.base.score, &main.resource.course)
        else {
            return;
        };
        if !is_playing(main) {
            return;
        }
        let models = models(main);
        let lnmode = if identity(&models).1 {
            main.player.lnmode
        } else {
            0
        };
        // 送信の設定に関わらず、コースは常に送る
        if main.resource.updates_course_score && course.release {
            let course = Arc::new(IrCourseData::new(course, lnmode));
            let ir_score = Arc::new(IrScoreData::from(score));
            for ir in &main.ir {
                let submission = Submission::Course(course.clone(), ir_score.clone());
                self.submissions.add(ir, submission);
            }
        }
        let old = &self.base.old_score;
        let is_updated = score.exscore() > old.exscore();
        let request = RankingRequest {
            ir: primary.clone(),
            target: RankingTarget::course(course, lnmode),
            rivals: rival_ids(main),
            local_score: if is_updated { score } else { old }.clone(),
            ranking: self.base.ranking.clone(),
        };
        let events = self.submissions.start(main.config.ir_send_count, request);
        self.base.ir = IrState::Processing(events);
    }
}

impl Screen for CourseResult {
    fn kind(&self) -> MainStateType {
        MainStateType::CourseResult
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        Some(SkinType::CourseResult)
    }

    fn score(&self) -> &ScoreDataProperty {
        &self.base.property
    }

    fn score_data(&self) -> Option<&ScoreData> {
        self.base.score.as_ref()
    }

    fn create(&mut self, main: &mut MainContext) {
        let models = models(main);
        let (hashes, has_ln) = identity(&models);
        let lnmode = main.player.lnmode;
        let play_data = &main.library.play_data;
        let constraint = main.resource.constraint();
        self.base.replays = std::array::from_fn(|index| {
            if play_data.exists_course_replay_data(&hashes, has_ln, lnmode, index, constraint) {
                ReplayStatus::Exist
            } else {
                ReplayStatus::NotExist
            }
        });
        // 演奏しなかった曲のゲージは空のまま終わったことにする
        let resource = &mut main.resource;
        let gauge = resource.groove_gauge.as_ref();
        let gauges = gauge.map_or(0, |gauge| gauge.gauges().len());
        for model in models.iter().skip(resource.course_gauges.len()) {
            let samples = (model.last_note_time() + 500) / 500;
            let log = vec![vec![0.0; samples.max(0) as usize]; gauges];
            resource.course_gauges.push(log);
        }
        let gauge = resource.groove_gauge.as_ref();
        self.base.gauge_type = gauge.map_or(0, GrooveGauge::gauge_type);
        self.update_score_database(main, &models);
        // リプレイの自動保存
        if is_playing(main) {
            for index in self.base.auto_saved_replays(main) {
                self.save_replay(main, index);
            }
        }
    }

    fn prepare(&mut self, main: &mut MainContext) {
        self.base.ir = IrState::Offline;
        let ranking = Self::ranking(main);
        self.base.show_ranking(ranking);
        self.send_to_ir(main);
        if let Some(score) = &self.base.score {
            let [clear, fail] = close_sounds(main).stops;
            let is_failed = score.clear == ClearType::Failed.id();
            let sound = if is_failed { fail } else { clear };
            main.play_looped(sound, main.config.audio.loop_course_result_sound);
        }
    }

    fn render(&mut self, main: &mut MainContext) {
        if self.base.update_ir(main) {
            self.update_target(main);
        }
        let sounds = close_sounds(main);
        if self.base.update_timers(main, true, &sounds) {
            main.player.gauge = main.resource.original_gauge_option;
            main.request(Request::ChangeState(MainStateType::MusicSelect));
        }
    }

    fn input(&mut self, main: &mut MainContext) {
        self.base.scroll_ranking(main);
        if main.timer.is_on(TIMER_FADEOUT) || !main.timer.is_on(TIMER_STARTINPUT) {
            return;
        }
        let pressed = take_pressed(main);
        for _ in 0..pressed.graph_changes {
            // コースのゲージの 3 種類を順に見せる
            let gauge = self.base.gauge_type as i32;
            self.base.gauge_type = ((gauge - 5) % 3 + 6) as usize;
        }
        if main.resource.score.is_none() || pressed.ok {
            let sounds = close_sounds(main);
            self.base.close(main, &sounds);
        }
        if let Some(index) = pressed.replay {
            self.save_replay(main, index);
        }
        open_ir(self, main);
    }

    fn shutdown(&mut self, main: &mut MainContext) {
        let sounds = close_sounds(main);
        sounds.stops.iter().for_each(|sound| main.stop(*sound));
        main.stop(sounds.close);
    }

    fn result(&self) -> Option<&dyn ResultView> {
        Some(self)
    }

    fn result_mut(&mut self) -> Option<&mut dyn ResultView> {
        Some(self)
    }
}

impl ResultView for CourseResult {
    fn display_score(&self) -> Option<&ScoreData> {
        self.base.score.as_ref()
    }

    fn display_old_score(&self) -> &ScoreData {
        &self.base.old_score
    }

    fn gauge_type(&self) -> i32 {
        self.base.gauge_type as i32
    }

    fn display_gauge_value(&self, main: &MainContext) -> f32 {
        final_gauge(main.resource.gauge.as_ref(), self.base.gauge_type)
    }

    fn final_gauge_value(&self, main: &MainContext) -> f32 {
        final_gauge(main.resource.course_gauges.last(), self.base.gauge_type)
    }

    fn replay_status(&self, index: usize) -> Option<ReplayStatus> {
        self.base.replays.get(index).copied()
    }

    fn save_replay(&mut self, main: &mut MainContext, index: usize) {
        if index >= REPLAYS
            || self.base.replays[index] == ReplayStatus::Saved
            || !is_playing(main)
            || main.resource.course_score.is_none()
            || !main.resource.updates_course_score
        {
            return;
        }
        // 保存されているリプレイデータがない場合は、EASY以上で自動保存
        let models = models(main);
        let (hashes, has_ln) = identity(&models);
        let (gauge, lnmode) = (main.player.gauge, main.player.lnmode);
        let constraint = main.resource.constraint().to_vec();
        let replays = &mut main.resource.course_replays;
        replays.iter_mut().for_each(|replay| replay.gauge = gauge);
        let play_data = &main.library.play_data;
        if play_data.write_course_replay_data(replays, &hashes, has_ln, lnmode, index, &constraint)
        {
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
        let duration = self.base.score.as_ref().map_or(0, |score| score.avgjudge);
        (duration != i64::MAX).then_some(duration)
    }

    fn timing_distribution(&self) -> &TimingDistribution {
        &self.base.timing
    }
}

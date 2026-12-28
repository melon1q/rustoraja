mod demo;

pub(crate) use demo::DemoPlay;

use std::cell::RefCell;
use std::sync::Arc;

use super::control_input_processor::{ControlContext, ControlInputProcessor};
use super::judge_manager::{JudgeContext, JudgeManager, JudgeSettings, PlayEnd};
use super::key_sound_processor::{BackgroundPlayer, PlayClock};
use super::lane_renderer::LaneFrame;
use super::play_setup::{PlaySetup, TIME_MARGIN};
use super::play_sounds::{JudgeEvent, JudgeEvents, play_event};
use super::{
    AngolmoisChartError, GrooveGauge, JudgeAlgorithm, KeyBeamProcessor, KeyDensityRegistry,
    KeyPressLog, KeyPressStats, LaneCanvas, LaneProperty, LaneRenderer, LaneSkin,
    NotePositionSmoother, PlayTimeTracker, PracticeConfiguration, RhythmTimerProcessor,
    SecondaryJudgingGroup, battle_sides, notes_display_timing_auto_adjuster,
};
use crate::audio::{AudioBus, KeySound};
use crate::audio_config::FrequencyType;
use crate::bms::model::{BmsModel, Mode as KeyMode, bms_model_utils};
use crate::bms_player_mode::{BmsPlayerMode, Mode};
use crate::graphics::Color;
use crate::input::KeyEvent;
use crate::ir::ranking_data::RankingState;
use crate::main_context::{PlaySkinState, Request};
use crate::main_state::{PlayParts, PlayState, PlayView, Screen};
use crate::message_queue::MessageScope;
use crate::pattern::{
    LaneShuffleModifier, PatternModifier, PracticeModifier, RandomModifier, key_mode_convert,
};
use crate::player_resource::GaugeLog;
use crate::skin::SkinType;
use crate::skin::object::SkinOffset;
use crate::skin::skin_property::*;
use crate::system_sound_manager::SoundType;
use crate::{
    CourseDataConstraint, MainContext, MainStateType, PlayConfig, ReplayData, ScoreData,
    ScoreDataProperty,
};

/// 読み込み中に、START を押したところから譜面を見せるタイマー
const TIMER_CHART_PREVIEW: i32 = 141;

const GUIDE_SOUNDS: [SoundType; 6] = [
    SoundType::GuidesePg,
    SoundType::GuideseGr,
    SoundType::GuideseGd,
    SoundType::GuideseBd,
    SoundType::GuidesePr,
    SoundType::GuideseMs,
];

/// 判定中の状態
#[derive(Debug, Default)]
struct JudgeRun {
    is_running: bool,
    /// 最後のノーツを過ぎた
    is_over: bool,
    /// 判定が壊れた。プレイは続けるが、正しくないスコアは保存しない
    has_failed: bool,
    previous_time: Option<i64>,
    /// 次に再生するリプレイの入力
    next_input: usize,
}

/// スキンを読み込んでから用意するもの
struct Stage {
    judge: JudgeManager,
    secondary: Option<SecondaryJudgingGroup>,
    lane_property: LaneProperty,
    /// 1P と、BATTLE なら 2P
    lanes: Vec<LaneRenderer>,
    gauges: Vec<GrooveGauge>,
    gauge_logs: Vec<GaugeLog>,
    controls: Vec<ControlInputProcessor>,
    beams: KeyBeamProcessor,
    rhythm: RhythmTimerProcessor,
}

/// BMSプレイヤー本体
///
/// 判定は、描画のたびに [`Screen::render`] の中で進める。入力の時刻は機器が付けたものを使う
pub struct BmsPlayer {
    setup: Option<PlaySetup>,
    stage: Option<Stage>,
    state: PlayState,
    pub(super) score: ScoreDataProperty,
    practice: PracticeConfiguration,
    /// 打鍵ログ。判定が記録し、描画の前に取り込む / Key press log, taken in before each frame is drawn
    pub key_press_log: KeyPressLog,
    /// 打鍵数の累計と今日の分 / Total and today's key presses
    pub key_press_stats: RefCell<KeyPressStats>,
    /// 打鍵密度などの計算。スキンが読み込み時に登録する / density computations, registered by the skin while it loads
    pub key_density: RefCell<KeyDensityRegistry>,
    run: JudgeRun,
    play_time: PlayTimeTracker,
    clock: PlayClock,
    background: Option<BackgroundPlayer>,
    play_speed: i32,
    /// リプレイHS保存用。READY の後に保存する
    replay_configs: [Option<PlayConfig>; 2],
    /// 1P/2P が最後にコンボを切った時間([`TIMER_PLAY`] 基準の ms)。
    /// POOR BGA の表示時間の判定(LR2 の OPTION 247/248, 267/268)に使う
    poor_layer_times: [Option<i64>; 2],
    /// プレイヤーごとの、ノートの位置の補正
    note_smoothers: Vec<NotePositionSmoother>,
    previous_time: i64,
    /// 途中から始めるときの、始める時間(ms)
    start_offset: i64,
    start_pressed_time: i64,
    notified_play_end: bool,
    /// ターゲットのランキングを待っている
    waits_for_target: bool,
}

impl Default for BmsPlayer {
    fn default() -> Self {
        Self::new()
    }
}

fn play_mode(main: &MainContext) -> BmsPlayerMode {
    main.resource.play_mode.unwrap_or(BmsPlayerMode::PLAY)
}

fn is_course(main: &MainContext) -> bool {
    main.resource.course_models.is_some()
}

fn has_no_speed(main: &MainContext) -> bool {
    let constraint = main.resource.constraint();
    constraint.contains(&CourseDataConstraint::NoSpeed)
}

fn stop_chara_timers(main: &mut MainContext, last: i32) {
    for timer in TIMER_PM_CHARA_1P_NEUTRAL..=last {
        main.timer.stop(timer);
    }
}

fn start_neutral_timers(main: &mut MainContext) {
    let timers = [TIMER_PM_CHARA_1P_NEUTRAL, TIMER_PM_CHARA_2P_NEUTRAL];
    if !timers.iter().all(|&timer| main.timer.is_on(timer)) {
        timers.iter().for_each(|&timer| main.timer.start(timer));
    }
}

impl PlaySetup {
    /// KEY MODE CONVERT の BATTLE でプレイしているか(1P/2P 対戦。BATTLE スキンを使う)
    pub fn is_battle(&self) -> bool {
        key_mode_convert::is_battle(&self.options)
    }

    /// BATTLE で 1P/2P を分けてプレイするか(譜面が左右に複製されている)
    fn is_battle_play(&self) -> bool {
        self.is_battle() && self.model.mode().player() == 2
    }

    fn gauge_option(&self, main: &MainContext) -> i32 {
        let replay = self.replay.as_ref();
        replay.map_or(main.player.gauge, |replay| replay.gauge)
    }

    /// 2P のゲージの種類
    pub fn gauge_option_2p(&self, main: &MainContext) -> i32 {
        match &self.replay {
            Some(replay) if replay.gauge_2p >= 0 => replay.gauge_2p,
            Some(replay) => replay.gauge,
            None => main.player.gauge_2p(),
        }
    }

    /// プレイのゲージを作る。BATTLE では片側(SP 譜面 1 つ分)のノーツ数で増減を決める
    fn gauge(&self, main: &MainContext, player: usize, gauge_type: i32) -> GrooveGauge {
        let resource = &main.resource;
        let course = is_course(main).then(|| resource.constraint());
        let gauge_type = gauge_type as usize;
        let is_standard = resource.primary_scoring_selection().is_standard();
        let mut gauge = if is_standard && self.is_battle_play() {
            let chart = battle_sides::gauge_chart(&self.model, player, resource.original_mode);
            let constraints = course.unwrap_or_default().iter().rev();
            let property = { constraints }.find_map(|constraint| constraint.gauge());
            GrooveGauge::with_property(&chart, gauge_type, course.is_some(), property)
        } else {
            let chart = resource.chart_parameters.as_ref();
            GrooveGauge::for_rule(self.rule, &self.model, gauge_type, chart, course)
        };
        if is_standard && let Some(previous) = &resource.gauge {
            gauge.carry_over(previous);
        }
        gauge
    }

    /// 2P のハイスピードとレーンカバー。それ以外の設定は 1P と同じ
    fn battle_config(&self, main: &MainContext) -> PlayConfig {
        let mode = main.player.play_config(self.model.mode());
        let saved = self.restored_battle_config.as_ref();
        let saved = saved.unwrap_or(mode.battle_2p_playconfig());
        // HS-FIX and other modifiers remain common.
        PlayConfig {
            hispeed: saved.hispeed,
            duration: saved.duration,
            lanecover: saved.lanecover,
            enablelanecover: saved.enablelanecover,
            note_visibility: saved.note_visibility,
            ..mode.playconfig.clone()
        }
    }

    fn judges(
        &self,
        main: &MainContext,
        lanes: &LaneProperty,
        skin: &PlaySkinState,
        with_secondary: bool,
    ) -> Result<(JudgeManager, Option<SecondaryJudgingGroup>), AngolmoisChartError> {
        let resource = &main.resource;
        let mode = play_mode(main);
        let settings = JudgeSettings {
            model: &self.model,
            lanes,
            original_mode: resource.original_mode.unwrap_or(self.model.mode()),
            play_mode: mode,
            chart: resource.chart_parameters.as_ref(),
            margin_time: resource.margin_time,
            player_config: &main.player,
            scoring_config: resource.scoring_config(&main.player),
            judge_algorithm: resource.judge_algorithm(&main.player).unwrap_or_default(),
            constraints: resource.constraint(),
            course_combo: is_course(main).then_some((resource.combo, resource.max_combo)),
            battle: self.is_battle(),
            judge_regions: skin.judge_regions,
            bomb_judge: skin.bomb_judge,
        };
        let judge = JudgeManager::new(&settings, self.rule)?;
        let secondary = with_secondary.then(|| {
            let selection = resource.primary_scoring_selection();
            let ids = main.player.secondary_scoring_rule_ids();
            let rules = SecondaryJudgingGroup::select_rules(ids, &selection);
            let end = i64::from(self.playtime) * 1000;
            let gauge = self.gauge_option(main) as usize;
            SecondaryJudgingGroup::new(&settings, &rules, is_course(main), end, gauge)
        });
        Ok((judge, secondary.flatten()))
    }
}

impl Stage {
    fn new(
        main: &MainContext,
        setup: &PlaySetup,
        skin: &PlaySkinState,
    ) -> Result<Self, AngolmoisChartError> {
        let model = &setup.model;
        let mode = model.mode();
        let is_battle = setup.is_battle_play();
        let mut lane_property = LaneProperty::new(mode);
        if is_battle && skin.is_flip_side {
            // 1P と 2P の入力を入れ替える
            lane_property.swap_player_sides();
        }
        let mut gauges = vec![setup.gauge(main, 0, setup.gauge_option(main))];
        if is_battle {
            gauges.push(setup.gauge(main, 1, setup.gauge_option_2p(main)));
        }
        let gauge_logs = gauges
            .iter()
            .map(|gauge| vec![Vec::new(); gauge.gauges().len()]);
        // BATTLE は 1P/2P を分けて数えるので、全レーンを 1 人分として数える副判定は行わない
        let (judge, secondary) = setup.judges(main, &lane_property, skin, !is_battle)?;
        let config = &main.player.play_config(mode).playconfig;
        let no_speed = has_no_speed(main);
        let mut configs = vec![config.clone()];
        if is_battle {
            configs.push(setup.battle_config(main));
        }
        let configs = configs.into_iter();
        let sides = match setup.is_battle() {
            true => vec![Some(0), Some(1)],
            false => vec![None],
        };
        let controls = sides.into_iter().map(|side| {
            let duration = main.player.exit_press_duration;
            let mut control =
                ControlInputProcessor::new(mode, play_mode(main), config, duration, side);
            control.enable_control = !no_speed;
            control
        });
        Ok(Self {
            judge,
            secondary,
            lanes: configs
                .map(|config| LaneRenderer::new(model, config, no_speed))
                .collect(),
            gauge_logs: gauge_logs.collect(),
            gauges,
            controls: controls.collect(),
            beams: KeyBeamProcessor::new(&lane_property),
            lane_property,
            rhythm: rhythm_timer(model, skin.note_expansion_rate),
        })
    }

    fn init_lanes(&mut self, model: &BmsModel) {
        self.lanes.iter_mut().for_each(|lanes| lanes.init(model));
    }

    /// ゲージログを、演奏時間 500ms ごとに1つ記録する
    fn log_gauges(&mut self, play_ms: i64) {
        for (gauge, logs) in self.gauges.iter().zip(&mut self.gauge_logs) {
            for (gauge, log) in gauge.gauges().iter().zip(logs) {
                if log.len() as i64 <= play_ms / 500 {
                    log.push(gauge.value());
                }
            }
        }
    }

    fn is_note_end(&self) -> bool {
        let is_end = |player| self.judge.past_notes(player) == self.judge.score(player).notes;
        is_end(0) && (!self.judge.is_battle() || is_end(1))
    }
}

/// 拡大率を変えるスキンだけが、4分のタイミングを使う
fn rhythm_timer(model: &BmsModel, note_expansion_rate: [i32; 2]) -> RhythmTimerProcessor {
    RhythmTimerProcessor::new(model, note_expansion_rate != [100, 100])
}

/// 曲の終わりに達したか
fn should_finish(judge_end: PlayEnd, play_ms: i64, end_ms: i64) -> bool {
    match judge_end {
        PlayEnd::Unsynchronized => play_ms > end_ms,
        PlayEnd::Finished => true,
        PlayEnd::Playing | PlayEnd::Failed => false,
    }
}

impl BmsPlayer {
    pub fn new() -> Self {
        Self {
            setup: None,
            stage: None,
            state: PlayState::Preload,
            score: ScoreDataProperty::new(),
            practice: PracticeConfiguration::new("practice"),
            key_press_log: KeyPressLog::new(),
            key_press_stats: RefCell::default(),
            key_density: RefCell::default(),
            run: JudgeRun::default(),
            play_time: PlayTimeTracker::default(),
            clock: PlayClock::default(),
            background: None,
            play_speed: 100,
            replay_configs: [None, None],
            poor_layer_times: [None; 2],
            note_smoothers: Vec::new(),
            previous_time: 0,
            start_offset: 0,
            start_pressed_time: 0,
            notified_play_end: false,
            waits_for_target: false,
        }
    }

    pub(super) fn setup(&self) -> Option<&PlaySetup> {
        self.setup.as_ref()
    }

    pub(super) fn state(&self) -> PlayState {
        self.state
    }

    pub(super) fn play_time(&self) -> &PlayTimeTracker {
        &self.play_time
    }

    pub(super) fn replay_configs(&self) -> &[Option<PlayConfig>; 2] {
        &self.replay_configs
    }

    pub(super) fn judge(&self) -> Option<&JudgeManager> {
        Some(&self.stage.as_ref()?.judge)
    }

    pub(super) fn judge_and_gauge(&mut self) -> Option<(&mut JudgeManager, &GrooveGauge)> {
        let stage = self.stage.as_mut()?;
        Some((&mut stage.judge, &stage.gauges[0]))
    }

    /// 判定用のキー音に重ねるガイド音
    fn set_guide_sounds(main: &MainContext) {
        for (judge, sound) in GUIDE_SOUNDS.into_iter().enumerate() {
            let is_on = main.player.guide_se;
            let path = is_on.then(|| main.sounds.sound_paths(sound));
            if is_on && path.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            let path = path.and_then(|paths| Some(paths.first()?.display().to_string()));
            for is_fast in [true, false] {
                main.audio
                    .set_additional_key_sound(judge, is_fast, path.as_deref());
            }
        }
    }

    /// 自己ベストとターゲットを、スキンに見せるスコアに設定する
    fn load_scores(&mut self, main: &mut MainContext) {
        let (Some(setup), Some(stage)) = (&self.setup, &self.stage) else {
            return;
        };
        let model = &setup.model;
        let selection = main.resource.primary_scoring_selection();
        let play_data = &main.library.play_data;
        let best = if selection.is_standard() {
            play_data.read_score_data(model, main.player.lnmode)
        } else {
            let mode = model.contains_undefined_long_note().then(|| model.lntype());
            play_data.read_rule_best(selection.effective, &model.sha256, mode.unwrap_or(0))
        };
        self.score.set_chart_records(best.as_ref());
        let best = best.unwrap_or_default();
        let score = stage.judge.score(0);
        let has_rival =
            main.resource.rival_score.is_some() && !is_course(main) && selection.is_standard();
        let target = if stage.judge.is_battle() {
            // BATTLE: ターゲットは 2P。スキンのターゲットの値に 2P の現在のスコアを出す
            Some(stage.judge.score(1).clone())
        } else if has_rival {
            main.resource.rival_score.clone()
        } else {
            self.waits_for_target = main.request_target_ranking();
            main.target_score(Some(score))
        };
        self.score.set_target_score(
            best.rule_score(),
            best.decode_ghost().as_deref(),
            target.as_ref().map_or(0, ScoreData::rule_score),
            None,
            score.notes,
            score.rule_max_score(),
        );
        if stage.judge.is_battle() {
            self.score.update_live_rival_score(0);
        }
        main.resource.target_score = target;
    }

    /// IR のターゲットは、ランキングを取得してから決まる
    fn update_target(&mut self, main: &mut MainContext) {
        let ranking = main.resource.ranking.as_ref();
        let state = ranking.map(|ranking| ranking.get().state);
        match state {
            Some(RankingState::Finish) => {}
            Some(RankingState::Access | RankingState::None) => return,
            _ => {
                self.waits_for_target = false;
                return;
            }
        }
        self.waits_for_target = false;
        let target = main.target_score(self.judge().map(|judge| judge.score(0)));
        let score = target.as_ref().map_or(0, ScoreData::rule_score);
        self.score.update_target_score(score);
        main.resource.target_score = target;
    }

    fn enter_ready(&mut self, main: &mut MainContext) {
        main.resource.bms.bga().prepare();
        self.state = PlayState::Ready;
        // 読み込みで時間が経過しているため、タイマーを更新してからREADYタイマーを設定
        main.timer.update();
        main.timer.start(TIMER_READY);
        main.play(SoundType::PlayReady);
        log::info!("STATE_READYに移行");
    }

    /// 読み込みを終え、START などを押していない状態が1秒続いたか
    fn is_loaded(&self, main: &MainContext, skin: &PlaySkinState) -> bool {
        let now = main.timer.now_micro_time();
        main.resource.media_load_finished()
            && now > (skin.load_start + skin.load_end) * 1000
            && now - self.start_pressed_time > 1_000_000
    }

    fn render_preload(&mut self, main: &mut MainContext, skin: &PlaySkinState) {
        let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) else {
            return;
        };
        let now = main.timer.now_micro_time();
        if main.player.chart_preview {
            let is_shown = main.timer.is_on(TIMER_CHART_PREVIEW);
            if is_shown && now > self.start_pressed_time {
                main.timer.stop(TIMER_CHART_PREVIEW);
                stage.init_lanes(&setup.model);
            } else if !is_shown && now == self.start_pressed_time {
                let mut timelines = setup.model.timelines.iter();
                let first = timelines.find(|timeline| timeline.has_notes());
                let start = first.map_or(0, |timeline| timeline.micro_time());
                let started_at = Some(now - start + 1_000_000);
                main.timer.set(TIMER_CHART_PREVIEW, started_at);
            }
        }
        if self.is_loaded(main, skin) {
            if main.player.chart_preview
                && let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage)
            {
                main.timer.stop(TIMER_CHART_PREVIEW);
                stage.init_lanes(&setup.model);
            }
            self.enter_ready(main);
        }
        start_neutral_timers(main);
    }

    /// 前の練習の譜面と表示を戻す
    fn restart_practice(&mut self, main: &mut MainContext) -> bool {
        let (resource, environment) = main.resource_environment();
        resource.reload_bms_file(environment);
        let Some(model) = main.resource.model.clone() else {
            // プレイ中に譜面ファイルがなくなった。PLAY への遷移は選曲画面に置き換わる。 / The chart file is gone; this leads to selection.
            main.request(Request::ChangeState(MainStateType::Play));
            return false;
        };
        if let Some(song) = &mut main.resource.song {
            Arc::make_mut(song).set_model((*model).clone());
        }
        if let (Some(setup), Some(stage)) = (&mut self.setup, &mut self.stage) {
            setup.model = (*model).clone();
            stage.init_lanes(&model);
            stage.beams.stopped = false;
        }
        let timers = [
            TIMER_PLAY,
            TIMER_RHYTHM,
            TIMER_FAILED,
            TIMER_FADEOUT,
            TIMER_ENDOFNOTE_1P,
        ];
        timers.iter().for_each(|&timer| main.timer.stop(timer));
        stop_chara_timers(main, TIMER_PM_CHARA_DANCE);
        true
    }

    fn enable_controls(&mut self, is_enabled: bool) {
        for control in self.stage.iter_mut().flat_map(|stage| &mut stage.controls) {
            control.enable_control = is_enabled;
            control.enable_cursor = is_enabled;
        }
    }

    fn render_practice(&mut self, main: &mut MainContext, skin: &PlaySkinState) {
        if main.timer.is_on(TIMER_PLAY) && !self.restart_practice(main) {
            return;
        }
        start_neutral_timers(main);
        self.enable_controls(false);
        // 上に出した設定画面の操作で、練習の設定を変えない
        if !main.devices.is_overlay {
            self.practice.process_input(&mut main.input, main.now);
        }
        if main.input.is_pressed(0) && self.is_loaded(main, skin) {
            self.enable_controls(true);
            self.start_practice(main, skin);
        }
    }

    /// 練習の設定で譜面を変え、ゲージ・レーン・判定を作り直す
    fn start_practice(&mut self, main: &mut MainContext, skin: &PlaySkinState) {
        let (Some(setup), Some(stage)) = (&mut self.setup, &mut self.stage) else {
            return;
        };
        let property = self.practice.property.clone();
        let model = &mut setup.model;
        let rate = property.freq as f32 / 100.0;
        if property.freq != 100 {
            bms_model_utils::change_frequency(model, rate);
        }
        match main.config.audio.freq_option {
            FrequencyType::Speed => {
                main.audio.set_global_pitch(1.0);
                if let Some(directory) = main.resource.chart_directory() {
                    main.audio.set_model(model, &directory, rate);
                }
            }
            FrequencyType::Frequency => main.audio.set_global_pitch(rate),
            FrequencyType::Unprocessed => {}
        }
        model.total = property.total;
        let time = |time: i32| i64::from(time * 100 / property.freq);
        let range = time(property.starttime)..time(property.endtime);
        PracticeModifier::new(range, property.gaugetype as usize).modify(model);
        let mode = model.mode();
        let threshold = main.player.hran_threshold_bpm;
        if mode.player() == 2 {
            if property.doubleop == 1 {
                LaneShuffleModifier::flip().modify(model);
            }
            RandomModifier::new(property.random2, 1, mode, threshold).modify(model);
        }
        RandomModifier::new(property.random, 0, mode, threshold).modify(model);
        // 判定幅は譜面の判定ランクから作るので、その前に設定する。
        // The judge builds its windows from the chart's rank, so the practice rank goes in first.
        model.judgerank = property.judgerank;
        stage.gauges[0] = self.practice.gauge(model);
        stage.init_lanes(model);
        match setup.judges(main, &stage.lane_property, skin, false) {
            Ok((judge, _)) => stage.judge = judge,
            Err(error) => log::error!("練習の判定を作れませんでした : {error}"),
        }
        let recorder = self.key_press_log.recorder();
        stage.judge.set_key_press_recorder(Some(recorder));
        if let Some(skin) = &mut main.skin.play {
            skin.pomyu.init();
        }
        self.start_offset = time((property.starttime - 1000).max(0));
        setup.playtime = (property.endtime + 1000) * 100 / property.freq + TIME_MARGIN;
        main.resource.model = Some(Arc::new(setup.model.clone()));
        self.enter_ready(main);
    }

    fn start_play(&mut self, main: &mut MainContext) {
        let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) else {
            return;
        };
        self.replay_configs = [0, 1].map(|side| Some(stage.lanes.get(side)?.config.clone()));
        self.state = PlayState::Play;
        self.notified_play_end = false;
        let offset = self.start_offset * 1000;
        let now = main.timer.now_micro_time();
        main.timer.set(TIMER_PLAY, Some(now - offset));
        main.timer.set(TIMER_RHYTHM, Some(now - offset));
        let end = i64::from(setup.playtime - TIME_MARGIN) * 1000;
        self.play_time.start(now, offset, end);
        main.input.start_time = now + main.timer.start_micro_time() - offset;
        main.input.keys.start(Some(main.resource.margin_time));
        main.input.begin_judge(setup.replay.as_ref());
        stage.beams.judge_started = true;
        self.run = JudgeRun {
            is_running: true,
            has_failed: self.run.has_failed,
            ..JudgeRun::default()
        };
        self.clock.update(&main.timer, self.play_speed);
        let (audio, volume) = (main.audio.clone(), main.config.audio.bgvolume);
        let play = move |note: &_| {
            audio.play_sound(KeySound::from(note), volume, 0, AudioBus::Bg);
        };
        self.background = BackgroundPlayer::start(&setup.model, offset, self.clock.clone(), play)
            .inspect_err(|error| log::error!("BGM を再生できません : {error}"))
            .ok();
        log::info!("STATE_PLAYに移行");
    }

    /// 前のフレームからの入力を判定する
    fn advance_judge(&mut self, main: &mut MainContext) {
        let (Some(setup), Some(stage)) = (&mut self.setup, &mut self.stage) else {
            return;
        };
        let Some(time) = main.timer.elapsed_micros(TIMER_PLAY) else {
            return;
        };
        if !self.run.is_running || self.run.is_over || self.run.previous_time == Some(time) {
            return;
        }
        self.run.previous_time = Some(time);
        // リプレイデータ再生
        if let Some(replay) = &setup.replay {
            let margin = main.resource.margin_time * 1000;
            while let Some(input) = replay.keylog.get(self.run.next_input) {
                let input = input.as_ref();
                if input.is_some_and(|input| input.time() + margin > time) {
                    break;
                }
                if let Some(input) = input {
                    main.input.keys.set(KeyEvent {
                        key: input.keycode as usize,
                        pressed: input.pressed,
                        time: input.time() + margin,
                    });
                }
                self.run.next_input += 1;
            }
        }
        let mut events = JudgeEvents::default();
        let mut context = JudgeContext {
            model: &mut setup.model,
            gauges: &mut stage.gauges,
            timers: Some(&mut main.timer),
            output: &mut events,
        };
        let (keys, secondary) = (&mut main.input.keys, stage.secondary.as_mut());
        let result = stage.judge.update(&mut context, time, keys, secondary);
        let last = setup.model.timelines.last();
        let end = last.map_or(0, |last| last.micro_time()) + i64::from(TIME_MARGIN) * 1000;
        self.run.is_over = time >= end;
        if self.run.is_over && setup.replay.is_some() {
            main.input.keys.reset();
        }
        for event in events.0 {
            self.handle(main, event);
        }
        if let Err(error) = result
            && !self.run.has_failed
        {
            log::error!("判定処理中のエラー : {error}");
            self.fail_judge(main);
        }
    }

    fn handle(&mut self, main: &mut MainContext, event: JudgeEvent) {
        let (Some(setup), Some(stage)) = (&self.setup, &self.stage) else {
            return;
        };
        if play_event(main, &setup.model.notes, event) {
            return;
        }
        match event {
            JudgeEvent::LanePressed(lane) => {
                let timers = &mut main.timer;
                stage.beams.key_on(timers, &stage.lane_property, lane);
            }
            JudgeEvent::ShiftDisplayTiming(step) => {
                notes_display_timing_auto_adjuster::shift_timing(&mut main.player, step);
            }
            JudgeEvent::Judged {
                player,
                judge,
                time,
                combo,
            } => {
                if combo == 0 {
                    self.poor_layer_times[player] = Some(time);
                }
                if player == 0 {
                    self.update_score(main, judge, time, combo);
                } else {
                    self.update_battle_score(main);
                }
            }
            _ => {}
        }
    }

    fn update_score(&mut self, main: &mut MainContext, judge: usize, time: i64, combo: i32) {
        let Some(stage) = &self.stage else {
            return;
        };
        if combo == 0 {
            let duration = main.player.misslayer_duration;
            main.resource.bms.bga().set_miss_layer_time(time, duration);
        }
        let score = stage.judge.score(0);
        let past_notes = stage.judge.past_notes(0);
        //フルコン判定
        let is_full_combo = past_notes == score.notes && past_notes == stage.judge.combo(0);
        self.score.update(Some(score), past_notes as usize);
        let rule_score = score.rule_score();
        let has_target = main.resource.target_score.is_some();
        let property = &self.score;
        for (timer, is_on) in [
            (TIMER_FULLCOMBO_1P, is_full_combo),
            (TIMER_SCORE_A, property.qualifies_rank(18)),
            (TIMER_SCORE_AA, property.qualifies_rank(21)),
            (TIMER_SCORE_AAA, property.qualifies_rank(24)),
            (TIMER_SCORE_BEST, rule_score >= property.best().score),
            (
                TIMER_SCORE_TARGET,
                has_target && rule_score >= property.rival().score,
            ),
        ] {
            main.timer.switch(timer, is_on);
        }
        if let Some(skin) = &mut main.skin.play {
            skin.pomyu.judge = judge as i32 + 1;
        }
    }

    /// BATTLE の 2P の判定を反映する(フルコンボ・ライバル(ターゲット)としての 2P のスコア)
    fn update_battle_score(&mut self, main: &mut MainContext) {
        let Some(stage) = &self.stage else {
            return;
        };
        let (judge, score) = (&stage.judge, stage.judge.score(1));
        let past_notes = judge.past_notes(1);
        let is_full_combo = past_notes == score.notes && past_notes == judge.combo(1);
        main.timer.switch(TIMER_FULLCOMBO_2P, is_full_combo);
        self.score.update_live_rival_score(score.rule_score());
        main.resource.target_score = Some(score.clone());
    }

    /// 判定でエラーが起きたとき。プレイは続けるが、正しくないスコアは保存しない。
    /// Play goes on, but the unreliable score is not saved.
    fn fail_judge(&mut self, main: &mut MainContext) {
        self.run.has_failed = true;
        let resource = &mut main.resource;
        resource.updates_score = false;
        resource.updates_course_score = false;
        for rule in super::SecondaryScoringRule::ALL {
            let mut eligibility = resource.scoring_eligibility(rule);
            eligibility.update_score = false;
            resource.set_scoring_eligibility(rule, eligibility);
        }
        main.show_message(
            "判定処理でエラーが発生したため、このスコアは保存されません",
            10000,
            Color::RED,
            MessageScope::Everywhere,
        );
    }

    fn render_play(&mut self, main: &mut MainContext) {
        let now = main.timer.now_micro_time();
        let delta = now - self.previous_time;
        // 再生速度の分だけ、演奏を始めた時刻をずらす
        let shift = delta * i64::from(100 - self.play_speed) / 100;
        let started_at = main.timer.get(TIMER_PLAY).unwrap_or(now) + shift;
        main.timer.set(TIMER_PLAY, Some(started_at));
        self.advance_judge(main);
        self.clock.update(&main.timer, self.play_speed);
        let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) else {
            return;
        };
        let (play_ms, end_ms) = ((now - started_at) / 1000, i64::from(setup.playtime));
        self.play_time.update(now, now - started_at);
        let judge_end = stage.judge.play_end(play_ms, end_ms);
        let freq = self.practice.property.freq;
        let bpm = stage.lanes[0].now_bpm;
        stage
            .rhythm
            .update(&mut main.timer, delta, bpm, self.play_speed, freq);
        stage.log_gauges(play_ms);
        for (gauge, timer) in stage
            .gauges
            .iter()
            .zip([TIMER_GAUGE_MAX_1P, TIMER_GAUGE_MAX_2P])
        {
            main.timer.switch(timer, gauge.gauge().is_max());
        }
        let gauge = &mut stage.gauges[0];
        let has_failed = match judge_end {
            PlayEnd::Unsynchronized => gauge.is_failed(),
            _ => judge_end == PlayEnd::Failed,
        };
        let config = main.resource.scoring_config(&main.player);
        let mut is_closed = gauge.update_auto_shift(config, has_failed);
        // BATTLE は 1P と 2P の両方が落ちたら閉店する。片方だけ落ちたらそのまま続ける
        is_closed &= stage.gauges.get(1).is_none_or(GrooveGauge::is_failed);
        if is_closed {
            self.fail(main);
        }
        let past_notes = self.judge().map_or(0, |judge| judge.past_notes(0));
        if let (Some(skin), Some(stage)) = (&mut main.skin.play, &self.stage) {
            let is_max = stage.gauges[0].gauge().is_max();
            skin.pomyu
                .update_timers(&mut main.timer, past_notes, is_max);
        }
        // 判定が壊れたときは、判定側の終了を待たずに曲の時間で終える / A broken judge never reports its end; finish by time
        let judge_end = match judge_end {
            PlayEnd::Playing if self.run.has_failed => PlayEnd::Unsynchronized,
            _ => judge_end,
        };
        if self.state == PlayState::Play && should_finish(judge_end, play_ms, end_ms) {
            self.state = PlayState::Finished;
            self.play_time.stop(now, now - started_at);
            main.timer.start(TIMER_MUSIC_END);
            stop_chara_timers(main, TIMER_PM_CHARA_2P_BAD);
            main.timer.stop(TIMER_PM_CHARA_DANCE);
            log::info!("STATE_FINISHEDに移行");
        } else if end_ms - i64::from(TIME_MARGIN) < play_ms {
            main.timer.switch(TIMER_ENDOFNOTE_1P, true);
        }
    }

    fn fail(&mut self, main: &mut MainContext) {
        self.state = PlayState::Failed;
        let (now, played) = (
            main.timer.now_micro_time(),
            main.timer.elapsed_micros(TIMER_PLAY),
        );
        self.play_time.stop(now, played.unwrap_or(0));
        main.timer.start(TIMER_FAILED);
        if main.resource.media_load_finished() {
            main.audio.stop_all();
        }
        main.play(SoundType::PlayStop);
        log::info!("STATE_FAILEDに移行");
    }

    /// 演奏が終わった最初のフレームで、判定と BGM を止める
    fn end_play(&mut self, main: &mut MainContext) {
        if !std::mem::replace(&mut self.notified_play_end, true) {
            main.request(Request::PlayEnded);
        }
        self.stop_judge(main);
        self.background = None;
    }

    fn stop_judge(&mut self, main: &mut MainContext) {
        let Some(stage) = &mut self.stage else {
            return;
        };
        let secondary = stage.secondary.take();
        if !std::mem::take(&mut self.run.is_running) {
            return;
        }
        stage.beams.stopped = true;
        stage.beams.judge_started = false;
        main.input.keys.end_judge();
        let play_data = Some(&*main.library.play_data);
        let started_at = main.timer.get(TIMER_PLAY).unwrap_or(i64::MIN);
        self.key_press_stats
            .get_mut()
            .save(play_data, &mut self.key_press_log, started_at);
        if let Some(secondary) = secondary {
            let results = secondary.finish(self.state == PlayState::Finished);
            self.save_secondary_results(main, results);
        }
    }

    fn render_failed(&mut self, main: &mut MainContext, skin: &PlaySkinState) {
        self.end_play(main);
        let is_play = play_mode(main).mode == Mode::Play;
        let start = main.input.is_start_pressed(None);
        if start != main.input.is_select_pressed(None) && !is_course(main) && is_play {
            self.retry(main, start);
        } else if main.timer.elapsed(TIMER_FAILED).unwrap_or(0) > skin.close {
            if main.resource.media_load_finished() {
                main.resource.bms.bga().stop();
            }
            self.pad_gauge_logs(main);
            self.leave(main);
        }
    }

    /// すぐにやり直す。`changes_chart` なら、オプションはそのままで乱数だけ変える
    fn retry(&mut self, main: &mut MainContext, changes_chart: bool) {
        let is_battle = self.is_battle();
        let replay = main.resource.replay.get_or_insert_default();
        // BATTLE はスコアを保存しないので、アシスト扱いでも同じ譜面でリプレイできる
        if !main.resource.updates_score && !is_battle {
            replay.randomoptionseed = -1;
            log::info!("アシストモード時は同じ譜面でリプレイできません");
        } else if changes_chart {
            replay.randomoptionseed = -1;
            log::info!("オプションを変更せずリプレイ");
        } else {
            main.resource.score = self.create_score(main);
            log::info!("同じ譜面でリプレイ");
        }
        self.save_config(main);
        let (resource, environment) = main.resource_environment();
        resource.reload_bms_file(environment);
        main.request(Request::ChangeState(MainStateType::Play));
    }

    /// 閉店した後のゲージは、曲の終わりまで 0 にする
    fn pad_gauge_logs(&mut self, main: &MainContext) {
        let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) else {
            return;
        };
        let times = [TIMER_FAILED, TIMER_PLAY].map(|timer| main.timer.get(timer));
        if let [Some(failed), Some(played)] = times {
            let failed_at = failed / 1000 - played / 1000;
            let end = i64::from(setup.playtime) + 500;
            for _ in (failed_at..end).step_by(500) {
                let mut logs = stage.gauge_logs.iter_mut().flatten();
                logs.by_ref().for_each(|log| log.push(0.0));
            }
        }
    }

    fn render_finished(&mut self, main: &mut MainContext, skin: &PlaySkinState) {
        self.end_play(main);
        if main.timer.elapsed(TIMER_MUSIC_END).unwrap_or(0) > skin.finish_margin {
            main.timer.switch(TIMER_FADEOUT, true);
        }
        if main.timer.elapsed(TIMER_FADEOUT).unwrap_or(0) > main.skin.fadeout {
            main.resource.bms.bga().stop();
            self.leave(main);
        }
    }

    /// 結果を渡して、次の画面に移る。練習なら、もう一度設定から始める
    fn leave(&mut self, main: &mut MainContext) {
        main.audio.set_global_pitch(1.0);
        let mode = play_mode(main).mode;
        if matches!(mode, Mode::Play | Mode::Replay) {
            main.resource.score = self.create_score(main);
        }
        self.save_config(main);
        if let (Some(setup), Some(stage)) = (&self.setup, &self.stage) {
            let resource = &mut main.resource;
            (resource.combo, resource.max_combo) = stage.judge.course_combo();
            resource.gauge = stage.gauge_logs.first().cloned();
            resource.groove_gauge = stage.gauges.first().cloned();
            resource.battle_gauge = stage.gauge_logs.get(1).cloned();
            resource.battle_groove_gauge = stage.gauges.get(1).cloned();
            resource.assist = setup.assist;
            // リザルト画面は、ノーツごとの判定を譜面から読む
            resource.model = Some(Arc::new(setup.model.clone()));
        }
        main.input.keys.set_enabled(true);
        self.reset_input_clock(main);
        if mode == Mode::Practice {
            self.state = PlayState::Practice;
            return;
        }
        let next = if main.resource.score.is_some() {
            MainStateType::Result
        } else if self.state == PlayState::Failed {
            MainStateType::MusicSelect
        } else {
            if main.resource.media_load_finished() {
                main.audio.stop_all();
            }
            let (resource, environment) = main.resource_environment();
            if resource.course_models.is_some() && resource.next_course(environment) {
                MainStateType::Play
            } else if resource.next_song(environment) {
                MainStateType::Decide
            } else {
                MainStateType::MusicSelect
            }
        };
        main.request(Request::ChangeState(next));
    }

    fn reset_input_clock(&self, main: &mut MainContext) {
        main.input.start_time = 0;
        main.input.keys.start(None);
    }

    /// 曲の終わり(完奏・途中終了・リトライ・練習)はすべてここを通る / Every end of a song comes here
    fn save_config(&mut self, main: &mut MainContext) {
        let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) else {
            return;
        };
        if let Some(step) = stage.judge.finish_timing_auto_adjust() {
            notes_display_timing_auto_adjuster::shift_timing(&mut main.player, step);
        }
        if has_no_speed(main) {
            return;
        }
        let is_battle = setup.is_battle();
        let mode = main.player.play_config_mut(setup.model.mode());
        for (side, lanes) in stage.lanes.iter().enumerate() {
            let config = if side == 1 {
                mode.battle_2p_playconfig_mut()
            } else {
                &mut mode.playconfig
            };
            let played = &lanes.config;
            if played.fixhispeed != PlayConfig::FIX_HISPEED_OFF {
                config.duration = played.duration;
            } else {
                config.hispeed = played.hispeed;
            }
            config.lanecover = played.lanecover;
            if is_battle {
                config.enablelanecover = played.enablelanecover;
            }
            config.lift = played.lift;
            config.hidden = played.hidden;
            config.note_visibility = played.note_visibility;
        }
    }

    fn set_play_speed(&mut self, main: &MainContext, speed: i32) {
        if self.play_speed == speed {
            return;
        }
        self.play_speed = speed;
        if main.config.audio.fast_forward == FrequencyType::Frequency {
            main.audio.set_global_pitch(speed as f32 / 100.0);
        }
    }

    /// プレイをやめる。全てのノーツを処理した後なら、完奏として終える
    pub fn stop_play(&mut self, main: &mut MainContext) {
        match self.state {
            PlayState::Practice | PlayState::Preload | PlayState::Ready => {
                if self.state == PlayState::Practice
                    && let Err(error) = self.practice.save()
                {
                    log::warn!("練習の設定を保存できません : {error}");
                }
                main.timer.start(TIMER_FADEOUT);
                self.state = PlayState::PracticeFinished;
                return;
            }
            _ if main.timer.is_on(TIMER_FAILED) || main.timer.is_on(TIMER_FADEOUT) => return,
            _ => {}
        }
        let now = main.timer.now_micro_time();
        let played = main.timer.elapsed_micros(TIMER_PLAY);
        self.play_time.stop(now, played.unwrap_or(0));
        let is_note_end = self.stage.as_ref().is_some_and(Stage::is_note_end);
        if self.state == PlayState::Finished
            || is_note_end
            || play_mode(main).mode == Mode::Autoplay
        {
            self.state = PlayState::Finished;
            main.timer.start(TIMER_FADEOUT);
        } else {
            self.fail(main);
        }
    }

    /// 判定が記録した打鍵を、スキンの描画前に表示状態へ取り込む。
    /// Takes the presses the judge recorded into the skin-facing state before the skin draws.
    fn drain_key_presses(&mut self, main: &MainContext) {
        if let Some(started_at) = main.timer.get(TIMER_PLAY) {
            self.key_press_log.drain(started_at);
            let now = main.timer.now_micro_time();
            self.key_density.get_mut().update(&self.key_press_log, now);
        }
    }
}

impl Screen for BmsPlayer {
    fn kind(&self) -> MainStateType {
        MainStateType::Play
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        let setup = self.setup.as_ref()?;
        SkinType::play_skin_type(setup.model.mode(), setup.is_battle())
    }

    fn score(&self) -> &ScoreDataProperty {
        &self.score
    }

    fn score_data(&self) -> Option<&ScoreData> {
        Some(self.judge()?.score(0))
    }

    fn create(&mut self, main: &mut MainContext) {
        *self = Self {
            practice: std::mem::take(&mut self.practice),
            ..Self::new()
        };
        main.resource.alternate_scores.clear();
        self.setup = PlaySetup::new(main);
        let Some(setup) = &self.setup else {
            return;
        };
        Self::set_guide_sounds(main);
        let mode = play_mode(main).mode;
        if matches!(mode, Mode::Play | Mode::Practice) {
            let side = main.resource.effective_play_side(&main.player);
            let config = main.player.play_input_config(setup.model.mode(), side);
            main.input.set_play_config(config);
        } else {
            main.input.keys.set_enabled(false);
        }
    }

    fn prepare(&mut self, main: &mut MainContext) {
        let (Some(setup), Some(skin)) = (&self.setup, &main.skin.play) else {
            return;
        };
        let mut stage = match Stage::new(main, setup, skin) {
            Ok(stage) => stage,
            Err(error) => {
                log::error!("判定を作れませんでした : {error}");
                return;
            }
        };
        self.key_press_log.configure(stage.judge.log_lanes());
        let recorder = self.key_press_log.recorder();
        stage.judge.set_key_press_recorder(Some(recorder));
        self.stage = Some(stage);
        // 手で入力するプレイだけ打鍵数を数える / only plays input by hand count key presses
        let mode = play_mode(main).mode;
        let is_counted = matches!(mode, Mode::Play | Mode::Practice);
        self.key_press_stats
            .get_mut()
            .load(Some(&main.library.play_data), is_counted);
        if mode == Mode::Practice {
            let notes = setup.model.total_notes() as i32;
            self.score
                .set_target_score(0, None, 0, None, notes, notes * 2);
            self.practice.create(&setup.model, &main.config);
            self.state = PlayState::Practice;
        } else {
            self.load_scores(main);
        }
    }

    fn render(&mut self, main: &mut MainContext) {
        let Some(skin) = main.skin.play.clone().filter(|_| self.stage.is_some()) else {
            main.request(Request::ChangeState(MainStateType::MusicSelect));
            return;
        };
        let now = main.timer.now_micro_time();
        if self.waits_for_target {
            self.update_target(main);
        }
        if now > main.skin.input * 1000 {
            main.timer.switch(TIMER_STARTINPUT, true);
        }
        if main.input.is_start_pressed(None) || main.input.is_select_pressed(None) {
            self.start_pressed_time = now;
        }
        match self.state {
            PlayState::Preload => self.render_preload(main, &skin),
            PlayState::Practice => self.render_practice(main, &skin),
            PlayState::PracticeFinished => {
                if main.timer.elapsed(TIMER_FADEOUT).unwrap_or(0) > main.skin.fadeout {
                    main.input.keys.set_enabled(true);
                    self.reset_input_clock(main);
                    main.request(Request::ChangeState(MainStateType::MusicSelect));
                }
            }
            PlayState::Ready => {
                if main.timer.elapsed(TIMER_READY).unwrap_or(0) > skin.play_start {
                    self.start_play(main);
                }
            }
            PlayState::Play => self.render_play(main),
            PlayState::Failed => self.render_failed(main, &skin),
            PlayState::Finished => self.render_finished(main, &skin),
        }
        self.drain_key_presses(main);
        self.previous_time = now;
    }

    fn input(&mut self, main: &mut MainContext) {
        let Some(stage) = &mut self.stage else {
            return;
        };
        let context = ControlContext {
            playing: main.timer.is_on(TIMER_PLAY),
            note_end: stage.is_note_end(),
            window_hold: main.player.window_hold,
            now_ms: main.now,
        };
        let (mut stops, mut speed) = (false, None);
        let last = stage.lanes.len() - 1;
        for (side, control) in stage.controls.iter_mut().enumerate().rev() {
            let lanes = &mut stage.lanes[side.min(last)];
            let actions = control.input(&mut main.input, lanes, &context);
            stops |= actions.stop;
            speed = actions.play_speed.or(speed);
        }
        if let Some(speed) = speed {
            self.set_play_speed(main, speed);
        }
        if stops {
            self.stop_play(main);
        }
        self.update_beams(main);
    }

    fn shutdown(&mut self, main: &mut MainContext) {
        self.stop_judge(main);
        self.background = None;
    }

    fn execute_event(&mut self, _main: &mut MainContext, id: i32, arg1: i32, _arg2: i32) {
        if self.state == PlayState::Practice
            && (BUTTON_PRACTICE_ITEM1..=BUTTON_PRACTICE_ITEM16).contains(&id)
        {
            let item = (id - BUTTON_PRACTICE_ITEM1) as usize;
            self.practice.change_visible_item(item, arg1 >= 0);
        }
    }

    fn play(&self) -> Option<&dyn PlayView> {
        Some(self)
    }

    fn play_mut(&mut self) -> Option<&mut dyn PlayView> {
        Some(self)
    }
}

impl BmsPlayer {
    /// キービームのタイマーと、皿の角度を進める
    fn update_beams(&mut self, main: &mut MainContext) {
        let Some(stage) = &mut self.stage else {
            return;
        };
        // オートプレイでは入力を無効にしているので、自動で押したキーだけを見る
        let is_autoplay = play_mode(main).mode == Mode::Autoplay;
        let keys = (!is_autoplay).then_some(&main.input.keys);
        let pressed = stage.judge.auto_press_times();
        let angles = stage
            .beams
            .update(&mut main.timer, &stage.lane_property, keys, pressed);
        let first = OFFSET_SCRATCHANGLE_1P as usize;
        for (offset, angle) in main.offsets[first..].iter_mut().zip(angles) {
            offset.r = angle as f32;
        }
    }

    /// ノートの位置をなめらかにする補正(us)
    fn note_time_offset(&mut self, main: &MainContext, side: usize, chart_time: i64) -> i64 {
        if !main.config.note_position_smoothing {
            return 0;
        }
        self.note_smoothers
            .resize_with(self.note_smoothers.len().max(side + 1), Default::default);
        let smoother = &mut self.note_smoothers[side];
        let origin = main.timer.get(TIMER_PLAY);
        let Some(origin) = origin.filter(|_| self.state == PlayState::Play) else {
            smoother.reset();
            return 0;
        };
        if main.config.vsync {
            smoother.sample(chart_time, origin, main.refresh_rate)
        } else {
            let now = main.timer.now_micro_time();
            smoother.sample_capped(chart_time, origin, main.config.max_frame_per_second, now)
        }
    }
}

impl PlayView for BmsPlayer {
    fn parts(&self) -> Option<PlayParts<'_>> {
        let stage = self.stage.as_ref()?;
        Some(PlayParts::new(&stage.judge, &stage.lanes, &stage.gauges))
    }

    fn state(&self) -> PlayState {
        self.state
    }

    fn skin_replaced(&mut self, note_expansion_rate: [i32; 2]) {
        if let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) {
            stage.rhythm = rhythm_timer(&setup.model, note_expansion_rate);
        }
    }

    fn mode(&self) -> Option<KeyMode> {
        Some(self.setup.as_ref()?.model.mode())
    }

    fn judge_algorithm(&self, main: &MainContext) -> JudgeAlgorithm {
        let judged = self
            .judge()
            .and_then(|judge| judge.score(0).judge_algorithm);
        judged.unwrap_or_else(|| {
            let rule = self.setup.as_ref().map(|setup| setup.rule);
            if rule == Some(super::BmsPlayerRule::LunaticRave2) {
                return JudgeAlgorithm::Lowest;
            }
            let mode = main.resource.original_mode.or(PlayView::mode(self));
            let mode = mode.unwrap_or(KeyMode::Beat7K);
            main.player.play_config(mode).playconfig.judge_algorithm()
        })
    }

    fn option_information(&self) -> Option<&ReplayData> {
        Some(&self.setup.as_ref()?.options)
    }

    fn playtime(&self) -> i32 {
        self.setup.as_ref().map_or(0, |setup| setup.playtime)
    }

    fn practice(&self) -> &PracticeConfiguration {
        &self.practice
    }

    fn practice_mut(&mut self) -> &mut PracticeConfiguration {
        &mut self.practice
    }

    fn key_press_log(&self) -> &KeyPressLog {
        &self.key_press_log
    }

    fn key_press_stats(&self) -> &RefCell<KeyPressStats> {
        &self.key_press_stats
    }

    fn key_density(&self) -> &RefCell<KeyDensityRegistry> {
        &self.key_density
    }

    fn is_battle(&self) -> bool {
        self.setup.as_ref().is_some_and(PlaySetup::is_battle)
    }

    /// POOR BGA の表示時間中か(LR2 の OPTION 248/268)。コンボを切ってから POOR BGA の表示時間の間を
    /// 表示時間中とする。POOR BGA の画像の有無は問わない
    fn is_poor_layer_showing(&self, main: &MainContext, player: usize) -> bool {
        let (Some(&Some(start)), Some(now)) = (
            self.poor_layer_times.get(player),
            main.timer.elapsed(TIMER_PLAY),
        ) else {
            return false;
        };
        (start..start + i64::from(main.player.misslayer_duration)).contains(&now)
    }

    fn model(&self) -> Option<&BmsModel> {
        Some(&self.setup.as_ref()?.model)
    }

    fn chart_time(&self, main: &MainContext, time: i64) -> i64 {
        if self.state == PlayState::Practice {
            return self.practice.property.starttime.into();
        }
        let start = [TIMER_PLAY, TIMER_CHART_PREVIEW]
            .into_iter()
            .find_map(|timer| main.timer.get(timer));
        start.map_or(0, |start| time - start / 1000) + i64::from(main.player.judgetiming)
    }

    fn draw_lanes(
        &mut self,
        main: &mut MainContext,
        side: usize,
        skin: &LaneSkin,
        canvas: &mut dyn LaneCanvas,
    ) {
        let time = self.chart_time(main, skin.time);
        let note_time_offset = self.note_time_offset(main, side, time * 1000);
        let is_battle = PlayView::is_battle(self);
        let (Some(setup), Some(stage)) = (&self.setup, &mut self.stage) else {
            return;
        };
        let Some(lanes) = stage.lanes.get_mut(side) else {
            return;
        };
        let frame = LaneFrame {
            model: &setup.model,
            time,
            practice: self.state == PlayState::Practice,
            note_time_offset,
            since_quarter_note: main.timer.now_time() - stage.rhythm.now_quarter_note_time(),
            lanes: skin.lanes,
            first_lane: skin.first_lane,
            offset: skin.offset,
            offset_center: skin.offset_center,
            note_expansion_rate: skin.note_expansion_rate,
        };
        let moved = lanes.draw(canvas, &frame, &main.player, &stage.judge);
        let mut set = |id: i32, change: &dyn Fn(&mut SkinOffset)| {
            main.offsets
                .get_mut(id as usize)
                .into_iter()
                .for_each(change);
        };
        let lane_cover = |offset: &mut SkinOffset| offset.y = moved.lane_cover;
        if side == 0 {
            set(OFFSET_LIFT, &|offset| offset.y = moved.lift);
            set(OFFSET_LANECOVER, &lane_cover);
            let height = skin.lanes.first().map_or(0.0, |lane| lane.region.height);
            set(OFFSET_HIDDEN_COVER, &|offset| match moved.hidden {
                Some(hidden) => (offset.a, offset.y) = (0.0, hidden * height),
                None => offset.a = -255.0,
            });
        }
        if side == 1 || !is_battle {
            set(OFFSET_LANECOVER_2P, &lane_cover);
        }
    }
}

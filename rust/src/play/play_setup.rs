use std::sync::Arc;

use super::primary_scoring_selection::PlayConditions;
use super::{
    BmsPlayerRule, GrooveGauge, JudgeAlgorithm, PrimaryScoringSelection, ScoringEligibility,
    SecondaryScoringRule, chart_scoring_plan,
};
use crate::bms::model::{BmsModel, Mode as KeyMode};
use crate::bms_player_mode::{BmsPlayerMode, Mode};
use crate::pattern::key_mode_convert::{ConvertSetting, RandomStage, normalize_double_option};
use crate::pattern::pattern_modifier::apply_log;
use crate::pattern::{
    AssistLevel, KeyModeConvert, LaneShuffleModifier, ModeModifier, PatternModifier, RandomModifier,
};
use crate::replay_data::ScoringSettings;
use crate::{MainContext, PlayConfig, PlayerConfig, ReplayData};

/// 最後のノーツの後の時間(ms)
pub const TIME_MARGIN: i32 = 5000;

/// プレイする譜面と、それに掛けたオプション
pub(super) struct PlaySetup {
    pub model: BmsModel,
    /// 実際に使ったオプション
    pub options: ReplayData,
    /// 再生するリプレイ
    pub replay: Option<ReplayData>,
    pub assist: i32,
    pub rule: BmsPlayerRule,
    /// 曲の長さ(ms)
    pub playtime: i32,
    /// リプレイから再現した、BATTLE の 2P のハイスピードなど
    pub restored_battle_config: Option<PlayConfig>,
}

fn assist(level: AssistLevel) -> i32 {
    match level {
        AssistLevel::None => 0,
        AssistLevel::LightAssist => 1,
        AssistLevel::Assist => 2,
    }
}

/// 譜面に順に掛けるオプション
enum Modifier {
    Lanes(LaneShuffleModifier),
    Random(RandomModifier),
    Convert(ModeModifier),
}

impl Modifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        match self {
            Self::Lanes(modifier) => modifier.modify(model),
            Self::Random(modifier) => modifier.modify(model),
            Self::Convert(modifier) => modifier.modify(model),
        }
    }

    fn shuffle(&self) -> Option<&LaneShuffleModifier> {
        match self {
            Self::Lanes(modifier) | Self::Random(RandomModifier::Lanes(modifier)) => Some(modifier),
            _ => None,
        }
    }
}

/// Replay modifiers are restored without changing the user's current configuration.
fn restore_chart(options: &mut ReplayData, source: &ReplayData) {
    restore_random(options, source);
    options.rand.clone_from(&source.rand);
    options.chart_modifiers.clone_from(&source.chart_modifiers);
}

fn restore_random(options: &mut ReplayData, source: &ReplayData) {
    options.randomoption = source.randomoption;
    options.randomoptionseed = source.randomoptionseed;
    options.randomoption2 = source.randomoption2;
    options.randomoption2seed = source.randomoption2seed;
    options.doubleoption = normalize_double_option(source.doubleoption);
}

/// 保存したか、新しく作ったシードで、`player` 側のオプションを作る
fn random_modifier(
    config: &PlayerConfig,
    option: i32,
    seed: &mut i64,
    player: usize,
    mode: KeyMode,
) -> Modifier {
    let mut modifier = RandomModifier::new(option, player, mode, config.hran_threshold_bpm);
    if *seed != -1 {
        modifier.set_seed(*seed);
    } else {
        *seed = modifier.seed();
    }
    log::info!("譜面オプション({}P) :  {option}, Seed : {seed}", player + 1);
    Modifier::Random(modifier)
}

struct Setup<'a> {
    main: &'a mut MainContext,
    options: ReplayData,
    replay: Option<ReplayData>,
    /// 譜面だけを再現するリプレイ
    chart_replay: Option<ReplayData>,
    /// ハイスピードだけを再現するリプレイ
    hispeed_replay: Option<ReplayData>,
    convert: ConvertSetting,
    assist: i32,
}

impl Setup<'_> {
    fn mode(&self) -> Mode {
        self.main
            .resource
            .play_mode
            .map_or(Mode::Play, |mode| mode.mode)
    }

    fn play_normally(&mut self) {
        self.main.resource.play_mode = Some(BmsPlayerMode::PLAY);
    }

    fn restore_chart_replay(&mut self, source: &ReplayData, unspecified: ConvertSetting) {
        restore_chart(&mut self.options, source);
        self.convert = ConvertSetting::from_replay(source, unspecified);
        self.chart_replay = Some(source.clone());
    }

    fn load_replay(&mut self, model: &BmsModel) {
        let main = &mut *self.main;
        let slot = main.resource.play_mode.map_or(0, |mode| mode.id) as usize;
        let (play_data, lnmode) = (&main.library.play_data, main.player.lnmode);
        let is_missing = if let Some(models) = &main.resource.course_models {
            // コースモードのリプレイは1曲目で読み込む
            if main.resource.course_replays.is_empty() {
                let models: Vec<_> = models.iter().flatten().collect();
                let hashes: Vec<_> = models.iter().map(|model| &*model.sha256).collect();
                let has_ln = models.iter().any(|m| m.contains_undefined_long_note());
                let constraint = main.resource.constraint();
                let replays =
                    play_data.read_course_replay_data(&hashes, has_ln, lnmode, slot, constraint);
                main.resource.course_replays = replays.unwrap_or_default();
            }
            self.replay = main.resource.current_course_replay().cloned();
            main.resource.course_replays.is_empty()
        } else {
            self.replay = play_data.read_replay_data(model, lnmode, slot);
            self.replay.is_none()
        };
        if is_missing {
            log::info!("リプレイデータを読み込めなかったため、通常プレイモードに移行");
            self.play_normally();
        } else if self.main.resource.course_models.is_none() {
            self.replay_parts();
        }
    }

    /// キーを押しながら始めたリプレイは、譜面などを再現した通常のプレイにする
    fn replay_parts(&mut self) {
        let Some(replay) = self.replay.clone() else {
            return;
        };
        let input = &self.main.input;
        let (chart, option, hispeed) = (
            input.is_pressed(1),
            input.is_pressed(2),
            input.is_pressed(4),
        );
        if !(chart || option || hispeed) {
            return;
        }
        let unconverted = ConvertSetting::from_config(&self.main.player).without_convert();
        if chart {
            // 保存された譜面オプション/Random Seedから譜面再現
            log::info!("リプレイ再現モード : 譜面");
            self.restore_chart_replay(&replay, unconverted);
        } else if option {
            // 保存された譜面オプションログから譜面オプション再現
            log::info!("リプレイ再現モード : オプション");
            self.options.randomoption = replay.randomoption;
            self.options.randomoption2 = replay.randomoption2;
            self.options.doubleoption = normalize_double_option(replay.doubleoption);
            self.convert = ConvertSetting::from_replay(&replay, unconverted);
        }
        if hispeed {
            // 保存されたHSオプションログからHSオプション再現
            log::info!("リプレイ再現モード : ハイスピード");
            self.hispeed_replay = Some(replay);
        }
        self.replay = None;
        self.play_normally();
    }

    /// 前回のプレイの記録。同じ譜面でやり直すときだけ使う
    fn previous(&self) -> Option<&ReplayData> {
        let previous = self.main.resource.replay.as_ref()?;
        (previous.randomoptionseed != -1).then_some(previous)
    }

    /// RANDOM構文処理
    fn select_randoms(&mut self, model: BmsModel) -> BmsModel {
        if model.random().is_none_or(<[i32]>::is_empty) {
            return model;
        }
        let replay = self.replay.as_ref().filter(|_| self.mode() == Mode::Replay);
        // 前回の記録があるのは、MusicResult、QuickRetry時のみ
        if let Some(saved) = replay.or(self.previous()) {
            self.options.rand = saved.rand.clone();
        }
        let mut selected = None;
        if !self.options.rand.is_empty() {
            let rand = self.options.rand.clone();
            let (resource, environment) = self.main.resource_environment();
            selected = resource.reload_with_randoms(environment, Some(rand));
        }
        let model = selected.map_or(model, |selected| BmsModel::clone(&selected));
        self.options.rand = model.random().unwrap_or_default().to_vec();
        log::info!("譜面分岐 : {:?}", self.options.rand);
        model
    }

    fn apply_chart_modifiers(&mut self, model: &mut BmsModel) {
        let main = &*self.main;
        let modifiers = match &self.replay {
            Some(replay) => replay.chart_modifiers.clone(),
            None => Some(self.options.chart_modifiers.clone().unwrap_or_else(|| {
                let plan = main.library.scores.plan(&model.sha256);
                plan.snapshot(&main.player)
            })),
        };
        for mut modifier in modifiers.iter().flat_map(chart_scoring_plan::modifiers) {
            self.assist = self.assist.max(assist(modifier.modify(model)));
        }
        self.options.chart_modifiers = modifiers;
    }

    /// KEY MODE CONVERT の設定を記録し、変換を掛ける場合はそれを返す。
    /// 7to9 連打回避のしきい値は保存された値があればそれを使い、プレイヤー設定は変更しない
    fn convert_modifier(
        &mut self,
        convert: ConvertSetting,
        mode: KeyMode,
        saved: Option<&ReplayData>,
    ) -> Option<Modifier> {
        convert.write_to(&mut self.options);
        let threshold = saved.and_then(|saved| saved.seven_to_nine_hran_threshold_bpm);
        let threshold = threshold.unwrap_or(self.main.player.hran_threshold_bpm);
        self.options.seven_to_nine_hran_threshold_bpm = Some(threshold);
        let target = convert.target(mode)?;
        log::info!(
            "KEY MODE CONVERT : {:?} ({mode:?} -> {target:?})",
            convert.convert
        );
        Some(Modifier::Convert(ModeModifier::new(convert, threshold)))
    }

    /// 譜面オプションを掛ける。アシストのものがあれば `false`
    fn apply_options(&mut self, model: &mut BmsModel) -> bool {
        let saved = self.replay.as_ref().or(self.previous()).cloned();
        if let Some(saved) = &saved {
            log::info!("リプレイデータから譜面再現 : option/seed");
            restore_random(&mut self.options, saved);
            let unconverted = ConvertSetting::from_config(&self.main.player).without_convert();
            self.convert = ConvertSetting::from_replay(saved, unconverted);
        }
        // KEY MODE CONVERT。譜面オプション(RANDOM)は変換の種類に応じて変換の前か後に掛ける
        let source = model.mode();
        let convert = self.convert.effective(source);
        let target = convert.target(source);
        let is_random_last = convert.convert.random_stage() == RandomStage::AfterConvert;
        let random_mode = target.filter(|_| is_random_last).unwrap_or(source);
        let chart_replay = self.chart_replay.take();
        let saved = saved.as_ref().or(chart_replay.as_ref());
        let convert = self.convert_modifier(convert, source, saved);
        let (first, last) = if target.is_some() && is_random_last {
            (convert, None)
        } else {
            (None, convert)
        };

        let mut modifiers = Vec::from_iter(first);
        let (config, options) = (&self.main.player, &mut self.options);
        if random_mode.player() == 2 {
            log::info!("譜面オプション(DP) :  {}", options.doubleoption);
            if options.doubleoption == 1 {
                modifiers.push(Modifier::Lanes(LaneShuffleModifier::flip()));
            }
            let (option, seed) = (options.randomoption2, &mut options.randomoption2seed);
            modifiers.push(random_modifier(config, option, seed, 1, random_mode));
        }
        let (option, seed) = (options.randomoption, &mut options.randomoptionseed);
        modifiers.push(random_modifier(config, option, seed, 0, random_mode));
        modifiers.extend(last);

        let mut patterns = vec![Vec::new(); random_mode.player()];
        let mut is_score_allowed = true;
        for modifier in &mut modifiers {
            let level = assist(modifier.modify(model));
            if level > 0 {
                log::info!("アシスト譜面オプションが選択されました");
                self.assist = self.assist.max(level);
                is_score_allowed = false;
            }
            if let Some(shuffle) = modifier.shuffle().filter(|shuffle| shuffle.shows_pattern()) {
                patterns[shuffle.player] = shuffle.pattern(model.mode());
            }
        }
        self.options.lane_shuffle_pattern = Some(patterns);
        is_score_allowed
    }

    /// 旧バージョンのリプレイにある、譜面変更ログの通りに再現する
    fn apply_pattern_log(&mut self, model: &mut BmsModel, replay: &ReplayData) {
        let convert = ConvertSetting::from_replay(replay, ConvertSetting::default());
        let convert = convert.effective(model.mode());
        if convert.convert == KeyModeConvert::SevenToNine {
            model.set_mode(KeyMode::Popn9K);
        }
        convert.write_to(&mut self.options);
        let log = replay.pattern.iter().flatten().flatten().cloned();
        apply_log(model, &log.collect::<Vec<_>>());
        log::info!("リプレイデータから譜面再現 : PatternModifyLog");
    }

    fn restore_hispeed(&mut self, mode: KeyMode) -> Option<PlayConfig> {
        let replay = self.hispeed_replay.take()?;
        let config = replay.config?;
        self.main.player.play_config_mut(mode).playconfig = config.clone();
        Some(replay.config_2p.unwrap_or(config))
    }

    /// ゲージを上げるキーを押しながら始めたリプレイ
    fn raise_replay_gauge(&mut self) {
        let input = &self.main.input;
        let count = i32::from(input.is_pressed(5)) + 2 * i32::from(input.is_pressed(3));
        let Some(replay) = &mut self.replay else {
            return;
        };
        for _ in 0..count {
            let gauge = replay.gauge as usize;
            if gauge != GrooveGauge::HAZARD && gauge != GrooveGauge::EXHARDCLASS {
                replay.gauge += 1;
            }
        }
    }

    fn select_rule(&mut self, model: &BmsModel) -> BmsPlayerRule {
        let resource = &self.main.resource;
        let config = &self.main.player;
        let mode = resource.original_mode.unwrap_or(model.mode());
        let conditions = PlayConditions {
            original_mode: mode,
            play_mode: resource.play_mode.unwrap_or(BmsPlayerMode::PLAY),
            is_course: resource.course_models.is_some(),
            gauge: config.gauge as usize,
            chart: resource.chart_parameters.as_ref(),
        };
        let selection = match &self.replay {
            Some(replay) => PrimaryScoringSelection::resolve_replay(replay, model, &conditions),
            None => {
                let requested = config.primary_scoring_rule(mode);
                PrimaryScoringSelection::resolve(requested, model, &conditions)
            }
        };
        log::info!(
            "Primary scoring: {} -> {} ({})",
            selection.requested,
            selection.effective,
            selection.reason
        );
        let rule = if selection.is_standard() {
            BmsPlayerRule::for_mode(model.mode())
        } else {
            selection.effective.score_rule()
        };
        let resource = &mut self.main.resource;
        resource.set_primary_scoring_selection(Some(selection));
        rule
    }

    fn prepare_scoring_settings(&mut self, mode: KeyMode) {
        let is_practice = self.mode() == Mode::Practice;
        let config = &self.main.player;
        let resource = &mut self.main.resource;
        let mode = resource.original_mode.unwrap_or(mode);
        let mut algorithm = config.play_config(mode).playconfig.judge_algorithm();
        if let Some(replay) = &self.replay {
            let saved = replay.judge_algorithm.as_deref();
            let saved = saved.and_then(JudgeAlgorithm::from_name).or_else(|| {
                let config = replay.config.as_ref()?;
                JudgeAlgorithm::from_name(&config.judgetype)
            });
            algorithm = saved.unwrap_or(algorithm);
        }
        self.options.judge_algorithm = Some(algorithm.name().into());
        resource.scoring_judge_algorithm = (!is_practice).then_some(algorithm);
        let saved = self.replay.as_ref();
        let settings = saved.and_then(|replay| replay.scoring_settings.clone());
        let settings = settings.unwrap_or_else(|| ScoringSettings::capture(config));
        let gauge = saved.map_or(config.gauge, |replay| replay.gauge);
        resource.set_scoring_settings((!is_practice).then_some(&settings), gauge);
        self.options.scoring_settings = Some(settings);
    }

    fn resolve_eligibility(&mut self, is_score_allowed: bool) {
        let applies_judge = self.mode() != Mode::Practice;
        let resource = &mut self.main.resource;
        for rule in SecondaryScoringRule::ALL {
            let config = resource.scoring_config(&self.main.player);
            let eligibility = ScoringEligibility::resolve(
                rule,
                config,
                is_score_allowed,
                self.assist,
                applies_judge,
            );
            resource.set_scoring_eligibility(rule, eligibility);
        }
        let rule = resource.primary_scoring_selection().effective;
        let eligibility = resource.scoring_eligibility(rule);
        self.assist = eligibility.assist;
        log::info!(
            "アシストレベル : {} - スコア保存 : {}",
            eligibility.assist,
            eligibility.update_score
        );
        resource.updates_score = eligibility.update_score;
        resource.updates_course_score &= eligibility.update_score;
    }
}

impl PlaySetup {
    /// 選ばれている譜面にオプションを掛け、スコア計算のルールを決める。譜面が無ければ `None`
    pub fn new(main: &mut MainContext) -> Option<Self> {
        let model = BmsModel::clone(main.resource.model.as_ref()?);
        let options = ReplayData {
            randomoption: main.player.random,
            randomoption2: main.player.random2,
            doubleoption: main.player.doubleoption(),
            ..ReplayData::default()
        };
        let convert = ConvertSetting::from_config(&main.player);
        let mut setup = Setup {
            main,
            options,
            replay: None,
            chart_replay: None,
            hispeed_replay: None,
            convert,
            assist: 0,
        };
        if let Some(source) = setup.main.resource.chart_option.clone() {
            // ライバルのオプション再現では変換が記録されていないので、旧 BATTLE 以外はプレイヤー設定のまま
            setup.restore_chart_replay(&source, convert);
            log::info!("譜面再現");
        }
        if setup.mode() == Mode::Replay {
            setup.load_replay(&model);
        }
        let mode = setup.mode();
        let mut model = setup.select_randoms(model);
        // 通常プレイの場合は最後のノーツ、オートプレイの場合はBG/BGAを含めた最後のノーツ
        let end = if mode == Mode::Autoplay {
            model.last_time()
        } else {
            model.last_note_time()
        };
        let is_live = matches!(mode, Mode::Play | Mode::Autoplay);
        // BPM変化がなければBPMガイドなし
        if is_live && setup.main.player.bpmguide && model.min_bpm() < model.max_bpm() {
            setup.assist = 1;
        }
        if mode != Mode::Practice {
            setup.apply_chart_modifiers(&mut model);
        }
        let mut is_score_allowed = !is_live || setup.assist == 0;
        log::info!("譜面オプション設定");
        match setup
            .replay
            .clone()
            .filter(|replay| replay.pattern.is_some())
        {
            Some(replay) => setup.apply_pattern_log(&mut model, &replay),
            None if mode != Mode::Practice => {
                is_score_allowed &= setup.apply_options(&mut model);
            }
            None => {}
        }
        let restored_battle_config = setup.restore_hispeed(model.mode());
        log::info!("ゲージ設定");
        setup.raise_replay_gauge();
        let rule = setup.select_rule(&model);
        setup.prepare_scoring_settings(model.mode());
        setup.resolve_eligibility(is_score_allowed);
        let resource = &mut setup.main.resource;
        if let Some(song) = &mut resource.song {
            let song = Arc::make_mut(song);
            let difficulty = song.difficulty;
            song.set_model(model.clone());
            song.difficulty = difficulty;
        }
        resource.model = Some(Arc::new(model.clone()));
        Some(Self {
            model,
            options: setup.options,
            replay: setup.replay,
            assist: setup.assist,
            rule,
            playtime: end + TIME_MARGIN,
            restored_battle_config,
        })
    }
}

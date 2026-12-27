use std::collections::{HashMap, hash_map};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::thread;

use crate::bms::model::{
    BmsModel, ChartInformation, ChartSource, Mode, NoteKind, bms_model_utils, decoder_for,
};
use crate::ir::RankingData;
use crate::play::judge_manager::TimingData;
use crate::play::{
    BmsPlayerRule, ChartParameters, GrooveGauge, JudgeAlgorithm, PrimaryScoringSelection,
    ScoringEligibility, SecondaryScoringRule,
};
use crate::replay_data::ScoringSettings;
use crate::select::bar::SongLibrary;
use crate::song::resource_check::ResourceCheck;
use crate::song::{SongData, SongResource, resource_check_task};
use crate::{
    BmsPlayerMode, BmsResource, Config, CourseData, CourseDataConstraint, PlaySide, PlayerConfig,
    PlayerData, ReplayData, ScoreData, TableDataAccessor,
};

/// ゲージの種類ごとの、時間に沿ったゲージの値
pub type GaugeLog = Vec<Vec<f32>>;

/// 譜面の読み込みに使う設定とデータベース
#[derive(Clone, Copy)]
pub struct ResourceEnvironment<'a> {
    pub config: &'a Config,
    pub player: &'a PlayerConfig,
    pub library: &'a SongLibrary,
}

/// Immutable result data for secondary scoring rules
#[derive(Debug, Clone, PartialEq)]
pub struct AlternateResultScore {
    pub rule: SecondaryScoringRule,
    pub score: Arc<ScoreData>,
    pub previous_best: Option<Arc<ScoreData>>,
    pub gauge_history: Option<Arc<GaugeHistory>>,
    /// 全てのノーツを判定し終えたか
    pub completed: bool,
}

/// 他のルールのゲージの推移。時刻は曲の時刻(マイクロ秒)
#[derive(Debug, Clone, PartialEq)]
pub struct GaugeHistory {
    pub gauge: GrooveGauge,
    pub values: GaugeLog,
    pub times_us: Vec<i64>,
    pub duration_us: i64,
}

/// 譜面のファイル。書庫の中や Web 上にあってもよい
#[derive(Debug)]
struct ResourceChartSource {
    location: String,
    resource: SongResource,
}

impl From<SongResource> for ResourceChartSource {
    fn from(resource: SongResource) -> Self {
        Self {
            location: resource.display_path(),
            resource,
        }
    }
}

impl ChartSource for ResourceChartSource {
    fn location(&self) -> Option<&str> {
        Some(&self.location)
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        self.resource.read()
    }

    fn path(&self) -> Option<&Path> {
        self.resource.local_path()
    }
}

/// 読み込んだ譜面
#[derive(Debug)]
struct LoadedChart {
    model: BmsModel,
    /// 判定ランクと TOTAL を変換する前の値。BMS だけにある
    parameters: Option<ChartParameters>,
    margin_time: i64,
}

fn load_chart(
    environment: ResourceEnvironment,
    info: &ChartInformation,
    uses_plan: bool,
) -> Option<LoadedChart> {
    let location = info.source.location()?.to_lowercase();
    let mut decoder = decoder_for(&location)?;
    let mut model = decoder.decode(info)?;
    if uses_plan && info.selected_randoms.is_none() {
        // 選曲中に見せた #RANDOM の分岐でプレイする
        let scores = &environment.library.scores;
        scores.adopt(&model.sha256, &model);
        let mut plan = scores.plan(&model.sha256);
        model = plan.decode(&mut *decoder, info)?;
    }
    let parameters = (!location.ends_with(".bmson")).then(|| ChartParameters::from_bms(&model));
    let margin_time = bms_model_utils::set_start_note_time(&mut model, 1000);
    BmsPlayerRule::validate(&mut model);

    // 地雷ノートに爆発音が定義されていない場合、デフォルト爆発音をセットする
    let default_sound = model.wav_list.len() as i32;
    let notes: Vec<_> = model
        .timelines
        .iter()
        .flat_map(|line| line.lane_notes().iter().copied().flatten())
        .collect();
    for id in notes {
        let note = &mut model.notes[id];
        if matches!(note.kind, NoteKind::Mine { .. }) && note.wav < 0 {
            note.wav = default_sound;
        }
    }
    Some(LoadedChart {
        model,
        parameters,
        margin_time,
    })
}

/// プレイヤーのコンポーネント間でデータをやり取りするためのクラス
pub struct PlayerResource {
    /// 選曲中のBMS
    pub model: Option<Arc<BmsModel>>,
    chart: Option<SongResource>,
    pub chart_parameters: Option<ChartParameters>,
    /// BMSの譜面を動かした時間
    pub margin_time: i64,
    /// 選曲中のBMSの情報
    pub song: Option<Arc<SongData>>,
    checking_resources: Option<Receiver<ResourceCheck>>,
    /// 変換前の元譜面のモード
    pub original_mode: Option<Mode>,
    /// プレイヤーデータ
    pub player_data: PlayerData,
    /// リプレイのスコア計算に使う設定。無ければ現在の設定
    scoring_config: Option<Box<PlayerConfig>>,
    pub scoring_judge_algorithm: Option<JudgeAlgorithm>,
    pub play_side: PlaySide,
    pub play_mode: Option<BmsPlayerMode>,
    pub bms: BmsResource,
    /// スコア
    pub score: Option<ScoreData>,
    pub alternate_scores: Vec<AlternateResultScore>,
    scoring_timings: HashMap<SecondaryScoringRule, TimingData>,
    primary_scoring_selection: Option<PrimaryScoringSelection>,
    /// ライバルスコア
    pub rival_score: Option<ScoreData>,
    /// ターゲットスコア
    pub target_score: Option<ScoreData>,
    /// ランキングデータ
    pub ranking: Option<Arc<RankingData>>,
    /// スコア更新するかどうか
    pub updates_score: bool,
    scoring_eligibility: HashMap<SecondaryScoringRule, ScoringEligibility>,
    pub updates_course_score: bool,
    pub groove_gauge: Option<GrooveGauge>,
    /// ゲージの遷移ログ
    pub gauge: Option<GaugeLog>,
    /// BATTLE の 2P のゲージ
    pub battle_groove_gauge: Option<GrooveGauge>,
    pub battle_gauge: Option<GaugeLog>,
    pub replay: Option<ReplayData>,
    /// 選曲画面で選んだ、譜面の配置を再現するオプション
    pub chart_option: Option<ReplayData>,
    auto_play_paths: Option<Vec<PathBuf>>,
    is_looped: bool,
    /// コースデータ
    pub course: Option<Arc<CourseData>>,
    /// コースの譜面
    pub course_models: Option<Vec<Option<Arc<BmsModel>>>>,
    /// 現在のコースの番号
    pub course_index: usize,
    /// コースのゲージ履歴
    pub course_gauges: Vec<GaugeLog>,
    /// コースリプレイ
    pub course_replays: Vec<ReplayData>,
    /// コーススコア
    pub course_score: Option<ScoreData>,
    course_timings: Vec<Option<Vec<i32>>>,
    /// 現在のコンボ
    pub combo: i32,
    pub max_combo: i32,
    /// 元のゲージオプション
    pub original_gauge_option: i32,
    /// アシストオプション使用の有無。0: なし 1: Light Assist 2: Assist
    pub assist: i32,
    table_name: String,
    table_level: String,
    table_full_name: OnceLock<String>,
}

impl PlayerResource {
    pub fn new(bms: BmsResource, player: &PlayerConfig) -> Self {
        Self {
            model: None,
            chart: None,
            chart_parameters: None,
            margin_time: 0,
            song: None,
            checking_resources: None,
            original_mode: None,
            player_data: PlayerData::default(),
            scoring_config: None,
            scoring_judge_algorithm: None,
            play_side: PlaySide::P1,
            play_mode: None,
            bms,
            score: None,
            alternate_scores: Vec::new(),
            scoring_timings: HashMap::new(),
            primary_scoring_selection: None,
            rival_score: None,
            target_score: None,
            ranking: None,
            updates_score: true,
            scoring_eligibility: HashMap::new(),
            updates_course_score: true,
            groove_gauge: None,
            gauge: None,
            battle_groove_gauge: None,
            battle_gauge: None,
            replay: None,
            chart_option: None,
            auto_play_paths: None,
            is_looped: false,
            course: None,
            course_models: None,
            course_index: 0,
            course_gauges: Vec::new(),
            course_replays: Vec::new(),
            course_score: None,
            course_timings: Vec::new(),
            combo: 0,
            max_combo: 0,
            original_gauge_option: player.gauge,
            assist: 0,
            table_name: String::new(),
            table_level: String::new(),
            table_full_name: OnceLock::new(),
        }
    }

    pub fn clear(&mut self) {
        self.scoring_judge_algorithm = None;
        self.scoring_config = None;
        self.primary_scoring_selection = None;
        self.scoring_eligibility.clear();
        self.scoring_timings.clear();
        self.course_models = None;
        self.course_index = 0;
        self.course_score = None;
        self.course_timings.clear();
        self.score = None;
        self.alternate_scores.clear();
        self.target_score = None;
        self.gauge = None;
        self.battle_gauge = None;
        self.battle_groove_gauge = None;
        self.course_replays.clear();
        self.course_gauges.clear();
        self.combo = 0;
        self.max_combo = 0;
        self.auto_play_paths = None;
        self.set_table_name("");
        self.set_table_level("");
    }

    /// BMSファイルの読み込み。読めないか、ノーツも何も無い譜面の場合は `false`
    pub fn set_bms_file(
        &mut self,
        environment: ResourceEnvironment,
        path: &Path,
        mode: BmsPlayerMode,
    ) -> bool {
        self.scoring_timings.clear();
        self.primary_scoring_selection = None;
        self.alternate_scores.clear();
        self.play_mode = Some(mode);
        self.replay = Some(ReplayData::default());
        let chart = SongResource::from(path);
        self.chart = Some(chart.clone());
        let source = ResourceChartSource::from(chart.clone());
        let info = ChartInformation::new(source, environment.player.lnmode, None);
        self.load_for_play(environment, &info);
        let Some(model) = self.model.clone() else {
            log::warn!(
                "楽曲が存在しないか、解析時にエラーが発生しました:{}",
                path.display()
            );
            return false;
        };
        if model.timelines.is_empty() {
            return false;
        }
        self.original_mode = Some(model.mode());
        self.bms
            .set_bms_file(&model, &chart, environment.config, mode);

        let is_registered = self.song.is_some();
        match &mut self.song {
            Some(song) => Arc::make_mut(song).set_model((*model).clone()),
            None => {
                let song = SongData::from_model((*model).clone(), false);
                self.song = Some(Arc::new(song));
            }
        }
        self.start_resource_check(environment, model, chart, is_registered);
        if self.table_name.is_empty() || self.course_index != 0 {
            self.set_table_information(environment.config);
        }
        true
    }

    /// 曲と同じフォルダのファイルが揃っているかを、裏で調べる
    fn start_resource_check(
        &mut self,
        environment: ResourceEnvironment,
        model: Arc<BmsModel>,
        chart: SongResource,
        is_registered: bool,
    ) {
        let (sender, receiver) = mpsc::channel();
        self.checking_resources = Some(receiver);
        let database = is_registered.then(|| environment.library.database.clone());
        let mut song = self.song.as_ref().map(|song| SongData::clone(song));
        thread::spawn(move || {
            if let (Some(check), Some(song)) =
                (resource_check_task::check(&model, &chart), &mut song)
            {
                resource_check_task::apply(song, check.clone(), database.as_deref());
                // 画面が先に終わっていれば届かない
                let _ = sender.send(check);
            }
        });
    }

    /// 裏で調べた結果が出ていれば、曲の情報に反映する
    pub fn update_resource_check(&mut self) {
        let Some(receiver) = &self.checking_resources else {
            return;
        };
        match receiver.try_recv() {
            Ok(check) => {
                if let Some(song) = &mut self.song {
                    resource_check_task::apply(Arc::make_mut(song), check, None);
                }
                self.checking_resources = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.checking_resources = None,
        }
    }

    fn load_for_play(&mut self, environment: ResourceEnvironment, info: &ChartInformation) {
        let is_replay = |mode: BmsPlayerMode| mode.mode == crate::Mode::Replay;
        let uses_plan = !self.play_mode.is_none_or(is_replay);
        let chart = load_chart(environment, info, uses_plan);
        self.chart_parameters = None;
        self.model = chart.map(|chart| {
            self.chart_parameters = chart.parameters;
            self.margin_time = chart.margin_time;
            Arc::new(chart.model)
        });
    }

    /// プレイには使わない譜面を読む
    pub fn load_model(
        environment: ResourceEnvironment,
        path: &Path,
        lnmode: i32,
    ) -> Option<BmsModel> {
        let source = ResourceChartSource::from(SongResource::from(path));
        let info = ChartInformation::new(source, lnmode, None);
        load_chart(environment, &info, true).map(|chart| chart.model)
    }

    /// `#RANDOM` の分岐を指定して、選曲中の譜面を読み直す
    pub fn reload_with_randoms(
        &mut self,
        environment: ResourceEnvironment,
        selected_randoms: Option<Vec<i32>>,
    ) -> Option<Arc<BmsModel>> {
        let model = self.model.as_ref()?;
        let mut info = model.chart_information.clone()?;
        info.selected_randoms = selected_randoms;
        self.load_for_play(environment, &info);
        self.model.clone()
    }

    pub fn set_model(&mut self, model: Option<Arc<BmsModel>>) {
        self.original_mode = model.as_deref().map(BmsModel::mode);
        self.model = model;
    }

    /// 実際に使う判定アルゴリズム
    pub fn judge_algorithm(&self, player: &PlayerConfig) -> Option<JudgeAlgorithm> {
        self.scoring_judge_algorithm.or_else(|| {
            let mode = self
                .original_mode
                .or(self.model.as_deref().map(BmsModel::mode));
            Some(player.play_config(mode?).playconfig.judge_algorithm())
        })
    }

    pub fn scoring_config<'a>(&'a self, player: &'a PlayerConfig) -> &'a PlayerConfig {
        self.scoring_config.as_deref().unwrap_or(player)
    }

    pub fn set_scoring_settings(&mut self, settings: Option<&ScoringSettings>, gauge: i32) {
        self.scoring_config = settings.map(|settings| Box::new(settings.to_player_config(gauge)));
    }

    /// SP で実際にプレイする側
    pub fn effective_play_side(&self, player: &PlayerConfig) -> PlaySide {
        let is_live = self
            .play_mode
            .is_some_and(|mode| mode.mode != crate::Mode::Replay);
        let mode = self.model.as_deref().map(BmsModel::mode);
        if player.is_independent_play_sides() && is_live && mode.is_some_and(PlaySide::supports) {
            self.play_side
        } else {
            PlaySide::P1
        }
    }

    pub fn set_scoring_timing(&mut self, rule: SecondaryScoringRule, timing: TimingData) {
        self.scoring_timings.insert(rule, timing);
    }

    pub fn scoring_timing(&self, rule: SecondaryScoringRule) -> Option<&TimingData> {
        self.scoring_timings.get(&rule)
    }

    pub fn primary_scoring_selection(&self) -> PrimaryScoringSelection {
        self.primary_scoring_selection
            .clone()
            .unwrap_or_else(PrimaryScoringSelection::standard)
    }

    pub fn set_primary_scoring_selection(&mut self, selection: Option<PrimaryScoringSelection>) {
        self.primary_scoring_selection = selection;
    }

    pub fn set_scoring_eligibility(
        &mut self,
        rule: SecondaryScoringRule,
        eligibility: ScoringEligibility,
    ) {
        match self.scoring_eligibility.entry(rule) {
            hash_map::Entry::Occupied(mut entry) => *entry.get_mut() = eligibility,
            hash_map::Entry::Vacant(entry) => _ = entry.insert(eligibility),
        }
    }

    pub fn scoring_eligibility(&self, rule: SecondaryScoringRule) -> ScoringEligibility {
        let eligibility = self.scoring_eligibility.get(&rule).cloned();
        eligibility.unwrap_or(ScoringEligibility {
            update_score: self.updates_score,
            assist: self.assist,
        })
    }

    /// BMSの音源、BGAデータの読み込みが終わっているか
    pub fn media_load_finished(&self) -> bool {
        self.bms.media_load_finished()
    }

    /// コースの譜面を読む。一つでも読めなければ `false`
    pub fn set_course_files(
        &mut self,
        environment: ResourceEnvironment,
        files: &[PathBuf],
    ) -> bool {
        if files.is_empty() {
            return false;
        }
        let load = |path: &PathBuf| {
            Self::load_model(environment, path, environment.player.lnmode)
                .map(|model| Some(Arc::new(model)))
        };
        let Some(models) = files.iter().map(load).collect() else {
            return false;
        };
        self.course_models = Some(models);
        self.course_index = 0;
        self.updates_course_score = true;
        true
    }

    /// 連続で自動再生する曲
    pub fn set_auto_play_songs(&mut self, paths: Vec<PathBuf>, is_looped: bool) {
        self.auto_play_paths = Some(paths);
        self.course_index = 0;
        self.is_looped = is_looped;
    }

    /// 次の曲の自動再生を始める。読めない曲は飛ばす
    pub fn next_song(&mut self, environment: ResourceEnvironment) -> bool {
        let Some(paths) = self.auto_play_paths.clone() else {
            return false;
        };
        for _ in 0..paths.len() {
            if self.course_index >= paths.len() {
                if !self.is_looped {
                    return false;
                }
                self.course_index = 0;
            }
            self.song = None;
            let path = &paths[self.course_index];
            self.course_index += 1;
            if self.set_bms_file(environment, path, BmsPlayerMode::AUTOPLAY) {
                return true;
            }
        }
        false
    }

    /// コースの次の曲を読む。最後の曲の後は `false`。
    /// 譜面が読めない場合も `true` で、[`model`](Self::model) は `None` になる
    pub fn next_course(&mut self, environment: ResourceEnvironment) -> bool {
        let Some(models) = self.course_models.as_ref() else {
            return false;
        };
        if self.course_index >= models.len() {
            return false;
        }
        self.course_index += 1;
        let Some(next) = models.get(self.course_index) else {
            return false;
        };
        let path = next
            .as_ref()
            .and_then(|model| model.path().map(PathBuf::from));
        self.song = None;
        let mode = self.play_mode.unwrap_or(BmsPlayerMode::PLAY);
        if !path.is_some_and(|path| self.set_bms_file(environment, &path, mode)) {
            self.model = None;
        }
        true
    }

    /// 選曲中の譜面を読み直し、前のプレイの結果を消す
    pub fn reload_bms_file(&mut self, environment: ResourceEnvironment) {
        if let Some(path) = self.model.as_ref().and_then(|model| model.path()) {
            let source = ResourceChartSource::from(SongResource::from(Path::new(path)));
            let info = ChartInformation::new(source, environment.player.lnmode, None);
            self.load_for_play(environment, &info);
        }
        let table = (self.table_name.clone(), self.table_level.clone());
        self.clear();
        self.set_table_name(table.0);
        self.set_table_level(table.1);
    }

    pub fn set_course_timing(&mut self, distribution: Vec<i32>) {
        let count = self.course_models.as_ref().map_or(0, Vec::len);
        if self.course_index < count {
            self.course_timings.resize(count, None);
            self.course_timings[self.course_index] = Some(distribution);
        }
    }

    /// コース全体の判定タイミングの分布
    pub fn course_timing(&self) -> Option<Vec<i32>> {
        let stages = self.course_timings.iter().flatten();
        stages.fold(None, |total, stage| {
            let mut total = total.unwrap_or_else(|| vec![0; stage.len()]);
            for (sum, count) in total.iter_mut().zip(stage) {
                *sum += count;
            }
            Some(total)
        })
    }

    pub fn course_title(&self) -> Option<&str> {
        self.course.as_ref().map(|course| course.name.as_str())
    }

    pub fn constraint(&self) -> &[CourseDataConstraint] {
        self.course
            .as_ref()
            .map_or(&[], |course| &course.constraint)
    }

    /// 現在の曲のコースリプレイ
    pub fn current_course_replay(&self) -> Option<&ReplayData> {
        self.course_replays.get(self.course_index)
    }

    pub fn table_name(&self) -> &str {
        &self.table_name
    }

    pub fn set_table_name(&mut self, name: impl Into<String>) {
        self.table_name = name.into();
        self.table_full_name = OnceLock::new();
    }

    pub fn table_level(&self) -> &str {
        &self.table_level
    }

    pub fn set_table_level(&mut self, level: impl Into<String>) {
        self.table_level = level.into();
        self.table_full_name = OnceLock::new();
    }

    pub fn table_full_name(&self) -> &str {
        self.table_full_name
            .get_or_init(|| format!("{}{}", self.table_level, self.table_name))
    }

    /// 選曲中の曲が載っている難易度表を、設定の順に探す
    fn set_table_information(&mut self, config: &Config) {
        let tables = TableDataAccessor::new(&config.tablepath).read_all();
        let found = self.song.as_ref().and_then(|song| {
            let is_same = |listed: &SongData| {
                (!listed.md5.is_empty() && listed.md5 == song.md5)
                    || (!listed.sha256().is_empty() && listed.sha256() == song.sha256())
            };
            let urls = config.table_url.iter();
            urls.flat_map(|url| tables.iter().filter(move |table| table.url == *url))
                .find_map(|table| {
                    let folder = table
                        .folders
                        .iter()
                        .find(|folder| folder.songs.iter().any(is_same))?;
                    Some((table.name.clone(), folder.name.clone()))
                })
        });
        let (name, level) = found.unwrap_or_default();
        self.set_table_name(name);
        self.set_table_level(level);
    }

    pub fn dispose(&mut self) {
        self.bms.dispose();
    }
}

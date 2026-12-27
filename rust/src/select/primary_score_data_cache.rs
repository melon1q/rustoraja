use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::ScoreDataCache;
use super::score_data_cache::ScoreSource;
use crate::bms::model::{
    BmsModel, ChartInformation, ChartSource, Mode, bms_model_utils, decoder_for,
};
use crate::pattern::key_mode_convert::{ConvertSetting, KeyModeConvert};
use crate::play::chart_scoring_plan::{ChartScoringPlan, modifiers};
use crate::play::primary_scoring_selection::{PrimaryScoringSelection, ScoringInfo, scoring_info};
use crate::play::{BmsPlayerRule, GrooveGauge, SecondaryScoringRule};
use crate::song::song_database_accessor::{ScoreSelection, ScoringSource, ScoringTarget};
use crate::song::{SongData, SongDatabaseAccessor, SongResource};
use crate::{PlayDataAccessor, PlayerConfig, ScoreData};

/// Song lamps and personal bests follow the same rule eligibility as single-song play.
#[derive(Debug, Default)]
pub struct PrimaryScoreDataCache {
    scores: ScoreDataCache,
    effective_rules: Mutex<HashMap<String, SecondaryScoringRule>>,
    scoring_infos: Mutex<HashMap<String, Option<ScoringInfo>>>,
    scoring_modes: Mutex<HashMap<String, i32>>,
    /// 譜面ごとの、次に選曲するまで変わらない乱数
    plans: Mutex<HashMap<String, ChartScoringPlan>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 計算中にはロックしない。同時に計算しても、結果は同じになる
fn cached<T: Clone>(
    cache: &Mutex<HashMap<String, T>>,
    key: String,
    compute: impl FnOnce() -> T,
) -> T {
    if let Some(value) = lock(cache).get(&key) {
        return value.clone();
    }
    let value = compute();
    lock(cache).entry(key).or_insert(value).clone()
}

impl PrimaryScoreDataCache {
    /// 現在の設定でのスコア
    pub fn with<'a>(
        &'a self,
        data: &'a PlayDataAccessor,
        config: &'a PlayerConfig,
    ) -> PrimaryScores<'a> {
        PrimaryScores {
            cache: self,
            data,
            config,
        }
    }

    pub fn clear(&self) {
        self.scores.clear();
        lock(&self.effective_rules).clear();
        lock(&self.scoring_infos).clear();
        lock(&self.scoring_modes).clear();
    }

    /// 選曲中の表示とプレイで同じ乱数を使う
    pub fn plan(&self, sha256: &str) -> ChartScoringPlan {
        lock(&self.plans).entry(sha256.into()).or_default().clone()
    }

    /// 実際に読み込んだ譜面の `#RANDOM` の分岐を、選曲中の表示にも使う
    pub fn adopt(&self, sha256: &str, model: &BmsModel) {
        let mut plans = lock(&self.plans);
        plans.entry(sha256.into()).or_default().adopt(model);
    }

    /// プレイが終わったら、次は別の乱数にする
    pub fn refresh_plan(&self, sha256: &str) {
        lock(&self.plans).remove(sha256);
    }

    /// `#RANDOM` の分岐が決まったら、同じ譜面の次のデコードでも使う
    fn keep_plan(&self, sha256: &str, plan: ChartScoringPlan) {
        let mut plans = lock(&self.plans);
        let current = plans.get(sha256);
        if current.is_some_and(|current| current.seed() == plan.seed()) {
            plans.insert(sha256.into(), plan);
        }
    }
}

/// [`PrimaryScoreDataCache`] と、それを読むための設定
#[derive(Clone, Copy)]
pub struct PrimaryScores<'a> {
    cache: &'a PrimaryScoreDataCache,
    data: &'a PlayDataAccessor,
    config: &'a PlayerConfig,
}

/// 譜面のファイル。書庫の中や Web 上にあってもよい
#[derive(Debug)]
struct ResourceSource {
    location: String,
    resource: SongResource,
}

impl ChartSource for ResourceSource {
    fn location(&self) -> Option<&str> {
        Some(&self.location)
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        self.resource.read()
    }
}

/// 同じ ID のモードが複数ある場合は最初のもの
fn mode(song: &SongData) -> Option<Mode> {
    Mode::ALL.into_iter().find(|mode| mode.id() == song.mode)
}

impl PrimaryScores<'_> {
    pub fn read_score(&self, song: &SongData, lnmode: i32) -> Option<ScoreData> {
        self.cache.scores.read_score(self, song, lnmode)
    }

    pub fn read_scores(
        &self,
        collect: impl FnMut(&SongData, Option<&ScoreData>),
        songs: &[SongData],
        lnmode: i32,
    ) {
        self.cache.scores.read_scores(self, collect, songs, lnmode);
    }

    pub fn contains(&self, song: &SongData, lnmode: i32) -> bool {
        self.cache.scores.contains(self, song, lnmode)
    }

    pub fn update(&self, song: &SongData, lnmode: i32) {
        self.cache.scores.update(self, song, lnmode);
    }

    /// One effective score/log view preserves global SQL ordering, limits and per-song fallback.
    pub fn query_songs(
        &self,
        database: &dyn SongDatabaseAccessor,
        condition: &str,
        information: Option<&str>,
    ) -> Vec<SongData> {
        let requested = Mode::ALL.map(|mode| self.config.primary_scoring_rule(mode));
        let sources: Vec<_> = SecondaryScoringRule::ALL
            .into_iter()
            .filter(|&rule| rule == SecondaryScoringRule::Beatoraja || requested.contains(&rule))
            .filter(|rule| {
                !matches!(
                    rule,
                    SecondaryScoringRule::Raindrop | SecondaryScoringRule::Bemuse
                )
            })
            .filter_map(|rule| {
                let paths = self.data.score_query_paths(rule)?;
                Some(ScoringSource {
                    rule: rule.id().into(),
                    score: paths.score.to_string_lossy().into_owned(),
                    scorelog: paths.scorelog.to_string_lossy().into_owned(),
                })
            })
            .collect();
        let lnmode = self.config.lnmode;
        let target = |song: &SongData| ScoringTarget {
            rule: self.effective_rule(song, lnmode).id().into(),
            mode: self.scoring_mode(song, lnmode),
        };
        let selection = ScoreSelection::Resolver(&target);
        database.songs_where(condition, &sources, selection, information)
    }

    pub fn uses_standard_rule(&self, song: &SongData, lnmode: i32) -> bool {
        self.effective_rule(song, lnmode) == SecondaryScoringRule::Beatoraja
    }

    /// 乱数で LN の種類が変わる譜面は、実際にデコードして調べる
    fn needs_planned_mode(&self, song: &SongData) -> bool {
        song.has_random_sequence() || self.config.longnote_mode > 0
    }

    pub fn scoring_mode(&self, song: &SongData, lnmode: i32) -> i32 {
        let indexed = if song.has_undefined_long_note() {
            lnmode
        } else {
            0
        };
        if !self.needs_planned_mode(song) {
            return indexed;
        }
        let key = self.cache_key(song, lnmode);
        cached(&self.cache.scoring_modes, key, || {
            match self.load_model(song, lnmode) {
                Some(model) if model.contains_undefined_long_note() => model.lntype(),
                Some(_) => 0,
                // Keep indexed metadata when the chart cannot be previewed.
                None => indexed,
            }
        })
    }

    /// 譜面を読めなければ `None`
    pub fn scoring_info(&self, song: &SongData, lnmode: i32) -> Option<ScoringInfo> {
        let key = self.cache_key(song, lnmode);
        cached(&self.cache.scoring_infos, key, || {
            let rule = self.effective_rule(song, lnmode);
            let is_plain = matches!(
                rule,
                SecondaryScoringRule::Beatoraja | SecondaryScoringRule::Lr2
            );
            if is_plain
                && self.config.longnote_mode == 0
                && self.config.extranote_depth == 0
                && !song.has_random_sequence()
            {
                return Some(ScoringInfo {
                    notes: song.notes,
                    maximum_score: song.notes * 2,
                });
            }
            scoring_info(rule, &self.load_model(song, lnmode)?).ok()
        })
    }

    fn load_model(&self, song: &SongData, lnmode: i32) -> Option<BmsModel> {
        let info = if let Some(path) = song.path() {
            let resource = SongResource::from(std::path::Path::new(path));
            let source = ResourceSource {
                location: resource.display_path(),
                resource,
            };
            ChartInformation::new(source, lnmode, None)
        } else {
            let original = song.model()?;
            let Some(info) = &original.chart_information else {
                return (self.config.longnote_mode == 0).then(|| (**original).clone());
            };
            ChartInformation {
                lntype: lnmode,
                selected_randoms: None,
                ..info.clone()
            }
        };
        let mut decoder = decoder_for(info.source.location()?)?;
        let mut plan = self.cache.plan(song.sha256());
        let mut model = plan.decode(&mut *decoder, &info)?;
        self.cache.keep_plan(song.sha256(), plan.clone());
        bms_model_utils::set_start_note_time(&mut model, 1000);
        BmsPlayerRule::validate(&mut model);
        for mut modifier in modifiers(&plan.snapshot(self.config)) {
            modifier.modify(&mut model);
        }
        Some(model)
    }

    /// 選曲中に変えると結果が変わる設定をまとめた値
    pub fn selection_context(&self) -> u64 {
        let config = self.config;
        let mut hasher = DefaultHasher::new();
        (config.gauge, config.lnmode, config.doubleoption()).hash(&mut hasher);
        self.key_mode_convert_context().hash(&mut hasher);
        self.modifier_context().hash(&mut hasher);
        for mode in Mode::ALL {
            config.primary_scoring_rule(mode).id().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// KEY MODE CONVERT and its options as a cache key component.
    fn key_mode_convert_context(&self) -> String {
        let convert = ConvertSetting::from_config(self.config);
        if convert.convert == KeyModeConvert::Off {
            return "0".into();
        }
        format!(
            "{}/{}/{}/{}",
            convert.convert as i32,
            convert.seven_to_nine_pattern(),
            convert.seven_to_nine_type(),
            convert.double_mirror_scratch()
        )
    }

    fn modifier_context(&self) -> String {
        let config = self.config;
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}",
            config.longnote_mode,
            config.longnote_rate,
            config.scroll_mode,
            config.scroll_section,
            config.scroll_rate,
            config.mine_mode,
            config.extranote_type,
            config.extranote_depth,
            config.extranote_scratch,
        )
    }

    pub fn effective_rule(&self, song: &SongData, lnmode: i32) -> SecondaryScoringRule {
        let key = self.cache_key(song, lnmode);
        cached(&self.cache.effective_rules, key, || {
            self.compute_effective_rule(song, lnmode)
        })
    }

    fn requested_rule(&self, song: &SongData) -> SecondaryScoringRule {
        mode(song).map_or(SecondaryScoringRule::Beatoraja, |mode| {
            self.config.primary_scoring_rule(mode)
        })
    }

    fn compute_effective_rule(&self, song: &SongData, lnmode: i32) -> SecondaryScoringRule {
        use SecondaryScoringRule::{Beatoraja, Bemuse, Lr2, Pulsus, Raindrop};
        let requested = self.requested_rule(song);
        if matches!(requested, Beatoraja | Raindrop | Bemuse) {
            return Beatoraja;
        }
        let mode = mode(song);
        let convert = ConvertSetting::from_config(self.config);
        if mode.is_some_and(|mode| convert.target(mode).is_some()) {
            return Beatoraja;
        }
        let gauge = usize::try_from(self.config.gauge).unwrap_or_default();
        // Ordinary LR2/Pulsus eligibility is fully described by indexed chart features. Avoid decoding every song in a folder.
        if self.config.longnote_mode == 0
            && !song.has_random_sequence()
            && matches!(requested, Lr2 | Pulsus)
        {
            let keys = match requested {
                Pulsus => mode == Some(Mode::Beat7K),
                _ => matches!(
                    mode,
                    Some(
                        Mode::Beat5K | Mode::Beat7K | Mode::Popn9K | Mode::Beat10K | Mode::Beat14K
                    )
                ),
            };
            let supported_gauge = [GrooveGauge::NORMAL, GrooveGauge::EASY, GrooveGauge::HARD]
                .contains(&gauge)
                || (requested == Lr2 && gauge == GrooveGauge::HAZARD);
            let ordinary_ln = !song.has_charge_note()
                && !song.has_hell_charge_note()
                && (!song.has_undefined_long_note() || lnmode == 0);
            let is_bmson = |path: &str| path.to_lowercase().ends_with(".bmson");
            let bms = requested != Lr2 || !song.path().is_some_and(is_bmson);
            return if keys && supported_gauge && ordinary_ln && bms {
                requested
            } else {
                Beatoraja
            };
        }
        self.load_model(song, lnmode).map_or(Beatoraja, |model| {
            PrimaryScoringSelection::preview(requested, &model, gauge).effective
        })
    }

    fn read(&self, song: &SongData, lnmode: i32, rule: SecondaryScoringRule) -> Option<ScoreData> {
        let mode = self.scoring_mode(song, lnmode);
        if rule == SecondaryScoringRule::Beatoraja {
            self.data.read_score_data_by_hash(song.sha256(), true, mode)
        } else {
            self.data.read_rule_best(rule, song.sha256(), mode)
        }
    }
}

impl ScoreSource for PrimaryScores<'_> {
    fn cache_key(&self, song: &SongData, lnmode: i32) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{lnmode}",
            song.sha256(),
            self.requested_rule(song).id(),
            self.config.gauge,
            self.key_mode_convert_context(),
            self.config.doubleoption(),
            self.modifier_context(),
            self.cache.plan(song.sha256()).seed(),
        )
    }

    fn read_score(&self, song: &SongData, lnmode: i32) -> Option<ScoreData> {
        self.read(song, lnmode, self.effective_rule(song, lnmode))
    }

    fn read_scores(
        &self,
        collect: &mut dyn FnMut(&SongData, Option<ScoreData>),
        songs: &[&SongData],
        lnmode: i32,
    ) {
        let mut standard = Vec::new();
        for &song in songs {
            let rule = self.effective_rule(song, lnmode);
            if rule == SecondaryScoringRule::Beatoraja && !self.needs_planned_mode(song) {
                standard.push(song);
            } else {
                collect(song, self.read(song, lnmode, rule));
            }
        }
        if !standard.is_empty() {
            let collect =
                |song: &SongData, score: Option<&ScoreData>| collect(song, score.cloned());
            self.data.collect_score_data(collect, &standard, lnmode);
        }
    }
}

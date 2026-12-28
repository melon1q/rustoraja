//! プレイデータアクセス

use std::borrow::Borrow;
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::{fmt, fs};

use chrono::{DateTime, Local, TimeZone};
use flate2::read::MultiGzDecoder;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::bms::model::{BmsModel, Mode};
use crate::input::InputDeviceType;
use crate::play::{BmsPlayerRule, JudgeAlgorithm, SecondaryScoringRule};
use crate::preview::preview_guard;
use crate::replay_data::gzip;
use crate::rule_score_store::RuleScoreStore;
use crate::score_database_accessor::{KeyPressCount, today};
use crate::song::SongData;
use crate::{
    ClearType, Config, CourseDataConstraint, PlayerData, ReplayData, ScoreData,
    ScoreDataLogDatabaseAccessor, ScoreDatabaseAccessor, ScoreLog, ScoreLogDatabaseAccessor,
    Validatable, gdx_json, safe_files, score_trophies,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScoreOutcome {
    Finished,
    Failed,
    Interrupted,
    InputLost,
    Error,
}

impl ScoreOutcome {
    pub const ALL: [Self; 5] = [
        Self::Finished,
        Self::Failed,
        Self::Interrupted,
        Self::InputLost,
        Self::Error,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Finished => "FINISHED",
            Self::Failed => "FAILED",
            Self::Interrupted => "INTERRUPTED",
            Self::InputLost => "INPUT_LOST",
            Self::Error => "ERROR",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|outcome| outcome.name() == name)
    }
}

/// Performance metadata, kept separate from aggregated best judgments.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreMetadata {
    pub avgjudge: i64,
    pub total_duration: i64,
    pub playtime: Option<i64>,
    pub option: i32,
    pub seed: i64,
    pub assist: i32,
    pub device_type: Option<InputDeviceType>,
    pub judge_algorithm: Option<JudgeAlgorithm>,
    pub rule: Option<BmsPlayerRule>,
    pub skin: Option<String>,
    pub ghost: Option<String>,
    pub playmode: Mode,
    pub progress_maxima: Option<Vec<i32>>,
    pub replay_file: Option<String>,
}

impl ScoreMetadata {
    pub fn new(score: &ScoreData) -> Self {
        Self {
            avgjudge: score.avgjudge,
            total_duration: score.total_duration,
            playtime: score.playtime,
            option: score.option,
            seed: score.seed,
            assist: score.assist,
            device_type: score.device_type,
            judge_algorithm: score.judge_algorithm,
            rule: score.rule,
            skin: score.skin.clone(),
            ghost: score.ghost.clone(),
            playmode: score.playmode(),
            progress_maxima: score.rule_progress_maxima.clone(),
            replay_file: score.replay_file.clone(),
        }
    }

    fn apply(&self, score: &mut ScoreData) {
        score.avgjudge = self.avgjudge;
        score.total_duration = self.total_duration;
        score.playtime = self.playtime;
        score.option = self.option;
        score.seed = self.seed;
        score.assist = self.assist;
        score.device_type = self.device_type;
        score.judge_algorithm = self.judge_algorithm;
        score.rule = self.rule;
        score.skin.clone_from(&self.skin);
        score.ghost.clone_from(&self.ghost);
        score.rule_progress_maxima.clone_from(&self.progress_maxima);
        score.replay_file.clone_from(&self.replay_file);
    }
}

/// One rule's actual judgments, not an aggregate personal best.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreAttempt {
    pub sha256: String,
    pub mode: i32,
    pub outcome: ScoreOutcome,
    pub notes: i32,
    pub passed: i32,
    pub combo: i32,
    pub minbp: i32,
    pub clear: ClearType,
    pub gauge: i32,
    pub gauge_value: f32,
    /// PG, GR, GD, BD, PR, MS の FAST と SLOW
    pub judge_counts: [i32; 12],
    pub native_score: i32,
    pub native_max_score: i32,
    pub metadata: Option<ScoreMetadata>,
}

impl ScoreAttempt {
    /// Attempts without a usable chart hash and LN mode are not stored
    pub fn is_valid(&self) -> bool {
        self.sha256.chars().count() == 64 && (0..=2).contains(&self.mode)
    }

    pub fn with_metadata(&self, score: &ScoreData) -> Self {
        Self {
            clear: ClearType::from_id(score.clear),
            metadata: Some(ScoreMetadata::new(score)),
            ..self.clone()
        }
    }

    pub fn exscore(&self) -> i32 {
        let [early_pg, late_pg, early_gr, late_gr, ..] = self.judge_counts;
        (early_pg + late_pg) * 2 + early_gr + late_gr
    }

    pub fn to_score_data(&self, playmode: Option<Mode>) -> ScoreData {
        let metadata = self.metadata.as_ref();
        let playmode = playmode.or(metadata.map(|metadata| metadata.playmode));
        let mut score = ScoreData::new(playmode.unwrap_or(Mode::Beat7K));
        if let Some(metadata) = metadata {
            metadata.apply(&mut score);
        }
        score.sha256.clone_from(&self.sha256);
        score.mode = self.mode;
        score.notes = self.notes;
        score.passnotes = self.passed;
        score.maxcombo = self.combo;
        score.minbp = self.minbp;
        score.clear = self.clear.id();
        score.gauge = self.gauge;
        score.native_score = self.native_score;
        score.native_max_score = self.native_max_score;
        for (judge, [early, late]) in self.judge_counts.as_chunks().0.iter().enumerate() {
            score.early[judge] = *early;
            score.late[judge] = *late;
        }
        score
    }

    pub(crate) fn can_update_best(&self) -> bool {
        matches!(self.outcome, ScoreOutcome::Finished | ScoreOutcome::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreQueryPaths {
    pub score: PathBuf,
    pub scorelog: PathBuf,
}

/// プレイデータアクセス用クラス
// TODO スコアハッシュを付与するかどうかの判定(前のスコアハッシュの正当性を確認できなかった時)
// TODO BATTLEは別ハッシュで登録したい
pub struct PlayDataAccessor {
    /// プレイヤーごとのフォルダ
    profile: PathBuf,
    scores: ScoreDatabaseAccessor,
    score_log: ScoreLogDatabaseAccessor,
    score_data_log: ScoreDataLogDatabaseAccessor,
    rule_scores: Mutex<HashMap<SecondaryScoringRule, Arc<RuleScoreStore>>>,
}

/// 複数の譜面のハッシュと、未定義 LN のある譜面を含むか
fn course_identity(models: &[impl Borrow<BmsModel>]) -> (Vec<&str>, bool) {
    let mut models = models.iter().map(Borrow::borrow);
    let hashes = models.clone().map(|model| model.sha256.as_str());
    (
        hashes.collect(),
        models.any(BmsModel::contains_undefined_long_note),
    )
}

fn chart_mode(model: &BmsModel, lnmode: i32) -> i32 {
    if model.contains_undefined_long_note() {
        lnmode
    } else {
        0
    }
}

impl PlayDataAccessor {
    pub fn new(config: &Config) -> Self {
        let profile = Path::new(&config.playerpath).join(&config.playername);
        let scores = ScoreDatabaseAccessor::new(&profile.join("score.db"));
        scores.create_table();
        Self {
            scores,
            score_log: ScoreLogDatabaseAccessor::new(&profile.join("scorelog.db")),
            score_data_log: ScoreDataLogDatabaseAccessor::new(&profile.join("scoredatalog.db")),
            rule_scores: Mutex::default(),
            profile,
        }
    }

    pub fn score_query_paths(&self, rule: SecondaryScoringRule) -> Option<ScoreQueryPaths> {
        let suffix = if rule == SecondaryScoringRule::Beatoraja {
            String::new()
        } else {
            if let Err(error) = self.rule_scores(rule, true) {
                log::warn!("Could not prepare score query for {} : {error}", rule.id());
                return None;
            }
            rule.database_suffix()
        };
        Some(ScoreQueryPaths {
            score: self.profile.join(format!("score{suffix}.db")),
            scorelog: self.profile.join(format!("scorelog{suffix}.db")),
        })
    }

    fn rule_scores(
        &self,
        rule: SecondaryScoringRule,
        create: bool,
    ) -> rusqlite::Result<Option<Arc<RuleScoreStore>>> {
        let mut stores = self
            .rule_scores
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = stores.get(&rule) {
            return Ok(Some(store.clone()));
        }
        let legacy =
            (rule == SecondaryScoringRule::Lr2).then(|| self.profile.join("score-lunaticrave2.db"));
        let suffix = rule.database_suffix();
        let has_scores = || self.profile.join(format!("score{suffix}.db")).exists();
        if !create && !legacy.as_ref().is_some_and(|legacy| legacy.exists()) && !has_scores() {
            return Ok(None);
        }
        let store = Arc::new(RuleScoreStore::new(&self.profile, &suffix)?);
        if let Some(legacy) = legacy {
            store.import_legacy_lr2(&legacy)?;
        }
        stores.insert(rule, store.clone());
        Ok(Some(store))
    }

    /// Read a local LR2 best without falling back to a beatoraja score. Mode is the effective LN key.
    pub fn read_lunatic_rave2_best(&self, sha256: &str, mode: i32) -> Option<ScoreData> {
        self.read_rule_best(SecondaryScoringRule::Lr2, sha256, mode)
    }

    pub fn read_rule_best(
        &self,
        rule: SecondaryScoringRule,
        sha256: &str,
        mode: i32,
    ) -> Option<ScoreData> {
        self.find_rule_best(rule, sha256, mode)
            .unwrap_or_else(|error| {
                log::warn!("Could not read local score for {} : {error}", rule.id());
                None
            })
    }

    /// [`Self::read_rule_best`] と同じ。読めなかったときは「スコアなし」と区別してエラーを返す。 / Fails if unreadable.
    pub fn find_rule_best(
        &self,
        rule: SecondaryScoringRule,
        sha256: &str,
        mode: i32,
    ) -> rusqlite::Result<Option<ScoreData>> {
        let Some(store) = self.rule_scores(rule, false)? else {
            return Ok(None);
        };
        let mut best = store.read_best(sha256, mode)?;
        if let Some(best) = &mut best {
            best.rule = Some(rule.score_rule());
        }
        Ok(best)
    }

    /// 保存に失敗したら `false` / `false` if saving failed
    pub fn write_rule_attempt(
        &self,
        rule: SecondaryScoringRule,
        attempt: &ScoreAttempt,
        score_allowed: bool,
    ) -> bool {
        if preview_guard::blocks("score write") {
            return true;
        }
        let write = || match self.rule_scores(rule, true)? {
            Some(store) => store.write(attempt, score_allowed),
            None => Ok(()),
        };
        let result = write();
        if let Err(error) = &result {
            log::warn!("Could not save local score for {} : {error}", rule.id());
        }
        result.is_ok()
    }

    /// レーン毎の打鍵数を読む。 Reads the presses per lane.
    ///
    /// `today_only` は今日の分だけ(0時区切り) / today only (midnight boundary)
    pub fn read_key_press_counts(&self, today_only: bool) -> Vec<KeyPressCount> {
        self.scores.key_press_counts(today_only.then(today))
    }

    /// 今日の打鍵数に加算する / Adds presses to today's counts
    pub fn add_key_press_counts(&self, counts: &[KeyPressCount]) {
        self.scores.add_key_press_counts(today(), counts);
    }

    pub fn read_player_data(&self) -> Option<PlayerData> {
        self.scores.player_data()
    }

    /// 一つ前の日からの増加分。以前の日がなければ全体
    pub fn read_today_player_data(&self) -> Option<PlayerData> {
        let mut recent = self.scores.recent_player_data(2).into_iter();
        let mut today = recent.next()?;
        if let Some(before) = recent.next() {
            let fields = [
                (&mut today.playcount, before.playcount),
                (&mut today.clear, before.clear),
                (&mut today.epg, before.epg),
                (&mut today.lpg, before.lpg),
                (&mut today.egr, before.egr),
                (&mut today.lgr, before.lgr),
                (&mut today.egd, before.egd),
                (&mut today.lgd, before.lgd),
                (&mut today.ebd, before.ebd),
                (&mut today.lbd, before.lbd),
                (&mut today.epr, before.epr),
                (&mut today.lpr, before.lpr),
                (&mut today.ems, before.ems),
                (&mut today.lms, before.lms),
                (&mut today.playtime, before.playtime),
            ];
            for (value, before) in fields {
                *value = value.wrapping_sub(before);
            }
        }
        Some(today)
    }

    /// 指定されたスコアデータを元にプレイヤーデータを更新する。`time` はプレイ時間(秒)
    pub fn update_player_data(&self, score: &ScoreData, time: i64) {
        if preview_guard::blocks("score write") {
            return;
        }
        let Some(mut data) = self.read_player_data() else {
            // 読めないまま続けると、累計が 0 から数え直しになる。 / Going on would restart the totals from zero.
            log::warn!("プレイヤーデータを読み込めないため、更新しません");
            return;
        };
        let totals = [
            (&mut data.epg, score.early[0]),
            (&mut data.lpg, score.late[0]),
            (&mut data.egr, score.early[1]),
            (&mut data.lgr, score.late[1]),
            (&mut data.egd, score.early[2]),
            (&mut data.lgd, score.late[2]),
            (&mut data.ebd, score.early[3]),
            (&mut data.lbd, score.late[3]),
            (&mut data.epr, score.early[4]),
            (&mut data.lpr, score.late[4]),
            (&mut data.ems, score.early[5]),
            (&mut data.lms, score.late[5]),
        ];
        for (total, count) in totals {
            *total = total.wrapping_add(count.into());
        }
        data.playcount += 1;
        if score.clear > ClearType::Failed.id() {
            data.clear += 1;
        }
        data.playtime += time;
        self.scores.set_player_data(&mut data);
    }

    /// 譜面のスコアデータを読み込む
    pub fn read_score_data(&self, model: &BmsModel, lnmode: i32) -> Option<ScoreData> {
        self.scores
            .score_data(&model.sha256, chart_mode(model, lnmode))
    }

    /// ハッシュ値と、未定義 LN を含むかどうかでスコアデータを読み込む
    pub fn read_score_data_by_hash(
        &self,
        hash: &str,
        has_ln: bool,
        lnmode: i32,
    ) -> Option<ScoreData> {
        self.scores
            .score_data(hash, if has_ln { lnmode } else { 0 })
    }

    /// [`Self::read_score_data`] と同じ。読めなかったときは「スコアなし」と区別してエラーを返す。 / Fails if unreadable.
    pub fn find_score_data(
        &self,
        model: &BmsModel,
        lnmode: i32,
    ) -> rusqlite::Result<Option<ScoreData>> {
        self.scores
            .find_score_data(&model.sha256, chart_mode(model, lnmode))
    }

    pub fn last_played_ln_mode(&self, sha256: &str, fallback: i32) -> i32 {
        self.scores.last_played_ln_mode(sha256, fallback)
    }

    /// スコアデータをまとめて読み込み、`collect` に渡す
    pub fn collect_score_data(
        &self,
        collect: impl FnMut(&SongData, Option<&ScoreData>),
        songs: &[impl Borrow<SongData>],
        lnmode: i32,
    ) {
        self.scores.collect_score_data(collect, songs, lnmode);
    }

    pub fn read_score_data_where(&self, condition: &str) -> Option<Vec<ScoreData>> {
        self.scores.score_data_where(condition)
    }

    /// スコアデータを書き込む。保存に失敗したら `false`
    ///
    /// プレイ回数のみ反映する場合は `improves_best` を `false` にする
    pub fn write_score_data(
        &self,
        new: Option<&mut ScoreData>,
        model: &BmsModel,
        lnmode: i32,
        improves_best: bool,
    ) -> bool {
        if preview_guard::blocks("score write") {
            return true;
        }
        let Some(new) = new else { return true };
        let hash = model.sha256.as_str();
        let mode = chart_mode(model, lnmode);
        let mut score = match self.scores.find_score_data(hash, mode) {
            Ok(Some(score)) => score,
            Ok(None) => ScoreData::unplayed(hash, mode),
            Err(error) => {
                // 読めないまま書くと、自己ベストとプレイ回数が今回の結果だけになってしまう。
                // Writing without it would reduce the best score and play count to this play alone.
                log::error!("自己ベストを読み込めないため、スコアを保存しません:{error}");
                return false;
            }
        };
        if new.clear > ClearType::Failed.id() {
            score.clearcount += 1;
        }
        let difference = update_score(&mut score, new, hash, improves_best);
        if score.notes <= 0 {
            score.notes = model.total_notes() as i32;
        }
        let trophies = score_trophies::for_attempt(new);
        score.trophy = score_trophies::merge(&score.trophy, &trophies);
        let saved = self.save_best(&mut score, difference);
        new.trophy = score_trophies::merge("", &trophies);
        new.mode = score.mode;
        new.date = score.date;
        new.playcount = score.playcount;
        new.clearcount = score.clearcount;
        new.scorehash = score_hash(new);
        self.score_data_log
            .set_score_data_log(std::slice::from_ref(new));

        self.update_player_data(new, last_judged_second(model));
        if saved {
            log::info!("スコアデータベース更新完了 ");
        }
        saved
    }

    fn save_best(&self, score: &mut ScoreData, difference: Option<ScoreLog>) -> bool {
        score.playcount += 1;
        score.date = chrono::Utc::now().timestamp();
        score.scorehash = score_hash(score);
        let saved = self.scores.set_score_data(std::slice::from_ref(score));
        if let Some(mut difference) = difference {
            difference.mode = score.mode;
            difference.date = score.date;
            self.score_log.set_score_log(&difference);
        }
        saved
    }

    /// コーススコアデータを読み込む
    pub fn read_course_score_data(
        &self,
        hashes: &[&str],
        has_ln: bool,
        lnmode: i32,
        option: i32,
        constraint: &[CourseDataConstraint],
    ) -> Option<ScoreData> {
        self.scores.score_data(
            &hashes.concat(),
            course_mode(has_ln, lnmode, option, constraint),
        )
    }

    /// コーススコアを読み込む。読めなかったときは「スコアなし」と区別してエラーを返す。 / Reads a course score; fails if unreadable.
    pub fn find_course_score_data(
        &self,
        models: &[impl Borrow<BmsModel>],
        lnmode: i32,
        option: i32,
        constraint: &[CourseDataConstraint],
    ) -> rusqlite::Result<Option<ScoreData>> {
        let (hashes, has_ln) = course_identity(models);
        self.scores.find_score_data(
            &hashes.concat(),
            course_mode(has_ln, lnmode, option, constraint),
        )
    }

    /// コーススコアデータを書き込む。保存に失敗したら `false`
    pub fn write_course_score_data(
        &self,
        new: Option<&ScoreData>,
        models: &[impl Borrow<BmsModel>],
        lnmode: i32,
        option: i32,
        constraint: &[CourseDataConstraint],
        improves_best: bool,
    ) -> bool {
        if preview_guard::blocks("score write") {
            return true;
        }
        let Some(new) = new else { return true };
        let (hashes, has_ln) = course_identity(models);
        let hash = hashes.concat();
        let mode = course_mode(has_ln, lnmode, option, constraint);
        let mut score = match self.scores.find_score_data(&hash, mode) {
            Ok(Some(score)) => score,
            Ok(None) => ScoreData::unplayed(&hash, mode),
            Err(error) => {
                log::error!("自己ベストを読み込めないため、コーススコアを保存しません:{error}");
                return false;
            }
        };
        if new.clear != ClearType::Failed.id() {
            score.clearcount += 1;
        }
        let difference = update_score(&mut score, new, &hash, improves_best);
        if score.notes <= 0 {
            score.notes = models
                .iter()
                .map(|model| model.borrow().total_notes() as i32)
                .sum();
        }
        let saved = self.save_best(&mut score, difference);
        if saved {
            log::info!("スコアデータベース更新完了 ");
        }
        saved
    }

    pub fn delete_score_data(&self, model: &BmsModel, lnmode: i32) {
        if !preview_guard::blocks("score write") {
            self.scores
                .delete_score_data(&model.sha256, chart_mode(model, lnmode));
        }
    }

    pub fn exists_replay_data(&self, hash: &str, has_ln: bool, lnmode: i32, index: usize) -> bool {
        self.replay_path(hash, has_ln, lnmode, index).exists()
    }

    /// リプレイデータを読み込む
    pub fn read_replay_data(
        &self,
        model: &BmsModel,
        lnmode: i32,
        index: usize,
    ) -> Option<ReplayData> {
        let path = self.chart_replay_path(model, lnmode, index);
        if !path.exists() {
            return None;
        }
        let mut replay: ReplayData = read_replay_file(&path)?;
        replay.validate().then_some(replay)
    }

    /// リプレイデータを書き込む。書き込めなければ `false`
    pub fn write_replay_data(
        &self,
        replay: &mut ReplayData,
        model: &BmsModel,
        lnmode: i32,
        index: usize,
    ) -> bool {
        if preview_guard::blocks("replay write") {
            return false;
        }
        replay.shrink();
        self.write_replay_file(&self.chart_replay_path(model, lnmode, index), replay)
    }

    pub fn delete_replay_data(&self, model: &BmsModel, lnmode: i32, index: usize) {
        if preview_guard::blocks("replay write") {
            return;
        }
        let path = self.chart_replay_path(model, lnmode, index);
        if let Err(error) = fs::remove_file(&path)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::error!("リプレイデータ削除失敗 : {} : {error}", path.display());
        }
    }

    pub fn exists_course_replay_data(
        &self,
        hashes: &[&str],
        has_ln: bool,
        lnmode: i32,
        index: usize,
        constraint: &[CourseDataConstraint],
    ) -> bool {
        self.course_replay_path(hashes, has_ln, lnmode, index, constraint)
            .exists()
    }

    /// コースリプレイデータを読み込む。一つでも使えなければ `None`
    pub fn read_course_replay_data(
        &self,
        hashes: &[&str],
        has_ln: bool,
        lnmode: i32,
        index: usize,
        constraint: &[CourseDataConstraint],
    ) -> Option<Vec<ReplayData>> {
        let path = self.course_replay_path(hashes, has_ln, lnmode, index, constraint);
        if !path.exists() {
            return None;
        }
        let replays: Vec<Option<ReplayData>> = read_replay_file(&path)?;
        let replays: Option<Vec<_>> = replays
            .into_iter()
            .map(|replay| replay.and_then(|mut replay| replay.validate().then_some(replay)))
            .collect();
        replays.filter(|replays| !replays.is_empty())
    }

    /// コースリプレイデータを書き込む。書き込めなければ `false`
    pub fn write_course_replay_data(
        &self,
        replays: &mut [ReplayData],
        hashes: &[&str],
        has_ln: bool,
        lnmode: i32,
        index: usize,
        constraint: &[CourseDataConstraint],
    ) -> bool {
        if preview_guard::blocks("replay write") {
            return false;
        }
        let path = self.course_replay_path(hashes, has_ln, lnmode, index, constraint);
        replays.iter_mut().for_each(ReplayData::shrink);
        let written = self.write_replay_file(&path, &*replays);
        if written {
            log::info!("コースリプレイを保存:{}", path.display());
        }
        written
    }

    fn write_replay_file(&self, path: &Path, replay: &(impl Serialize + ?Sized)) -> bool {
        let write = || {
            fs::create_dir_all(self.profile.join("replay"))?;
            safe_files::write(path, &gzip(gdx_json::to_string(replay).as_bytes()))
        };
        let result = write();
        if let Err(error) = &result {
            log::error!("リプレイデータ書き込み失敗 : {} : {error}", path.display());
        }
        result.is_ok()
    }

    /// Saves a per-play replay log under `replaylog/YYYY-MM/DD/` and returns its
    /// player-relative path using forward slashes, or `None` when not saved.
    pub fn write_replay_log(&self, replay: &mut ReplayData) -> Option<String> {
        self.write_replay_log_in(replay, &Local)
    }

    pub fn write_replay_log_in<Tz: TimeZone<Offset: fmt::Display>>(
        &self,
        replay: &mut ReplayData,
        zone: &Tz,
    ) -> Option<String> {
        if preview_guard::blocks("replay write") {
            return None;
        }
        if !replay.keylog.is_empty() {
            replay.shrink();
        }
        if replay.keyinput.as_deref().is_none_or(str::is_empty) {
            return None;
        }
        let time = if replay.date > 0 {
            DateTime::from_timestamp_secs(replay.date)?
        } else {
            chrono::Utc::now()
        };
        let time = time.with_timezone(zone);
        let folder = format!("replaylog/{}", time.format("%Y-%m/%d"));
        let directory = self.profile.join(&folder);
        if let Err(error) = fs::create_dir_all(&directory) {
            let directory = directory.display();
            log::warn!("リプレイ履歴ディレクトリ作成失敗 : {directory} : {error}");
            return None;
        }
        let base = time.format("%Y%m%d_%H%M%S").to_string();
        let mut name = format!("{base}.brd");
        let mut suffix = 1;
        while directory.join(&name).exists() {
            name = format!("{base}_{suffix}.brd");
            suffix += 1;
        }
        let target = directory.join(&name);
        match fs::write(&target, gzip(gdx_json::to_string(replay).as_bytes())) {
            Ok(()) => Some(format!("{folder}/{name}")),
            Err(error) => {
                log::warn!("リプレイ履歴保存失敗 : {} : {error}", target.display());
                None
            }
        }
    }

    fn chart_replay_path(&self, model: &BmsModel, lnmode: i32, index: usize) -> PathBuf {
        let has_ln = model.contains_undefined_long_note();
        self.replay_path(&model.sha256, has_ln, lnmode, index)
    }

    fn replay_path(&self, name: &str, has_ln: bool, lnmode: i32, index: usize) -> PathBuf {
        let prefix = match lnmode {
            1 if has_ln => "C",
            2 if has_ln => "H",
            _ => "",
        };
        let index = if index > 0 {
            format!("_{index}")
        } else {
            String::new()
        };
        self.profile
            .join("replay")
            .join(format!("{prefix}{name}{index}.brd"))
    }

    fn course_replay_path(
        &self,
        hashes: &[&str],
        has_ln: bool,
        lnmode: i32,
        index: usize,
        constraint: &[CourseDataConstraint],
    ) -> PathBuf {
        use CourseDataConstraint::{Class, Mirror, Random};
        let mut name: String = hashes
            .iter()
            .flat_map(|hash| hash.chars().take(10))
            .collect();
        let numbers: String = constraint
            .iter()
            .filter(|constraint| !matches!(constraint, Class | Mirror | Random))
            .map(|&constraint| format!("{:02}", constraint as i32 + 1))
            .collect();
        if !numbers.is_empty() {
            name.push('_');
            name.push_str(&numbers);
        }
        self.replay_path(&name, has_ln, lnmode, index)
    }
}

/// 最後に判定されたノートの時刻(秒)
fn last_judged_second(model: &BmsModel) -> i64 {
    let judged = model.timelines.iter().rev().find(|tl| {
        let mut notes = (0..model.mode().key()).filter_map(|lane| tl.note(lane));
        notes.any(|id| model.notes[id].state != 0)
    });
    judged.map_or(0, |tl| tl.micro_time() / 1_000_000)
}

fn course_mode(has_ln: bool, lnmode: i32, option: i32, constraint: &[CourseDataConstraint]) -> i32 {
    let mut hispeed = 0;
    let mut judge = 0;
    let mut gauge = 0;
    for constraint in constraint {
        match constraint {
            CourseDataConstraint::NoSpeed => hispeed = 1,
            CourseDataConstraint::NoGood => judge = 1,
            CourseDataConstraint::NoGreat => judge = 2,
            CourseDataConstraint::GaugeLr2 => gauge = 1,
            CourseDataConstraint::Gauge5Keys => gauge = 2,
            CourseDataConstraint::Gauge7Keys => gauge = 3,
            CourseDataConstraint::Gauge9Keys => gauge = 4,
            CourseDataConstraint::Gauge24Keys => gauge = 5,
            _ => {}
        }
    }
    let lnmode = if has_ln { lnmode } else { 0 };
    lnmode + option * 10 + hispeed * 100 + judge * 1000 + gauge * 10000
}

pub(crate) fn score_hash(score: &ScoreData) -> String {
    let judges = score.early.iter().zip(&score.late);
    let judges: String = judges
        .map(|(early, late)| format!("{early},{late},"))
        .collect();
    let text = format!(
        "{},{},{judges}{},{},{},{},{},{},{},{},{},{}",
        score.sha256,
        score.exscore(),
        score.clear,
        score.minbp,
        score.maxcombo,
        score.mode,
        score.clearcount,
        score.playcount,
        score.option,
        score.random,
        score.trophy,
        score.date
    );
    format!("035{:x}", Sha256::digest(text))
}

/// 自己ベストを今回のスコアで更新し、更新があればその記録を返す
pub(crate) fn update_score(
    score: &mut ScoreData,
    new: &ScoreData,
    hash: &str,
    improves_best: bool,
) -> Option<ScoreLog> {
    let mut log = ScoreLog {
        clear: score.clear.max(new.clear),
        oldclear: score.clear,
        score: score.rule_score(),
        oldscore: score.rule_score(),
        minbp: score.minbp,
        oldminbp: score.minbp,
        avgjudge: score.avgjudge,
        oldavgjudge: score.avgjudge,
        combo: score.maxcombo,
        oldcombo: score.maxcombo,
        ..ScoreLog::default()
    };
    if improves_best {
        log.score = log.score.max(new.rule_score());
        log.minbp = log.minbp.min(new.minbp);
        log.avgjudge = log.avgjudge.min(new.avgjudge);
        log.combo = log.combo.max(new.maxcombo);
    }
    let improved = log.clear != log.oldclear
        || log.score != log.oldscore
        || log.minbp != log.oldminbp
        || log.avgjudge != log.oldavgjudge
        || log.combo != log.oldcombo;
    score.update(new, improves_best);
    log.sha256 = Some(hash.into());
    improved.then_some(log)
}

/// Reads a compressed replay without allowing malformed local replay data to
/// interrupt selection or play startup.
pub(crate) fn read_replay_file<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let read = || -> Result<T, Box<dyn std::error::Error>> {
        let mut json = Vec::new();
        MultiGzDecoder::new(fs::File::open(path)?).read_to_end(&mut json)?;
        Ok(gdx_json::from_str(&String::from_utf8_lossy(&json))?)
    };
    read()
        .inspect_err(|error| {
            log::warn!("リプレイデータ読み込み失敗 : {} : {error}", path.display());
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    fn score(count: i32, clear: ClearType) -> ScoreData {
        let mut score = ScoreData::new(Mode::Beat7K);
        score.notes = 1000;
        score.early[0] = count;
        score.clear = clear.id();
        score
    }

    #[test]
    fn unreadable_scores_are_not_replaced() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("test")).unwrap();
        let mut config = Config::default();
        config.playerpath = directory.path().to_str().unwrap().into();
        config.playername = "test".into();
        let data = PlayDataAccessor::new(&config);
        let mut model = BmsModel::new(Mode::Beat7K);
        model.sha256 = "b".repeat(64);
        let course = [model.clone(), model.clone()];
        let write = |count, clear| {
            let mut new = score(count, clear);
            data.write_score_data(Some(&mut new), &model, 0, true)
        };
        let write_course = |count, clear| {
            let new = score(count, clear);
            data.write_course_score_data(Some(&new), &course, 0, 0, &[], true)
        };
        assert!(write(1000, ClearType::Max) && write_course(1000, ClearType::Max));

        let lock = Connection::open(directory.path().join("test/score.db")).unwrap();
        lock.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE")
            .unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| assert!(!write(10, ClearType::Failed)));
        });
        assert!(data.find_score_data(&model, 0).is_err());
        assert!(!write_course(10, ClearType::Failed));
        data.update_player_data(&score(10, ClearType::Failed), 1);
        drop(lock);

        let best = data.read_score_data(&model, 0).unwrap();
        assert_eq!((best.early[0], best.playcount), (1000, 1));
        assert_eq!(data.read_player_data().unwrap().playcount, 1);
        assert!(write(10, ClearType::Failed));
        let best = data.read_score_data(&model, 0).unwrap();
        assert_eq!((best.early[0], best.playcount), (1000, 2));
        let best = data.find_course_score_data(&course, 0, 0, &[]).unwrap();
        assert_eq!(best.unwrap().early[0], 1000);
    }
}

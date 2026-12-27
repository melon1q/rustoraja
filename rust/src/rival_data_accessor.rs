use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::{fs, thread};

use log::{info, warn};

use crate::external::score_data_importer;
use crate::ir::{IrPlayerData, IrScoreData, IrStatus};
use crate::select::ScoreDataCache;
use crate::select::score_data_cache::ScoreSource;
use crate::song::SongData;
use crate::{PlayerInformation, ScoreData, ScoreDatabaseAccessor};

/// ライバルデータ管理用
#[derive(Clone)]
pub struct RivalDataAccessor(Arc<Shared>);

struct Shared {
    directory: PathBuf,
    rivals: Mutex<Arc<Vec<Rival>>>,
    syncing: AtomicBool,
    closed: AtomicBool,
}

/// ライバルとそのスコア
pub struct Rival {
    pub information: PlayerInformation,
    source: RivalScores,
    scores: ScoreDataCache,
}

struct RivalScores {
    database: ScoreDatabaseAccessor,
    /// スコアに付ける名前。IR から取得したスコアには名前が入っている
    player: Option<String>,
}

/// 同期する IR と、取り込むデータ
pub struct RivalSync {
    pub ir: IrStatus,
    /// ライバルを取り込むか
    pub import_rivals: bool,
    /// 自分のスコアを取り込む場合は、そのデータベース
    pub import_scores: Option<PathBuf>,
}

impl ScoreSource for RivalScores {
    fn read_score(&self, song: &SongData, lnmode: i32) -> Option<ScoreData> {
        let mode = if song.has_undefined_long_note() {
            lnmode
        } else {
            0
        };
        self.database.score_data(song.sha256(), mode)
    }

    fn read_scores(
        &self,
        collect: &mut dyn FnMut(&SongData, Option<ScoreData>),
        songs: &[&SongData],
        lnmode: i32,
    ) {
        let collect = |song: &SongData, score: Option<&ScoreData>| {
            let mut score = score.cloned();
            if let (Some(score), Some(player)) = (&mut score, &self.player) {
                score.player.clone_from(player);
            }
            collect(song, score);
        };
        self.database.collect_score_data(collect, songs, lnmode);
    }
}

impl Rival {
    fn new(
        information: PlayerInformation,
        database: ScoreDatabaseAccessor,
        player: Option<String>,
    ) -> Self {
        Self {
            information,
            source: RivalScores { database, player },
            scores: ScoreDataCache::default(),
        }
    }

    pub fn read_score(&self, song: &SongData, lnmode: i32) -> Option<ScoreData> {
        self.scores.read_score(&self.source, song, lnmode)
    }

    pub fn read_scores(
        &self,
        collect: impl FnMut(&SongData, Option<&ScoreData>),
        songs: &[SongData],
        lnmode: i32,
    ) {
        self.scores
            .read_scores(&self.source, collect, songs, lnmode);
    }

    pub fn contains(&self, song: &SongData, lnmode: i32) -> bool {
        self.scores.contains(&self.source, song, lnmode)
    }
}

impl Default for RivalDataAccessor {
    fn default() -> Self {
        Self::new("rival")
    }
}

fn convert(scores: &[IrScoreData]) -> Vec<ScoreData> {
    scores.iter().map(IrScoreData::to_score_data).collect()
}

impl RivalDataAccessor {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self(Arc::new(Shared {
            directory: directory.into(),
            rivals: Mutex::default(),
            syncing: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        }))
    }

    pub fn rivals(&self) -> Arc<Vec<Rival>> {
        let rivals = &self.0.rivals;
        rivals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// ローカルライバルの読み込みとIRからのスコア同期をバックグラウンドで開始する。
    /// 同期中に重複して呼ばれても、新しい同期は追加しない。
    ///
    /// スコアの取り込みを指定した場合、呼び出し側は次から取り込まないように設定を直す
    pub fn update(&self, sync: Option<RivalSync>) {
        let shared = &self.0;
        if shared.closed.load(Ordering::SeqCst) || shared.syncing.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        let thread = thread::Builder::new().name("rival-score-sync".into());
        let spawned = thread.spawn(move || {
            this.update_now(sync.as_ref());
            this.0.syncing.store(false, Ordering::SeqCst);
        });
        if let Err(error) = spawned {
            warn!("ライバルスコア同期の初期化失敗 : {error}");
            shared.syncing.store(false, Ordering::SeqCst);
        }
    }

    /// 呼び出したスレッドで同期する
    pub fn update_now(&self, sync: Option<&RivalSync>) {
        if let Some(sync) = sync
            && let Some(database) = &sync.import_scores
        {
            import_player_scores(&sync.ir, database);
        }
        if let Err(error) = self.update_rivals(sync) {
            warn!("ライバルスコア同期の初期化失敗 : {error}");
        }
    }

    fn update_rivals(&self, sync: Option<&RivalSync>) -> std::io::Result<()> {
        let directory = &self.0.directory;
        fs::create_dir_all(directory)?;
        let mut rivals = Vec::new();
        let mut targets = Vec::new();
        let mut synced = HashSet::new();
        if let Some(sync) = sync.filter(|sync| sync.import_rivals) {
            for player in fetch_rivals(&sync.ir) {
                let id = player.id.as_deref().unwrap_or("null");
                let path = directory.join(format!("{}{id}.db", sync.ir.name));
                let information = PlayerInformation {
                    id: player.id.clone(),
                    name: player.name.clone(),
                    rank: player.rank.clone(),
                    ..PlayerInformation::default()
                };
                let database = ScoreDatabaseAccessor::new(&path);
                rivals.push(Rival::new(information.clone(), database, None));
                targets.push((player, information, path.clone()));
                synced.insert(path);
            }
        }
        load_local_rivals(directory, &synced, &mut rivals)?;
        *self.0.rivals.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(rivals);
        let Some(sync) = sync else { return Ok(()) };
        for (player, information, path) in targets {
            if self.0.closed.load(Ordering::SeqCst) {
                break;
            }
            let name = information.name.clone().unwrap_or_default();
            match self.sync_rival_scores(&sync.ir, &player, information, &path) {
                Ok(true) => info!("IRからのライバルスコア同期完了 : {name}"),
                Ok(false) => {}
                Err(error) => warn!("IRからのライバルスコア同期を中断 : {name} : {error}"),
            }
        }
        Ok(())
    }

    /// 前回の続きから、新しいスコアを取得する。途中で終了したら `false`
    fn sync_rival_scores(
        &self,
        ir: &IrStatus,
        player: &IrPlayerData,
        mut information: PlayerInformation,
        path: &Path,
    ) -> Result<bool, String> {
        let database = ScoreDatabaseAccessor::new(path);
        database.create_table();
        if let Some(saved) = database.information() {
            information.sync_revision = saved.sync_revision;
        }
        database.set_information(&information);
        loop {
            let revision = information.sync_revision;
            let sync = ir.connection.play_data_since(Some(player), revision);
            let sync = sync.map_err(|error| error.to_string())?;
            database.set_score_data(&convert(&sync.scores));
            if sync.has_more && sync.score_revision <= revision {
                return Err("リビジョンが進みません".into());
            }
            information.sync_revision = sync.score_revision;
            database.set_information(&information);
            if self.0.closed.load(Ordering::SeqCst) {
                return Ok(false);
            }
            if !sync.has_more {
                return Ok(true);
            }
        }
    }

    /// 同期中なら、次の通信の前に中断する
    pub fn close(&self) {
        self.0.closed.store(true, Ordering::SeqCst);
    }
}

fn fetch_rivals(ir: &IrStatus) -> Vec<IrPlayerData> {
    ir.connection.rivals().unwrap_or_else(|error| {
        warn!("IRからのライバル取得失敗 : {error}");
        Vec::new()
    })
}

fn import_player_scores(ir: &IrStatus, database: &Path) {
    let scores = match ir.connection.play_data(Some(&ir.player), None) {
        Ok(scores) => convert(&scores),
        Err(error) => {
            warn!("IRからのスコアインポート失敗 : {error}");
            return;
        }
    };
    let database = ScoreDatabaseAccessor::new(database);
    match score_data_importer::import(&database, &scores, &ir.name) {
        Ok(()) => info!("IRからのスコアインポート完了"),
        Err(error) => warn!("IRからのスコアインポート失敗 : {error}"),
    }
}

fn load_local_rivals(
    directory: &Path,
    synced: &HashSet<PathBuf>,
    rivals: &mut Vec<Rival>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_none_or(|extension| extension != "db") || synced.contains(&path) {
            continue;
        }
        let database = ScoreDatabaseAccessor::new(&path);
        if let Some(information) = database.information() {
            let name = information.name.clone();
            let shown = name.as_deref().unwrap_or_default();
            info!("ローカルに保存されているライバルスコア取得完了 : {shown}");
            rivals.push(Rival::new(information, database, name));
        }
    }
    Ok(())
}

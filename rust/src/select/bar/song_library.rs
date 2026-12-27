use std::path::PathBuf;
use std::sync::Arc;

use crate::select::PrimaryScoreDataCache;
use crate::select::primary_score_data_cache::PrimaryScores;
use crate::song::{SongData, SongDatabaseAccessor, SongInformationAccessor};
use crate::{PlayDataAccessor, PlayerConfig};

/// 選曲画面が読むデータベース。読み込みのスレッドと共有する
#[derive(Clone)]
pub struct SongLibrary {
    pub database: Arc<dyn SongDatabaseAccessor>,
    pub information: Option<Arc<SongInformationAccessor>>,
    /// 譜面情報データベースのパス
    pub information_path: Option<PathBuf>,
    pub play_data: Arc<PlayDataAccessor>,
    pub scores: Arc<PrimaryScoreDataCache>,
}

/// [`SongLibrary`] を、ある設定で読む
#[derive(Clone, Copy)]
pub struct SongSource<'a> {
    pub library: &'a SongLibrary,
    pub config: &'a PlayerConfig,
}

impl SongLibrary {
    pub fn with<'a>(&'a self, config: &'a PlayerConfig) -> SongSource<'a> {
        SongSource {
            library: self,
            config,
        }
    }
}

impl SongSource<'_> {
    pub fn database(&self) -> &dyn SongDatabaseAccessor {
        &*self.library.database
    }

    pub fn scores(&self) -> PrimaryScores<'_> {
        self.library
            .scores
            .with(&self.library.play_data, self.config)
    }

    /// SQL の条件に合う楽曲。スコアや譜面情報も条件にできる
    pub fn query(&self, condition: &str) -> Vec<SongData> {
        let information = self.library.information.as_ref();
        let path = information.and(self.library.information_path.as_ref());
        let path = path.map(|path| path.to_string_lossy());
        self.scores()
            .query_songs(self.database(), condition, path.as_deref())
    }
}

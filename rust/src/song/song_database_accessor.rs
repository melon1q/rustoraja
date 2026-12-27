use std::collections::HashMap;

use super::{
    FolderData, ResourceCheck, SongData, SongInformationAccessor, SongReview, SongUpdateTask,
};
use crate::ir::IrReviewState;

/// 1つのルールのスコアの場所
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoringSource {
    pub rule: String,
    /// スコアデータベースのパス
    pub score: String,
    /// スコアログデータベースのパス
    pub scorelog: String,
}

/// 譜面に使うルールと、スコアの LN モード
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoringTarget {
    pub rule: String,
    pub mode: i32,
}

/// Resolves scoring rule and mode from lightweight chart metadata (sha256, mode, feature, path).
pub type ScoringTargetResolver<'a> = dyn Fn(&SongData) -> ScoringTarget + 'a;

/// どのスコアを検索の対象にするか
#[derive(Clone, Copy)]
pub enum ScoreSelection<'a> {
    /// すべての行
    All,
    /// 種類が未指定のロングノートを持つ譜面はこの LN モード、他の譜面は 0 の行
    LnMode(i32),
    /// 譜面ごとのルール。`modes` にない譜面の LN モードは [`Self::LnMode`] と同じ
    Rules {
        rules: &'a HashMap<String, String>,
        modes: Option<&'a HashMap<String, i32>>,
        lnmode: i32,
    },
    /// 譜面ごとに決めるルールと LN モード
    Resolver(&'a ScoringTargetResolver<'a>),
}

/// 楽曲データベースへのアクセスインターフェイス
pub trait SongDatabaseAccessor: Send + Sync {
    /// すべての譜面。同じ譜面は1つだけ返す
    fn all_songs(&self) -> Vec<SongData> {
        self.songs_by_text("")
    }

    /// カラムの値で楽曲を取得する。`column` は SQL の一部になる
    fn songs_by(&self, column: &str, value: &str) -> Vec<SongData>;

    /// MD5/SHA256で指定した楽曲をまとめて取得する。後に指定したものから順に返す
    fn songs_by_hashes(&self, hashes: &[&str]) -> Vec<SongData>;

    /// スコアデータベース、スコアログデータベース、譜面情報データベースを跨いでSQLで問い合わせを行う
    ///
    /// - `condition`: SQL の条件
    /// - `sources`: スコアの場所。[`ScoreSelection::All`] と [`ScoreSelection::LnMode`] では最初のものだけを使う
    /// - `information`: 譜面情報データベースのパス
    fn songs_where(
        &self,
        condition: &str,
        sources: &[ScoringSource],
        selection: ScoreSelection,
        information: Option<&str>,
    ) -> Vec<SongData>;

    fn songs_by_text(&self, text: &str) -> Vec<SongData>;

    /// 楽曲を保存する。`song_review` も保存する
    fn set_songs(&self, songs: &mut [SongData]);

    fn set_song_reviews(&self, songs: &mut [SongData]) {
        self.set_songs(songs);
    }

    /// Updates the current player's review level without modifying song metadata.
    fn set_song_review_level(&self, _song: &mut SongData, _level: f64) -> bool {
        false
    }

    fn ir_review(&self, _account: &str, _sha256: &str, _lnmode: i32) -> Option<IrReviewState> {
        None
    }

    fn set_ir_review(&self, _account: &str, _state: &IrReviewState) {}

    fn song_review(&self, _sha256: &str) -> Option<SongReview> {
        None
    }

    /// カラムの値でフォルダを取得する。`column` は SQL の一部になる
    fn folders_by(&self, column: &str, value: &str) -> Vec<FolderData>;

    /// 進捗の確認、中断、書き込みの保留ができる更新。呼び出したスレッドで行う。最後まで更新したら true。中断、失敗なら false
    ///
    /// Updates on the calling thread; `task` reports progress, cancels, and holds writes back.
    /// Returns true when completed, false when cancelled or failed.
    fn update(&self, task: &SongUpdateTask, information: Option<&SongInformationAccessor>) -> bool;

    /// Missing-resource details of a chart, or `None` when nothing is missing,
    /// the chart is unchecked, or this database does not record them.
    fn resource_check(&self, _path: &str) -> Option<ResourceCheck> {
        None
    }

    /// Stores a check result and the matching song.content flags.
    fn set_resource_check(&self, _path: &str, _check: &ResourceCheck) {}

    /// Paths of charts whose resources have not been checked yet.
    fn resource_unchecked_paths(&self, _limit: i32) -> Vec<String> {
        Vec::new()
    }

    /// Checks up to `limit` charts not yet checked (rows of databases
    /// created before the check existed). Returns how many were processed; 0
    /// when none are left. Pauses, also between checking and writing, while `held` is true.
    fn check_unchecked_resources(&self, _limit: i32, _held: &dyn Fn() -> bool) -> usize {
        0
    }

    fn count_unchecked_resource_songs(&self) -> i32 {
        0
    }

    fn count_missing_resource_songs(&self) -> i32 {
        0
    }
}

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::ScoreData;
use crate::song::SongData;

/// スコアデータの読み込み元
pub trait ScoreSource {
    fn cache_key(&self, song: &SongData, _lnmode: i32) -> String {
        song.sha256().into()
    }

    fn read_score(&self, song: &SongData, lnmode: i32) -> Option<ScoreData>;

    /// まとめて読み込み、曲ごとに `collect` に渡す
    fn read_scores(
        &self,
        collect: &mut dyn FnMut(&SongData, Option<ScoreData>),
        songs: &[&SongData],
        lnmode: i32,
    );
}

/// スコアデータのキャッシュ。描画スレッドとバーの読み込みスレッドの両方から使う。未プレイは `None` を入れる
///
/// Used by both the render thread and the bar loader thread. Holds `None` for unplayed charts.
#[derive(Debug, Default)]
pub struct ScoreDataCache {
    /// LN MODE ごと。最後は LN MODE によらない譜面
    scores: [Mutex<HashMap<String, Option<ScoreData>>>; 4],
}

impl ScoreDataCache {
    fn scores(
        &self,
        song: &SongData,
        lnmode: i32,
    ) -> MutexGuard<'_, HashMap<String, Option<ScoreData>>> {
        let index = if song.has_undefined_long_note() {
            lnmode as usize
        } else {
            3
        };
        self.scores[index]
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// 指定した楽曲データ、LN MODEに対するスコアデータ
    pub fn read_score(
        &self,
        source: &impl ScoreSource,
        song: &SongData,
        lnmode: i32,
    ) -> Option<ScoreData> {
        let key = source.cache_key(song, lnmode);
        if let Some(score) = self.scores(song, lnmode).get(&key) {
            return score.clone();
        }
        let score = source.read_score(song, lnmode);
        self.scores(song, lnmode).insert(key, score.clone());
        score
    }

    /// 曲ごとのスコアを `collect` に渡す。キャッシュにある曲が先になる
    pub fn read_scores(
        &self,
        source: &impl ScoreSource,
        mut collect: impl FnMut(&SongData, Option<&ScoreData>),
        songs: &[SongData],
        lnmode: i32,
    ) {
        let mut missing = Vec::new();
        for song in songs {
            let key = source.cache_key(song, lnmode);
            let score = self.scores(song, lnmode).get(&key).cloned();
            match score {
                Some(score) => collect(song, score.as_ref()),
                None => missing.push(song),
            }
        }
        if missing.is_empty() {
            return;
        }
        // キャッシュに存在しなかったスコアデータをキャッシュに登録
        let mut add = |song: &SongData, score: Option<ScoreData>| {
            collect(song, score.as_ref());
            let key = source.cache_key(song, lnmode);
            self.scores(song, lnmode).insert(key, score);
        };
        source.read_scores(&mut add, &missing, lnmode);
    }

    pub fn contains(&self, source: &impl ScoreSource, song: &SongData, lnmode: i32) -> bool {
        let key = source.cache_key(song, lnmode);
        self.scores(song, lnmode).contains_key(&key)
    }

    pub fn clear(&self) {
        for scores in &self.scores {
            scores
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }
    }

    /// 読み込み直す
    pub fn update(&self, source: &impl ScoreSource, song: &SongData, lnmode: i32) {
        let score = source.read_score(song, lnmode);
        let key = source.cache_key(song, lnmode);
        self.scores(song, lnmode).insert(key, score);
    }
}

//! 他のプレイヤーソフトや IR のスコアの取り込み

use std::path::Path;

use log::{error, info};
use rusqlite::{Connection, OpenFlags, Row};

use crate::song::SongDatabaseAccessor;
use crate::{ScoreData, ScoreDatabaseAccessor};

/// LR2 のクリア番号に対応するクリアタイプ
const LR2_CLEARS: [i32; 7] = [0, 1, 4, 5, 6, 8, 9];

/// LR2 のスコアデータベースを取り込む。曲データベースにない譜面のスコアは取り込まない
pub fn import_lr2(scores: &ScoreDatabaseAccessor, path: &Path, songs: &dyn SongDatabaseAccessor) {
    scores.create_table();
    let result = read_lr2(path, songs).and_then(|imported| import(scores, &imported, "LR2"));
    if let Err(error) = result {
        error!("スコア移行時の例外:{error}");
    }
}

fn read_lr2(path: &Path, songs: &dyn SongDatabaseAccessor) -> rusqlite::Result<Vec<ScoreData>> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = connection.prepare("SELECT * FROM score")?;
    let mut rows = statement.query([])?;
    let mut scores = Vec::new();
    while let Some(row) = rows.next()? {
        let md5: Option<String> = row.get("hash")?;
        let songs = songs.songs_by_hashes(&[md5.as_deref().unwrap_or_default()]);
        if let Some(song) = songs.first() {
            let mut score = lr2_score(row)?;
            score.sha256 = song.sha256().into();
            score.notes = song.notes;
            scores.push(score);
        }
    }
    Ok(scores)
}

fn lr2_score(row: &Row<'_>) -> rusqlite::Result<ScoreData> {
    let mut score = ScoreData::default();
    let judges = ["perfect", "great", "good", "bad", "poor"];
    for (count, column) in score.early.iter_mut().zip(judges) {
        *count = row.get(column)?;
    }
    score.minbp = row.get("minbp")?;
    let clear: usize = row.get::<_, u32>("clear")? as usize;
    let unknown = || rusqlite::Error::InvalidParameterName(format!("clear {clear}"));
    score.clear = *LR2_CLEARS.get(clear).ok_or_else(unknown)?;
    score.playcount = row.get("playcount")?;
    score.clearcount = row.get("clearcount")?;
    Ok(score)
}

/// 自己ベストを更新するスコアだけを保存する。既存のスコアを読めなければ失敗し、何も書き込まない。
///
/// Fails and writes nothing if an existing score cannot be read.
pub fn import(
    database: &ScoreDatabaseAccessor,
    scores: &[ScoreData],
    scorehash: &str,
) -> rusqlite::Result<()> {
    let mut updated = Vec::new();
    for score in scores {
        let old = database.find_score_data(&score.sha256, score.mode)?;
        let mut best = old.unwrap_or_else(|| {
            let mut new = ScoreData::default();
            new.playcount = score.playcount;
            new.clearcount = score.clearcount;
            new.sha256.clone_from(&score.sha256);
            new.mode = score.mode;
            new.notes = score.notes;
            new
        });
        best.scorehash = scorehash.into();
        if best.update(score, true) {
            updated.push(best);
        }
    }
    if !database.set_score_data(&updated) {
        return Err(rusqlite::Error::StatementChangedRows(0));
    }
    let count = updated.len();
    info!("スコアインポート完了 - インポート数 : {count}");
    Ok(())
}

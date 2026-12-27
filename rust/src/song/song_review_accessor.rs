use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, params};

use super::{SongData, SongReview};
use crate::ir::IrReviewState;
use crate::sqlite_database_accessor::{Cell, Column, Database, Record, Table, query, validate};

const REVIEW: Table = Table {
    name: "review",
    columns: &[
        Column::text("sha256").not_null().primary_key(),
        Column::text("tag"),
        Column::integer("favorite"),
        Column::integer("hidden").default("0"),
        Column::real("levelreview"),
        Column::text("comment"),
    ],
};

impl Record for SongReview {
    fn set(&mut self, column: &str, value: ValueRef) {
        match column {
            "sha256" => self.sha256 = Cell::from_sql(value),
            "tag" => self.tag = Cell::from_sql(value),
            // `hidden` のカラムは後にあるので、古い形式のビットは残らない
            "favorite" => self.set_favorite(Cell::from_sql(value)),
            "hidden" => self.set_hidden(Cell::from_sql(value)),
            "levelreview" => self.set_level_review(Cell::from_sql(value)),
            "comment" => self.comment = Cell::from_sql(value),
            _ => {}
        }
    }

    fn get(&self, column: &str) -> Value {
        match column {
            "sha256" => self.sha256.to_sql(),
            "tag" => self.tag.to_sql(),
            "favorite" => (self.favorite() & 3).to_sql(),
            "hidden" => self.hidden().to_sql(),
            "levelreview" => self.level_review().to_sql(),
            "comment" => self.comment.to_sql(),
            _ => Value::Null,
        }
    }
}

/// ユーザーの楽曲評価データベースへのアクセスクラス
pub struct SongReviewAccessor {
    database: Database,
}

fn hash_of(review: &SongReview) -> Option<&str> {
    review.sha256.as_deref().filter(|hash| !hash.is_empty())
}

fn save_review(connection: &Connection, review: &SongReview) -> rusqlite::Result<()> {
    let sql = "INSERT INTO review (sha256, tag, favorite, hidden, levelreview, comment)
        VALUES (?, ?, ?, ?, ?, ?)
        ON CONFLICT (sha256) DO UPDATE SET tag=excluded.tag, favorite=excluded.favorite,
            hidden=excluded.hidden, levelreview=excluded.levelreview, comment=excluded.comment";
    let values = REVIEW.columns.iter().map(|column| review.get(column.name));
    connection
        .prepare_cached(sql)?
        .execute(rusqlite::params_from_iter(values))?;
    Ok(())
}

/// Older versions kept the visibility in the bits 2 and 3 of `favorite`.
fn migrate_visibility(connection: &mut Connection) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    transaction
        .execute_batch("CREATE TABLE IF NOT EXISTS review_migration (id TEXT PRIMARY KEY)")?;
    let is_new = transaction.execute(
        "INSERT OR IGNORE INTO review_migration (id) VALUES ('separate_visibility_v1')",
        [],
    )?;
    if is_new == 1 {
        transaction.execute(
            "UPDATE review SET hidden = (COALESCE(hidden, 0) | ((COALESCE(favorite, 0) >> 2) & 3)),
                favorite = COALESCE(favorite, 0) & 3",
            [],
        )?;
    }
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS ir_review (
            account TEXT NOT NULL, sha256 TEXT NOT NULL, lnmode INTEGER NOT NULL,
            favorite INTEGER NOT NULL, fetched_at INTEGER NOT NULL,
            PRIMARY KEY (account, sha256, lnmode))",
    )?;
    transaction.commit()
}

/// 今の形式に変える前に、一度だけ控えを残す
fn back_up(path: &Path) -> io::Result<()> {
    let mut backup = path.as_os_str().to_owned();
    backup.push(".pre-reactions.bak");
    if path.is_file() && !Path::new(&backup).exists() {
        fs::copy(path, backup)?;
    }
    Ok(())
}

impl SongReviewAccessor {
    pub fn new(path: &Path) -> Self {
        if let Some(parent) = path.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            log::error!("楽曲評価データベースディレクトリ作成中の例外:{error}");
        }
        let accessor = Self {
            database: Database::new(path),
        };
        if let Err(error) = back_up(path) {
            log::error!("楽曲データベース初期化中の例外:{error}");
            return accessor;
        }
        let created = accessor.database.run(|connection| {
            validate(connection, &[REVIEW])?;
            migrate_visibility(connection)
        });
        if let Err(error) = created {
            log::error!("楽曲データベース初期化中の例外:{error}");
        }
        accessor
    }

    pub fn ir_review(&self, account: &str, sha256: &str, lnmode: i32) -> Option<IrReviewState> {
        let sql = "SELECT favorite FROM ir_review WHERE account=? AND sha256=? AND lnmode=?";
        let favorite = self.database.run(|connection| {
            connection
                .query_row(sql, params![account, sha256, lnmode], |row| row.get(0))
                .optional()
        });
        let favorite = favorite.unwrap_or_else(|error| {
            log::warn!("IR review cache read failed: {error}");
            None
        });
        IrReviewState::new(sha256, lnmode, favorite?)
            .inspect_err(|error| log::warn!("IR review cache read failed: {error}"))
            .ok()
    }

    pub fn set_ir_review(&self, account: &str, state: &IrReviewState) {
        let sql = "INSERT INTO ir_review (account, sha256, lnmode, favorite, fetched_at)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT (account, sha256, lnmode)
            DO UPDATE SET favorite=excluded.favorite, fetched_at=excluded.fetched_at";
        let set = self.database.run(|connection| {
            let now = chrono::Utc::now().timestamp_millis();
            let values = params![
                account,
                state.sha256(),
                state.ln_mode(),
                state.favorite(),
                now
            ];
            connection.execute(sql, values)
        });
        if let Err(error) = set {
            log::warn!("IR review cache write failed: {error}");
        }
    }

    pub fn song_reviews(&self) -> HashMap<String, SongReview> {
        let reviews: Vec<SongReview> = self
            .database
            .run(|connection| query(connection, "SELECT * FROM review", []))
            .unwrap_or_else(|error| {
                log::error!("楽曲評価データベース取得中の例外:{error}");
                Vec::new()
            });
        let reviews = reviews.into_iter();
        reviews
            .filter_map(|review| Some((hash_of(&review)?.to_string(), review)))
            .collect()
    }

    pub fn song_review(&self, sha256: &str) -> Option<SongReview> {
        if sha256.is_empty() {
            return None;
        }
        let sql = "SELECT * FROM review WHERE sha256 = ?";
        let reviews: Vec<SongReview> = self
            .database
            .run(|connection| query(connection, sql, [sha256]))
            .unwrap_or_else(|error| {
                log::error!("楽曲評価データベース取得中の例外:{error}");
                Vec::new()
            });
        reviews.into_iter().next()
    }

    pub fn set_song_review(&self, review: &SongReview) {
        if hash_of(review).is_none() {
            return;
        }
        let set = self
            .database
            .run(|connection| save_review(connection, review));
        if let Err(error) = set {
            log::error!("楽曲評価データベース更新中の例外:{error}");
        }
    }

    /// 自分で付けたレベルだけを変える。保存できなければ `false`
    pub fn set_level_review(&self, sha256: &str, level: f64) -> bool {
        if sha256.is_empty() || !level.is_finite() || level < 0.0 {
            return false;
        }
        let sql = "INSERT INTO review (sha256, tag, favorite, levelreview, comment)
            VALUES (?, '', 0, ?, '')
            ON CONFLICT (sha256) DO UPDATE SET levelreview = excluded.levelreview";
        let set = self
            .database
            .run(|connection| connection.execute(sql, params![sha256, level]));
        set.unwrap_or_else(|error| {
            log::error!("楽曲評価データベースのレベル更新中の例外:{error}");
            0
        }) == 1
    }

    /// 曲のタグとお気に入りを保存する。レベルとコメントは保存済みのものを保つ
    pub fn set_song_reviews(&self, songs: &mut [SongData]) {
        if songs.is_empty() {
            return;
        }
        let mut reviews = self.song_reviews();
        let set = self.database.transaction(|connection| {
            for song in songs.iter_mut().filter(|song| !song.sha256().is_empty()) {
                let hash = song.sha256().to_string();
                let review = reviews.entry(hash.clone()).or_default();
                review.sha256 = Some(hash);
                let current = song.song_review();
                review.tag = Some(current.tag.clone().unwrap_or_default());
                review.set_favorite(current.favorite());
                review.set_hidden(current.hidden());
                save_review(connection, review)?;
            }
            Ok(())
        });
        if let Err(error) = set {
            log::error!("楽曲評価データベース更新中の例外:{error}");
        }
    }
}

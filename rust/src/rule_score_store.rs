use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

use crate::play_data_accessor::{ScoreAttempt, ScoreOutcome, score_hash, update_score};
use crate::score_data_log_database_accessor::write_attempt_log;
use crate::score_database_accessor::{read_score, write_score};
use crate::score_log_database_accessor::write_score_log;
use crate::{
    ClearType, ScoreData, ScoreDataLogDatabaseAccessor, ScoreDatabaseAccessor,
    ScoreLogDatabaseAccessor, score_trophies,
};

const LR2_MIGRATION: &str = "score-lunaticrave2.db:v1";
const JUDGMENT_COLUMNS: [&str; 12] = [
    "epg", "lpg", "egr", "lgr", "egd", "lgd", "ebd", "lbd", "epr", "lpr", "ems", "lms",
];

/// Coordinates the standard score accessors across attached, rule-specific `SQLite` files.
pub(crate) struct RuleScoreStore {
    score_path: PathBuf,
    best_log_path: PathBuf,
    history_path: PathBuf,
}

impl RuleScoreStore {
    pub fn new(profile: &Path, suffix: &str) -> rusqlite::Result<Self> {
        let store = Self {
            score_path: profile.join(format!("score{suffix}.db")),
            best_log_path: profile.join(format!("scorelog{suffix}.db")),
            history_path: profile.join(format!("scoredatalog{suffix}.db")),
        };
        ScoreDatabaseAccessor::new(&store.score_path).create_table();
        ScoreLogDatabaseAccessor::new(&store.best_log_path);
        ScoreDataLogDatabaseAccessor::new(&store.history_path).create_attempt_columns()?;
        store.open()?.execute(
            "CREATE TABLE IF NOT EXISTS native_score (
                sha256 TEXT NOT NULL, mode INTEGER NOT NULL, native_score INTEGER NOT NULL,
                native_max_score INTEGER NOT NULL, PRIMARY KEY (sha256, mode))",
            [],
        )?;
        Ok(store)
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let connection = Connection::open(&self.score_path)?;
        connection.busy_timeout(Duration::from_secs(1))?;
        Ok(connection)
    }

    pub fn read_best(&self, sha256: &str, mode: i32) -> rusqlite::Result<Option<ScoreData>> {
        read_best(&self.open()?, sha256, mode)
    }

    pub fn write(&self, attempt: &ScoreAttempt, allowed: bool) -> rusqlite::Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.in_transaction(None, |connection| save(connection, attempt, allowed, now))
    }

    pub fn import_legacy_lr2(&self, legacy: &Path) -> rusqlite::Result<()> {
        if !legacy.exists() {
            return Ok(());
        }
        self.in_transaction(Some(legacy), |connection| {
            connection.execute(
                "CREATE TABLE IF NOT EXISTS main.score_store_migration (id TEXT PRIMARY KEY)",
                [],
            )?;
            let is_new = connection.execute(
                "INSERT OR IGNORE INTO main.score_store_migration VALUES (?)",
                [LR2_MIGRATION],
            )?;
            if is_new == 0 {
                return Ok(());
            }
            // The old database wrote the history and aggregate together. Replaying eligible rows
            // in order reconstructs the aggregate and also provides the new best-update log.
            let mut statement =
                connection.prepare("SELECT * FROM legacy.play_history ORDER BY id")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let allowed = row.get::<_, i32>("best_eligible")? != 0;
                save(
                    connection,
                    &legacy_attempt(row)?,
                    allowed,
                    row.get("played_at")?,
                )?;
            }
            Ok(())
        })
    }

    fn in_transaction(
        &self,
        legacy: Option<&Path>,
        action: impl FnOnce(&Connection) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<()> {
        let mut connection = self.open()?;
        let attached = [
            ("bestlog", &self.best_log_path),
            ("history", &self.history_path),
        ];
        for (schema, path) in attached {
            let sql = format!("ATTACH DATABASE ? AS {schema}");
            connection.execute(&sql, [path.to_string_lossy()])?;
        }
        if let Some(legacy) = legacy {
            connection.execute("ATTACH DATABASE ? AS legacy", [read_only_uri(legacy)])?;
        }
        // SQLite only guarantees an atomic commit across files with a disk-backed main
        // database and rollback journals, not WAL.
        for schema in ["main", "bestlog", "history"] {
            let sql = format!("PRAGMA {schema}.journal_mode=DELETE");
            let mode: String = connection.query_row(&sql, [], |row| row.get(0))?;
            if !mode.eq_ignore_ascii_case("delete") {
                return Err(failure(&format!(
                    "Could not enable rollback journal for {schema}"
                )));
            }
            connection.execute_batch(&format!("PRAGMA {schema}.synchronous=FULL"))?;
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        action(&transaction)?;
        transaction.commit()
    }
}

fn failure(message: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(message.into())
}

/// SQLite の URI。`%`, `?`, `#` などを含むパスも開ける
fn read_only_uri(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let path = path.to_string_lossy().replace('\\', "/");
    let encoded: String = path
        .bytes()
        .map(|byte| match byte {
            b'/' | b':' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
            _ if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect();
    let root = if encoded.starts_with('/') { "" } else { "/" };
    format!("file://{root}{encoded}?mode=ro")
}

fn read_best(
    connection: &Connection,
    sha256: &str,
    mode: i32,
) -> rusqlite::Result<Option<ScoreData>> {
    let Some(mut best) = read_score(connection, sha256, mode)? else {
        return Ok(None);
    };
    let native = connection
        .query_row(
            "SELECT native_score, native_max_score FROM native_score WHERE sha256 = ? AND mode = ?",
            params![best.sha256, best.mode],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((score, maximum)) = native {
        best.native_score = score;
        best.native_max_score = maximum;
    }
    Ok(Some(best))
}

fn legacy_attempt(row: &Row) -> rusqlite::Result<ScoreAttempt> {
    let invalid = || failure("Invalid entry in legacy LR2 history");
    let mut judge_counts = [0; 12];
    for (count, column) in judge_counts.iter_mut().zip(JUDGMENT_COLUMNS) {
        *count = row.get::<_, Option<i32>>(column)?.unwrap_or(0);
    }
    let outcome: Option<String> = row.get("outcome")?;
    let outcome = outcome.and_then(|name| ScoreOutcome::from_name(&name));
    let attempt = ScoreAttempt {
        sha256: row
            .get::<_, Option<String>>("sha256")?
            .ok_or_else(invalid)?,
        mode: row.get("mode")?,
        outcome: outcome.ok_or_else(invalid)?,
        notes: row.get("notes")?,
        passed: row.get("passed")?,
        combo: row.get("combo")?,
        minbp: row.get("minbp")?,
        clear: ClearType::from_id(row.get("clear")?),
        gauge: row.get("gauge")?,
        gauge_value: row.get::<_, f64>("gauge_value")? as f32,
        judge_counts,
        native_score: -1,
        native_max_score: -1,
        metadata: None,
    };
    if attempt.is_valid() {
        Ok(attempt)
    } else {
        Err(invalid())
    }
}

fn save(
    connection: &Connection,
    attempt: &ScoreAttempt,
    allowed: bool,
    date: i64,
) -> rusqlite::Result<()> {
    if !attempt.is_valid() {
        return Err(failure("Invalid score identity"));
    }
    let eligible = allowed && attempt.can_update_best();
    let mut score = attempt.to_score_data(None);
    score.date = date;
    if eligible {
        let best = read_best(connection, &score.sha256, score.mode)?;
        let mut best = best.unwrap_or_else(|| ScoreData::unplayed(&score.sha256, score.mode));
        let difference = update_score(&mut best, &score, &score.sha256, true);
        let trophies = score_trophies::for_attempt(&score);
        best.trophy = score_trophies::merge(&best.trophy, &trophies);
        score.trophy = score_trophies::merge("", &trophies);
        best.playcount += 1;
        if score.clear > ClearType::Failed.id() {
            best.clearcount += 1;
        }
        best.date = best.date.max(date);
        best.scorehash = score_hash(&best);
        write_score(connection, &best)?;
        if best.native_score >= 0 {
            connection.execute(
                "INSERT OR REPLACE INTO main.native_score VALUES (?, ?, ?, ?)",
                params![
                    best.sha256,
                    best.mode,
                    best.native_score,
                    best.native_max_score
                ],
            )?;
        }
        if let Some(mut difference) = difference {
            difference.date = date;
            difference.mode = score.mode;
            write_score_log(connection, "bestlog", &difference)?;
        }
        score.playcount = best.playcount;
        score.clearcount = best.clearcount;
    }
    score.scorehash = score_hash(&score);
    write_attempt_log(connection, "history", &score, attempt, eligible)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_history_rolls_back_every_file() {
        let directory = tempfile::tempdir().unwrap();
        // 特殊文字を含むパスでも開ける / paths may contain characters with a meaning in URIs
        let profile = directory.path().join("a b%20?#あ");
        std::fs::create_dir(&profile).unwrap();
        let legacy = profile.join("score-lunaticrave2.db");
        let hash = "1".repeat(64);
        let counts = JUDGMENT_COLUMNS
            .map(|column| format!("{column} INTEGER"))
            .join(",");
        Connection::open(&legacy)
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE play_history (id INTEGER PRIMARY KEY, sha256 TEXT, mode INTEGER,
                    outcome TEXT, played_at INTEGER, best_eligible INTEGER, notes INTEGER,
                    passed INTEGER, combo INTEGER, minbp INTEGER, clear INTEGER, gauge INTEGER,
                    gauge_value REAL, {counts});
                 INSERT INTO play_history (sha256, mode, outcome, played_at, best_eligible, notes,
                    passed, combo, minbp, clear, gauge, gauge_value, epg)
                 VALUES ('{hash}', 0, 'FINISHED', 10, 1, 250, 200, 110, 5, 5, 2, 80, 90),
                        ('{hash}', 0, 'INTERRUPTED', 11, 0, 250, 200, 120, 1, 1, 2, 80, 120);"
            ))
            .unwrap();

        let store = RuleScoreStore::new(&profile, "_lr2").unwrap();
        let count = |path: &Path, table: &str| -> i64 {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            let connection = Connection::open(path).unwrap();
            connection.query_row(&sql, [], |row| row.get(0)).unwrap()
        };
        let counts = || {
            (
                count(&store.score_path, "score"),
                count(&store.best_log_path, "scorelog"),
                count(&store.history_path, "scoredatalog"),
            )
        };
        let history = Connection::open(&store.history_path).unwrap();
        history
            .execute_batch(
                "CREATE TRIGGER reject BEFORE INSERT ON scoredatalog WHEN NEW.epg = 120
                 BEGIN SELECT RAISE(ABORT, 'injected failure'); END",
            )
            .unwrap();
        let error = store.import_legacy_lr2(&legacy).unwrap_err();
        assert!(error.to_string().contains("injected failure"));
        assert_eq!(counts(), (0, 0, 0));

        history.execute_batch("DROP TRIGGER reject").unwrap();
        for _ in 0..2 {
            store.import_legacy_lr2(&legacy).unwrap();
            assert_eq!(counts(), (1, 1, 2));
        }
        let best = store.read_best(&hash, 0).unwrap().unwrap();
        assert_eq!((best.exscore(), best.playcount), (180, 1));
    }
}

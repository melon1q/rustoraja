use std::path::Path;

use rusqlite::{Connection, params};

use crate::ScoreData;
use crate::play_data_accessor::ScoreAttempt;
use crate::score_database_accessor::SCORE_COLUMNS;
use crate::sqlite_database_accessor::{
    Column, Database, Table, insert, migrate_legacy_primary_key, validate,
};

const TABLE_NAME: &str = "scoredatalog";

const SCORE_DATA_LOG: Table = Table {
    name: TABLE_NAME,
    columns: &SCORE_COLUMNS,
};

const METADATA: Table = Table {
    name: TABLE_NAME,
    columns: &[
        Column::integer("playtime"),
        Column::integer("total_duration"),
        Column::integer("assist"),
        Column::text("device_type"),
        Column::text("judge_algorithm"),
        Column::text("scoring_rule"),
        Column::text("skin"),
        Column::text("replay_file"),
    ],
};

const ATTEMPT: Table = Table {
    name: TABLE_NAME,
    columns: &[
        Column::text("outcome"),
        Column::integer("best_eligible"),
        Column::integer("passed"),
        Column::integer("gauge"),
        Column::real("gauge_value"),
        Column::integer("native_score"),
        Column::integer("native_max_score"),
    ],
};

/// スコアデータログデータベースアクセサ
pub struct ScoreDataLogDatabaseAccessor {
    database: Database,
}

impl ScoreDataLogDatabaseAccessor {
    pub fn new(path: &Path) -> Self {
        let database = Database::new(path);
        let prepare = database.run(|connection| {
            migrate_legacy_primary_key(connection, &SCORE_DATA_LOG)?;
            validate(connection, &[SCORE_DATA_LOG, METADATA])
        });
        if let Err(error) = prepare {
            log::error!("スコアデータログデータベース初期化中の例外:{error}");
        }
        Self { database }
    }

    pub fn set_score_data_log(&self, scores: &[ScoreData]) {
        let set = self.database.transaction(|connection| {
            for score in scores {
                insert(connection, None, &SCORE_DATA_LOG, score)?;
                write_metadata(connection, "main", score)?;
            }
            Ok(())
        });
        if let Err(error) = set {
            log::error!("スコア更新時の例外:{error}");
        }
    }

    pub(crate) fn create_attempt_columns(&self) -> rusqlite::Result<()> {
        self.database
            .run(|connection| validate(connection, &[ATTEMPT]))
    }
}

pub(crate) fn write_attempt_log(
    connection: &Connection,
    schema: &str,
    score: &ScoreData,
    attempt: &ScoreAttempt,
    eligible: bool,
) -> rusqlite::Result<()> {
    insert(connection, Some(schema), &SCORE_DATA_LOG, score)?;
    write_metadata(connection, schema, score)?;
    let sql = format!(
        "UPDATE {schema}.{TABLE_NAME} SET outcome = ?, best_eligible = ?, passed = ?, gauge = ?, \
         gauge_value = ?, native_score = ?, native_max_score = ? WHERE rowid = last_insert_rowid()"
    );
    connection.execute(
        &sql,
        params![
            attempt.outcome.name(),
            eligible,
            attempt.passed,
            attempt.gauge,
            attempt.gauge_value,
            attempt.native_score,
            attempt.native_max_score,
        ],
    )?;
    Ok(())
}

fn write_metadata(
    connection: &Connection,
    schema: &str,
    score: &ScoreData,
) -> rusqlite::Result<()> {
    let sql = format!(
        "UPDATE {schema}.{TABLE_NAME} SET playtime = ?, total_duration = ?, assist = ?, \
         device_type = ?, judge_algorithm = ?, scoring_rule = ?, skin = ?, replay_file = ? \
         WHERE rowid = last_insert_rowid()"
    );
    connection.execute(
        &sql,
        params![
            score.playtime.unwrap_or(-1),
            score.total_duration,
            score.assist,
            score.device_type.map(|device| device.name()),
            score.judge_algorithm.map(|algorithm| algorithm.name()),
            score.rule.map(|rule| rule.name()),
            score.skin,
            score.replay_file,
        ],
    )?;
    Ok(())
}

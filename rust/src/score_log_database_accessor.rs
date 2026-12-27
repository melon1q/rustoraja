use std::path::Path;

use rusqlite::Connection;

use crate::sqlite_database_accessor::{
    Column, Database, Table, insert, migrate_legacy_primary_key, record, validate,
};
use crate::{ClearType, Validatable};

const SCORE_LOG: Table = Table {
    name: "scorelog",
    columns: &[
        Column::text("sha256").not_null(),
        Column::integer("mode"),
        Column::integer("clear"),
        Column::integer("oldclear"),
        Column::integer("score"),
        Column::integer("oldscore"),
        Column::integer("combo"),
        Column::integer("oldcombo"),
        Column::integer("minbp"),
        Column::integer("oldminbp"),
        Column::integer("avgjudge")
            .not_null()
            .default("9223372036854775807"),
        Column::integer("oldavgjudge")
            .not_null()
            .default("9223372036854775807"),
        Column::integer("date"),
    ],
};

/// スコアログ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreLog {
    /// 譜面ハッシュ(SHA256)。更新がなければ `None`
    pub sha256: Option<String>,
    /// LNモード
    pub mode: i32,
    /// 新クリアランプ
    pub clear: i32,
    /// 旧クリアランプ
    pub oldclear: i32,
    /// 新スコア
    pub score: i32,
    /// 旧スコア
    pub oldscore: i32,
    /// 新コンボ
    pub combo: i32,
    /// 旧コンボ
    pub oldcombo: i32,
    /// 新ミスカウント
    pub minbp: i32,
    /// 旧ミスカウント
    pub oldminbp: i32,
    /// 平均判定時間
    pub avgjudge: i64,
    /// 旧平均判定時間
    pub oldavgjudge: i64,
    /// スコア最終更新日時(unixtime, 秒単位)
    pub date: i64,
}

impl Default for ScoreLog {
    fn default() -> Self {
        Self {
            sha256: None,
            mode: 0,
            clear: 0,
            oldclear: 0,
            score: 0,
            oldscore: 0,
            combo: 0,
            oldcombo: 0,
            minbp: 0,
            oldminbp: 0,
            avgjudge: i64::MAX,
            oldavgjudge: i64::MAX,
            date: 0,
        }
    }
}

record!(ScoreLog {
    "sha256" => sha256,
    "mode" => mode,
    "clear" => clear,
    "oldclear" => oldclear,
    "score" => score,
    "oldscore" => oldscore,
    "combo" => combo,
    "oldcombo" => oldcombo,
    "minbp" => minbp,
    "oldminbp" => oldminbp,
    "avgjudge" => avgjudge,
    "oldavgjudge" => oldavgjudge,
    "date" => date,
});

impl Validatable for ScoreLog {
    fn validate(&mut self) -> bool {
        self.mode >= 0
            && (0..=ClearType::Max as i32).contains(&self.clear)
            && (0..=self.clear).contains(&self.oldclear)
            && self.score >= 0
            && self.oldscore <= self.score
            && self.combo >= 0
            && self.oldcombo <= self.combo
            && self.minbp >= 0
            && self.oldminbp >= self.minbp
            && self.avgjudge >= 0
            && self.oldavgjudge >= self.avgjudge
            && self.date >= 0
    }
}

/// スコアログデータベースアクセサ
pub struct ScoreLogDatabaseAccessor {
    database: Database,
}

impl ScoreLogDatabaseAccessor {
    pub fn new(path: &Path) -> Self {
        let database = Database::new(path);
        let prepare = database.run(|connection| {
            migrate_legacy_primary_key(connection, &SCORE_LOG)?;
            validate(connection, &[SCORE_LOG])
        });
        if let Err(error) = prepare {
            log::error!("スコアログデータベース初期化中の例外:{error}");
        }
        Self { database }
    }

    pub fn set_score_log(&self, log: &ScoreLog) {
        let set = self
            .database
            .run(|connection| insert(connection, None, &SCORE_LOG, log));
        if let Err(error) = set {
            log::error!("スコアログ更新時の例外:{error}");
        }
    }
}

pub(crate) fn write_score_log(
    connection: &Connection,
    schema: &str,
    log: &ScoreLog,
) -> rusqlite::Result<()> {
    insert(connection, Some(schema), &SCORE_LOG, log)
}

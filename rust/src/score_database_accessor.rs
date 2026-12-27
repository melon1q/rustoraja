use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::Path;

use chrono::{Local, NaiveTime, TimeZone};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::song::SongData;
use crate::sqlite_database_accessor::{
    Column, Database, Table, insert, is_hex_hash, query, query_by_hashes, quote_hashes, record,
    validate,
};
use crate::{PlayerData, PlayerInformation, ScoreData, remove_invalid_elements};

const INFO: Table = Table {
    name: "info",
    columns: &[
        Column::text("id").not_null().primary_key(),
        Column::text("name").not_null(),
        Column::text("rank"),
        Column::integer("syncRevision").default("-1"),
    ],
};

const PLAYER: Table = Table {
    name: "player",
    columns: &[
        Column::integer("date").primary_key(),
        Column::integer("playcount"),
        Column::integer("clear"),
        Column::integer("epg"),
        Column::integer("lpg"),
        Column::integer("egr"),
        Column::integer("lgr"),
        Column::integer("egd"),
        Column::integer("lgd"),
        Column::integer("ebd"),
        Column::integer("lbd"),
        Column::integer("epr"),
        Column::integer("lpr"),
        Column::integer("ems"),
        Column::integer("lms"),
        Column::integer("playtime"),
        Column::integer("maxcombo"),
    ],
};

/// 日毎・レーン毎の打鍵数。side は 1P/2P 側、skin_offset は KEYON タイマーと同じ番号
///
/// Presses per day and lane: side is the 1P/2P side, skin_offset numbers lanes as the KEYON timers do
const KEYPRESS: Table = Table {
    name: "keypress",
    columns: &[
        Column::integer("date").not_null().primary_key(),
        Column::integer("side").not_null().primary_key(),
        Column::integer("skin_offset").not_null().primary_key(),
        Column::integer("count").not_null().default("0"),
    ],
};

const SCORE: Table = Table {
    name: "score",
    columns: &{
        let mut columns = SCORE_COLUMNS;
        columns[0] = columns[0].primary_key();
        columns[1] = columns[1].primary_key();
        columns
    },
};

/// score テーブルと scoredatalog テーブルに共通のカラム
pub(crate) const SCORE_COLUMNS: [Column; 29] = [
    Column::text("sha256").not_null(),
    Column::integer("mode"),
    Column::integer("clear"),
    Column::integer("epg"),
    Column::integer("lpg"),
    Column::integer("egr"),
    Column::integer("lgr"),
    Column::integer("egd"),
    Column::integer("lgd"),
    Column::integer("ebd"),
    Column::integer("lbd"),
    Column::integer("epr"),
    Column::integer("lpr"),
    Column::integer("ems"),
    Column::integer("lms"),
    Column::integer("notes"),
    Column::integer("combo"),
    Column::integer("minbp"),
    Column::integer("avgjudge").not_null().default("2147483647"),
    Column::integer("playcount"),
    Column::integer("clearcount"),
    Column::text("trophy"),
    Column::text("ghost"),
    Column::integer("option"),
    Column::integer("seed"),
    Column::integer("random"),
    Column::integer("date"),
    Column::integer("state"),
    Column::text("scorehash"),
];

record!(PlayerInformation {
    "id" => id,
    "name" => name,
    "rank" => rank,
    "syncrevision" => sync_revision,
});

record!(PlayerData {
    "date" => date,
    "playcount" => playcount,
    "clear" => clear,
    "epg" => epg,
    "lpg" => lpg,
    "egr" => egr,
    "lgr" => lgr,
    "egd" => egd,
    "lgd" => lgd,
    "ebd" => ebd,
    "lbd" => lbd,
    "epr" => epr,
    "lpr" => lpr,
    "ems" => ems,
    "lms" => lms,
    "playtime" => playtime,
    "maxcombo" => maxcombo,
});

record!(ScoreData {
    "sha256" => sha256,
    "mode" => mode,
    "clear" => clear,
    "epg" => early[0],
    "lpg" => late[0],
    "egr" => early[1],
    "lgr" => late[1],
    "egd" => early[2],
    "lgd" => late[2],
    "ebd" => early[3],
    "lbd" => late[3],
    "epr" => early[4],
    "lpr" => late[4],
    "ems" => early[5],
    "lms" => late[5],
    "notes" => notes,
    "combo" => maxcombo,
    "minbp" => minbp,
    "avgjudge" => avgjudge,
    "playcount" => playcount,
    "clearcount" => clearcount,
    "trophy" => trophy,
    "ghost" => ghost,
    "option" => option,
    "seed" => seed,
    "random" => random,
    "date" => date,
    "state" => state,
    "scorehash" => scorehash,
});

/// 打鍵数の1件。 One key press count: a lane (side, skin offset) and its presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPressCount {
    pub side: i32,
    pub offset: i32,
    pub count: i64,
}

/// スコアデータベースアクセサ
pub struct ScoreDatabaseAccessor {
    database: Database,
}

impl ScoreDatabaseAccessor {
    pub fn new(path: &Path) -> Self {
        Self {
            database: Database::new(path),
        }
    }

    pub fn create_table(&self) {
        let create = self.database.run(|connection| {
            validate(connection, &[INFO, PLAYER, KEYPRESS, SCORE])?;
            if query_player_data(connection, 1)?.is_empty() {
                insert(connection, None, &PLAYER, &PlayerData::default())?;
            }
            Ok(())
        });
        if let Err(error) = create {
            log::error!("スコアデータベース初期化中の例外:{error}");
        }
    }

    pub fn information(&self) -> Option<PlayerInformation> {
        self.database
            .run(|connection| query(connection, "SELECT * FROM info", []))
            .unwrap_or_else(|error| {
                log::error!("スコア取得時の例外:{error}");
                Vec::new()
            })
            .into_iter()
            .next()
    }

    pub fn set_information(&self, information: &PlayerInformation) {
        let set = self.database.run(|connection| {
            connection.execute("DELETE FROM info", [])?;
            insert(connection, None, &INFO, information)
        });
        if let Err(error) = set {
            log::error!("スコア取得時の例外:{error}");
        }
    }

    pub fn score_data(&self, hash: &str, mode: i32) -> Option<ScoreData> {
        self.find_score_data(hash, mode).unwrap_or_else(|error| {
            log::error!("スコア取得時の例外:{error}");
            None
        })
    }

    /// スコアを取得する。読めなかったときは「スコアなし」と区別できるようエラーを返す。
    /// 読んだ値をもとに書き戻す処理は、必ずこちらを使う(`score_data` だとロック中に自己ベストを空で上書きしてしまう)。
    ///
    /// Reads a score, failing when it cannot be read so that this is not mistaken for "no score".
    /// Anything that writes back what it read must use this: with `score_data` a locked database
    /// replaced the best score with an empty one.
    pub fn find_score_data(&self, hash: &str, mode: i32) -> rusqlite::Result<Option<ScoreData>> {
        let scores: Vec<ScoreData> = self.database.run(|connection| {
            let sql = "SELECT * FROM score WHERE sha256 = ? AND mode = ?";
            query(connection, sql, params![hash, mode])
        })?;
        let scores = remove_invalid_elements(scores.into_iter().map(Some));
        // 同じクリアなら最初のもの
        Ok(scores.into_iter().rev().max_by_key(|score| score.clear))
    }

    pub fn last_played_ln_mode(&self, sha256: &str, fallback: i32) -> i32 {
        let sql = "SELECT mode FROM score
            WHERE sha256 = ? AND mode BETWEEN 0 AND 2 AND playcount > 0 AND date > 0
            ORDER BY date DESC, (mode = ?) DESC, mode LIMIT 1";
        self.database
            .run(|connection| {
                connection
                    .query_row(sql, params![sha256, fallback], |row| row.get(0))
                    .optional()
            })
            .unwrap_or_else(|error| {
                log::warn!("Failed to read the last played LN mode: {error}");
                None
            })
            .unwrap_or(fallback)
    }

    /// プレイヤースコアデータを取得する。未定義 LN のある譜面だけが `mode` ごとのスコアを持つ
    pub fn collect_score_data(
        &self,
        mut collect: impl FnMut(&SongData, Option<&ScoreData>),
        songs: &[impl Borrow<SongData>],
        mode: i32,
    ) {
        for (has_ln, mode) in [(true, mode), (false, 0)] {
            let songs = || {
                songs
                    .iter()
                    .map(Borrow::borrow)
                    .filter(move |song| song.has_undefined_long_note() == has_ln)
            };
            // 16 進以外は一致し得ない。SQL に入れずに「スコアなし」で返す。 / Cannot match; reported below as no score.
            let hashes: Vec<_> = songs()
                .map(SongData::sha256)
                .filter(|hash| is_hex_hash(hash))
                .collect();
            let scores = self.database.run(|connection| {
                query_by_hashes::<ScoreData>(connection, &hashes, |group| {
                    let hashes = quote_hashes(group.iter().copied());
                    format!("SELECT * FROM score WHERE sha256 IN ({hashes}) AND mode = {mode}")
                })
            });
            let scores = match scores {
                Ok(scores) => remove_invalid_elements(scores.into_iter().map(Some)),
                Err(error) => {
                    log::error!("スコア取得時の例外:{error}");
                    continue;
                }
            };
            // 最初に見つかったものを使う / the first match wins
            let mut by_sha256 = HashMap::with_capacity(scores.len());
            for score in &scores {
                by_sha256.entry(score.sha256.as_str()).or_insert(score);
            }
            for song in songs() {
                collect(song, by_sha256.get(song.sha256()).copied());
            }
        }
    }

    /// 条件に合うスコア。読めなければ `None`
    pub fn score_data_where(&self, condition: &str) -> Option<Vec<ScoreData>> {
        let sql = format!("SELECT * FROM score WHERE {condition}");
        match self.database.run(|connection| query(connection, &sql, [])) {
            Ok(scores) => Some(remove_invalid_elements(scores.into_iter().map(Some))),
            Err(error) => {
                log::error!("スコア取得時の例外:{error}");
                None
            }
        }
    }

    /// 保存できたら `true` / true if saved
    pub fn set_score_data(&self, scores: &[ScoreData]) -> bool {
        let set = self.database.transaction(|connection| {
            scores
                .iter()
                .try_for_each(|score| write_score(connection, score))
        });
        if let Err(error) = &set {
            log::error!("スコア更新時の例外:{error}");
        }
        set.is_ok()
    }

    /// 譜面ごとに、指定のカラムだけを書き換える
    pub fn update_score_data<'a>(
        &self,
        updates: impl IntoIterator<Item = (&'a str, Vec<(&'a str, Value)>)>,
    ) {
        let update = self.database.transaction(|connection| {
            for (hash, values) in updates {
                if values.is_empty() {
                    continue;
                }
                let columns: Vec<_> = values
                    .iter()
                    .map(|(column, _)| format!("{column} = ?"))
                    .collect();
                let sql = format!("UPDATE score SET {} WHERE sha256 = ?", columns.join(","));
                let values = values.into_iter().map(|(_, value)| value);
                let hash = Value::Text(hash.into());
                connection.execute(&sql, params_from_iter(values.chain([hash])))?;
            }
            Ok(())
        });
        if let Err(error) = update {
            log::error!("スコア更新時の例外:{error}");
        }
    }

    pub fn delete_score_data(&self, sha256: &str, mode: i32) {
        let sql = "DELETE FROM score WHERE sha256 = ? and mode = ?";
        let delete = self
            .database
            .run(|connection| connection.execute(sql, params![sha256, mode]));
        if let Err(error) = delete {
            log::error!("スコア更新時の例外:{error}");
        }
    }

    /// プレイヤーデータを取得する
    pub fn player_data(&self) -> Option<PlayerData> {
        self.recent_player_data(1).into_iter().next()
    }

    /// 新しい順のプレイヤーデータ。`count` が 0 ならすべて
    pub fn recent_player_data(&self, count: usize) -> Vec<PlayerData> {
        self.database
            .run(|connection| query_player_data(connection, count))
            .unwrap_or_else(|error| {
                log::error!("プレイヤーデータ取得時の例外:{error}");
                Vec::new()
            })
    }

    /// レーン毎の打鍵数を返す。 Returns the presses per lane.
    ///
    /// `date` はこの日だけを数える日付(unix秒)。`None` なら全期間 / the only day to count (unix
    /// seconds), or `None` for all time
    pub fn key_press_counts(&self, date: Option<i64>) -> Vec<KeyPressCount> {
        let filter = if date.is_some() {
            " WHERE date = ?"
        } else {
            ""
        };
        let sql = format!(
            "SELECT side, skin_offset, SUM([count]) FROM keypress{filter} GROUP BY side, skin_offset"
        );
        let counts = self.database.run(|connection| {
            connection
                .prepare(&sql)?
                .query_map(params_from_iter(date), |row| {
                    Ok(KeyPressCount {
                        side: row.get(0)?,
                        offset: row.get(1)?,
                        count: row.get(2)?,
                    })
                })?
                .collect()
        });
        counts.unwrap_or_else(|error| {
            log::error!("打鍵数取得時の例外:{error}");
            Vec::new()
        })
    }

    /// 指定日の打鍵数に加算する。 Adds presses to the given day's counts.
    pub fn add_key_press_counts(&self, date: i64, counts: &[KeyPressCount]) {
        if counts.is_empty() {
            return;
        }
        let sql = "INSERT INTO keypress (date, side, skin_offset, [count]) VALUES (?, ?, ?, ?) \
             ON CONFLICT(date, side, skin_offset) DO UPDATE SET [count] = [count] + excluded.[count]";
        let add = self.database.transaction(|connection| {
            let mut statement = connection.prepare(sql)?;
            for count in counts {
                statement.execute(params![date, count.side, count.offset, count.count])?;
            }
            Ok(())
        });
        if let Err(error) = add {
            log::error!("打鍵数更新時の例外:{error}");
        }
    }

    /// プレイヤーデータを今日の分として設定する
    pub fn set_player_data(&self, data: &mut PlayerData) {
        data.date = today();
        let set = self
            .database
            .transaction(|connection| insert(connection, None, &PLAYER, data));
        if let Err(error) = set {
            log::error!("スコア更新時の例外:{error}");
        }
    }
}

pub(crate) fn write_score(connection: &Connection, score: &ScoreData) -> rusqlite::Result<()> {
    insert(connection, None, &SCORE, score)
}

pub(crate) fn read_score(
    connection: &Connection,
    hash: &str,
    mode: i32,
) -> rusqlite::Result<Option<ScoreData>> {
    let sql = "SELECT * FROM main.score WHERE sha256 = ? AND mode = ?";
    let scores = query(connection, sql, params![hash, mode])?;
    Ok(scores.into_iter().next())
}

fn query_player_data(connection: &Connection, count: usize) -> rusqlite::Result<Vec<PlayerData>> {
    let limit = if count > 0 {
        format!(" limit {count}")
    } else {
        String::new()
    };
    let sql = format!("SELECT * FROM player ORDER BY date DESC{limit}");
    query(connection, &sql, [])
}

/// 今日の日付(ローカル時刻の0時、unix秒)。player テーブルと同じ区切り。
///
/// Today's date (local midnight in unix seconds), the same boundary the player table uses.
pub fn today() -> i64 {
    let now = Local::now();
    let midnight = now.date_naive().and_time(NaiveTime::MIN);
    // 夏時間で0時がない日は、その日の最初の時刻
    (0..24)
        .find_map(|hour| {
            Local
                .from_local_datetime(&(midnight + chrono::TimeDelta::hours(hour)))
                .earliest()
        })
        .unwrap_or(now)
        .timestamp()
}

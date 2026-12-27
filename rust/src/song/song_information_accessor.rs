use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;
use rusqlite::types::{Value, ValueRef};

use super::{SongData, SongInformation};
use crate::bms::model::BmsModel;
use crate::remove_invalid_elements;
use crate::sqlite_database_accessor::{
    Cell, Column, Database, Record, Table, insert, is_hex_hash, open, query, query_by_hashes,
    quote_hashes, validate,
};

const INFORMATION: Table = Table {
    name: "information",
    columns: &[
        Column::text("sha256").not_null().primary_key(),
        Column::integer("n"),
        Column::integer("ln"),
        Column::integer("s"),
        Column::integer("ls"),
        Column::real("total"),
        Column::real("density"),
        Column::real("peakdensity"),
        Column::real("enddensity"),
        Column::real("mainbpm"),
        Column::text("distribution"),
        Column::text("speedchange"),
        Column::text("lanenotes"),
    ],
};

impl Record for SongInformation {
    fn set(&mut self, column: &str, value: ValueRef) {
        let text = String::from_sql;
        match column {
            "sha256" => self.sha256 = text(value),
            "n" => self.n = Cell::from_sql(value),
            "ln" => self.ln = Cell::from_sql(value),
            "s" => self.s = Cell::from_sql(value),
            "ls" => self.ls = Cell::from_sql(value),
            "total" => self.total = Cell::from_sql(value),
            "density" => self.density = Cell::from_sql(value),
            "peakdensity" => self.peakdensity = Cell::from_sql(value),
            "enddensity" => self.enddensity = Cell::from_sql(value),
            "mainbpm" => self.mainbpm = Cell::from_sql(value),
            "distribution" => self.set_distribution(&text(value)),
            "speedchange" => self.set_speedchange(&text(value)),
            "lanenotes" => self.set_lanenotes(&text(value)),
            _ => {}
        }
    }

    fn get(&self, column: &str) -> Value {
        let text = |text: &str| Value::Text(text.into());
        match column {
            "sha256" => text(&self.sha256),
            "n" => self.n.to_sql(),
            "ln" => self.ln.to_sql(),
            "s" => self.s.to_sql(),
            "ls" => self.ls.to_sql(),
            "total" => self.total.to_sql(),
            "density" => self.density.to_sql(),
            "peakdensity" => self.peakdensity.to_sql(),
            "enddensity" => self.enddensity.to_sql(),
            "mainbpm" => self.mainbpm.to_sql(),
            "distribution" => text(self.distribution()),
            "speedchange" => text(self.speedchange()),
            "lanenotes" => text(self.lanenotes()),
            _ => Value::Null,
        }
    }
}

/// 楽曲情報データベースへのアクセスクラス
pub struct SongInformationAccessor {
    path: PathBuf,
    database: Database,
    /// 更新中のトランザクションを持つ接続
    update: Mutex<Option<Connection>>,
}

fn warn_unreadable(error: &rusqlite::Error) {
    log::warn!("楽曲情報データベース読み込み失敗 : {error}");
}

impl SongInformationAccessor {
    pub fn new(path: &Path) -> Self {
        let accessor = Self {
            path: path.into(),
            database: Database::new(path),
            update: Mutex::new(None),
        };
        let created = accessor
            .database
            .run(|connection| validate(connection, &[INFORMATION]));
        if let Err(error) = created {
            log::error!("楽曲データベース初期化中の例外:{error}");
        }
        accessor
    }

    pub fn informations_where(&self, condition: &str) -> Vec<SongInformation> {
        let sql = format!("SELECT * FROM information WHERE {condition}");
        let informations = self
            .database
            .run(|connection| query(connection, &sql, []))
            .unwrap_or_else(|error| {
                warn_unreadable(&error);
                Vec::new()
            });
        remove_invalid_elements(informations.into_iter().map(Some))
    }

    pub fn information(&self, sha256: &str) -> Option<SongInformation> {
        let sql = "SELECT * FROM information WHERE sha256 = ?";
        let informations = self
            .database
            .run(|connection| query(connection, sql, [sha256]))
            .unwrap_or_else(|error| {
                warn_unreadable(&error);
                Vec::new()
            });
        remove_invalid_elements(informations.into_iter().map(Some))
            .into_iter()
            .next()
    }

    /// 見つかった曲に楽曲情報を設定する
    pub fn set_information_of(&self, songs: &mut [SongData]) {
        let hashes: Vec<_> = songs
            .iter()
            .map(SongData::sha256)
            .filter(|hash| is_hex_hash(hash))
            .collect();
        let informations = self.database.run(|connection| {
            query_by_hashes::<SongInformation>(connection, &hashes, |group| {
                let hashes = quote_hashes(group.iter().copied());
                format!("SELECT * FROM information WHERE sha256 IN ({hashes})")
            })
        });
        let informations = match informations {
            Ok(informations) => remove_invalid_elements(informations.into_iter().map(Some)),
            Err(error) => return warn_unreadable(&error),
        };
        // 曲ごとに一覧を先頭から探すと、数万曲では曲数の二乗の比較になる。
        // Scanning the list for every song would take songs x songs comparisons for large lists.
        let mut by_sha256 = HashMap::with_capacity(informations.len());
        for information in &informations {
            by_sha256
                .entry(information.sha256.as_str())
                .or_insert(information);
        }
        for song in songs {
            if let Some(&information) = by_sha256.get(song.sha256()) {
                song.information = Some(information.clone());
            }
        }
    }

    fn current_update(&self) -> MutexGuard<'_, Option<Connection>> {
        self.update.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 更新を始める。`end_update` まで、他からは更新前の内容が見える
    pub fn start_update(&self) -> bool {
        let start = || {
            let connection = open(&self.path)?;
            connection.execute_batch("BEGIN")?;
            Ok::<_, rusqlite::Error>(connection)
        };
        match start() {
            Ok(connection) => {
                *self.current_update() = Some(connection);
                true
            }
            Err(error) => {
                *self.current_update() = None;
                log::warn!("楽曲情報データベース更新を開始できません : {error}");
                false
            }
        }
    }

    pub fn update(&self, information: &SongInformation) {
        if let Some(connection) = &*self.current_update()
            && let Err(error) = insert(connection, None, &INFORMATION, information)
        {
            let hash = &information.sha256;
            log::warn!("楽曲情報の更新をスキップしました : {hash} : {error}");
        }
    }

    pub fn update_model(&self, model: &BmsModel) {
        match SongInformation::new(model) {
            Ok(information) => self.update(&information),
            Err(error) => {
                let path = model.path();
                log::warn!("楽曲情報の更新をスキップしました : {path:?} : {error}");
            }
        }
    }

    pub fn end_update(&self) {
        if let Some(connection) = self.current_update().take()
            && let Err(error) = connection.execute_batch("COMMIT")
        {
            log::warn!("楽曲情報データベース更新の確定に失敗しました : {error}");
        }
    }
}

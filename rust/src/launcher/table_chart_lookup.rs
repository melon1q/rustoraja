use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use log::warn;
use rusqlite::{Connection, OpenFlags, ToSql, params_from_iter};

use crate::is_hex_hash;
use crate::song::SongData;
use crate::sqlite_database_accessor::query;

/// SQLite に一度に渡すハッシュの数
const BATCH: usize = 500;

/// The editor can query charts without migrating or updating either game database.
#[derive(Debug)]
pub struct TableChartLookup {
    path: PathBuf,
}

/// The SHA-256, or the MD5 if there is none, in lower case
pub fn chart_hash(song: &SongData) -> Option<String> {
    if song.sha256().is_empty() {
        normalized_hash(&song.md5, 32)
    } else {
        normalized_hash(song.sha256(), 64)
    }
}

fn normalized_hash(hash: &str, length: usize) -> Option<String> {
    (hash.len() == length && is_hex_hash(hash)).then(|| hash.to_ascii_lowercase())
}

impl TableChartLookup {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn by_hash(&self, hash: &str) -> Vec<SongData> {
        let column = match hash.len() {
            32 => "md5",
            64 => "sha256",
            _ => return Vec::new(),
        };
        if !is_hex_hash(hash) {
            return Vec::new();
        }
        self.find(&format!("SELECT * FROM song WHERE {column} = ?"), [hash])
    }

    pub fn by_text(&self, text: &str) -> Vec<SongData> {
        let sql = "SELECT * FROM song \
             WHERE rtrim(title||' '||subtitle||' '||artist||' '||subartist||' '||genre) LIKE ? \
             GROUP BY sha256";
        self.find(sql, [format!("%{text}%")])
    }

    pub fn by_hashes<'a>(
        &self,
        hashes: impl Iterator<Item = &'a str> + Clone,
    ) -> HashMap<String, SongData> {
        let mut found = HashMap::new();
        for (column, length) in [("sha256", 64), ("md5", 32)] {
            let keys = hashes.clone().filter(|hash| hash.len() == length);
            for batch in keys.collect::<Vec<_>>().chunks(BATCH) {
                let placeholders = vec!["?"; batch.len()].join(",");
                let sql = format!("SELECT * FROM song WHERE {column} IN ({placeholders})");
                for song in self.find(&sql, batch) {
                    let hash = if length == 64 {
                        song.sha256()
                    } else {
                        &song.md5
                    };
                    if let Some(key) = normalized_hash(hash, length) {
                        found.entry(key).or_insert(song);
                    }
                }
            }
        }
        found
    }

    fn find<P: ToSql>(&self, sql: &str, parameters: impl IntoIterator<Item = P>) -> Vec<SongData> {
        let find = || {
            let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
            let connection = Connection::open_with_flags(&self.path, flags)?;
            connection.busy_timeout(Duration::from_millis(250))?;
            query(&connection, sql, params_from_iter(parameters))
        };
        find().unwrap_or_else(|error: rusqlite::Error| {
            warn!("Table editor chart search failed: {error}");
            Vec::new()
        })
    }
}

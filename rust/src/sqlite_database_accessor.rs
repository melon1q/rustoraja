//! SQLiteデータベースアクセスの共通部分

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, Params, Row, params_from_iter};

use crate::java_text::double_to_string;

/// 1 つの SQL に入れるハッシュの数。SQLite は 1,000,000 バイトを超える SQL を拒否する(SHA-256 で約 14,900 件)。
///
/// Hashes per statement. SQLite rejects statements over 1,000,000 bytes (about 14,900 SHA-256 values).
pub(crate) const MAX_HASHES_PER_QUERY: usize = 5000;

/// 他の接続の書き込みを待つ時間
const BUSY_TIMEOUT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 3000 });

/// ファイルとその接続。最初に使うときに開くので、開けないときは使うたびにエラーになる
pub(crate) struct Database {
    path: PathBuf,
    connection: Mutex<Option<Connection>>,
}

impl Database {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.into(),
            connection: Mutex::new(None),
        }
    }

    pub fn run<T>(
        &self,
        action: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let mut connection = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let connection = match &mut *connection {
            Some(connection) => connection,
            none => none.insert(open(&self.path)?),
        };
        action(connection)
    }

    /// 1つのトランザクションで実行する。エラーなら何も書かれない
    pub fn transaction<T>(
        &self,
        action: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        self.run(|connection| {
            let transaction = connection.transaction()?;
            let result = action(&transaction)?;
            transaction.commit()?;
            Ok(result)
        })
    }
}

pub(crate) fn open(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.pragma_update(None, "synchronous", "OFF")?;
    Ok(connection)
}

/// SQLiteテーブル
#[derive(Debug, Clone, Copy)]
pub(crate) struct Table {
    pub name: &'static str,
    pub columns: &'static [Column],
}

/// SQLiteカラム
#[derive(Debug, Clone, Copy)]
pub(crate) struct Column {
    pub name: &'static str,
    /// 値の型式
    pub kind: &'static str,
    pub not_null: bool,
    pub primary_key: bool,
    pub default: Option<&'static str>,
}

impl Column {
    pub const fn new(name: &'static str, kind: &'static str) -> Self {
        Self {
            name,
            kind,
            not_null: false,
            primary_key: false,
            default: None,
        }
    }

    pub const fn text(name: &'static str) -> Self {
        Self::new(name, "TEXT")
    }

    pub const fn integer(name: &'static str) -> Self {
        Self::new(name, "INTEGER")
    }

    pub const fn real(name: &'static str) -> Self {
        Self::new(name, "REAL")
    }

    pub const fn not_null(self) -> Self {
        Self {
            not_null: true,
            ..self
        }
    }

    pub const fn primary_key(self) -> Self {
        Self {
            primary_key: true,
            ..self
        }
    }

    pub const fn default(self, value: &'static str) -> Self {
        Self {
            default: Some(value),
            ..self
        }
    }

    fn definition(&self) -> String {
        let not_null = if self.not_null { " NOT NULL" } else { "" };
        let default = self
            .default
            .map_or(String::new(), |value| format!(" DEFAULT {value}"));
        format!("[{}] {}{not_null}{default}", self.name, self.kind)
    }
}

/// 指定のカラムを持つテーブルを作成する。 テーブルやカラムが存在しない場合、作成する。
pub(crate) fn validate(connection: &Connection, tables: &[Table]) -> rusqlite::Result<()> {
    for table in tables {
        if !exists_table(connection, table.name)? {
            let mut definitions: Vec<_> = table.columns.iter().map(Column::definition).collect();
            let keys: Vec<_> = table
                .columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name)
                .collect();
            if !keys.is_empty() {
                definitions.push(format!("PRIMARY KEY({})", keys.join(",")));
            }
            let sql = format!("CREATE TABLE [{}] ({});", table.name, definitions.join(","));
            connection.execute(&sql, [])?;
        }
        let existing = table_info(connection, table.name)?;
        for column in table.columns {
            if !existing.iter().any(|(name, _)| name == column.name) {
                let sql = format!(
                    "ALTER TABLE {} ADD COLUMN {}",
                    table.name,
                    column.definition()
                );
                connection.execute(&sql, [])?;
            }
        }
    }
    Ok(())
}

pub(crate) fn exists_table(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
    connection
        .prepare_cached("SELECT * FROM sqlite_master WHERE name = ? and type='table';")?
        .exists([name])
}

/// テーブルのカラムの名前と、主キーの中での順番(1から。主キーでなければ0)
pub(crate) fn table_info(
    connection: &Connection,
    name: &str,
) -> rusqlite::Result<Vec<(String, i32)>> {
    connection
        .prepare(&format!("PRAGMA table_info('{name}');"))?
        .query_map([], |row| Ok((row.get("name")?, row.get("pk")?)))?
        .collect()
}

/// 主キーを持つ以前のログのテーブルを、主キーのないテーブルに移し替える
pub(crate) fn migrate_legacy_primary_key(
    connection: &Connection,
    table: &Table,
) -> rusqlite::Result<()> {
    let name = table.name;
    if !exists_table(connection, name)?
        || !table_info(connection, name)?
            .iter()
            .any(|&(_, key)| key == 1)
    {
        return Ok(());
    }
    let legacy = format!("{name}_legacy_pk_{}", chrono::Utc::now().timestamp_millis());
    log::info!("{name}.dbの旧PRIMARY KEYを解除します : {legacy}");
    connection.execute(&format!("ALTER TABLE {name} RENAME TO {legacy}"), [])?;
    validate(connection, &[*table])?;
    let existing = table_info(connection, &legacy)?;
    let columns: Vec<_> = table
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|column| existing.iter().any(|(name, _)| name == column))
        .collect();
    if !columns.is_empty() {
        let columns = columns.join(",");
        let sql = format!("INSERT INTO {name} ({columns}) SELECT {columns} FROM {legacy}");
        connection.execute(&sql, [])?;
    }
    connection.execute(&format!("DROP TABLE {legacy}"), [])?;
    Ok(())
}

/// テーブルの1行と、カラム名で対応する値
pub(crate) trait Record: Default {
    /// `column` は小文字。知らないカラムは無視する
    fn set(&mut self, column: &str, value: ValueRef);
    fn get(&self, column: &str) -> Value;
}

/// `Record` のフィールドにできる値。型の違う値は SQLite の規則で変換する
pub(crate) trait Cell {
    fn from_sql(value: ValueRef) -> Self;
    fn to_sql(&self) -> Value;
}

impl Cell for i64 {
    fn from_sql(value: ValueRef) -> Self {
        match value {
            ValueRef::Null => 0,
            ValueRef::Integer(value) => value,
            ValueRef::Real(value) => value as i64,
            ValueRef::Text(text) | ValueRef::Blob(text) => leading_integer(text),
        }
    }

    fn to_sql(&self) -> Value {
        Value::Integer(*self)
    }
}

impl Cell for i32 {
    fn from_sql(value: ValueRef) -> Self {
        i64::from_sql(value) as i32
    }

    fn to_sql(&self) -> Value {
        Value::Integer((*self).into())
    }
}

impl Cell for f64 {
    fn from_sql(value: ValueRef) -> Self {
        match value {
            ValueRef::Null => 0.0,
            ValueRef::Integer(value) => value as f64,
            ValueRef::Real(value) => value,
            ValueRef::Text(text) | ValueRef::Blob(text) => leading_real(text),
        }
    }

    fn to_sql(&self) -> Value {
        Value::Real(*self)
    }
}

impl Cell for String {
    fn from_sql(value: ValueRef) -> Self {
        Option::<String>::from_sql(value).unwrap_or_default()
    }

    fn to_sql(&self) -> Value {
        Value::Text(self.clone())
    }
}

impl Cell for Option<String> {
    fn from_sql(value: ValueRef) -> Self {
        match value {
            ValueRef::Null => None,
            ValueRef::Integer(value) => Some(value.to_string()),
            ValueRef::Real(value) => Some(double_to_string(value)),
            ValueRef::Text(text) | ValueRef::Blob(text) => {
                Some(String::from_utf8_lossy(text).into_owned())
            }
        }
    }

    fn to_sql(&self) -> Value {
        self.clone().map_or(Value::Null, Value::Text)
    }
}

fn leading_integer(text: &[u8]) -> i64 {
    let text = text.trim_ascii_start();
    let (negative, digits) = match text {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, text),
    };
    let digits = digits.iter().take_while(|byte| byte.is_ascii_digit());
    digits.fold(0i64, |value, byte| {
        let digit = i64::from(byte - b'0');
        let value = value.saturating_mul(10);
        if negative {
            value.saturating_sub(digit)
        } else {
            value.saturating_add(digit)
        }
    })
}

fn leading_real(text: &[u8]) -> f64 {
    let text = String::from_utf8_lossy(text);
    let text = text.trim_ascii_start();
    let number = |end: usize| text.get(..end)?.parse::<f64>().ok();
    let length = text
        .bytes()
        .take_while(|byte| matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
        .count();
    (1..=length).rev().find_map(number).unwrap_or(0.0)
}

/// カラム名とフィールドの対応。カラム名は小文字で書く
macro_rules! record {
    ($type:ty { $($column:literal => $($field:ident).+ $([$index:literal])?),* $(,)? }) => {
        impl $crate::sqlite_database_accessor::Record for $type {
            fn set(&mut self, column: &str, value: rusqlite::types::ValueRef) {
                use $crate::sqlite_database_accessor::Cell;
                match column {
                    $($column => self.$($field).+$([$index])? = Cell::from_sql(value),)*
                    _ => {}
                }
            }

            fn get(&self, column: &str) -> rusqlite::types::Value {
                use $crate::sqlite_database_accessor::Cell;
                match column {
                    $($column => self.$($field).+$([$index])?.to_sql(),)*
                    _ => rusqlite::types::Value::Null,
                }
            }
        }
    };
}
pub(crate) use record;

pub(crate) fn read_record<T: Record>(row: &Row) -> rusqlite::Result<T> {
    let mut record = T::default();
    let statement = row.as_ref();
    for index in 0..statement.column_count() {
        let name = statement.column_name(index)?.to_ascii_lowercase();
        record.set(&name, row.get_ref(index)?);
    }
    Ok(record)
}

pub(crate) fn query<T: Record>(
    connection: &Connection,
    sql: &str,
    params: impl Params,
) -> rusqlite::Result<Vec<T>> {
    connection
        .prepare_cached(sql)?
        .query_map(params, read_record)?
        .collect()
}

/// テーブルのすべてのカラムを持つ1行を書く。同じ主キーの行は置き換える
pub(crate) fn insert(
    connection: &Connection,
    schema: Option<&str>,
    table: &Table,
    record: &impl Record,
) -> rusqlite::Result<()> {
    let schema = schema.map_or(String::new(), |schema| format!("{schema}."));
    let columns: Vec<_> = table.columns.iter().map(|column| column.name).collect();
    let sql = format!(
        "INSERT OR REPLACE INTO {schema}{} ({}) VALUES({});",
        table.name,
        columns.join(","),
        vec!["?"; columns.len()].join(",")
    );
    let values = columns
        .iter()
        .map(|column| record.get(&column.to_ascii_lowercase()));
    connection
        .prepare_cached(&sql)?
        .execute(params_from_iter(values))?;
    Ok(())
}

/// ハッシュの一覧を SQL の長さの上限に収まる数ずつに分けて検索し、結果を順につなげて返す。少ない一覧は 1 回で検索する。
/// 複数のハッシュに一致する行は、分けた検索のそれぞれから返ることがある。
///
/// Queries the hashes in groups that fit in one statement and joins the rows in order; a small list
/// takes one query. A row that matches several hashes can be returned by more than one group.
///
/// `sql` はハッシュの組から SQL を作る / builds the statement for one group of hashes
pub(crate) fn query_by_hashes<T: Record>(
    connection: &Connection,
    hashes: &[&str],
    sql: impl Fn(&[&str]) -> String,
) -> rusqlite::Result<Vec<T>> {
    let mut result = Vec::new();
    for group in hashes.chunks(MAX_HASHES_PER_QUERY) {
        let rows: Vec<T> = connection
            .prepare(&sql(group))?
            .query_map([], read_record)?
            .collect::<rusqlite::Result<_>>()?;
        result.extend(rows);
    }
    Ok(result)
}

/// `IN (...)` に入れる文字列にする。空の一覧は空文字列(何にも一致しない)。
///
/// Formats hashes for `IN (...)`; an empty list matches nothing.
pub(crate) fn quote_hashes<'a>(hashes: impl IntoIterator<Item = &'a str>) -> String {
    let quoted: Vec<_> = hashes.into_iter().map(|hash| format!("'{hash}'")).collect();
    quoted.join(",")
}

/// 保存されているハッシュと一致し得る文字列かどうか。難易度表など外部の値を SQL に入れる前に調べる
pub fn is_hex_hash(hash: &str) -> bool {
    (1..=64).contains(&hash.len()) && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_other_types_as_sqlite_does() {
        let text = |text: &'static str| ValueRef::Text(text.as_bytes());
        assert_eq!(i32::from_sql(text(" -12x")), -12);
        assert_eq!(i32::from_sql(text("abc")), 0);
        assert_eq!(i64::from_sql(text("99999999999999999999")), i64::MAX);
        assert_eq!(i32::from_sql(ValueRef::Real(3.9)), 3);
        assert_eq!(f64::from_sql(text("1.5e2abc")), 150.0);
        assert_eq!(f64::from_sql(text("1e")), 1.0);
        assert_eq!(String::from_sql(ValueRef::Integer(7)), "7");
        assert_eq!(Option::<String>::from_sql(ValueRef::Null), None);
    }

    #[test]
    fn only_hexadecimal_hashes_reach_the_sql() {
        assert!(is_hex_hash("0123456789abcdefABCDEF"));
        assert!(!is_hex_hash(""));
        assert!(!is_hex_hash("' OR 1=1 --"));
        assert!(!is_hex_hash(&"a".repeat(65)));
        assert_eq!(quote_hashes(["a", "b"]), "'a','b'");
        assert_eq!(quote_hashes([]), "");
    }
}

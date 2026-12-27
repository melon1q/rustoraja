use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use super::song_database_accessor::{ScoreSelection, ScoringSource, SongDatabaseAccessor};
use super::song_database_updater::SongDatabaseUpdater;
use super::song_update_task::Phase;
use super::{
    DirectoryLookup, FolderData, FolderLookup, ResourceCheck, SongData, SongInformationAccessor,
    SongResource, SongReview, SongReviewAccessor, SongUpdateTask, archive, resource_checker,
};
use crate::bms::model::{
    BmsDecoder, BmsModel, BmsonDecoder, ByteArrayChartSource, ChartDecoder, ChartInformation,
    PathChartSource,
};
use crate::config::SongArchiveExtractMode;
use crate::ir::IrReviewState;
use crate::remove_invalid_elements;
use crate::song::resource_resolver::Lookup;
use crate::sqlite_database_accessor::{
    Cell, Column, Database, Record, Table, insert, is_hex_hash, open, query, query_by_hashes,
    quote_hashes, record, table_info, validate,
};

const FOLDER: Table = Table {
    name: "folder",
    columns: &[
        Column::text("title"),
        Column::text("subtitle"),
        Column::text("command"),
        Column::text("path").primary_key(),
        Column::text("banner"),
        Column::text("parent"),
        Column::integer("type"),
        Column::integer("date"),
        Column::integer("adddate"),
        Column::integer("max"),
    ],
};

const SONG: Table = Table {
    name: "song",
    columns: &[
        Column::text("md5").not_null(),
        Column::text("sha256").not_null(),
        Column::text("title"),
        Column::text("subtitle"),
        Column::text("genre"),
        Column::text("artist"),
        Column::text("subartist"),
        Column::text("tag"),
        Column::text("path").primary_key(),
        Column::text("folder"),
        Column::text("stagefile"),
        Column::text("banner"),
        Column::text("backbmp"),
        Column::text("preview"),
        Column::text("parent"),
        Column::integer("level"),
        Column::integer("difficulty"),
        Column::integer("maxbpm"),
        Column::integer("minbpm"),
        Column::integer("length"),
        Column::integer("mode"),
        Column::integer("judge"),
        Column::integer("feature"),
        Column::integer("content"),
        Column::integer("date"),
        Column::integer("favorite"),
        Column::integer("adddate"),
        Column::integer("notes"),
        Column::text("charthash"),
    ],
};

const SONG_RESOURCE: Table = Table {
    name: "song_resource",
    columns: &[
        Column::text("path").not_null().primary_key(),
        Column::integer("version"),
        Column::integer("checkdate"),
        Column::integer("sound_events"),
        Column::integer("sound_missing_events"),
        Column::integer("bga_refs"),
        Column::integer("bga_missing"),
        Column::text("files"),
    ],
};

record!(FolderData {
    "title" => title,
    "subtitle" => subtitle,
    "command" => command,
    "path" => path,
    "banner" => banner,
    "parent" => parent,
    "type" => kind,
    "date" => date,
    "adddate" => adddate,
    "max" => max,
});

/// [`SongData`] のうち、同じ名前のフィールドを持つカラム
macro_rules! song_columns {
    ($($name:ident),*) => {
        impl Record for SongData {
            fn set(&mut self, column: &str, value: ValueRef) {
                match column {
                    $(stringify!($name) => self.$name = Cell::from_sql(value),)*
                    "sha256" => self.set_sha256(Cell::from_sql(value)),
                    "path" => self.set_path(Cell::from_sql(value)),
                    _ => {}
                }
            }

            fn get(&self, column: &str) -> Value {
                match column {
                    $(stringify!($name) => self.$name.to_sql(),)*
                    "sha256" => Value::Text(self.sha256().into()),
                    "path" => self.path().map_or(Value::Null, |path| Value::Text(path.into())),
                    _ => Value::Null,
                }
            }
        }
    };
}
song_columns!(
    md5, title, subtitle, genre, artist, subartist, tag, folder, stagefile, banner, backbmp,
    preview, parent, level, difficulty, maxbpm, minbpm, length, mode, judge, feature, content,
    date, favorite, adddate, notes, charthash
);

/// song.content bits owned by the resource check.
pub(super) const RESOURCE_CONTENT_MASK: i32 = SongData::CONTENT_MISSING_SOUND
    | SongData::CONTENT_MISSING_BGA
    | SongData::CONTENT_MISSING_IMAGE
    | SongData::CONTENT_RESOURCE_CHECKED;

/// 譜面を登録するときに、値を変える処理
pub trait SongDatabaseAccessorPlugin: Send + Sync {
    fn update(&self, model: &BmsModel, song: &mut SongData);
}

/// 圧縮ファイルの扱い
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveOptions {
    /// 曲のフォルダにある圧縮ファイルの中の譜面も登録する
    pub scan: bool,
    pub extract_mode: SongArchiveExtractMode,
}

impl Default for ArchiveOptions {
    fn default() -> Self {
        Self {
            scan: false,
            extract_mode: SongArchiveExtractMode::NoTemporaryFiles,
        }
    }
}

/// 楽曲データベースへのアクセスクラス
pub struct SqliteSongDatabaseAccessor {
    pub(super) path: PathBuf,
    database: Database,
    reviews: Option<Reviews>,
    pub(super) archives: ArchiveOptions,
    pub(super) plugins: Vec<Box<dyn SongDatabaseAccessorPlugin>>,
}

struct Reviews {
    path: String,
    database: SongReviewAccessor,
    /// 読み込み済みの評価。変更すると読み直す
    cache: Mutex<Option<Arc<HashMap<String, SongReview>>>>,
}

impl Reviews {
    fn all(&self) -> Arc<HashMap<String, SongReview>> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache
            .get_or_insert_with(|| Arc::new(self.database.song_reviews()))
            .clone()
    }

    fn set(&self, songs: &mut [SongData]) {
        self.database.set_song_reviews(songs);
        self.invalidate();
    }

    fn invalidate(&self) {
        *self.cache.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn create_tables(connection: &Connection) -> rusqlite::Result<()> {
    let tables = [FOLDER, SONG, SONG_RESOURCE];
    // songテーブル作成(存在しない場合)
    validate(connection, &tables)?;
    let columns = table_info(connection, "song")?;
    if columns
        .iter()
        .any(|(name, key)| name == "sha256" && *key == 1)
    {
        connection.execute_batch("ALTER TABLE [song] RENAME TO [old_song]")?;
        validate(connection, &tables)?;
        // 元のコードのとおり、adddate、favorite、notes の順番がカラムと異なる
        connection.execute_batch(
            "INSERT INTO song SELECT
                md5, sha256, title, subtitle, genre, artist, subartist, tag, path,
                folder, stagefile, banner, backbmp, preview, parent, level, difficulty,
                maxbpm, minbpm, length, mode, judge, feature, content,
                date, favorite, notes, adddate, charthash
                FROM old_song GROUP BY path HAVING MAX(adddate);
            DROP TABLE old_song",
        )?;
    }
    connection.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_song_folder ON song(folder);
        CREATE INDEX IF NOT EXISTS idx_song_sha256 ON song(sha256);
        CREATE INDEX IF NOT EXISTS idx_folder_parent ON folder(parent)",
    )
}

pub(super) fn stored_resource_check(
    connection: &Connection,
    path: &str,
) -> rusqlite::Result<Option<ResourceCheck>> {
    let sql = "SELECT sound_events, sound_missing_events, bga_refs, bga_missing, files
        FROM song_resource WHERE path = ?";
    let mut statement = connection.prepare_cached(sql)?;
    let check = statement.query_row([path], |row| {
        let integer = |index| Ok::<_, rusqlite::Error>(Cell::from_sql(row.get_ref(index)?));
        Ok(ResourceCheck {
            sound_events: integer(0)?,
            sound_missing_events: integer(1)?,
            bga_refs: integer(2)?,
            bga_missing: integer(3)?,
            missing: ResourceCheck::parse_missing(&String::from_sql(row.get_ref(4)?)),
        })
    });
    check.optional()
}

/// 不足のない譜面は詳細を持たない
pub(super) fn write_resource_check(
    connection: &Connection,
    path: &str,
    check: &ResourceCheck,
    time: i64,
) -> rusqlite::Result<()> {
    if check.is_complete() {
        connection
            .prepare_cached("DELETE FROM song_resource WHERE path = ?")?
            .execute([path])?;
        return Ok(());
    }
    let sql = "INSERT OR REPLACE INTO song_resource
        (path, version, checkdate, sound_events, sound_missing_events, bga_refs, bga_missing, files)
        VALUES(?,?,?,?,?,?,?,?)";
    connection.prepare_cached(sql)?.execute(params![
        path,
        ResourceCheck::VERSION,
        time,
        check.sound_events,
        check.sound_missing_events,
        check.bga_refs,
        check.bga_missing,
        check.to_json()
    ])?;
    Ok(())
}

/// `bits`: 検査結果の `content`
pub(super) fn write_resource_content(
    connection: &Connection,
    path: &str,
    bits: i32,
) -> rusqlite::Result<()> {
    connection
        .prepare_cached("UPDATE song SET content = (content & ?) | ? WHERE path = ?")?
        .execute(params![!RESOURCE_CONTENT_MASK, bits, path])?;
    Ok(())
}

fn count_songs(connection: &Connection, condition: &str, flags: i32) -> rusqlite::Result<i32> {
    let sql = format!("SELECT COUNT(*) FROM song WHERE {condition}");
    connection.query_row(&sql, [flags], |row| row.get(0))
}

const MISSING_RESOURCE: (&str, i32) = ("(content & ?) != 0", SongData::CONTENT_MISSING_RESOURCE);
const UNCHECKED_RESOURCE: (&str, i32) = ("(content & ?) = 0", SongData::CONTENT_RESOURCE_CHECKED);

/// Drops details of charts no longer in the song table and logs a summary.
pub(super) fn finish_resource_update(connection: &Connection) -> rusqlite::Result<()> {
    let sql = "DELETE FROM song_resource WHERE path NOT IN (SELECT path FROM song)";
    connection.execute(sql, [])?;
    let missing = count_songs(connection, MISSING_RESOURCE.0, MISSING_RESOURCE.1)?;
    let unchecked = count_songs(connection, UNCHECKED_RESOURCE.0, UNCHECKED_RESOURCE.1)?;
    log::info!("リソース不足の譜面 : {missing} / 未チェック : {unchecked}");
    Ok(())
}

/// Lookup for the charts of one folder while updating. Plain folders share one
/// listing; archive charts resolve through their song resource.
enum ChartLookup<'a> {
    Folder(&'a FolderLookup),
    Archive(DirectoryLookup),
}

impl Lookup for ChartLookup<'_> {
    fn exists(&self, relative_path: &str) -> io::Result<bool> {
        match self {
            Self::Folder(lookup) => lookup.exists(relative_path),
            Self::Archive(lookup) => lookup.exists(relative_path),
        }
    }

    fn fallback(&self, name: &str) -> io::Result<Option<String>> {
        match self {
            Self::Folder(lookup) => lookup.fallback(name),
            Self::Archive(lookup) => lookup.fallback(name),
        }
    }

    fn exists_ignoring_case(&self, name: &str) -> bool {
        match self {
            Self::Folder(lookup) => lookup.exists_ignoring_case(name),
            Self::Archive(lookup) => lookup.exists_ignoring_case(name),
        }
    }
}

/// `shared`: 譜面のあるフォルダの一覧。同じフォルダの譜面で使い回す
pub(super) fn resource_lookup<'a>(
    chart: &Path,
    shared: &'a OnceLock<FolderLookup>,
) -> impl Lookup + use<'a> {
    if archive::is_virtual_path(chart) {
        ChartLookup::Archive(DirectoryLookup::new(SongResource::from(chart).parent()))
    } else {
        let folder = || FolderLookup::new(chart.parent().unwrap_or(chart).into());
        ChartLookup::Folder(shared.get_or_init(folder))
    }
}

pub(super) fn check_resources(
    model: &BmsModel,
    chart: &Path,
    shared: &OnceLock<FolderLookup>,
) -> Option<ResourceCheck> {
    resource_checker::check(model, &resource_lookup(chart, shared))
        .inspect_err(|error| {
            log::warn!("リソースチェック失敗 : {} : {error}", chart.display());
        })
        .ok()
}

pub(super) fn decode_chart(path: &Path) -> Option<BmsModel> {
    // 種類が未指定のロングノートは LN として扱う
    let lntype = 0;
    let name = path.to_string_lossy().to_lowercase();
    let is_bmson = name.ends_with(".bmson");
    if !archive::is_virtual_path(path) {
        let information = ChartInformation::new(PathChartSource::new(path), lntype, None);
        return if is_bmson {
            BmsonDecoder::new().decode(&information)
        } else {
            BmsDecoder::new().decode(&information)
        };
    }
    let data = archive::read_entry(path).inspect_err(|error| {
        log::error!(
            "Error while decoding chart at path: {} {error}",
            path.display()
        );
    });
    let data = data.ok()?;
    if is_bmson {
        let location = SongResource::from(path).display_path();
        let source = ByteArrayChartSource::new(Some(location), data);
        BmsonDecoder::new().decode(&ChartInformation::new(source, lntype, None))
    } else {
        BmsDecoder::new().decode_bytes(&data, None, false, lntype, None)
    }
}

fn sort_by_hash_position(songs: &mut [SongData], hashes: &[&str]) {
    // 重複したハッシュは最後の位置
    let positions: HashMap<_, _> = hashes.iter().zip(0..).collect();
    let position = |hash: &str| positions.get(&hash).copied().unwrap_or(usize::MAX);
    songs.sort_by_cached_key(|song| {
        let position = position(song.sha256()).min(position(&song.md5));
        std::cmp::Reverse(position)
    });
}

fn log_query_error(error: &rusqlite::Error) {
    log::error!("song.db更新時の例外:{error}");
}

impl SqliteSongDatabaseAccessor {
    /// - `path`: データベースのファイル
    /// - `review_path`: プレイヤーの楽曲評価データベース。`None` なら、タグとお気に入りを曲データベースに保存する
    pub fn new(path: &Path, review_path: Option<&Path>, archives: ArchiveOptions) -> Self {
        let reviews = review_path.filter(|path| !path.as_os_str().is_empty());
        let accessor = Self {
            path: path.into(),
            database: Database::new(path),
            reviews: reviews.map(|path| Reviews {
                path: path.to_string_lossy().into_owned(),
                database: SongReviewAccessor::new(path),
                cache: Mutex::new(None),
            }),
            archives,
            plugins: Vec::new(),
        };
        let created = accessor
            .database
            .run(|connection| create_tables(connection));
        if let Err(error) = created {
            log::error!("楽曲データベース初期化中の例外:{error}");
        }
        if let Some(reviews) = &accessor.reviews
            && let Err(error) = accessor.migrate_legacy_reviews(reviews)
        {
            log::error!("楽曲評価データ移行中の例外:{error}");
        }
        accessor
    }

    pub fn add_plugin(&mut self, plugin: Box<dyn SongDatabaseAccessorPlugin>) {
        self.plugins.push(plugin);
    }

    /// 以前は曲データベースに保存していたタグとお気に入りを、評価データベースに移す
    fn migrate_legacy_reviews(&self, reviews: &Reviews) -> rusqlite::Result<()> {
        let sql = "SELECT sha256, tag, favorite FROM song
            WHERE (tag IS NOT NULL AND tag != '') OR favorite > 0";
        let legacy: Vec<SongData> = self.database.run(|connection| query(connection, sql, []))?;
        let mut existing = reviews.database.song_reviews();
        let mut targets = Vec::new();
        for mut song in legacy {
            let review = existing.entry(song.sha256().into()).or_default();
            review.sha256 = Some(song.sha256().into());
            let needs_tag =
                review.tag.as_ref().is_none_or(String::is_empty) && !song.tag.is_empty();
            let needs_favorite = review.favorite() == 0 && song.favorite > 0;
            if needs_tag {
                review.tag = Some(song.tag.clone());
            }
            if needs_favorite {
                review.set_favorite(song.favorite);
            }
            if needs_tag || needs_favorite {
                song.set_song_review(Some(review.clone()));
                targets.push(song);
            }
        }
        reviews.set(&mut targets);
        let sql = "UPDATE song SET favorite = 0 WHERE favorite > 0";
        self.database
            .run(|connection| connection.execute(sql, []))?;
        Ok(())
    }

    /// 更新で書き換えても保つ、譜面ごとのタグとお気に入り
    pub(super) fn kept_values(
        &self,
        connection: &Connection,
    ) -> rusqlite::Result<(HashMap<String, String>, HashMap<String, i32>)> {
        let mut tags = HashMap::new();
        let mut favorites = HashMap::new();
        if let Some(reviews) = &self.reviews {
            for (hash, review) in reviews.all().iter() {
                if let Some(tag) = review.tag.as_ref().filter(|tag| !tag.is_empty()) {
                    tags.insert(hash.clone(), tag.clone());
                }
            }
        } else {
            let songs = query(connection, "SELECT sha256, tag, favorite FROM song", [])?;
            let songs: Vec<SongData> = songs;
            for song in songs {
                let hash = song.sha256().to_string();
                if song.favorite > 0 {
                    favorites.insert(hash.clone(), song.favorite);
                }
                if !song.tag.is_empty() {
                    tags.insert(hash, song.tag);
                }
            }
        }
        Ok((tags, favorites))
    }

    fn finish_songs(&self, songs: Vec<SongData>) -> Vec<SongData> {
        let mut songs = remove_invalid_elements(songs.into_iter().map(Some));
        if songs.is_empty() {
            return songs;
        }
        let reviews = self.reviews.as_ref().map(Reviews::all).unwrap_or_default();
        for song in &mut songs {
            let review = reviews.get(song.sha256()).cloned();
            song.set_song_review(review);
        }
        songs
    }

    fn finish_query(&self, songs: rusqlite::Result<Vec<SongData>>) -> Vec<SongData> {
        match songs {
            Ok(songs) => self.finish_songs(songs),
            Err(error) => {
                log_query_error(&error);
                Vec::new()
            }
        }
    }

    /// 検索に使う曲のテーブル。評価データベースがあれば、タグとお気に入りはその値にする
    fn song_source(&self) -> &'static str {
        if self.reviews.is_none() {
            return "song";
        }
        "(SELECT md5, song.sha256 AS sha256, title, subtitle, genre, artist, subartist,
            COALESCE(review.tag, '') AS tag, path, folder, stagefile, banner, backbmp, preview, parent,
            level, difficulty, maxbpm, minbpm, length, mode, judge, feature, content, song.date AS date,
            ((COALESCE(review.favorite, 0) & 3) | ((COALESCE(review.hidden, 0) & 3) << 2)) AS favorite,
            adddate, notes, charthash
            FROM song LEFT OUTER JOIN reviewdb.review AS review ON song.sha256 = review.sha256)"
    }

    fn query_with_scores(
        &self,
        condition: &str,
        sources: &[ScoringSource],
        selection: ScoreSelection,
        information: Option<&str>,
    ) -> rusqlite::Result<Vec<SongData>> {
        // 接続したままのデータベースを残さないように、検索ごとに開く
        let connection = open(&self.path)?;
        let attach = |path: &str, name: &str| {
            let sql = format!("ATTACH DATABASE ? AS {name}");
            connection.execute(&sql, [path]).map(|_| ())
        };
        let is_by_rule = matches!(
            selection,
            ScoreSelection::Rules { .. } | ScoreSelection::Resolver(_)
        );
        let sources = if is_by_rule {
            sources
        } else {
            &sources[..sources.len().min(1)]
        };
        for (index, source) in sources.iter().enumerate() {
            let (score, log) = schemas(index);
            attach(&source.score, &score)?;
            attach(&source.scorelog, &log)?;
        }
        create_score_views(&connection, sources, selection)?;
        if let Some(reviews) = &self.reviews {
            attach(&reviews.path, "reviewdb")?;
        }
        let songs = self.song_source();
        let scores = "(score LEFT OUTER JOIN scorelog ON score.sha256 = scorelog.sha256)";
        let tables = match information {
            Some(information) => {
                attach(information, "infodb")?;
                format!(
                    "{songs} AS song INNER JOIN
                    (information LEFT OUTER JOIN {scores} ON information.sha256 = score.sha256)
                    ON song.sha256 = information.sha256"
                )
            }
            None => {
                format!("{songs} AS song LEFT OUTER JOIN {scores} ON song.sha256 = score.sha256")
            }
        };
        let sql = format!(
            "SELECT DISTINCT md5, song.sha256 AS sha256, title, subtitle, genre, artist, subartist,
            path, folder, stagefile, banner, backbmp, parent, song.level AS level, difficulty,
            maxbpm, minbpm, song.mode AS mode, judge, feature, content, song.date AS date, favorite,
            song.notes AS notes, adddate, preview, length, charthash
            FROM {tables} WHERE {condition}"
        );
        query(&connection, &sql, [])
    }
}

/// `sources` の `index` 番目のスコアとスコアログのデータベースの名前
fn schemas(index: usize) -> (String, String) {
    match index {
        0 => ("scoredb".into(), "scorelogdb".into()),
        _ => (format!("rule_score{index}"), format!("rule_log{index}")),
    }
}

/// 種類が未指定のロングノートを持つ譜面だけ `lnmode`、他は 0 になる式
fn undefined_ln_mode(lnmode: i32) -> String {
    let undefined = SongData::FEATURE_UNDEFINEDLN;
    let lnmode = lnmode.clamp(0, 2);
    format!(
        "CASE WHEN EXISTS (SELECT 1 FROM main.song c
        WHERE c.sha256 = s.sha256 AND (c.feature & {undefined}) != 0) THEN {lnmode} ELSE 0 END"
    )
}

/// 対象のスコアだけを持つ `score` と `scorelog` を作る
fn create_score_views(
    connection: &Connection,
    sources: &[ScoringSource],
    selection: ScoreSelection,
) -> rusqlite::Result<()> {
    let lnmode = match selection {
        ScoreSelection::All => return Ok(()),
        ScoreSelection::LnMode(lnmode) => {
            let mode = undefined_ln_mode(lnmode);
            return connection.execute_batch(&format!(
                "CREATE TEMP VIEW score AS SELECT s.* FROM scoredb.score s WHERE s.mode = {mode};
                CREATE TEMP VIEW scorelog AS SELECT s.* FROM scorelogdb.scorelog s WHERE s.mode = {mode}"
            ));
        }
        ScoreSelection::Rules { lnmode, .. } => lnmode,
        ScoreSelection::Resolver(_) => 0,
    };
    let has_all_modes = create_primary_rules(connection, sources.len(), selection)?;
    let mode = if has_all_modes {
        "r.mode".into()
    } else {
        format!("COALESCE(r.mode, {})", undefined_ln_mode(lnmode))
    };
    let mut scores = Vec::new();
    let mut logs = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let (score, log) = schemas(index);
        let rule = source.rule.replace('\'', "''");
        let filter = format!(
            "JOIN primary_rules r ON r.sha256 = s.sha256 AND r.rule = '{rule}' WHERE s.mode = {mode}"
        );
        let ex = "(s.epg * 2 + s.lpg * 2 + s.egr + s.lgr)";
        scores.push(if source.rule == "beatoraja" {
            format!(
                "SELECT s.*, {ex} AS rule_score, s.notes * 2 AS rule_max_score
                FROM {score}.score s {filter}"
            )
        } else {
            format!(
                "SELECT s.*, COALESCE(n.native_score, {ex}) AS rule_score,
                COALESCE(n.native_max_score, s.notes * 2) AS rule_max_score
                FROM {score}.score s
                LEFT JOIN {score}.native_score n ON n.sha256 = s.sha256 AND n.mode = s.mode {filter}"
            )
        });
        logs.push(format!("SELECT s.* FROM {log}.scorelog s {filter}"));
    }
    connection.execute_batch(&format!(
        "CREATE TEMP VIEW score AS {}; CREATE TEMP VIEW scorelog AS {}",
        scores.join(" UNION ALL "),
        logs.join(" UNION ALL ")
    ))
}

/// 譜面ごとのルールの表を作る。LN モードがすべて決まっていれば `true`
fn create_primary_rules(
    connection: &Connection,
    source_count: usize,
    selection: ScoreSelection,
) -> rusqlite::Result<bool> {
    connection.execute_batch(
        "CREATE TEMP TABLE primary_rules (sha256 TEXT PRIMARY KEY, rule TEXT NOT NULL, mode INTEGER)",
    )?;
    let transaction = connection.unchecked_transaction()?;
    let mut insert = transaction.prepare("INSERT INTO primary_rules VALUES (?, ?, ?)")?;
    let mut has_all_modes = true;
    match selection {
        ScoreSelection::Resolver(resolver) => {
            let hashes = (0..source_count).map(schemas).map(|(score, log)| {
                format!("SELECT sha256 FROM {score}.score UNION SELECT sha256 FROM {log}.scorelog")
            });
            let hashes: Vec<_> = hashes.collect();
            let sql = format!(
                "SELECT sha256, mode, feature, path FROM song WHERE sha256 IN ({}) GROUP BY sha256",
                hashes.join(" UNION ")
            );
            let songs: Vec<SongData> = query(connection, &sql, [])?;
            for song in &songs {
                let target = resolver(song);
                insert.execute(params![song.sha256(), target.rule, target.mode])?;
            }
        }
        ScoreSelection::Rules { rules, modes, .. } => {
            for (hash, rule) in rules {
                let mode = modes.and_then(|modes| modes.get(hash));
                has_all_modes &= mode.is_some();
                insert.execute(params![hash, rule, mode])?;
            }
        }
        ScoreSelection::All | ScoreSelection::LnMode(_) => {}
    }
    drop(insert);
    transaction.commit()?;
    Ok(has_all_modes)
}

impl SongDatabaseAccessor for SqliteSongDatabaseAccessor {
    fn all_songs(&self) -> Vec<SongData> {
        let sql = "SELECT * FROM song GROUP BY sha256";
        self.finish_query(self.database.run(|connection| query(connection, sql, [])))
    }

    fn songs_by(&self, column: &str, value: &str) -> Vec<SongData> {
        let sql = format!("SELECT * FROM song WHERE {column} = ?");
        let songs = self
            .database
            .run(|connection| query(connection, &sql, [value]));
        self.finish_query(songs)
    }

    fn songs_by_hashes(&self, hashes: &[&str]) -> Vec<SongData> {
        // 16 進以外は保存済みのハッシュと一致し得ないので、SQL に入れない(難易度表など外部の値をそのまま埋め込まない)。
        // Non-hex strings can never match a stored hash; keep them (e.g. from external tables) out of the SQL.
        let valid: Vec<_> = hashes
            .iter()
            .copied()
            .filter(|hash| is_hex_hash(hash))
            .collect();
        let songs = self.database.run(|connection| {
            query_by_hashes::<SongData>(connection, &valid, |group| {
                let is_md5 = |hash: &&str| hash.len() <= 32;
                let hashes = group.iter().copied();
                let md5 = quote_hashes(hashes.clone().filter(is_md5));
                let sha256 = quote_hashes(hashes.filter(|hash| !is_md5(hash)));
                format!("SELECT * FROM song WHERE md5 IN ({md5}) OR sha256 IN ({sha256})")
            })
        });
        let songs = songs.map(|mut songs| {
            // MD5 と SHA-256 の両方で指定された曲は、分けた検索の両方から返り得る。
            // A song asked for by both its MD5 and its SHA-256 can come from two groups.
            let mut paths = HashSet::new();
            songs.retain(|song| {
                song.path()
                    .is_none_or(|path| paths.insert(path.to_string()))
            });
            sort_by_hash_position(&mut songs, hashes);
            songs
        });
        self.finish_query(songs)
    }

    fn songs_where(
        &self,
        condition: &str,
        sources: &[ScoringSource],
        selection: ScoreSelection,
        information: Option<&str>,
    ) -> Vec<SongData> {
        if sources.is_empty() {
            return Vec::new();
        }
        self.finish_query(self.query_with_scores(condition, sources, selection, information))
    }

    fn songs_by_text(&self, text: &str) -> Vec<SongData> {
        let sql = "SELECT * FROM song
            WHERE rtrim(title||' '||subtitle||' '||artist||' '||subartist||' '||genre) LIKE ?
            GROUP BY sha256";
        let songs = self
            .database
            .run(|connection| query(connection, sql, [format!("%{text}%")]));
        self.finish_query(songs)
    }

    fn set_songs(&self, songs: &mut [SongData]) {
        if let Some(reviews) = &self.reviews {
            reviews.set(songs);
        }
        let set = self.database.transaction(|connection| {
            songs
                .iter()
                .try_for_each(|song| insert(connection, None, &SONG, song))
        });
        if let Err(error) = set {
            log_query_error(&error);
        }
    }

    fn set_song_reviews(&self, songs: &mut [SongData]) {
        if let Some(reviews) = &self.reviews {
            reviews.set(songs);
        } else {
            for song in &mut *songs {
                song.favorite = song.song_review().favorite();
            }
            self.set_songs(songs);
        }
    }

    fn set_song_review_level(&self, song: &mut SongData, level: f64) -> bool {
        let Some(reviews) = &self.reviews else {
            return false;
        };
        if !reviews.database.set_level_review(song.sha256(), level) {
            return false;
        }
        song.song_review().set_level_review(level);
        reviews.invalidate();
        true
    }

    fn ir_review(&self, account: &str, sha256: &str, lnmode: i32) -> Option<IrReviewState> {
        let reviews = self.reviews.as_ref()?;
        reviews.database.ir_review(account, sha256, lnmode)
    }

    fn set_ir_review(&self, account: &str, state: &IrReviewState) {
        if let Some(reviews) = &self.reviews {
            reviews.database.set_ir_review(account, state);
        }
    }

    fn song_review(&self, sha256: &str) -> Option<SongReview> {
        self.reviews.as_ref()?.database.song_review(sha256)
    }

    fn folders_by(&self, column: &str, value: &str) -> Vec<FolderData> {
        let sql = format!("SELECT * FROM folder WHERE {column} = ?");
        let folders = self
            .database
            .run(|connection| query(connection, &sql, [value]));
        folders.unwrap_or_else(|error| {
            log_query_error(&error);
            Vec::new()
        })
    }

    fn update(&self, task: &SongUpdateTask, information: Option<&SongInformationAccessor>) -> bool {
        let is_completed = if task.roots().is_empty() {
            log::warn!("楽曲ルートフォルダが登録されていません");
            false
        } else {
            SongDatabaseUpdater::new(self, task, information).update()
        };
        task.set_phase(Phase::Ended);
        is_completed
    }

    fn resource_check(&self, path: &str) -> Option<ResourceCheck> {
        let check = self
            .database
            .run(|connection| stored_resource_check(connection, path));
        check.unwrap_or_else(|error| {
            log::warn!("リソースチェック結果の読み込み失敗 : {error}");
            None
        })
    }

    fn set_resource_check(&self, path: &str, check: &ResourceCheck) {
        let set = self.database.transaction(|connection| {
            write_resource_check(connection, path, check, now())?;
            write_resource_content(connection, path, check.apply_content(0))
        });
        if let Err(error) = set {
            log::warn!("リソースチェック結果の書き込み失敗 : {error}");
        }
    }

    fn resource_unchecked_paths(&self, limit: i32) -> Vec<String> {
        let (condition, flags) = UNCHECKED_RESOURCE;
        let sql = format!("SELECT path FROM song WHERE {condition} LIMIT ?");
        let paths = self.database.run(|connection| {
            connection
                .prepare_cached(&sql)?
                .query_map([flags, limit], |row| Ok(String::from_sql(row.get_ref(0)?)))?
                .collect()
        });
        paths.unwrap_or_else(|error| {
            log::warn!("未チェック楽曲の取得失敗 : {error}");
            Vec::new()
        })
    }

    fn check_unchecked_resources(&self, limit: i32, held: &dyn Fn() -> bool) -> usize {
        let wait = || {
            while held() {
                thread::sleep(Duration::from_millis(200));
            }
        };
        let paths = self.resource_unchecked_paths(limit);
        if paths.is_empty() {
            return 0;
        }
        let now = now();
        let checks = paths.into_iter().map(|path| {
            wait();
            let chart = Path::new(&path);
            let check = decode_chart(chart)
                .and_then(|model| check_resources(&model, chart, &OnceLock::new()));
            // Unreadable charts are marked checked so that they are not retried forever.
            let check = check.unwrap_or(ResourceCheck {
                sound_events: 0,
                sound_missing_events: 0,
                bga_refs: 0,
                bga_missing: 0,
                missing: Vec::new(),
            });
            (path, check)
        });
        let checks: Vec<_> = checks.collect();
        wait();
        let written = self.database.transaction(|connection| {
            for (path, check) in &checks {
                write_resource_check(connection, path, check, now)?;
                write_resource_content(connection, path, check.apply_content(0))?;
            }
            Ok(checks.len())
        });
        written.unwrap_or_else(|error| {
            log::warn!("リソースチェック結果の書き込み失敗 : {error}");
            0
        })
    }

    fn count_unchecked_resource_songs(&self) -> i32 {
        let (condition, flags) = UNCHECKED_RESOURCE;
        let count = |connection: &mut Connection| count_songs(connection, condition, flags);
        self.database.run(count).unwrap_or_default()
    }

    fn count_missing_resource_songs(&self) -> i32 {
        let (condition, flags) = MISSING_RESOURCE;
        let count = |connection: &mut Connection| count_songs(connection, condition, flags);
        self.database.run(count).unwrap_or_default()
    }
}

/// 1行のすべての値
pub(super) type RowValues = Vec<Value>;

pub(super) fn song_row(song: &SongData) -> RowValues {
    row(&SONG, song)
}

pub(super) fn folder_row(folder: &FolderData) -> RowValues {
    row(&FOLDER, folder)
}

fn row(table: &Table, record: &impl Record) -> RowValues {
    let columns = table.columns.iter();
    columns.map(|column| record.get(column.name)).collect()
}

pub(super) fn insert_song(connection: &Connection, row: &RowValues) -> rusqlite::Result<()> {
    insert_row(connection, &SONG, row)
}

pub(super) fn insert_folder(connection: &Connection, row: &RowValues) -> rusqlite::Result<()> {
    insert_row(connection, &FOLDER, row)
}

fn insert_row(connection: &Connection, table: &Table, row: &RowValues) -> rusqlite::Result<()> {
    let columns: Vec<_> = table.columns.iter().map(|column| column.name).collect();
    let sql = format!(
        "INSERT OR REPLACE INTO {} ({}) VALUES({})",
        table.name,
        columns.join(","),
        vec!["?"; columns.len()].join(",")
    );
    connection
        .prepare_cached(&sql)?
        .execute(params_from_iter(row))?;
    Ok(())
}

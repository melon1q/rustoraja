//! 楽曲データベースの更新
//!
//! 読み取りと譜面の解析は書き込みトランザクションの外で行い、結果を [`Property`] に溜めて、
//! 短いトランザクションに分けて書く。更新中も選曲側は読み書きでき、プレイ中は書き込みだけを後回しにできる。
//! フォルダの行は中の譜面より後に書くので、どこで中断しても次の差分更新で続きが行われる。
//!
//! Reads and decodes outside any write transaction, queues the results and writes them in short transactions, so
//! the select screen stays usable and writes can be held during play. A folder row is written after its charts, so
//! an update interrupted anywhere is completed by the next differential update.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, Metadata};
use std::io;
use std::num::NonZero;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Instant;

use rusqlite::{Connection, ErrorCode, ToSql, params, params_from_iter};

use super::archive::{self, ArchiveContents};
use super::file_walker::{Visitor, is_hidden, modified_seconds, walk};
use super::song_update_task::{Cancelled, Phase};
use super::sqlite_song_database_accessor::{
    RESOURCE_CONTENT_MASK, SqliteSongDatabaseAccessor, check_resources, decode_chart,
    finish_resource_update, folder_row, insert_folder, insert_song, resource_lookup, song_row,
    stored_resource_check, write_resource_check, write_resource_content,
};
use super::{
    FolderData, FolderLookup, ResourceCheck, SongData, SongInformation, SongInformationAccessor,
    SongUpdateTask, song_utils,
};
use crate::bms::model::BmsModel;
use crate::config::SongArchiveExtractMode;
use crate::java_path;
use crate::sqlite_database_accessor::{open, query};

/// 1トランザクションの件数。短く保ち、プレイ開始や選曲側の操作を待たせない。 / Writes per transaction, kept short.
const BATCH_SIZE: usize = 500;
/// 書き込み保留中に溜める件数の上限。達したら解析も止めて待つ。 / Writes kept in memory while held; decoding stops beyond this.
const HELD_LIMIT: usize = 10000;
const BUSY_RETRIES: usize = 10;
/// 登録するパスは、このフォルダからの相対パスにする
const ROOT: &str = ".";

/// 更新を止めるもの
enum Stop {
    Cancelled,
    Database(rusqlite::Error),
}

impl From<Cancelled> for Stop {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

impl From<rusqlite::Error> for Stop {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

/// データベースに登録する表記に揃える。"." は絶対パスにする。 / The spelling stored in the database; "." becomes absolute.
fn normalize(path: &Path) -> PathBuf {
    let normalized = java_path::normalize(path);
    if normalized.as_os_str().is_empty() {
        java_path::absolute(&normalized)
    } else {
        normalized
    }
}

/// データベースに登録するパス / The path as stored in the database.
fn stored_path(path: &Path) -> String {
    let relative = path.strip_prefix(ROOT).unwrap_or(path);
    relative.to_string_lossy().into_owned()
}

/// フォルダの登録パス。区切り文字で終わる。 / A folder's path as stored, ending with a separator.
fn stored_folder(path: &Path) -> String {
    let mut stored = stored_path(path);
    if !stored.ends_with(MAIN_SEPARATOR) {
        stored.push(MAIN_SEPARATOR);
    }
    stored
}

fn crc_of(path: &Path, roots: &[String]) -> String {
    song_utils::crc32(&path.to_string_lossy(), roots, ROOT)
}

/// 親フォルダのCRC。ドライブ直下など、親がないフォルダは最上位に置く。 / CRC of the parent; a folder without one, such as a drive, is at the top.
fn parent_crc(path: &Path, roots: &[String]) -> String {
    let parent = path.parent().filter(|path| !path.as_os_str().is_empty());
    let parent = parent.map(Path::to_path_buf);
    let parent = parent.or_else(|| java_path::absolute(path).parent().map(Path::to_path_buf));
    parent.map_or_else(
        || song_utils::ROOT_CRC.into(),
        |parent| crc_of(&parent, roots),
    )
}

/// prefix のフォルダの直下かどうか。CRC32 は別のフォルダと一致することがあり、複数のルートの親は同じ値になるので、パスでも確かめる。
///
/// Whether a stored path is directly in a folder. Different folders can share a CRC32, and the parents of all roots do.
fn is_direct_child(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix).is_some_and(|name| {
        name.find(MAIN_SEPARATOR)
            .is_none_or(|separator| separator + MAIN_SEPARATOR.len_utf8() == name.len())
    })
}

/// どの接頭辞でも始まらないという条件。1つにつき同じ値を2つ渡す。 / Matches paths under none of the prefixes; takes each prefix twice.
fn not_under(prefixes: &[String]) -> String {
    " AND substr(path, 1, length(?)) <> ?".repeat(prefixes.len())
}

fn twice(prefixes: &[String]) -> impl Iterator<Item = &dyn ToSql> {
    prefixes
        .iter()
        .flat_map(|prefix| [prefix as &dyn ToSql, prefix])
}

/// path が prefix で始まる行を消す。LIKE と違い、_ や % や大文字小文字で別のフォルダを巻き込まず、索引も使える。 / Exact, indexed prefix match, unlike LIKE.
fn delete_prefix(connection: &Connection, table: &str, prefix: &str) -> rusqlite::Result<()> {
    let mut end = prefix.to_string();
    let last = end.pop().map_or('\0', |last| {
        char::from_u32(u32::from(last) + 1).unwrap_or(char::MAX)
    });
    end.push(last);
    let sql = format!("DELETE FROM {table} WHERE path >= ? AND path < ?");
    connection.prepare_cached(&sql)?.execute([prefix, &end])?;
    Ok(())
}

fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

/// song database更新用クラス。
pub(super) struct SongDatabaseUpdater<'a> {
    accessor: &'a SqliteSongDatabaseAccessor,
    task: &'a SongUpdateTask,
    roots: Vec<String>,
    information: Option<&'a SongInformationAccessor>,
}

impl<'a> SongDatabaseUpdater<'a> {
    pub fn new(
        accessor: &'a SqliteSongDatabaseAccessor,
        task: &'a SongUpdateTask,
        information: Option<&'a SongInformationAccessor>,
    ) -> Self {
        let mut roots = Vec::new();
        for root in task.roots() {
            let root = normalize(Path::new(root)).to_string_lossy().into_owned();
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        Self {
            accessor,
            task,
            roots,
            information,
        }
    }

    /// データベースを更新する。最後まで更新したかどうかを返す
    pub fn update(&self) -> bool {
        let start = Instant::now();
        let completed = self.run().unwrap_or_else(|error| {
            log::error!("楽曲データベース更新時の例外:{error}");
            false
        });
        let time = start.elapsed().as_millis();
        let count = self.task.progress().updated;
        let result = if completed {
            "楽曲更新完了"
        } else {
            "楽曲更新終了(未完了)"
        };
        let average = match u128::try_from(count) {
            Ok(count) if count > 0 => (time / count).to_string(),
            _ => "不明".into(),
        };
        log::info!("{result} : Time - {time} 更新譜面数 - {count} 1曲あたりの時間 - {average}");
        completed
    }

    fn run(&self) -> rusqlite::Result<bool> {
        let mut property = Property::new(self)?;
        // 全更新でも先に消さない。更新中も選曲でき、登録し直さなかった行は最後に消す。
        // A rebuild does not empty the tables first: songs stay selectable, and rows not rewritten are removed at the end.
        if !self.task.is_rebuild() {
            self.delete_outside_roots(&mut property);
        }
        match self.update_folders(&mut property) {
            Ok(()) => Ok(!property.has_failed),
            Err(Stop::Cancelled) => {
                log::info!("楽曲更新を中断しました");
                property.flush_cancelled()?;
                Ok(false)
            }
            Err(Stop::Database(error)) => Err(error),
        }
    }

    fn update_folders(&self, property: &mut Property<'a>) -> Result<(), Stop> {
        let task = self.task;
        let paths: Vec<PathBuf> = match task.path() {
            Some(path) => vec![normalize(Path::new(path))],
            None => self.roots.iter().map(PathBuf::from).collect(),
        };
        task.set_phase(Phase::Scanning);
        let mut folders = Vec::new();
        for path in &paths {
            let archives = self.accessor.archives;
            if archives.scan && archives.extract_mode == SongArchiveExtractMode::SongDirectory {
                self.migrate_archives(path, property)?;
            }
            match self.scan(path)? {
                Ok(mut folder) => {
                    if task.path().is_none() {
                        folder.needs_update = !self.is_registered_root(&folder, property);
                    }
                    folders.push(folder);
                }
                Err(error) => {
                    // 外付けドライブが外れている場合など。登録済みの行は残す。 / E.g. a disconnected drive; its rows are kept.
                    log::error!("楽曲データベース更新時の例外:{error}");
                    property.keep_prefix(stored_folder(path));
                }
            }
        }
        let total: usize = folders.iter().map(BmsFolder::count_charts).sum();
        task.set_total(total as i32);
        task.set_phase(Phase::Updating);
        let has_folders = !folders.is_empty();
        // 処理済みのツリーは手放す。 / Let go of processed trees.
        for folder in folders {
            folder.process(property)?;
        }
        if task.path().is_some() && has_folders {
            self.add_missing_parents(&paths[0], property)?;
        }
        property.flush()?;
        task.set_phase(Phase::Finishing);
        if task.is_rebuild() {
            // 読めなかったフォルダの行は、なくなったとは限らないので残す。 / Rows of unreadable folders may still be valid.
            let kept = std::mem::take(&mut property.kept_prefixes);
            let time = property.update_time as i32;
            property.add(move |connection| {
                let outdated = format!(" WHERE adddate IS NOT ?{}", not_under(&kept));
                for table in ["folder", "song"] {
                    let params = std::iter::once(&time as &dyn ToSql).chain(twice(&kept));
                    let sql = format!("DELETE FROM {table}{outdated}");
                    connection.execute(&sql, params_from_iter(params))?;
                }
                Ok(())
            });
        }
        property.add(finish_resource_update);
        property.flush()
    }

    /// ルートディレクトリに含まれないフォルダの削除。登録時と同じ表記の、区切り文字までを含むルートで比べる。
    /// LIKE では "bms" が "bms2" にも一致し、表記が違うと登録済みの曲がすべて消える。
    ///
    /// Compares with the roots as stored, including the separator: with LIKE, "bms" also matches "bms2", and a root
    /// spelled differently from the stored paths would delete every song below it.
    fn delete_outside_roots(&self, property: &mut Property) {
        let prefixes = self.roots.iter().map(|root| stored_folder(Path::new(root)));
        let prefixes: Vec<_> = prefixes.collect();
        property.add(move |connection| {
            let outside = not_under(&prefixes);
            let sql = format!(
                "DELETE FROM folder WHERE path NOT LIKE 'LR2files%' AND path NOT LIKE '%.lr2folder'{outside}"
            );
            connection.execute(&sql, params_from_iter(twice(&prefixes)))?;
            let sql = format!("DELETE FROM song WHERE path IS NOT NULL{outside}");
            connection.execute(&sql, params_from_iter(twice(&prefixes)))?;
            Ok(())
        });
    }

    /// 全更新で、変更のないルート直下の譜面を毎回解析し直さないための確認。 / Avoids decoding charts directly in an unchanged root on every update.
    fn is_registered_root(&self, folder: &BmsFolder, property: &Property) -> bool {
        let sql = "SELECT date, adddate, parent FROM folder WHERE path = ?";
        let records = query(&property.connection, sql, [stored_folder(&folder.path)]);
        let records: Vec<FolderData> = records.unwrap_or_default();
        records.iter().any(|record| {
            i64::from(record.date) == folder.modified
                && property.is_current(record.adddate)
                && parent_crc(&folder.path, &self.roots) == record.parent
        })
    }

    /// 1フォルダだけの更新で、ルートまでの未登録の親フォルダを足す。ないと、選曲画面でルートからたどれない。
    /// 日付は入れず、次の全体の更新で登録し直す。
    ///
    /// Adds missing folders between an updated folder and its root; without them the select screen cannot reach it.
    /// They carry no date, so the next full update registers them properly.
    fn add_missing_parents(&self, path: &Path, property: &mut Property) -> rusqlite::Result<()> {
        for parent in path.ancestors().skip(1) {
            if !self.roots.iter().any(|root| parent.starts_with(root)) {
                return Ok(());
            }
            let sql = "SELECT 1 FROM folder WHERE path = ?";
            let stored = stored_folder(parent);
            if !property.connection.prepare_cached(sql)?.exists([&stored])? {
                property.add_folder(&FolderData {
                    title: java_path::name(parent),
                    path: stored,
                    parent: parent_crc(parent, &self.roots),
                    date: -1,
                    adddate: property.update_time as i32,
                    ..FolderData::default()
                });
            }
        }
        Ok(())
    }

    /// フォルダか、アーカイブ内を指すパスを探索する。 / Scans a folder, or the archive a virtual path points into.
    fn scan(&self, start: &Path) -> Result<io::Result<BmsFolder>, Cancelled> {
        let scans_archives = self.accessor.archives.scan;
        let archive = scans_archives.then(|| archive::archive_path(start));
        let archive = archive.flatten().filter(|archive| archive.is_file());
        if let Some(archive) = archive {
            return Ok(self.scan_single_archive(&archive));
        }
        let mut scanner = Scanner {
            task: self.task,
            scans_archives,
            start,
            open_folders: Vec::new(),
            result: None,
        };
        walk(start, &mut scanner)?;
        Ok(scanner.result.ok_or_else(|| {
            let message = format!("楽曲フォルダを読み込めません : {}", start.display());
            io::Error::other(message)
        }))
    }

    fn scan_single_archive(&self, archive: &Path) -> io::Result<BmsFolder> {
        let modified = modified_seconds(&fs::metadata(archive)?);
        let folder = BmsFolder::from_archive(archive, modified)?;
        if folder.charts.is_empty() {
            let message = format!("楽曲アーカイブに譜面がありません : {}", archive.display());
            return Err(io::Error::other(message));
        }
        self.task.add_found(folder.charts.len());
        Ok(folder)
    }

    /// 圧縮ファイルを曲のフォルダに展開する
    fn migrate_archives(&self, start: &Path, property: &mut Property) -> Result<(), Cancelled> {
        let mut finder = ArchiveFinder {
            task: self.task,
            start,
            archives: Vec::new(),
        };
        walk(start, &mut finder)?;
        for archive in finder.archives {
            // 展開は大量のファイルを書くので、プレイ中は行わない。 / Extraction writes many files; not during play.
            self.task.await_writable()?;
            let normalized = java_path::normalize(&java_path::absolute(&archive));
            let archive = archive.display();
            match archive::expand_to_song_directory(&normalized) {
                Ok(destination) => {
                    delete_archive_records(property, &normalized);
                    let destination = destination.display();
                    log::info!("楽曲アーカイブを展開しました : {archive} -> {destination}");
                }
                Err(error) => log::warn!("楽曲アーカイブ展開失敗:{archive} : {error}"),
            }
        }
        Ok(())
    }
}

fn delete_archive_records(property: &mut Property, archive: &Path) {
    let archive = archive.to_string_lossy();
    let escaped = archive.replace('\\', "\\\\").replace('%', "\\%");
    let pattern = format!("{}!%", escaped.replace('_', "\\_"));
    property.add(move |connection| {
        for table in ["song", "folder"] {
            let sql = format!("DELETE FROM {table} WHERE path LIKE ? ESCAPE '\\'");
            connection.execute(&sql, [&pattern])?;
        }
        Ok(())
    });
}

/// 中を見ないフォルダ
fn is_skipped(directory: &Path, start: &Path) -> bool {
    (directory != start && is_hidden(directory)) || archive::is_archive_storage_directory(directory)
}

struct ArchiveFinder<'a> {
    task: &'a SongUpdateTask,
    start: &'a Path,
    archives: Vec<PathBuf>,
}

impl Visitor for ArchiveFinder<'_> {
    fn enter(&mut self, directory: &Path, _: &Metadata) -> Result<bool, Cancelled> {
        self.task.check_cancelled()?;
        Ok(!is_skipped(directory, self.start))
    }

    fn file(&mut self, file: &Path, _: &Metadata) {
        if !is_hidden(file) && archive::is_supported_archive(file) {
            self.archives.push(file.into());
        }
    }

    // 続く探索で記録する。 / Logged by the scan that follows.
    fn failed(&mut self, _: &Path, _: &io::Error, _: bool) {}

    fn leave(&mut self, _: &Path, _: Option<io::Error>) {}
}

struct Scanner<'a> {
    task: &'a SongUpdateTask,
    scans_archives: bool,
    start: &'a Path,
    /// 探索中のフォルダと、それを含むフォルダ
    open_folders: Vec<BmsFolder>,
    result: Option<BmsFolder>,
}

impl Visitor for Scanner<'_> {
    fn enter(&mut self, directory: &Path, metadata: &Metadata) -> Result<bool, Cancelled> {
        self.task.check_cancelled()?;
        if is_skipped(directory, self.start) {
            return Ok(false);
        }
        let folder = BmsFolder::new(
            directory.into(),
            java_path::name(directory),
            modified_seconds(metadata),
        );
        self.open_folders.push(folder);
        Ok(true)
    }

    fn file(&mut self, file: &Path, metadata: &Metadata) {
        let Some(parent) = self.open_folders.last_mut() else {
            return;
        };
        if is_hidden(file) {
            return;
        }
        let modified = modified_seconds(metadata);
        if self.scans_archives && archive::is_supported_archive(file) {
            match BmsFolder::from_archive(file, modified) {
                Ok(archive) if archive.charts.is_empty() => {}
                Ok(archive) => {
                    self.task.add_found(archive.charts.len());
                    parent.folders.push(archive);
                }
                Err(error) => {
                    log::warn!("楽曲アーカイブ読み込み失敗:{} : {error}", file.display());
                }
            }
        } else if parent.add_file(file, modified) {
            self.task.add_found(1);
        }
    }

    fn failed(&mut self, path: &Path, error: &io::Error, is_gone: bool) {
        log::warn!("楽曲ファイル探索中の例外:{} : {error}", path.display());
        if let Some(parent) = self.open_folders.last_mut().filter(|_| !is_gone) {
            parent.unreadable.insert(stored_path(path));
            parent.unreadable.insert(stored_folder(path));
        }
    }

    fn leave(&mut self, directory: &Path, error: Option<io::Error>) {
        let Some(mut folder) = self.open_folders.pop() else {
            return;
        };
        if let Some(error) = error {
            log::warn!("楽曲フォルダ探索中の例外:{} : {error}", directory.display());
            folder.is_partly_listed = true;
        }
        match self.open_folders.last_mut() {
            Some(parent) => parent.folders.push(folder),
            None => self.result = Some(folder),
        }
    }
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    extensions.iter().any(|extension| name.ends_with(extension))
}

fn is_preview_file(name: &str) -> bool {
    (name.starts_with("preview") || name.starts_with("_preview"))
        && has_extension(name, &[".wav", ".ogg", ".mp3", ".flac"])
}

fn is_chart_file(name: &str) -> bool {
    has_extension(name, &[".bms", ".bme", ".bml", ".pms", ".bmson"])
}

fn is_hidden_entry(entry: &str) -> bool {
    entry
        .split(['/', '\\'])
        .any(|name| !matches!(name, "." | "..") && name.starts_with('.'))
}

struct ChartFile {
    path: PathBuf,
    modified: i64,
}

/// A chart to (re)process
struct UpdateTarget {
    path: PathBuf,
    stored: String,
    modified: i64,
    /// `content` of the stored row; `None` for a chart new to the database
    previous_content: Option<i32>,
}

struct DecodedSong {
    song: SongData,
    has_sound: bool,
    check: Option<ResourceCheck>,
    information: Option<SongInformation>,
}

struct BmsFolder {
    path: PathBuf,
    title: String,
    modified: i64,
    needs_update: bool,
    /// 読めなかった直下のファイルとフォルダの登録パス。なくなったとは限らないので行を消さない。 / Stored paths of unreadable children; their rows are kept.
    unreadable: HashSet<String>,
    /// 一覧の途中で失敗した。何がなくなったか分からないので行を消さない。 / Listing failed midway, so nothing is known to be gone.
    is_partly_listed: bool,
    has_text: bool,
    charts: Vec<ChartFile>,
    folders: Vec<BmsFolder>,
    /// 圧縮ファイルの中のファイル。小文字にした名前
    archive_entries: HashSet<String>,
    preview: Option<String>,
}

impl BmsFolder {
    fn new(path: PathBuf, title: String, modified: i64) -> Self {
        Self {
            path,
            title,
            modified,
            needs_update: true,
            unreadable: HashSet::new(),
            is_partly_listed: false,
            has_text: false,
            charts: Vec::new(),
            folders: Vec::new(),
            archive_entries: HashSet::new(),
            preview: None,
        }
    }

    fn from_archive(archive: &Path, modified: i64) -> io::Result<Self> {
        let contents = archive::read_contents(archive)?;
        let root = archive::virtual_root(archive, contents.root_directory.as_deref())?;
        let mut folder = Self::new(root, java_path::name(archive), modified);
        folder.add_archive_files(archive, &contents)?;
        Ok(folder)
    }

    fn add_name(&mut self, name: &str) {
        let lower_case = name.to_lowercase();
        self.has_text |= lower_case.ends_with(".txt");
        if self.preview.is_none() && is_preview_file(&lower_case) {
            self.preview = Some(name.into());
        }
    }

    /// 譜面を足したかどうかを返す
    fn add_file(&mut self, file: &Path, modified: i64) -> bool {
        let name = java_path::name(file);
        self.add_name(&name);
        let is_chart = is_chart_file(&name.to_lowercase());
        if is_chart {
            let path = file.into();
            self.charts.push(ChartFile { path, modified });
        }
        is_chart
    }

    fn add_archive_files(&mut self, archive: &Path, contents: &ArchiveContents) -> io::Result<()> {
        let root = contents.root_directory.as_deref();
        let prefix = root.map_or(String::new(), |root| format!("{root}/"));
        for entry in &contents.entries {
            if is_hidden_entry(entry) || !entry.starts_with(&prefix) {
                continue;
            }
            self.add_name(entry.rsplit('/').next().unwrap_or(entry));
            self.archive_entries.insert(entry.to_lowercase());
            if archive::is_chart_entry(entry) {
                self.charts.push(ChartFile {
                    path: archive::virtual_path(archive, entry, root)?,
                    modified: self.modified,
                });
            }
        }
        Ok(())
    }

    /// 確認の対象になる譜面数。譜面のあるフォルダより下は対象外。 / Charts to check; nothing below a folder with charts is.
    fn count_charts(&self) -> usize {
        if self.charts.is_empty() {
            self.folders.iter().map(Self::count_charts).sum()
        } else {
            self.charts.len()
        }
    }

    /// 1つのフォルダの失敗で更新全体を止めない。 / A failure in one folder does not stop the update.
    fn process(self, property: &mut Property) -> Result<(), Cancelled> {
        if !property.processed.insert(self.path.clone()) {
            // 別のルートの中にあるルート。 / A root inside another root.
            property.task.add_processed(self.count_charts());
            return Ok(());
        }
        let path = self.path.clone();
        match self.process_directory(property) {
            Ok(()) => Ok(()),
            Err(Stop::Cancelled) => Err(Cancelled),
            Err(Stop::Database(error)) => {
                log::error!("楽曲データベース更新時の例外:{} : {error}", path.display());
                property.has_failed = true;
                property.keep_prefix(stored_folder(&path));
                Ok(())
            }
        }
    }

    /// 登録済みの譜面
    fn stored_songs(&self, property: &Property, prefix: &str) -> rusqlite::Result<Vec<SongData>> {
        let columns = "SELECT path, parent, date, adddate, preview, content FROM song";
        if let Some(archive) = archive::archive_path(&self.path) {
            let name = stored_path(&archive);
            // Include old nested records using an indexed, case-sensitive prefix range.
            // '"' immediately follows the virtual-path marker '!' in binary order.
            let sql = format!("{columns} WHERE path >= ? AND path < ?");
            let range = [format!("{name}!"), format!("{name}\"")];
            return query(&property.connection, &sql, range);
        }
        let sql = format!("{columns} WHERE folder = ?");
        let crc = crc_of(&self.path, property.roots);
        let mut songs: Vec<SongData> = query(&property.connection, &sql, [crc])?;
        songs.retain(|song| {
            song.path()
                .is_some_and(|path| is_direct_child(path, prefix))
        });
        Ok(songs)
    }

    fn process_directory(mut self, property: &mut Property) -> Result<(), Stop> {
        property.task.check_cancelled()?;
        let prefix = stored_folder(&self.path);
        for path in &self.unreadable {
            property.keep_prefix(path.clone());
        }
        if self.is_partly_listed {
            property.keep_prefix(prefix.clone());
        }
        let songs = self.stored_songs(property, &prefix)?;
        let mut stored_folders: Vec<FolderData> = query(
            &property.connection,
            "SELECT path,date,adddate FROM folder WHERE parent = ?",
            [crc_of(&self.path, property.roots)],
        )?;
        stored_folders.retain(|folder| is_direct_child(&folder.path, &prefix));

        let updated = self.process_charts(songs, property)?;
        property.task.add_updated(updated);
        property.task.add_processed(self.charts.len());

        let folders = std::mem::take(&mut self.folders);
        let contains_charts = !self.charts.is_empty();
        let mut children = Vec::with_capacity(folders.len());
        for mut folder in folders {
            let stored = stored_folder(&folder.path);
            let position = stored_folders
                .iter()
                .position(|record| record.path == stored);
            if let Some(position) = position {
                let record = stored_folders.remove(position);
                let is_unchanged = i64::from(record.date) == folder.modified;
                if is_unchanged && property.is_current(record.adddate) {
                    folder.needs_update = false;
                }
            }
            children.push(folder);
        }
        if !contains_charts {
            for folder in children {
                folder.process(property)?;
            }
        }
        // folderテーブルの更新
        if self.needs_update {
            property.add_folder(&FolderData {
                title: self.title,
                path: prefix,
                parent: parent_crc(&self.path, property.roots),
                date: self.modified as i32,
                adddate: property.update_time as i32,
                ..FolderData::default()
            });
        }
        // ディレクトリ内に存在しないフォルダレコードを削除
        for FolderData { path, .. } in stored_folders {
            if !self.is_partly_listed && !self.unreadable.contains(&path) {
                property.add(move |connection| {
                    delete_prefix(connection, "folder", &path)?;
                    delete_prefix(connection, "song", &path)
                });
            }
        }
        match property.flush_if_full() {
            Err(Stop::Database(error)) => {
                // 溜めたまま次の機会に書く。最後まで書けなければ更新の失敗になる。 / Stays queued for the next flush; the last one reports failure.
                log::warn!("楽曲データベースの書き込みを後で再試行します : {error}");
                Ok(())
            }
            result => result,
        }
    }

    /// 追加、更新した譜面数を返す
    fn process_charts(
        &self,
        songs: Vec<SongData>,
        property: &mut Property,
    ) -> Result<usize, Cancelled> {
        let lookup = OnceLock::new();
        let mut targets = Vec::new();
        // Unchanged charts whose resources must be checked again.
        let mut full_rechecks = Vec::new();
        let mut stored_rechecks = Vec::new();
        let paths = songs.iter().enumerate();
        let paths = paths.filter_map(|(index, song)| Some((song.path()?.to_string(), index)));
        let mut unseen: HashMap<String, usize> = paths.collect();
        for chart in &self.charts {
            let stored = stored_path(&chart.path);
            let record = unseen.remove(&stored).map(|index| &songs[index]);
            let target = UpdateTarget {
                path: chart.path.clone(),
                stored,
                modified: chart.modified,
                previous_content: record.map(|song| song.content),
            };
            let record = record.filter(|song| {
                i64::from(song.date) == chart.modified && property.is_current(song.adddate)
            });
            let Some(record) = record else {
                targets.push(target);
                continue;
            };
            self.update_unchanged(&target, record, property);
            let missing = SongData::CONTENT_MISSING_RESOURCE | SongData::CONTENT_MISSING_IMAGE;
            if property.task.is_rebuild() {
                // Already rewritten before this rebuild was interrupted.
            } else if self.needs_update {
                // Files were added, removed or renamed in this folder.
                full_rechecks.push(target);
            } else if record.content & missing != 0 {
                // Missing files may have been added to a subfolder.
                stored_rechecks.push(target);
            }
        }
        let has_information = property.information.is_some();
        let decoded = property.map_charts(&targets, |target| {
            self.decode(target, &lookup, has_information)
        })?;
        let mut count = 0;
        for (target, decoded) in targets.iter().zip(decoded) {
            if let Some(decoded) = decoded.flatten() {
                count += usize::from(self.register(target, decoded, property));
            }
        }
        // ディレクトリ内のファイルに存在しないレコードを削除
        for song in &songs {
            if let Some(path) = song.path()
                && unseen.contains_key(path)
                && !self.is_partly_listed
                && !self.unreadable.contains(path)
            {
                property.delete_song(path.into());
            }
        }
        recheck_resources(full_rechecks, stored_rechecks, &lookup, property)?;
        Ok(count)
    }

    /// 変わっていない譜面の、親フォルダとプレビューだけを直す
    fn update_unchanged(&self, target: &UpdateTarget, record: &SongData, property: &mut Property) {
        // ルートの追加や削除で、最上位に表示するフォルダが変わる。 / Adding or removing roots changes what is at the top level.
        let parent = parent_crc(target.path.parent().unwrap_or(&self.path), property.roots);
        let mut set = |column: &str, value: String| {
            let sql = format!("UPDATE song SET {column}=? WHERE path=?");
            let path = target.stored.clone();
            property.add(move |connection| connection.execute(&sql, [&value, &path]).map(|_| ()));
        };
        if parent != record.parent {
            set("parent", parent);
        }
        let preview = self.resolve_preview(&target.path, &record.preview);
        if preview != record.preview {
            set("preview", preview);
        }
    }

    fn decode(
        &self,
        target: &UpdateTarget,
        lookup: &OnceLock<FolderLookup>,
        has_information: bool,
    ) -> Option<DecodedSong> {
        let model = decode_chart(&target.path)?;
        let has_sound = !model.wav_list.is_empty();
        let song = SongData::from_model_with(model, self.has_text, false);
        let model = song.model()?.clone();
        let information = has_information.then(|| SongInformation::new(&model));
        let information = information.transpose().unwrap_or_else(|error| {
            let path = &target.stored;
            log::warn!("楽曲情報の更新をスキップしました : {path} : {error}");
            None
        });
        Some(DecodedSong {
            check: check_resources(&model, &target.path, lookup),
            song,
            has_sound,
            information,
        })
    }

    /// 登録したかどうかを返す。ノーツも音もない譜面は登録しない
    fn register(
        &self,
        target: &UpdateTarget,
        decoded: DecodedSong,
        property: &mut Property,
    ) -> bool {
        let mut song = decoded.song;
        if song.notes == 0 && !decoded.has_sound {
            property.delete_song(target.stored.clone());
            return false;
        }
        if song.difficulty == 0 {
            song.difficulty = guess_difficulty(&song);
        }
        song.preview = self.resolve_preview(&target.path, &song.preview);
        let tag = property.tags.get(song.sha256()).cloned();
        let favorite = property.favorites.get(song.sha256()).copied();
        if let Some(model) = song.model().cloned() {
            for plugin in &property.accessor.plugins {
                plugin.update(&model, &mut song);
            }
        }
        let folder = target.path.parent().unwrap_or(&self.path);
        song.tag = tag.unwrap_or_default();
        song.set_path(target.stored.clone());
        song.folder = crc_of(folder, property.roots);
        song.parent = parent_crc(folder, property.roots);
        song.date = target.modified as i32;
        song.favorite = favorite.unwrap_or(0);
        song.adddate = property.update_time as i32;
        if let Some(check) = decoded.check {
            song.content = check.apply_content(song.content);
            property.write_resource(target, check);
        }
        property.add_song(&song, decoded.information);
        true
    }

    fn resolve_preview(&self, chart: &Path, preview: &str) -> String {
        if preview.is_empty() {
            return self.preview.clone().unwrap_or_default();
        }
        if self.preview_exists(chart, preview) {
            return preview.into();
        }
        let separator = preview.rfind(['/', '\\']);
        let extension = preview.rfind('.').filter(|&dot| separator < Some(dot));
        let fallback = extension.and_then(|extension| {
            let extensions = [".ogg", ".mp3", ".flac"].iter();
            extensions
                .map(|other| format!("{}{other}", &preview[..extension]))
                .find(|fallback| self.preview_exists(chart, fallback))
        });
        fallback.unwrap_or_else(|| preview.into())
    }

    fn preview_exists(&self, chart: &Path, preview: &str) -> bool {
        let folder = chart.parent().unwrap_or(&self.path);
        let candidate = java_path::normalize(&folder.join(preview));
        match archive::entry_name(&candidate) {
            Some(entry) => self.archive_entries.contains(&entry.to_lowercase()),
            None => candidate.is_file(),
        }
    }
}

/// 難易度の定義がない譜面の難易度を、タイトルかノーツ数から決める
fn guess_difficulty(song: &SongData) -> i32 {
    let subtitle = song.subtitle.to_lowercase();
    let title = format!("{}{}", song.title, song.subtitle).to_lowercase();
    let names = [
        ("beginner", 1),
        ("normal", 2),
        ("hyper", 3),
        ("another", 4),
        ("insane", 5),
        ("leggendaria", 5),
    ];
    let find = |text: &str| names.iter().find(|(name, _)| text.contains(name));
    match find(&subtitle).or_else(|| find(&title)) {
        Some(&(_, difficulty)) => difficulty,
        None => match song.notes {
            ..250 => 1,
            250..600 => 2,
            600..1000 => 3,
            1000..2000 => 4,
            _ => 5,
        },
    }
}

/// Rechecks unchanged charts without rewriting their song rows (which would
/// reset adddate). Charts recorded as missing files are re-resolved from the
/// stored names; charts in a changed folder are decoded again.
fn recheck_resources(
    mut full: Vec<UpdateTarget>,
    stored: Vec<UpdateTarget>,
    lookup: &OnceLock<FolderLookup>,
    property: &mut Property,
) -> Result<(), Cancelled> {
    for target in stored {
        let warn = |error: &dyn std::fmt::Display| {
            log::warn!("リソース再チェック失敗 : {} : {error}", target.stored);
        };
        let check = match stored_resource_check(&property.connection, &target.stored) {
            Ok(Some(check)) => check,
            Ok(None) => {
                full.push(target);
                continue;
            }
            Err(error) => {
                warn(&error);
                continue;
            }
        };
        match check.recheck(&resource_lookup(&target.path, lookup)) {
            Ok(check) => property.update_resource(&target, check),
            Err(error) => warn(&error),
        }
    }
    let checks = property.map_charts(&full, |target| {
        let model: BmsModel = decode_chart(&target.path)?;
        check_resources(&model, &target.path, lookup)
    })?;
    for (target, check) in full.iter().zip(checks) {
        if let Some(check) = check.flatten() {
            property.update_resource(target, check);
        }
    }
    Ok(())
}

type RunWrite = dyn Fn(&Connection) -> rusqlite::Result<()>;

/// 溜めておく書き込み1件。溜めた順に実行する。 / One queued write; run in the order queued.
struct Write {
    run: Box<RunWrite>,
    /// 譜面と一緒に保存する楽曲情報
    information: Option<SongInformation>,
}

/// 更新1回分の状態と、まだ書いていない変更。更新スレッドだけが使う。 / State and unwritten changes of one update; used by the updating thread only.
struct Property<'a> {
    accessor: &'a SqliteSongDatabaseAccessor,
    task: &'a SongUpdateTask,
    roots: &'a [String],
    information: Option<&'a SongInformationAccessor>,
    tags: HashMap<String, String>,
    favorites: HashMap<String, i32>,
    update_time: i64,
    /// 読み取り専用。書き込みは [`Self::add`] で溜める。 / For reading only; queue writes with [`Self::add`].
    connection: Connection,
    writer: Connection,
    writes: VecDeque<Write>,
    /// 処理したフォルダ / folders already processed
    processed: HashSet<PathBuf>,
    /// 確認できなかったフォルダ。全更新でも下の行を消さない。 / Folders that could not be checked; a rebuild keeps their rows.
    kept_prefixes: Vec<String>,
    has_failed: bool,
}

impl<'a> Property<'a> {
    fn new(updater: &'a SongDatabaseUpdater<'a>) -> rusqlite::Result<Self> {
        let connection = open(&updater.accessor.path)?;
        // 楽曲のタグ,FAVORITEの保持
        let (tags, favorites) = updater.accessor.kept_values(&connection)?;
        let rebuild_time = updater.task.rebuild_time();
        Ok(Self {
            accessor: updater.accessor,
            task: updater.task,
            roots: &updater.roots,
            information: updater.information,
            tags,
            favorites,
            update_time: rebuild_time.unwrap_or_else(|| chrono::Utc::now().timestamp()),
            connection,
            writer: open(&updater.accessor.path)?,
            writes: VecDeque::new(),
            processed: HashSet::new(),
            kept_prefixes: Vec::new(),
            has_failed: false,
        })
    }

    fn keep_prefix(&mut self, prefix: String) {
        if !self.kept_prefixes.contains(&prefix) {
            self.kept_prefixes.push(prefix);
        }
    }

    /// 全更新ではこの更新で登録し直した行だけが最新。 / In a rebuild only rows it has rewritten are current.
    fn is_current(&self, adddate: i32) -> bool {
        !self.task.is_rebuild() || adddate == self.update_time as i32
    }

    /// 譜面を並列に解析する。プレイ中はこのスレッドだけで行う。 / Decodes in parallel, or on this thread alone during play.
    fn map_charts<T: Sync, R: Send + Sync>(
        &self,
        charts: &[T],
        decode: impl Fn(&T) -> R + Sync,
    ) -> Result<Vec<Option<R>>, Cancelled> {
        let decode = |chart: &T| (!self.task.is_cancelled()).then(|| decode(chart));
        let results = if charts.len() <= 1 || self.task.is_write_held() {
            charts.iter().map(decode).collect()
        } else {
            let processors = thread::available_parallelism().map_or(1, NonZero::get);
            let workers = (processors - 1).clamp(1, charts.len());
            let next = AtomicUsize::new(0);
            let results: Vec<OnceLock<R>> = charts.iter().map(|_| OnceLock::new()).collect();
            let work = || {
                while let Some(index) = Some(next.fetch_add(1, Ordering::Relaxed))
                    && let Some(chart) = charts.get(index)
                {
                    if let Some(result) = decode(chart) {
                        // 1つの譜面を解析するのは1つのスレッドだけ
                        let _ = results[index].set(result);
                    }
                }
            };
            thread::scope(|scope| {
                for _ in 1..workers {
                    scope.spawn(work);
                }
                work();
            });
            results.into_iter().map(OnceLock::into_inner).collect()
        };
        // 中断時の結果は欠けているので使わない。 / Results are incomplete once cancelled.
        self.task.check_cancelled()?;
        Ok(results)
    }

    fn add(&mut self, run: impl Fn(&Connection) -> rusqlite::Result<()> + 'static) {
        self.writes.push_back(Write {
            run: Box::new(run),
            information: None,
        });
    }

    fn add_folder(&mut self, folder: &FolderData) {
        let row = folder_row(folder);
        self.add(move |connection| insert_folder(connection, &row));
    }

    /// 譜面モデルを抱えないよう、行の値だけを溜める。 / Keeps only the row values, not the chart model.
    fn add_song(&mut self, song: &SongData, information: Option<SongInformation>) {
        let row = song_row(song);
        self.writes.push_back(Write {
            run: Box::new(move |connection| insert_song(connection, &row)),
            information,
        });
    }

    fn delete_song(&mut self, path: String) {
        self.add(move |connection| {
            connection
                .prepare_cached("DELETE FROM song WHERE path = ?")?
                .execute(params![path])?;
            Ok(())
        });
    }

    /// Writes the details row of a freshly checked chart. Rows of charts that
    /// had no missing files before are absent, so complete results only delete
    /// when something was recorded.
    fn write_resource(&mut self, target: &UpdateTarget, check: ResourceCheck) {
        let missing = SongData::CONTENT_MISSING_RESOURCE | SongData::CONTENT_MISSING_IMAGE;
        let previous = target.previous_content.filter(|&content| content >= 0);
        let had_row = previous.is_some_and(|content| content & missing != 0);
        if !check.is_complete() || had_row {
            let path = target.stored.clone();
            let time = self.update_time;
            self.add(move |connection| write_resource_check(connection, &path, &check, time));
        }
    }

    /// Stores a recheck of an unchanged chart: details row and content flags.
    fn update_resource(&mut self, target: &UpdateTarget, check: ResourceCheck) {
        let bits = check.apply_content(0);
        self.write_resource(target, check);
        let previous = target.previous_content.filter(|&content| content >= 0);
        if previous.is_none_or(|content| content & RESOURCE_CONTENT_MASK != bits) {
            let path = target.stored.clone();
            self.add(move |connection| write_resource_content(connection, &path, bits));
        }
    }

    fn flush_if_full(&mut self) -> Result<(), Stop> {
        let limit = if self.task.is_write_held() {
            HELD_LIMIT
        } else {
            BATCH_SIZE
        };
        if self.writes.len() >= limit {
            self.flush()?;
        }
        Ok(())
    }

    /// 溜めた変更をすべて書く。保留中なら待つ。 / Writes everything queued, waiting while writes are held.
    fn flush(&mut self) -> Result<(), Stop> {
        while !self.writes.is_empty() {
            self.task.await_writable()?;
            self.write_batch()?;
        }
        Ok(())
    }

    /// 中断時、書き込める状態なら解析済みの分を残す。 / On cancellation, keeps what was decoded if writing is allowed.
    fn flush_cancelled(&mut self) -> rusqlite::Result<()> {
        while !self.writes.is_empty() && !self.task.is_write_held() {
            self.write_batch()?;
        }
        Ok(())
    }

    fn write_batch(&mut self) -> rusqlite::Result<()> {
        let size = self.writes.len().min(BATCH_SIZE);
        let mut retry = 0;
        while let Err(error) = self.try_write(size) {
            if !is_busy(&error) || retry >= BUSY_RETRIES {
                return Err(error);
            }
            // 他の接続が書き込み中。確定していないので、同じ分をやり直す。 / Another writer holds the database; nothing was committed.
            log::info!("楽曲データベースが使用中のため再試行します : {error}");
            retry += 1;
        }
        self.writes.drain(..size);
        Ok(())
    }

    fn try_write(&mut self, size: usize) -> rusqlite::Result<()> {
        // 楽曲情報を先に確定する。逆順で中断すると、譜面が登録済みとみなされて情報が作られない。
        // Information is committed first: otherwise an interruption would leave registered charts without it.
        let information = self
            .information
            .filter(|information| information.start_update());
        let result = self.write_songs(size, information);
        if let Some(information) = information {
            information.end_update();
        }
        result
    }

    fn write_songs(
        &mut self,
        size: usize,
        information: Option<&SongInformationAccessor>,
    ) -> rusqlite::Result<()> {
        let transaction = self.writer.transaction()?;
        for write in self.writes.iter().take(size) {
            if let (Some(accessor), Some(information)) = (information, &write.information) {
                accessor.update(information);
            }
            match (write.run)(&transaction) {
                Err(error) if is_busy(&error) => return Err(error),
                // 1件の不正な値で更新全体を止めない。 / One bad row does not stop the update.
                Err(error) => log::warn!("楽曲データベース書き込み失敗 : {error}"),
                Ok(()) => {}
            }
        }
        if let Some(information) = information {
            information.end_update();
        }
        transaction.commit()
    }
}

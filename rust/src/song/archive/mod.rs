//! Registry and path-based facade for song archives. Add a format to [`song_archive::Format`] to
//! support another archive format.
//!
//! 圧縮ファイルの中のファイルは `song.zip!/folder/chart.bms` のようなパスで表す。`song.zip!-folder/chart.bms` は、
//! 全体を含むフォルダを隠した表記で、中身は同じファイルを指す。

mod archive_index_cache;
mod archive_song_resource;
mod rar_song_archive;
mod song_archive;
mod zip_song_archive;

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use archive_index_cache::{ArchiveIndexCache, Entries};
pub use archive_song_resource::ArchiveSongResource;
pub use song_archive::Active;
use song_archive::{Format, MAX_EXTRACTED_SIZE, normalize_entry_name};

use super::SongResource;
use crate::java_path;

const ARCHIVE_STORAGE_DIRECTORY: &str = ".beatoraja-archives";
/// An update works on one archive at a time; a few more cover the playing song and its neighbours.
const INDEX_CACHE_CAPACITY: usize = 4;

type Reader = fn(&Path) -> io::Result<Vec<String>>;
static INDEXES: ArchiveIndexCache<Reader> =
    ArchiveIndexCache::new(INDEX_CACHE_CAPACITY, list_entries);
static INDEX_READS: AtomicU64 = AtomicU64::new(0);

/// A path into an archive
struct ArchivePath {
    archive: PathBuf,
    entry_name: String,
    visible_root: Option<String>,
    is_directory: bool,
}

/// The entries of an archive and its single top-level content directory, if it has one
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveContents {
    pub entries: Vec<String>,
    pub root_directory: Option<String>,
}

fn unsafe_entry(name: &str) -> io::Error {
    let message = format!("Unsafe archive entry: {name}");
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn is_supported_archive(path: &Path) -> bool {
    Format::of(path).is_some()
}

/// Converts a local or virtual archive path into a resource abstraction.
pub fn resource(path: &Path) -> SongResource {
    match parse(path) {
        Some(path) => SongResource::Archive(ArchiveSongResource::new(
            &path.archive,
            path.entry_name,
            path.visible_root,
            path.is_directory,
        )),
        None => SongResource::local(path),
    }
}

/// Returns an archive path whose visible hierarchy omits one shared top-level
/// directory while preserving the actual archive entry name internally.
pub fn virtual_path(
    archive: &Path,
    entry_name: &str,
    root_directory: Option<&str>,
) -> io::Result<PathBuf> {
    let name = normalize_entry_name(entry_name).ok_or_else(|| unsafe_entry(entry_name))?;
    let marker = match root_directory {
        None => "!/",
        Some(root) => {
            let root = normalize_root_directory(root)?;
            if !name.starts_with(&format!("{root}/")) {
                let message =
                    format!("Archive entry is not inside the root directory: {entry_name}");
                return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
            }
            "!-"
        }
    };
    Ok(append(archive, &format!("{marker}{name}")))
}

pub fn virtual_root(archive: &Path, root_directory: Option<&str>) -> io::Result<PathBuf> {
    match root_directory {
        None => Ok(append(archive, "!")),
        Some(root) => Ok(append(
            archive,
            &format!("!-{}", normalize_root_directory(root)?),
        )),
    }
}

fn append(path: &Path, suffix: &str) -> PathBuf {
    let mut path = path.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

pub fn is_virtual_path(path: &Path) -> bool {
    parse(path).is_some()
}

/// Returns the local archive file backing a virtual archive path, if any.
pub fn archive_path(path: &Path) -> Option<PathBuf> {
    parse(path).map(|path| path.archive)
}

pub fn entry_name(path: &Path) -> Option<String> {
    parse(path).map(|path| path.entry_name)
}

pub fn open_stream(path: &Path) -> io::Result<Box<dyn Read>> {
    match parse(path) {
        Some(path) => open_entry(&path.archive, &path.entry_name),
        None => Ok(Box::new(File::open(path)?)),
    }
}

/// Returns an ordinary path for a regular path or materializes one archive
/// entry. This deliberately never extracts an entire archive.
pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    resource(path).materialize()
}

/// Extracts one archived chart and the audio files in and below its directory,
/// keeping their relative layout, and returns the extracted chart. Videos,
/// images and other charts stay in the archive. The caller owns `root`.
pub fn extract_chart_with_audio(
    chart: &Path,
    root: &Path,
    max_size: u64,
    active: Active,
) -> io::Result<PathBuf> {
    let source = parse(chart).filter(|source| !source.is_directory);
    let source = source
        .ok_or_else(|| io::Error::other(format!("Not an archived chart: {}", chart.display())))?;
    let entry = &source.entry_name;
    let directory = entry.rfind('/').map_or("", |index| &entry[..=index]);
    let filter =
        |name: &str| name == entry || (name.starts_with(directory) && is_audio_entry(name));
    format_of(&source.archive)?.extract(&source.archive, root, filter, max_size, active)?;
    let extracted = root.join(entry);
    if !extracted.is_file() {
        let message = format!("Archive entry does not exist: {}", chart.display());
        return Err(io::Error::other(message));
    }
    Ok(extracted)
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    let name = name.to_lowercase();
    extensions.iter().any(|extension| name.ends_with(extension))
}

fn is_audio_entry(entry: &str) -> bool {
    has_extension(entry, &[".wav", ".ogg", ".mp3", ".flac"])
}

/// Expands an archive beside itself and moves the source archive into the
/// reserved, non-scanned archive storage directory.
pub fn expand_to_song_directory(archive: &Path) -> io::Result<PathBuf> {
    let error = |message: &str, path: &Path| {
        Err(io::Error::other(format!(
            "Song archive {message}: {}",
            path.display()
        )))
    };
    let archive = java_path::normalize(&java_path::absolute(archive));
    let contents = read_contents(&archive)?;
    if !contents.entries.iter().any(|entry| is_chart_entry(entry)) {
        return error(
            "does not contain a chart within one directory level",
            &archive,
        );
    }
    let Some(parent) = archive.parent() else {
        return error("does not have a parent directory", &archive);
    };
    let filename = java_path::name(&archive);
    let (base_name, _) = split_extension(&filename);
    let root = contents.root_directory.as_deref();
    let target = parent.join(root.unwrap_or(base_name));
    if target.exists() {
        return error("destination already exists", &target);
    }
    let staging = create_temporary_directory(parent, &format!(".{base_name}-extract-"))?;
    let expand = || {
        let format = format_of(&archive)?;
        let active: Active = Arc::new(|| true);
        format.extract(&archive, &staging, |_| true, MAX_EXTRACTED_SIZE, active)?;
        let extracted = root.map_or_else(|| staging.clone(), |root| staging.join(root));
        if !extracted.is_dir() {
            return error("root was not extracted", &archive);
        }
        let storage = parent.join(ARCHIVE_STORAGE_DIRECTORY);
        fs::create_dir_all(&storage)?;
        let stored = unique_path(&storage, &filename);
        fs::rename(&archive, &stored)?;
        if let Err(error) = fs::rename(&extracted, &target) {
            // 元に戻せなくても、最初のエラーを報告する
            let _ = fs::rename(&stored, &archive);
            return Err(error);
        }
        Ok(target)
    };
    let result = expand();
    // 残っていても、曲のフォルダとしては使われない
    let _ = fs::remove_dir_all(&staging);
    result
}

fn create_temporary_directory(parent: &Path, prefix: &str) -> io::Result<PathBuf> {
    static CREATED: AtomicU64 = AtomicU64::new(0);
    loop {
        let number = CREATED.fetch_add(1, Ordering::Relaxed);
        let directory = parent.join(format!("{prefix}{}-{number}", std::process::id()));
        match fs::create_dir(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

pub fn is_archive_storage_directory(directory: &Path) -> bool {
    directory
        .file_name()
        .is_some_and(|name| name == ARCHIVE_STORAGE_DIRECTORY)
}

/// Reads the archive's index. Existence checks use a cached copy instead.
pub fn list_entries(archive: &Path) -> io::Result<Vec<String>> {
    let format = format_of(archive)?;
    INDEX_READS.fetch_add(1, Ordering::Relaxed);
    format.list_entries(archive)
}

/// How many times an archive index has been read by this process, for tests.
#[doc(hidden)]
pub fn index_read_count() -> u64 {
    INDEX_READS.load(Ordering::Relaxed)
}

fn open_entry(archive: &Path, name: &str) -> io::Result<Box<dyn Read>> {
    format_of(archive)?.open_entry(archive, name)
}

/// Same order as the archive listing, without re-reading it for case fallback.
fn cached_entries(archive: &Path) -> io::Result<Arc<Entries>> {
    INDEXES.entries(archive)
}

fn entry_size(archive: &Path, name: &str) -> io::Result<u64> {
    format_of(archive)?.entry_size(archive, name)
}

fn resolve_entry_name(base: &str, relative_path: &str) -> io::Result<String> {
    let relative_path = relative_path.replace('\\', "/");
    let raw = if base.is_empty() {
        relative_path.clone()
    } else {
        format!("{base}/{relative_path}")
    };
    normalize_entry_name(&raw).ok_or_else(|| unsafe_entry(&relative_path))
}

/// Inspects entries and identifies a single top-level content directory.
pub fn read_contents(archive: &Path) -> io::Result<ArchiveContents> {
    let entries = list_entries(archive)?;
    let is_metadata = |entry: &str| entry.starts_with("__MACOSX/") || entry.starts_with("._");
    let mut directories = entries
        .iter()
        .filter(|entry| !is_metadata(entry))
        .map(|entry| entry.split_once('/').map(|(directory, _)| directory));
    let first = directories.next().flatten();
    let is_shared = directories.all(|directory| directory == first);
    let root_directory = first.filter(|_| is_shared).map(Into::into);
    Ok(ArchiveContents {
        entries,
        root_directory,
    })
}

/// Reads a chart entry without materializing the entire archive.
pub fn read_entry(path: &Path) -> io::Result<Vec<u8>> {
    match parse(path) {
        Some(path) => format_of(&path.archive)?.read_entry(&path.archive, &path.entry_name),
        None => fs::read(path),
    }
}

fn format_of(archive: &Path) -> io::Result<Format> {
    Format::of(archive).ok_or_else(|| {
        let message = format!("Unsupported song archive: {}", archive.display());
        io::Error::other(message)
    })
}

fn parse(path: &Path) -> Option<ArchivePath> {
    let value = path.to_string_lossy();
    let lower_case = value.to_ascii_lowercase();
    Format::all().find_map(|format| {
        let extension = format.extension();
        let archive_end = lower_case.find(&format!("{extension}!"))? + extension.len();
        let (archive, rest) = value.split_at(archive_end);
        let mut rest = rest[1..].chars();
        let (entry_name, visible_root, is_directory) = match rest.next() {
            None => (String::new(), None, true),
            Some('/' | '\\') => (normalize_entry_name(rest.as_str())?, None, false),
            Some('-') => {
                let root_and_entry = rest.as_str().replace('\\', "/");
                match root_and_entry.split_once('/') {
                    None => {
                        let root = normalize_root_directory(&root_and_entry).ok()?;
                        (root.clone(), Some(root), true)
                    }
                    Some((root, entry)) => {
                        let root = normalize_root_directory(root).ok()?;
                        let entry = normalize_entry_name(entry)?;
                        (format!("{root}/{entry}"), Some(root), false)
                    }
                }
            }
            Some(_) => return None,
        };
        Some(ArchivePath {
            archive: archive.into(),
            entry_name,
            visible_root,
            is_directory,
        })
    })
}

fn normalize_root_directory(root_directory: &str) -> io::Result<String> {
    let name = normalize_entry_name(root_directory).ok_or_else(|| unsafe_entry(root_directory))?;
    if name.contains('/') {
        let message =
            format!("Archive root directory must be a single path component: {root_directory}");
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    }
    Ok(name)
}

/// Detects charts only at the archive root or one directory below it, before
/// visible-root collapsing. Resource access is not subject to this depth limit.
pub fn is_chart_entry(entry: &str) -> bool {
    normalize_entry_name(entry).is_some_and(|name| {
        name.matches('/').count() <= 1
            && has_extension(&name, &[".bms", ".bme", ".bml", ".pms", ".bmson"])
    })
}

/// Splits at the last dot, unless the name starts with it.
fn split_extension(filename: &str) -> (&str, &str) {
    let dot = filename.rfind('.').filter(|&dot| dot > 0);
    filename.split_at(dot.unwrap_or(filename.len()))
}

fn unique_path(directory: &Path, filename: &str) -> PathBuf {
    let (base_name, suffix) = split_extension(filename);
    let numbered = (1_u64..).map(|index| format!("{base_name} ({index}){suffix}"));
    std::iter::once(filename.to_string())
        .chain(numbered)
        .map(|name| directory.join(name))
        .find(|candidate| !candidate.exists())
        .expect("there are more numbers than files")
}

//! What all song archive formats share. [`Format`] opens an archive, while this module centralizes
//! limits and path validation.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{rar_song_archive, zip_song_archive};

pub(super) const MAX_EXTRACTED_SIZE: u64 = 4 * 1024 * 1024 * 1024;
const MAX_CHART_SIZE: u64 = 64 * 1024 * 1024;
const MAX_ENTRY_COUNT: usize = 100_000;

/// Whether an extraction may go on
pub type Active = Arc<dyn Fn() -> bool + Send + Sync>;

/// 対応している圧縮形式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Zip,
    Rar,
}

pub(super) struct Entry {
    pub name: String,
    pub is_directory: bool,
    pub size: u64,
}

/// One opened archive with its entries in the order of the file
pub(super) trait OpenArchive {
    fn entries(&self) -> &[Entry];

    /// Whether `name`, an entry name that has been listed, belongs to the entry
    fn matches(&self, entry: &Entry, name: &str) -> bool;

    /// The content of an entry. The reader does not need the archive any more.
    fn reader(&self, index: usize) -> io::Result<Box<dyn Read>>;

    /// Writes the content of the entries for which there is a target, in the order of the file.
    fn extract(&self, targets: Vec<Option<PathBuf>>, limit: &Arc<OutputLimit>) -> io::Result<()>;

    /// [`Self::extract`] for entries that do not depend on each other
    fn copy_entries(
        &self,
        targets: Vec<Option<PathBuf>>,
        limit: &Arc<OutputLimit>,
    ) -> io::Result<()> {
        for (index, target) in targets.into_iter().enumerate() {
            if let Some(target) = target {
                io::copy(&mut self.reader(index)?, &mut limit.create(&target)?)?;
            }
        }
        Ok(())
    }
}

impl Format {
    const ALL: [Self; 2] = [Self::Zip, Self::Rar];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::Rar => ".rar",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::Rar => "RAR",
        }
    }

    pub fn all() -> impl Iterator<Item = Self> {
        Self::ALL.into_iter()
    }

    /// The format of an existing file, judged by its extension
    pub fn of(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let mut formats = Self::all();
        let format = formats.find(|format| name.ends_with(format.extension()))?;
        path.is_file().then_some(format)
    }

    fn open(self, archive: &Path) -> io::Result<Box<dyn OpenArchive>> {
        match self {
            Self::Zip => zip_song_archive::open(archive),
            Self::Rar => rar_song_archive::open(archive),
        }
    }

    fn error(self, message: &str) -> io::Error {
        io::Error::other(format!("{} {message}", self.label()))
    }

    pub fn list_entries(self, archive: &Path) -> io::Result<Vec<String>> {
        let opened = self.open(archive)?;
        let names = self.checked_names(archive, opened.entries())?;
        Ok(names.into_iter().flatten().collect())
    }

    pub fn entry_size(self, archive: &Path, name: &str) -> io::Result<u64> {
        let opened = self.open(archive)?;
        let index = self.find(&*opened, name)?;
        Ok(opened.entries()[index].size)
    }

    /// Opens one entry. Dropping the returned reader also closes the archive.
    pub fn open_entry(self, archive: &Path, name: &str) -> io::Result<Box<dyn Read>> {
        let opened = self.open(archive)?;
        let index = self.find(&*opened, name)?;
        opened.reader(index)
    }

    pub fn read_entry(self, archive: &Path, name: &str) -> io::Result<Vec<u8>> {
        let opened = self.open(archive)?;
        let index = self.find(&*opened, name)?;
        let size = opened.entries()[index].size;
        let mut content = Vec::new();
        if size <= MAX_CHART_SIZE {
            let reader = opened.reader(index)?;
            reader.take(MAX_CHART_SIZE + 1).read_to_end(&mut content)?;
        }
        if size.max(content.len() as u64) > MAX_CHART_SIZE {
            return Err(self.error(&format!("chart is too large: {name}")));
        }
        Ok(content)
    }

    /// Extracts the entries whose normalized name is accepted. Fails once `max_size` bytes are
    /// exceeded or `active` turns false, leaving partial files for the caller to remove.
    pub fn extract(
        self,
        archive: &Path,
        root: &Path,
        filter: impl Fn(&str) -> bool,
        max_size: u64,
        active: Active,
    ) -> io::Result<()> {
        let opened = self.open(archive)?;
        let names = self.checked_names(archive, opened.entries())?;
        let targets = names
            .into_iter()
            .map(|name| name.filter(|name| filter(name)).map(|name| root.join(name)));
        let archive = archive.display();
        let limit = OutputLimit {
            max_size,
            size: AtomicU64::new(0),
            message: format!("{} is too large after extraction: {archive}", self.label()),
            active,
        };
        opened.extract(targets.collect(), &Arc::new(limit))
    }

    fn find(self, opened: &dyn OpenArchive, name: &str) -> io::Result<usize> {
        let is_match = |entry: &Entry| !entry.is_directory && opened.matches(entry, name);
        opened
            .entries()
            .iter()
            .position(is_match)
            .ok_or_else(|| self.error(&format!("entry does not exist: {name}")))
    }

    /// The normalized name of every entry, `None` for directories
    fn checked_names(self, archive: &Path, entries: &[Entry]) -> io::Result<Vec<Option<String>>> {
        if entries.len() > MAX_ENTRY_COUNT {
            let message = format!("contains too many entries: {}", archive.display());
            return Err(self.error(&message));
        }
        let mut names = HashSet::new();
        entries
            .iter()
            .map(|entry| {
                if entry.is_directory {
                    return Ok(None);
                }
                let name = normalize_entry_name(&entry.name)
                    .filter(|name| names.insert(name.clone()))
                    .ok_or_else(|| {
                        let label = self.label();
                        io::Error::other(format!("Unsafe {label} entry: {}", entry.name))
                    })?;
                Ok(Some(name))
            })
            .collect()
    }
}

/// `None` for names that leave the archive or are ambiguous
pub(super) fn normalize_entry_name(name: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    let mut name = name.as_str();
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    // 末尾の区切りは残る
    let components = name.strip_suffix('/').unwrap_or(name);
    let is_unsafe = |component: &str| matches!(component, "" | "." | "..");
    (!components.split('/').any(is_unsafe)).then(|| name.into())
}

/// The bytes that one extraction may still write
pub(super) struct OutputLimit {
    max_size: u64,
    size: AtomicU64,
    message: String,
    active: Active,
}

impl OutputLimit {
    fn require_active(&self) -> io::Result<()> {
        if (self.active)() {
            Ok(())
        } else {
            Err(io::Error::other("Archive extraction cancelled"))
        }
    }

    pub fn create(self: &Arc<Self>, target: &Path) -> io::Result<LimitedFile> {
        self.require_active()?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(LimitedFile {
            file: File::create(target)?,
            limit: self.clone(),
        })
    }
}

pub(super) struct LimitedFile {
    file: File,
    limit: Arc<OutputLimit>,
}

impl Write for LimitedFile {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let limit = &self.limit;
        limit.require_active()?;
        let length = buffer.len() as u64;
        if limit.size.fetch_add(length, Ordering::Relaxed) + length > limit.max_size {
            return Err(io::Error::other(limit.message.clone()));
        }
        self.file.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

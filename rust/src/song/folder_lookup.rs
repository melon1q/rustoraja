use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use unicode_normalization::UnicodeNormalization;

use super::resource_resolver::Lookup;
use super::{DirectoryLookup, SongResource};

/// Existence lookup for files next to a chart, backed by one directory listing
/// per (sub)directory instead of one stat per candidate name. Used while
/// updating songdata.db, where a folder's charts and all their extension
/// fallbacks are checked together.
///
/// Names are matched exactly first. A name that only matches ignoring case or
/// Unicode normalization (NFC/NFD on macOS) is confirmed with a stat, so the
/// result follows the file system's own rules, as the loaders do.
///
/// Thread-safe: the charts of one folder are checked in parallel while decoding.
pub struct FolderLookup {
    directory: PathBuf,
    fallback: DirectoryLookup,
    listings: Mutex<HashMap<String, Option<Arc<Listing>>>>,
}

#[derive(Default)]
struct Listing {
    exact: HashSet<String>,
    folded: HashSet<String>,
}

/// The name that is equal for names which some file systems do not tell apart
pub(super) fn folded(name: &str) -> String {
    if name.is_ascii() {
        name.to_ascii_lowercase()
    } else {
        name.nfc().collect::<String>().to_lowercase()
    }
}

/// Splits a path with either separator into the directory and the file name.
fn split(relative_path: &str) -> (String, String) {
    let path = relative_path.replace('\\', "/");
    match path.rsplit_once('/') {
        Some((parent, name)) => (parent.into(), name.into()),
        None => (String::new(), path),
    }
}

impl FolderLookup {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            fallback: DirectoryLookup::new(SongResource::local(&directory)),
            directory,
            listings: Mutex::default(),
        }
    }

    /// `None` if the directory cannot be read
    fn listing(&self, parent: &str) -> Option<Arc<Listing>> {
        let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(listing) = listings.get(parent) {
            return listing.clone();
        }
        let listing = self.read_listing(parent).ok().map(Arc::new);
        listings.insert(parent.into(), listing.clone());
        listing
    }

    fn read_listing(&self, parent: &str) -> io::Result<Listing> {
        let mut listing = Listing::default();
        for entry in fs::read_dir(self.directory.join(parent))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            listing.folded.insert(folded(&name));
            listing.exact.insert(name);
        }
        Ok(listing)
    }

    fn stat_exists(&self, relative_path: &str) -> bool {
        self.directory.join(relative_path).exists()
    }
}

impl Lookup for FolderLookup {
    fn exists(&self, relative_path: &str) -> io::Result<bool> {
        if relative_path.is_empty() {
            return Ok(false);
        }
        let (parent, name) = split(relative_path);
        let is_outside = parent.contains("..") || parent.starts_with('/') || parent.contains(':');
        // A file directly next to the chart is the common case.
        let is_beside = !relative_path.contains(['/', '\\', ':']);
        if !is_beside && (name.is_empty() || is_outside) {
            return Ok(self.stat_exists(relative_path));
        }
        Ok(match self.listing(&parent) {
            None => self.stat_exists(relative_path),
            Some(listing) => {
                listing.exact.contains(&name)
                    || (listing.folded.contains(&folded(&name)) && self.stat_exists(relative_path))
            }
        })
    }

    fn fallback(&self, name: &str) -> io::Result<Option<String>> {
        if !name.contains('/') && !self.exists_ignoring_case(name) {
            return Ok(None);
        }
        self.fallback.fallback(name)
    }

    /// True when a file whose name differs only in letter case exists.
    fn exists_ignoring_case(&self, name: &str) -> bool {
        let (parent, name) = split(name);
        self.listing(&parent)
            .is_some_and(|listing| listing.folded.contains(&folded(&name)))
    }
}

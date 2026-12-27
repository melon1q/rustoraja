use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use super::SongResource;
use super::folder_lookup::folded;
use super::resource_resolver::Lookup;

/// Directory listings live only for one chart load or folder scan.
pub struct DirectoryLookup {
    root: SongResource,
    listings: Mutex<HashMap<String, Arc<Listing>>>,
}

#[derive(Default)]
struct Listing {
    exact: HashMap<String, SongResource>,
    folded: HashMap<String, SongResource>,
}

impl Listing {
    fn new(directory: &SongResource) -> Self {
        let mut listing = Self::default();
        // HTTP resources and unreadable folders support exact lookups only.
        for child in directory.list().unwrap_or_default() {
            let name = child.name();
            let same = listing.folded.entry(folded(&name));
            let same = same.or_insert_with(|| child.clone());
            if name < same.name() {
                *same = child.clone();
            }
            listing.exact.insert(name, child);
        }
        listing
    }
}

impl DirectoryLookup {
    pub fn new(root: SongResource) -> Self {
        Self {
            root,
            listings: Mutex::default(),
        }
    }

    fn listing(&self, name: &str, directory: &SongResource) -> Arc<Listing> {
        let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(listing) = listings.get(name) {
            return listing.clone();
        }
        let listing = Arc::new(Listing::new(directory));
        listings.insert(name.into(), listing.clone());
        listing
    }
}

impl Lookup for DirectoryLookup {
    fn exists(&self, relative_path: &str) -> io::Result<bool> {
        self.root.resolve(relative_path)?.exists()
    }

    fn fallback(&self, name: &str) -> io::Result<Option<String>> {
        let mut directory = self.root.clone();
        let mut result = String::new();
        for part in name.split('/') {
            if matches!(part, "" | ".") {
                continue;
            }
            if part == ".." {
                directory = directory.parent();
                result.push_str("../");
                continue;
            }
            let listing = self.listing(&result, &directory);
            let child = listing.exact.get(part);
            let Some(child) = child.or_else(|| listing.folded.get(&folded(part))) else {
                return Ok(None);
            };
            result.push_str(&child.name());
            result.push('/');
            directory = child.clone();
        }
        result.pop();
        if result.is_empty() || !self.exists(&result)? {
            return Ok(None);
        }
        Ok(Some(result))
    }
}

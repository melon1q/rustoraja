use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

/// Entry names of the most recently used archives, for existence checks. A chart
/// is checked against thousands of candidate names, and reading an archive's
/// index costs far more than the check itself.
///
/// Every lookup compares the archive's size, modification time and file key,
/// so a replaced archive is read again. No archive is kept open.
///
/// Thread-safe: charts of one archive are checked in parallel, and concurrent
/// first lookups share a single read.
pub(super) struct ArchiveIndexCache<R> {
    capacity: usize,
    /// Reads the normalized entry names of an archive.
    reader: R,
    /// The least recently used archive is the first one.
    slots: Mutex<Vec<(PathBuf, Slot)>>,
}

type Slot = Arc<Mutex<Option<(Stamp, Arc<Entries>)>>>;

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    file_key: (u64, u64),
}

impl Stamp {
    fn of(archive: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(archive)?;
        Ok(Self {
            size: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            file_key: {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            },
        })
    }
}

/// The names in the order of the archive, and sorted to find them
#[derive(Debug)]
pub(super) struct Entries {
    names: Vec<String>,
    sorted: Vec<u32>,
}

impl Entries {
    fn new(names: Vec<String>) -> Self {
        let mut sorted: Vec<u32> = (0..names.len() as u32).collect();
        sorted.sort_unstable_by(|&a, &b| names[a as usize].cmp(&names[b as usize]));
        Self { names, sorted }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The first name in sorted order that is not before `name`
    fn at_or_after(&self, name: &str) -> Option<&str> {
        let is_before = |&index: &u32| self.names[index as usize].as_str() < name;
        let index = self.sorted.partition_point(is_before);
        Some(&self.names[*self.sorted.get(index)? as usize])
    }

    pub fn contains(&self, name: &str) -> bool {
        self.at_or_after(name) == Some(name)
    }

    pub fn has_prefix(&self, prefix: &str) -> bool {
        self.at_or_after(prefix)
            .is_some_and(|name| name.starts_with(prefix))
    }
}

impl<R: Fn(&Path) -> io::Result<Vec<String>>> ArchiveIndexCache<R> {
    pub const fn new(capacity: usize, reader: R) -> Self {
        Self {
            capacity,
            reader,
            slots: Mutex::new(Vec::new()),
        }
    }

    pub fn entries(&self, archive: &Path) -> io::Result<Arc<Entries>> {
        let read = || (self.reader)(archive).map(|names| Arc::new(Entries::new(names)));
        let Ok(stamp) = Stamp::of(archive) else {
            // Missing or unreadable: let the reader report it.
            return read();
        };
        let slot = self.slot(archive);
        let mut index = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((current, entries)) = &*index
            && *current == stamp
        {
            return Ok(entries.clone());
        }
        let entries = read()?;
        // If the archive changed while it was being read, the next lookup sees
        // another stamp and reads it again.
        *index = Some((stamp, entries.clone()));
        Ok(entries)
    }

    fn slot(&self, archive: &Path) -> Slot {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let found = slots.iter().position(|(path, _)| path == archive);
        let slot = found.map_or_else(|| (archive.into(), Slot::default()), |i| slots.remove(i));
        let result = slot.1.clone();
        slots.push(slot);
        if slots.len() > self.capacity {
            slots.remove(0);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    fn read_lines(path: &Path) -> io::Result<Vec<String>> {
        Ok(fs::read_to_string(path)?.lines().map(Into::into).collect())
    }

    #[test]
    fn concurrent_first_lookups_share_one_read() {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("a");
        fs::write(&archive, "one\ntwo").unwrap();
        let reads = AtomicUsize::new(0);
        let cache = ArchiveIndexCache::new(2, |path: &Path| {
            reads.fetch_add(1, Ordering::Relaxed);
            read_lines(path)
        });
        std::thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| assert!(cache.entries(&archive).unwrap().contains("two")));
            }
        });
        assert_eq!(reads.into_inner(), 1);
    }

    #[test]
    fn replaced_and_rarely_used_archives_are_read_again() {
        let root = tempfile::tempdir().unwrap();
        let reads = Cell::new(0);
        let cache = ArchiveIndexCache::new(2, |path: &Path| {
            reads.set(reads.get() + 1);
            read_lines(path)
        });
        let path = |name: &str| root.path().join(name);
        let write = |name: &str, text: &str, modified: SystemTime| {
            fs::write(path(name), text).unwrap();
            let file = fs::File::options().write(true).open(path(name)).unwrap();
            file.set_modified(modified).unwrap();
        };
        let lookup = |name: &str| {
            let entries = cache.entries(&path(name)).unwrap();
            (entries.names().join(","), reads.get())
        };
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        write("a", "one", time);
        write("b", "two", time);
        write("c", "three", time);
        assert_eq!(lookup("a"), ("one".into(), 1));
        write("a", "longer", time);
        assert_eq!(lookup("a"), ("longer".into(), 2));
        write("a", "LONGER", time + Duration::from_secs(2));
        assert_eq!(lookup("a"), ("LONGER".into(), 3));
        for (name, count) in [("b", 4), ("a", 4), ("c", 5), ("a", 5), ("b", 6)] {
            assert_eq!(lookup(name).1, count, "{name}");
        }
        fs::remove_file(path("b")).unwrap();
        assert!(cache.entries(&path("b")).is_err());
    }

    #[test]
    fn finds_names_and_directories() {
        let entries = Entries::new(["b/c", "a", "b-c"].map(String::from).into());
        assert!(entries.contains("a") && entries.contains("b/c"));
        assert!(!entries.contains("b") && !entries.contains("c"));
        assert!(entries.has_prefix("b/") && entries.has_prefix(""));
        assert!(!entries.has_prefix("a/"));
        assert!(!Entries::new(Vec::new()).has_prefix(""));
    }
}

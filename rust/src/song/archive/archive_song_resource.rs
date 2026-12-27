use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::{cached_entries, entry_size, open_entry, resolve_entry_name};
use crate::java_path;
use crate::song::song_resource::file_cache_key;

/// A read-only view of a file or directory inside a song archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSongResource {
    archive: PathBuf,
    entry_name: String,
    visible_root: Option<String>,
    is_directory: bool,
}

/// The entry names in a directory start with this
fn prefix(directory: &str) -> String {
    if directory.is_empty() {
        String::new()
    } else {
        format!("{directory}/")
    }
}

impl ArchiveSongResource {
    pub(super) fn new(
        archive: &Path,
        entry_name: String,
        visible_root: Option<String>,
        is_directory: bool,
    ) -> Self {
        Self {
            archive: java_path::normalize(&java_path::absolute(archive)),
            entry_name,
            visible_root,
            is_directory,
        }
    }

    fn with_entry(&self, entry_name: String, is_directory: bool) -> Self {
        Self {
            entry_name,
            is_directory,
            ..self.clone()
        }
    }

    fn parent_entry_name(&self) -> &str {
        let name = &self.entry_name;
        name.rfind('/').map_or("", |separator| &name[..separator])
    }

    fn error<T>(&self, message: &str) -> io::Result<T> {
        let path = self.display_path();
        Err(io::Error::other(format!("{message}: {path}")))
    }

    pub fn parent(&self) -> Self {
        if self.entry_name.is_empty() || self.visible_root.as_ref() == Some(&self.entry_name) {
            return self.clone();
        }
        self.with_entry(self.parent_entry_name().into(), true)
    }

    pub fn resolve(&self, relative_path: &str) -> io::Result<Self> {
        if relative_path.is_empty() {
            return Ok(self.clone());
        }
        let base = if self.is_directory {
            &self.entry_name
        } else {
            self.parent_entry_name()
        };
        let resolved = resolve_entry_name(base, relative_path)?;
        if let Some(root) = &self.visible_root
            && resolved != *root
            && !resolved.starts_with(&prefix(root))
        {
            let message = format!("Archive resource escapes visible root: {relative_path}");
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        }
        Ok(self.with_entry(resolved, false))
    }

    pub fn name(&self) -> String {
        if self.entry_name.is_empty() {
            return java_path::name(&self.archive);
        }
        let name = self.entry_name.rsplit('/').next();
        name.unwrap_or_default().into()
    }

    pub fn display_path(&self) -> String {
        let archive = self.archive.display();
        let name = &self.entry_name;
        match &self.visible_root {
            Some(_) => format!("{archive}!-{name}"),
            None if name.is_empty() => format!("{archive}!"),
            None => format!("{archive}!/{name}"),
        }
    }

    pub fn cache_key(&self) -> String {
        format!("{}!{}", file_cache_key(&self.archive), self.entry_name)
    }

    pub fn exists(&self) -> io::Result<bool> {
        let entries = cached_entries(&self.archive)?;
        Ok(if self.is_directory {
            entries.has_prefix(&prefix(&self.entry_name))
        } else {
            entries.contains(&self.entry_name)
        })
    }

    pub fn is_directory(&self) -> bool {
        self.is_directory
    }

    pub fn size(&self) -> io::Result<u64> {
        if self.is_directory {
            return self.error("Archive directories do not have a size");
        }
        entry_size(&self.archive, &self.entry_name)
    }

    pub fn open_stream(&self) -> io::Result<Box<dyn Read>> {
        if self.is_directory {
            return self.error("Cannot open an archive directory");
        }
        open_entry(&self.archive, &self.entry_name)
    }

    pub fn list(&self) -> io::Result<Vec<Self>> {
        if !self.is_directory {
            return self.error("Cannot list an archive file");
        }
        let prefix = prefix(&self.entry_name);
        let entries = cached_entries(&self.archive)?;
        let mut names = HashSet::new();
        let children = entries
            .names()
            .iter()
            .filter_map(|entry| entry.strip_prefix(&prefix))
            .filter(|child| !child.is_empty())
            .map(|child| {
                child
                    .split_once('/')
                    .map_or((child, false), |(child, _)| (child, true))
            })
            .filter(|&(child, _)| names.insert(child))
            .map(|(child, is_directory)| self.with_entry(format!("{prefix}{child}"), is_directory));
        Ok(children.collect())
    }
}

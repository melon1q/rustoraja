use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LINK: &str = "recording";
const MAX_FILES: usize = 8192;

/// A recording the game started. Its file may be deleted only while the game can prove that it is
/// the one this recording wrote.
#[derive(Debug, Default)]
pub struct Recording {
    pub start_sent: bool,
    pub started: bool,
    pub acknowledged: bool,
    pub keep: bool,
    pub invalid: bool,
    pub requested_at: Option<SystemTime>,
    pub stop_path: Option<String>,
    pub event_path: Option<String>,
    directory: Option<PathBuf>,
    existing: HashSet<PathBuf>,
    output: Option<Output>,
}

/// A temporary hard link next to the output keeps its identity
#[derive(Debug)]
struct Output {
    path: PathBuf,
    metadata: Metadata,
    link_directory: PathBuf,
}

impl Recording {
    /// The recording no longer belongs to the game.
    pub fn disown(&mut self) {
        self.invalid = true;
        self.keep = true;
    }

    /// Some file systems expose the creation time only to the second. The listing before the start
    /// still excludes existing files.
    pub fn mark_requested(&mut self) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let seconds = now.unwrap_or_default().as_secs();
        self.requested_at = Some(UNIX_EPOCH + Duration::from_secs(seconds));
    }

    pub fn capture_directory(&mut self, path: &str) {
        let capture = || {
            let path = Path::new(path);
            if !path.is_absolute() {
                return None;
            }
            let directory = path.canonicalize().ok()?;
            let entries = fs::read_dir(&directory).ok()?.take(MAX_FILES + 1);
            let files: HashSet<_> = entries
                .map(|entry| Some(entry.ok()?.path()))
                .collect::<Option<_>>()?;
            (files.len() <= MAX_FILES).then_some((directory, files))
        };
        if let Some((directory, files)) = capture() {
            self.directory = Some(directory);
            self.existing = files;
        }
    }

    pub fn capture_stopped_file(&mut self) {
        if !self.acknowledged || !self.started {
            return;
        }
        self.output = self.find_output();
    }

    fn find_output(&self) -> Option<Output> {
        let directory = self.directory.as_deref()?;
        let path = Path::new(self.stop_path.as_deref()?);
        if !path.is_absolute() || path.parent()?.canonicalize().ok()? != directory {
            return None;
        }
        let path = directory.join(path.file_name()?);
        if self.existing.contains(&path) {
            return None;
        }
        let metadata = fs::symlink_metadata(&path).ok()?;
        // Some file systems have no creation time.
        let created = metadata.created().or_else(|_| metadata.modified()).ok()?;
        if !metadata.is_file() || created < self.requested_at? {
            return None;
        }
        let link_directory = (0..100).find_map(|index| {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
            let name = format!(".beatoraja-obs-{}{index}", nanos.as_nanos());
            let link_directory = directory.join(name);
            fs::create_dir(&link_directory).ok()?;
            Some(link_directory)
        })?;
        let output = Output {
            path,
            metadata,
            link_directory,
        };
        // Volumes without links retain the file.
        if fs::hard_link(&output.path, output.link_directory.join(LINK)).is_err() {
            output.release();
            return None;
        }
        Some(output)
    }

    /// Deletes the file if it is still the one that was recorded.
    pub fn delete_owned_file(&self) {
        let (Some(directory), Some(output)) = (&self.directory, &self.output) else {
            return;
        };
        match output.delete(directory) {
            Ok(true) => log::info!(
                "OBS: removed unselected game-owned recording: {}",
                output.path.display()
            ),
            Ok(false) => {}
            Err(_) => log::warn!("OBS: retaining recording; deletion could not be verified"),
        }
    }

    pub fn release_identity(&mut self) {
        if let Some(output) = self.output.take() {
            output.release();
        }
    }
}

impl Output {
    fn delete(&self, directory: &Path) -> io::Result<bool> {
        let parent = self.path.parent().unwrap_or(directory);
        if parent.canonicalize()? != directory {
            return Ok(false);
        }
        let now = fs::symlink_metadata(&self.path)?;
        let is_unchanged = now.is_file()
            && is_same_file(&self.path, &self.link_directory.join(LINK))?
            && self.metadata.created().ok() == now.created().ok()
            && self.metadata.modified()? == now.modified()?
            && self.metadata.len() == now.len();
        if is_unchanged {
            fs::remove_file(&self.path)?;
        }
        Ok(is_unchanged)
    }

    fn release(&self) {
        let link = self.link_directory.join(LINK);
        let removed = match fs::remove_file(link) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => fs::remove_dir(&self.link_directory),
        };
        if removed.is_err() {
            log::warn!("OBS: could not remove temporary recording identity");
        }
    }
}

#[cfg(unix)]
fn is_same_file(first: &Path, second: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let (first, second) = (fs::symlink_metadata(first)?, fs::symlink_metadata(second)?);
    Ok((first.dev(), first.ino()) == (second.dev(), second.ino()))
}

/// The identity of a file is not available from the standard library, so the file is kept.
#[cfg(not(unix))]
fn is_same_file(_first: &Path, _second: &Path) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}

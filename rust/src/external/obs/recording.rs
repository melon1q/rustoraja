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

/// Volumes that give no identity return an error, so their files are kept.
#[cfg(windows)]
fn is_same_file(first: &Path, second: &Path) -> io::Result<bool> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
    };

    // The identity is certain only while the file is open. A link is not followed.
    let open = |path: &Path| {
        let mut options = OpenOptions::new();
        options.access_mode(0);
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
    };
    let identity = |file: &fs::File| {
        let mut info = FILE_ID_INFO::default();
        let size = size_of::<FILE_ID_INFO>() as u32;
        // SAFETY: the handle is open during the call, and `info` is as large as `size` says.
        let is_known = unsafe {
            let info = (&raw mut info).cast();
            GetFileInformationByHandleEx(file.as_raw_handle(), FileIdInfo, info, size)
        };
        if is_known == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((info.VolumeSerialNumber, info.FileId.Identifier))
    };
    let (first, second) = (open(first)?, open(second)?);
    Ok(identity(&first)? == identity(&second)?)
}

#[cfg(not(any(unix, windows)))]
fn is_same_file(_first: &Path, _second: &Path) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording that has stopped, and its file
    fn stopped(directory: &Path) -> (Recording, PathBuf) {
        let mut recording = Recording {
            started: true,
            acknowledged: true,
            ..Recording::default()
        };
        recording.capture_directory(directory.to_str().unwrap());
        recording.mark_requested();
        let path = directory.join("play.mkv");
        fs::write(&path, "play").unwrap();
        recording.stop_path = Some(path.to_str().unwrap().to_owned());
        recording.capture_stopped_file();
        assert!(recording.output.is_some());
        (recording, path)
    }

    #[test]
    fn only_links_to_the_same_file_are_the_same() {
        let root = tempfile::tempdir().unwrap();
        let [file, link, copy] = ["file", "link", "copy"].map(|name| root.path().join(name));
        fs::write(&file, "play").unwrap();
        fs::hard_link(&file, &link).unwrap();
        fs::copy(&file, &copy).unwrap();
        assert!(is_same_file(&file, &link).unwrap());
        assert!(!is_same_file(&file, &copy).unwrap());
        assert!(is_same_file(&file, &root.path().join("missing")).is_err());
    }

    #[test]
    fn a_recording_is_deleted_with_its_link() {
        let root = tempfile::tempdir().unwrap();
        let (mut recording, path) = stopped(root.path());
        recording.delete_owned_file();
        recording.release_identity();
        assert!(!path.exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_file_that_took_the_place_of_the_recording_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let (mut recording, path) = stopped(root.path());
        let times = fs::metadata(&path).unwrap();
        fs::rename(&path, root.path().join("moved.mkv")).unwrap();
        fs::write(&path, "mine").unwrap();
        // Only the identity tells the two apart.
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(times.modified().unwrap()).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            let created = fs::FileTimes::new().set_created(times.created().unwrap());
            file.set_times(created).unwrap();
        }
        drop(file);
        recording.delete_owned_file();
        recording.release_identity();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert!(root.path().join("moved.mkv").exists());
    }
}

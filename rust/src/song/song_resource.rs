//! Read-only resources belonging to a song and the single-file materialization cache for them.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ureq::http::Response;
use ureq::{Agent, Body};
use url::Url;

use super::archive::{self, ArchiveSongResource};
use crate::java_path;

/// Read-only resource belonging to a song. A resource may be a local file, an
/// archive entry, or a remotely hosted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SongResource {
    Local(PathBuf),
    Archive(ArchiveSongResource),
    /// A directly accessible HTTP(S) file. Directory listing intentionally
    /// requires a future manifest API and is unsupported.
    Remote(Url),
}

/// Point-in-time summary of archive/remote files materialized for path-only APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaterializedStatistics {
    pub file_count: usize,
    pub total_bytes: u64,
}

static MATERIALIZED: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

static HTTP: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build()
        .into()
});

fn materialized() -> MutexGuard<'static, Option<HashMap<String, PathBuf>>> {
    MATERIALIZED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stable identity of the current content of a local file
pub(super) fn file_cache_key(path: &Path) -> String {
    let absolute = java_path::absolute(path);
    let absolute = absolute.display();
    let stamp = fs::metadata(path).and_then(|metadata| Ok((metadata.len(), metadata.modified()?)));
    match stamp {
        Ok((size, modified)) => {
            let modified = modified.duration_since(std::time::UNIX_EPOCH);
            let modified = modified.map_or_else(|before| before.duration(), |after| after);
            format!("{absolute}:{size}:{}", modified.as_nanos())
        }
        Err(_) => absolute.to_string(),
    }
}

impl From<&Path> for SongResource {
    /// A local file or, for a virtual path, an entry of an archive
    fn from(path: &Path) -> Self {
        archive::resource(path)
    }
}

impl SongResource {
    pub fn local(path: &Path) -> Self {
        Self::Local(java_path::normalize(path))
    }

    pub fn parent(&self) -> Self {
        match self {
            Self::Local(path) => match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => Self::Local(parent.into()),
                _ => self.clone(),
            },
            Self::Archive(resource) => Self::Archive(resource.parent()),
            Self::Remote(url) => {
                let parent = url.join(".");
                Self::Remote(parent.unwrap_or_else(|_| url.clone()))
            }
        }
    }

    /// 圧縮ファイルの外や表示しないフォルダを指すパスはエラーになる
    pub fn resolve(&self, relative_path: &str) -> io::Result<Self> {
        Ok(match self {
            Self::Local(path) => Self::local(&path.join(relative_path)),
            Self::Archive(resource) => Self::Archive(resource.resolve(relative_path)?),
            Self::Remote(url) => {
                let url = url.join(relative_path);
                Self::Remote(
                    url.map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?,
                )
            }
        })
    }

    pub fn name(&self) -> String {
        match self {
            Self::Local(path) => java_path::name(path),
            Self::Archive(resource) => resource.name(),
            Self::Remote(url) => {
                let name = url.path().rsplit('/').next().unwrap_or_default();
                percent_decode(name).into_owned()
            }
        }
    }

    pub fn display_path(&self) -> String {
        match self {
            Self::Local(path) => path.display().to_string(),
            Self::Archive(resource) => resource.display_path(),
            Self::Remote(url) => url.to_string(),
        }
    }

    /// Stable identity used by audio and image caches.
    pub fn cache_key(&self) -> String {
        match self {
            Self::Local(path) => file_cache_key(path),
            Self::Archive(resource) => resource.cache_key(),
            Self::Remote(url) => url.to_string(),
        }
    }

    pub fn exists(&self) -> io::Result<bool> {
        match self {
            Self::Local(path) => Ok(path.exists()),
            Self::Archive(resource) => resource.exists(),
            Self::Remote(url) => {
                let response = HTTP.head(url.as_str()).call();
                let response = response.map_err(io::Error::other)?;
                Ok(response.status().is_success())
            }
        }
    }

    pub fn is_directory(&self) -> bool {
        match self {
            Self::Local(path) => path.is_dir(),
            Self::Archive(resource) => resource.is_directory(),
            Self::Remote(_) => false,
        }
    }

    pub fn size(&self) -> io::Result<u64> {
        match self {
            Self::Local(path) => Ok(fs::metadata(path)?.len()),
            Self::Archive(resource) => resource.size(),
            Self::Remote(url) => {
                let response = HTTP.head(url.as_str()).call();
                let response = response.map_err(io::Error::other)?;
                let length = response.headers().get("content-length");
                let length = length.and_then(|length| length.to_str().ok()?.parse().ok());
                length.ok_or_else(|| {
                    let message = format!("Remote resource does not report a size: {url}");
                    io::Error::other(message)
                })
            }
        }
    }

    pub fn open_stream(&self) -> io::Result<Box<dyn Read>> {
        match self {
            Self::Local(path) => Ok(Box::new(File::open(path)?)),
            Self::Archive(resource) => resource.open_stream(),
            Self::Remote(url) => {
                let response: Response<Body> =
                    HTTP.get(url.as_str()).call().map_err(io::Error::other)?;
                let status = response.status();
                if status.is_client_error() || status.is_server_error() {
                    let message = format!("Server returned HTTP response code {status}: {url}");
                    return Err(io::Error::other(message));
                }
                Ok(Box::new(response.into_body().into_reader()))
            }
        }
    }

    pub fn read(&self) -> io::Result<Vec<u8>> {
        let mut content = Vec::new();
        self.open_stream()?.read_to_end(&mut content)?;
        Ok(content)
    }

    pub fn list(&self) -> io::Result<Vec<Self>> {
        match self {
            Self::Local(path) => fs::read_dir(path)?
                .map(|entry| Ok(Self::local(&entry?.path())))
                .collect(),
            Self::Archive(resource) => {
                Ok(resource.list()?.into_iter().map(Self::Archive).collect())
            }
            Self::Remote(url) => Err(io::Error::other(format!(
                "Remote song resources require a manifest to list entries: {url}"
            ))),
        }
    }

    /// Returns a directly usable local path when this resource has one.
    pub fn local_path(&self) -> Option<&Path> {
        match self {
            Self::Local(path) => Some(path),
            _ => None,
        }
    }

    /// Creates a single-file cache entry when a third-party API only accepts a
    /// path. This never expands an entire archive.
    pub fn materialize(&self) -> io::Result<PathBuf> {
        if let Some(path) = self.local_path() {
            return Ok(path.into());
        }
        let key = self.cache_key();
        let mut files = materialized();
        let files = files.get_or_insert_default();
        if let Some(path) = files.get(&key).filter(|path| path.is_file()) {
            return Ok(path.clone());
        }
        let name = self.name();
        let extension = name.rfind('.').filter(|&dot| dot + 1 < name.len());
        let suffix = extension.map_or(".tmp", |dot| &name[dot..]);
        let (target, mut file) = create_temporary_file("beatoraja-song-resource-", suffix)?;
        let copied = self
            .open_stream()
            .and_then(|mut input| io::copy(&mut input, &mut file));
        if let Err(error) = copied {
            // 書きかけのファイルは使われない
            let _ = fs::remove_file(&target);
            return Err(error);
        }
        files.insert(key, target.clone());
        Ok(target)
    }
}

/// `%xx` を元の文字に戻す
fn percent_decode(text: &str) -> Cow<'_, str> {
    let mut decoded = Vec::with_capacity(text.len());
    let mut bytes = text.as_bytes();
    while let [first, rest @ ..] = bytes {
        let hex = rest.get(..2).and_then(|hex| str::from_utf8(hex).ok());
        let byte = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match byte.filter(|_| *first == b'%') {
            Some(byte) => {
                decoded.push(byte);
                bytes = &rest[2..];
            }
            None => {
                decoded.push(*first);
                bytes = rest;
            }
        }
    }
    String::from_utf8(decoded).map_or(Cow::Borrowed(text), Cow::Owned)
}

fn create_temporary_file(prefix: &str, suffix: &str) -> io::Result<(PathBuf, File)> {
    let directory = std::env::temp_dir();
    let process = std::process::id();
    let mut number = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    loop {
        let path = directory.join(format!("{prefix}{process}-{number}{suffix}"));
        match File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

pub fn materialized_statistics() -> MaterializedStatistics {
    let files = materialized();
    let files = files.iter().flat_map(HashMap::values);
    files.fold(MaterializedStatistics::default(), |sum, path| {
        // A concurrently cleaned temporary file does not invalidate the snapshot.
        let size = fs::metadata(path).map_or(0, |metadata| metadata.len());
        MaterializedStatistics {
            file_count: sum.file_count + 1,
            total_bytes: sum.total_bytes + size,
        }
    })
}

/// Deletes the temporary files. Call it when the program ends.
pub fn delete_materialized() {
    for path in materialized().take().into_iter().flatten() {
        // 消せなくても、OS の一時ファイルとして扱われる
        let _ = fs::remove_file(path.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_resources_are_addressed_like_files() {
        let url = Url::parse("https://example.com/song/%E6%9B%B2.bms").unwrap();
        let chart = SongResource::Remote(url);
        assert_eq!(chart.name(), "曲.bms");
        let directory = chart.parent();
        assert_eq!(directory.display_path(), "https://example.com/song/");
        let sound = directory.resolve("se/a.wav").unwrap();
        assert_eq!(sound.display_path(), "https://example.com/song/se/a.wav");
        assert!(!sound.is_directory() && sound.list().is_err());
    }

    #[test]
    fn local_resources() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.txt"), "text").unwrap();
        let directory = SongResource::from(root.path());
        let file = directory.resolve("x/../a.txt").unwrap();
        assert!(directory.is_directory() && file.exists().unwrap());
        assert_eq!(
            (file.size().unwrap(), file.read().unwrap()),
            (4, b"text".into())
        );
        assert_eq!(directory.list().unwrap(), std::slice::from_ref(&file));
        assert_eq!(file.parent(), directory);
        assert_eq!(file.materialize().unwrap(), root.path().join("a.txt"));
        let key = file.cache_key();
        fs::write(root.path().join("a.txt"), "longer").unwrap();
        assert_ne!(file.cache_key(), key);
    }
}

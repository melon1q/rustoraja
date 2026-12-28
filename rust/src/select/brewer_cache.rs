//! ツールが作ったプレビューの保存先。Java 版の beatoraja と同じ形式で、互いに使える
//!
//! Entries are published only after the WAV and its inputs pass validation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::brewer_client::{BrewerClient, Generation, is_truthy};
use crate::audio::wav_reader::WavReader;
use crate::bms::model::to_hex;
use crate::java_path;
use crate::song::archive::{self, Active};
use crate::tool::strict_json;
use crate::tool::tool_process::LIMIT;

const MIB: u64 = 1 << 20;
const MAX_CHART: u64 = 8 * MIB;
/// 圧縮ファイルから取り出す音源の上限
const MAX_SOURCE: u64 = 1 << 30;
/// 圧縮ファイルから取り出すときに残しておく空き容量
const KEEP_FREE: u64 = 256 * MIB;
const STALE_SOURCE: Duration = Duration::from_secs(3600);
const SAMPLE_RATE: i32 = 48000;
/// 16bit ステレオの1サンプル
const FRAME: usize = 4;
const MAX_AUDIO: u64 = 30 * SAMPLE_RATE as u64 * FRAME as u64 + 44;
const MAX_SHARED: usize = 256;
/// Covers the 400 ms playback deadline of a preview generated ahead of it.
const RECENT: Duration = Duration::from_millis(500);
/// File checks mostly wait for the file system.
const CHECK_THREADS: usize = 4;
const MIN_CHECKS: usize = 32;
/// 良い順
const MODES: [&str; 3] = ["quality", "standard", "fast"];

/// 再生中のファイル。古くなっても消さない
pub type Playing = Arc<Mutex<Option<PathBuf>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub audio: PathBuf,
    pub mode: String,
}

fn require(condition: bool, reason: &str) -> io::Result<()> {
    { condition.then_some(()) }.ok_or_else(|| io::Error::other(reason))
}

fn digest(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn is_hash(name: &str) -> bool {
    let is_hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    name.len() == 64 && name.bytes().all(is_hex)
}

/// リンクはたどらない
fn is_directory(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|it| it.is_dir())
}

/// リンクはたどらない
fn regular_file(path: &Path) -> Option<Metadata> {
    path.symlink_metadata().ok().filter(Metadata::is_file)
}

fn is_missing(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(error) if error.kind() == ErrorKind::NotFound)
}

fn modified_millis(metadata: &Metadata) -> io::Result<i64> {
    Ok(match metadata.modified()?.duration_since(UNIX_EPOCH) {
        Ok(time) => time.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    })
}

/// Windows では、Java の `Path` と同じように大文字と小文字を区別しない
fn comparable(path: &Path) -> PathBuf {
    if cfg!(windows) {
        text(path).to_uppercase().into()
    } else {
        path.into()
    }
}

fn is_same(a: &Path, b: &Path) -> bool {
    comparable(a) == comparable(b)
}

fn is_inside(path: &Path, directory: &Path) -> bool {
    comparable(path).starts_with(comparable(directory))
}

fn read_json(path: &Path) -> io::Result<Value> {
    let is_small = regular_file(path).is_some_and(|it| it.len() <= LIMIT as u64);
    require(is_small, "Invalid metadata")?;
    strict_json::parse(&fs::read(path)?)
}

/// 使った順に消せるように、フォルダの更新日時を今にする
fn touch(directory: &Path) -> io::Result<()> {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        options.access_mode(FILE_WRITE_ATTRIBUTES);
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    #[cfg(not(windows))]
    options.read(true);
    options.open(directory)?.set_modified(SystemTime::now())
}

/// 自分が使える空き容量
#[cfg(windows)]
fn usable_space(directory: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let path: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let mut space = 0;
    // SAFETY: the path ends with a zero, and the outputs that are not needed may be null.
    let result = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &raw mut space,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(space)
}

/// 自分が使える空き容量
#[cfg(unix)]
#[allow(clippy::unnecessary_cast, reason = "the types depend on the platform")]
fn usable_space(directory: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(directory.as_os_str().as_bytes())?;
    let mut space = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path ends with a zero, and `space` is only read after it was filled.
    let space = unsafe {
        if libc::statvfs(path.as_ptr(), space.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        space.assume_init()
    };
    Ok(space.f_bavail as u64 * space.f_frsize as u64)
}

/// 最後に消す一時フォルダ
struct TemporaryDirectory(PathBuf);

impl TemporaryDirectory {
    fn new(root: &Path, prefix: &str) -> io::Result<Self> {
        loop {
            let path = temporary_path(root, prefix);
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        // 完成したものは移動済み。消せなかった音源は `remove_stale_sources` が消す
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temporary_path(root: &Path, prefix: &str) -> PathBuf {
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let time = time.unwrap_or_default().as_nanos();
    root.join(format!("{prefix}{}-{time}-{number}", std::process::id()))
}

/// The archive file stands in for every dependency of a chart inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Archived {
    archive: PathBuf,
    entry: String,
    size: u64,
    modified: i64,
}

impl Archived {
    /// 圧縮ファイルの中の譜面でなければ `None`
    fn read(chart: &Path) -> io::Result<Option<Self>> {
        let Some((archive, entry)) = archive::archive_path(chart).zip(archive::entry_name(chart))
        else {
            return Ok(None);
        };
        let archive = java_path::real(&archive)?;
        let metadata = archive.metadata()?;
        require(metadata.is_file(), "Invalid archive")?;
        Ok(Some(Self {
            archive,
            entry,
            size: metadata.len(),
            modified: modified_millis(&metadata)?,
        }))
    }

    fn stamp(&self) -> Value {
        json!({
            "path": text(&self.archive),
            "entry": self.entry,
            "size": self.size,
            "mtimeMillis": self.modified,
        })
    }

    fn matches(&self, stamp: &Value) -> bool {
        ["path", "entry", "size", "mtimeMillis"]
            .iter()
            .all(|name| self.stamp()[name] == stamp[name])
    }
}

enum Source {
    /// 譜面の SHA-256
    File(String),
    /// Cache hits only compare the archive stamp; nothing is extracted.
    Archive(Archived),
}

struct Input {
    /// 実際のパス。圧縮ファイルの中なら、渡されたまま
    chart: PathBuf,
    source: Source,
    version: String,
    seconds: i32,
}

impl Input {
    fn new(chart: &Path, client: &BrewerClient) -> io::Result<Self> {
        let (chart, source) = match Archived::read(chart)? {
            Some(archived) => (chart.to_owned(), Source::Archive(archived)),
            None => {
                let chart = java_path::real(chart)?;
                let metadata = chart.metadata()?;
                let is_valid = metadata.is_file() && metadata.len() <= MAX_CHART;
                require(is_valid, "Invalid chart")?;
                let hash = digest(&fs::read(&chart)?);
                (chart, Source::File(hash))
            }
        };
        Ok(Self {
            chart,
            source,
            version: client.version().into(),
            seconds: client.seconds(),
        })
    }

    fn key(&self, mode: &str) -> String {
        let (version, seconds) = (&self.version, self.seconds);
        let source = match &self.source {
            Source::File(hash) => format!("{}\n{hash}", text(&self.chart)),
            Source::Archive(Archived { archive, entry, .. }) => {
                format!("archive\n{}\n{entry}", text(archive))
            }
        };
        digest(format!("{source}\n{version}\n{mode}:auto:{seconds}:wav").as_bytes())
    }

    fn check(&self, mode: &str, audio: &Path, result: &Value) -> io::Result<()> {
        let is_expected = result["file"] == "preview.wav"
            && result["mode"] == mode
            && result["generatorVersion"] == self.version.as_str();
        require(is_expected, "Unexpected preview result")?;
        let hash = match &self.source {
            Source::Archive(archived) => {
                check_audio(audio, self.seconds, result)?;
                return require(archived.matches(&result["archive"]), "Archive changed");
            }
            Source::File(hash) => hash,
        };
        let folder = self.chart.parent().unwrap_or(&self.chart);
        let dependencies = result["dependencies"].as_array();
        let dependencies = dependencies.ok_or_else(|| io::Error::other("Missing dependencies"))?;
        let absent = result["absentDependencies"].as_array();
        let absent = absent.map_or(&[][..], Vec::as_slice);
        thread::scope(|scope| {
            let mut checks = vec![scope.spawn(|| check_audio(audio, self.seconds, result))];
            for items in parts(dependencies) {
                let check = |item| check_dependency(folder, item);
                checks.push(scope.spawn(move || items.iter().try_for_each(check)));
            }
            // A newly added preferred sample supersedes the extension fallback.
            for items in parts(absent) {
                let check = |item| check_absent(folder, item);
                checks.push(scope.spawn(move || items.iter().try_for_each(check)));
            }
            let mut results = checks.into_iter().map(thread::ScopedJoinHandle::join);
            results.try_for_each(|result| {
                result.unwrap_or_else(|_| Err(io::Error::other("Preview check failed")))
            })
        })?;
        let is_chart = |item: &Value| {
            let path = item["path"].as_str();
            path.is_some_and(|path| is_same(Path::new(path), &self.chart))
        };
        let is_unchanged = dependencies.iter().any(is_chart)
            && self.chart.metadata()?.len() <= MAX_CHART
            && *hash == digest(&fs::read(&self.chart)?);
        require(is_unchanged, "Chart changed")
    }
}

/// 同時に調べる分に分ける
fn parts(items: &[Value]) -> std::slice::Chunks<'_, Value> {
    items.chunks(items.len().div_ceil(CHECK_THREADS).max(MIN_CHECKS))
}

fn check_dependency(folder: &Path, dependency: &Value) -> io::Result<()> {
    let path = Path::new(dependency["path"].as_str().unwrap_or_default());
    let is_valid = path.is_absolute()
        && is_inside(path, folder)
        && is_same(path, &java_path::real(path)?)
        && regular_file(path).is_some_and(|file| {
            Some(file.len()) == dependency["size"].as_u64()
                && modified_millis(&file).ok() == dependency["mtimeMillis"].as_i64()
        });
    require(is_valid, "Stale dependency")
}

fn check_absent(folder: &Path, path: &Value) -> io::Result<()> {
    let path = Path::new(path.as_str().unwrap_or_default());
    let is_valid = path.is_absolute()
        && java_path::normalize(path) == path
        && is_inside(path, folder)
        && is_missing(path);
    require(is_valid, "Sample resolution changed")
}

/// 大きすぎるか、`hash` と違えば `None`
fn read_audio(path: &Path, hash: &str) -> Option<Vec<u8>> {
    regular_file(path).filter(|file| file.len() <= MAX_AUDIO)?;
    fs::read(path).ok().filter(|bytes| digest(bytes) == hash)
}

fn check_audio(path: &Path, seconds: i32, result: &Value) -> io::Result<()> {
    let hash = result["wavSha256"].as_str().unwrap_or_default();
    let bytes = read_audio(path, hash).ok_or_else(|| io::Error::other("Invalid WAV"))?;
    let is_valid = WavReader::new(&bytes).is_ok_and(|wav| {
        let frames = (wav.data.len() / FRAME) as i64;
        let duration = result["duration"].as_f64().unwrap_or(0.0);
        (wav.format, wav.channels, wav.sample_rate, wav.bits)
            == (WavReader::FORMAT_PCM, 2, SAMPLE_RATE, 16)
            && wav.data.len() == wav.length
            && wav.length % FRAME == 0
            && frames > 0
            && frames <= i64::from(seconds) * i64::from(SAMPLE_RATE)
            && frames == (duration * f64::from(SAMPLE_RATE) + 0.5).floor() as i64
    });
    require(is_valid, "Malformed WAV")
}

/// 他の譜面のために作られた音声
struct Shared {
    audio: PathBuf,
    sha256: String,
}

/// 完成したプレビューを消す
fn remove(entry: &Path) -> io::Result<()> {
    let ignore_missing = |result: io::Result<()>| match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    };
    ignore_missing(fs::remove_file(entry.join("preview.wav")))?;
    ignore_missing(fs::remove_file(entry.join("result.json")))?;
    ignore_missing(fs::remove_dir(entry))
}

/// 1つのツールの `cache/<id>` フォルダ
pub struct BrewerCache {
    root: PathBuf,
    budget: u64,
    playing: Playing,
    /// 最後に作ったファイルと、確かめた時刻
    generated: Option<(PathBuf, Instant)>,
}

impl BrewerCache {
    pub fn new(directory: &Path, cache_mib: i32, playing: Playing) -> io::Result<Self> {
        let path = java_path::normalize(&java_path::absolute(directory));
        if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
            let error = format!("Linked preview cache: {}", path.display());
            return Err(io::Error::other(error));
        }
        fs::create_dir_all(&path)?;
        Ok(Self {
            root: java_path::real(&path)?,
            budget: u64::try_from(cache_mib).unwrap_or(0) * MIB,
            playing,
            generated: None,
        })
    }

    /// Only removes complete generated entries and folder records, never jobs or user files.
    pub fn clear(directory: &Path) -> io::Result<()> {
        if !is_directory(directory) {
            return Ok(());
        }
        let cache = Self::new(directory, 0, Playing::default())?;
        cache.prune(0, None)?;
        let folders = cache.folders();
        if is_directory(&folders) {
            fs::remove_dir_all(folders)?;
        }
        Ok(())
    }

    fn folders(&self) -> PathBuf {
        self.root.join("folders")
    }

    fn is_playing(&self, audio: &Path) -> bool {
        let playing = self.playing.lock().unwrap_or_else(PoisonError::into_inner);
        playing.as_deref() == Some(audio)
    }

    /// Names the chart whose preview all charts in the folder share. The preview itself is
    /// validated as usual.
    fn folder_record(&self, chart: &Path) -> io::Result<PathBuf> {
        let folder = match archive::archive_path(chart).zip(archive::entry_name(chart)) {
            Some((archive, entry)) => {
                let directory = entry.rfind('/').map_or("", |index| &entry[..=index]);
                format!("{}!/{directory}", text(&java_path::real(&archive)?))
            }
            None => {
                let chart = java_path::real(chart)?;
                text(chart.parent().unwrap_or(&chart))
            }
        };
        Ok(self.folders().join(digest(folder.as_bytes())))
    }

    /// Another chart in the same folder which already has a preview
    pub fn sibling(&self, chart: &Path) -> io::Result<Option<PathBuf>> {
        let record = self.folder_record(chart)?;
        if regular_file(&record).is_none_or(|it| it.len() > LIMIT as u64) {
            return Ok(None);
        }
        let Ok(sibling) = fs::read_to_string(&record) else {
            return Ok(None);
        };
        let sibling = PathBuf::from(sibling);
        let exists = archive::is_virtual_path(&sibling) || sibling.is_file();
        let is_sibling = exists
            && !is_same(&sibling, chart)
            && self.folder_record(&sibling).is_ok_and(|it| it == record);
        Ok(is_sibling.then_some(sibling))
    }

    /// フォルダのプレビューがまだなければ、`chart` のものにする
    pub fn remember(&self, chart: &Path) -> io::Result<()> {
        if is_missing(&self.folder_record(chart)?) {
            self.replace(chart)?;
        }
        Ok(())
    }

    /// フォルダのプレビューを `chart` のものにする
    pub fn replace(&self, chart: &Path) -> io::Result<()> {
        let record = self.folder_record(chart)?;
        let folders = self.folders();
        fs::create_dir_all(&folders)?;
        let next = temporary_path(&folders, "new-");
        let result = fs::write(&next, text(chart)).and_then(|()| fs::rename(&next, &record));
        if result.is_err() {
            let _ = fs::remove_file(&next);
        }
        result
    }

    /// `minimum` 以上の質で、最も良いもの
    pub fn best(
        &self,
        chart: &Path,
        client: &BrewerClient,
        minimum: &str,
    ) -> io::Result<Option<Entry>> {
        let input = Input::new(chart, client)?;
        for mode in MODES {
            if let Some(audio) = self.lookup(&input, mode)? {
                let mode = mode.into();
                return Ok(Some(Entry { audio, mode }));
            }
            if mode == minimum {
                break;
            }
        }
        Ok(None)
    }

    /// This cache just generated and validated the preview, so another full check would only
    /// repeat the work.
    pub fn is_just_validated(&self, entry: &Entry) -> bool {
        let is_recent = |(audio, time): &(PathBuf, Instant)| {
            *audio == entry.audio && time.elapsed() < RECENT && regular_file(audio).is_some()
        };
        self.generated.as_ref().is_some_and(is_recent)
    }

    fn lookup(&self, input: &Input, mode: &str) -> io::Result<Option<PathBuf>> {
        let entry = self.root.join(input.key(mode));
        if !is_directory(&entry) {
            return Ok(None);
        }
        let audio = entry.join("preview.wav");
        let result = read_json(&entry.join("result.json"));
        if result
            .and_then(|result| input.check(mode, &audio, &result))
            .is_ok()
        {
            if let Err(error) = touch(&entry) {
                log::debug!("{}: {error}", entry.display());
            }
            return Ok(Some(audio));
        }
        require(!self.is_playing(&audio), "Stale preview still in use")?;
        remove(&entry)?;
        Ok(None)
    }

    /// 完成したプレビューのフォルダ
    fn entries(&self) -> io::Result<Vec<PathBuf>> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if is_hash(&entry.file_name().to_string_lossy()) && is_directory(&entry.path()) {
                entries.push(entry.path());
            }
        }
        Ok(entries)
    }

    fn shared(
        &self,
        input: &Input,
        mode: &str,
        active: &Active,
    ) -> io::Result<BTreeMap<String, Shared>> {
        let mut shared = BTreeMap::new();
        for entry in self.entries()? {
            require(active(), "Selection changed")?;
            if shared.len() >= MAX_SHARED {
                break;
            }
            // A broken record cannot provide shared audio.
            let Ok(result) = read_json(&entry.join("result.json")) else {
                continue;
            };
            let key = result["audioKey"].as_str().filter(|key| is_hash(key));
            if let Some(key) = key
                && result["generatorVersion"] == input.version.as_str()
                && result["mode"] == mode
            {
                let sha256 = result["wavSha256"].as_str().unwrap_or_default().into();
                let audio = entry.join("preview.wav");
                shared.insert(key.to_owned(), Shared { audio, sha256 });
            }
        }
        Ok(shared)
    }

    /// 保存されたプレビュー。なければ作る
    pub fn get(
        &mut self,
        chart: &Path,
        client: &mut BrewerClient,
        mode: &str,
        active: &Active,
    ) -> io::Result<PathBuf> {
        let input = Input::new(chart, client)?;
        if let Some(existing) = self.lookup(&input, mode)? {
            return Ok(existing);
        }
        require(active(), "Selection changed")?;
        let shared = self.shared(&input, mode, active)?;
        let job = TemporaryDirectory::new(&self.root, "job-")?;
        let mut source = None;
        let extracted = match &input.source {
            Source::File(_) => None,
            Source::Archive(_) => {
                self.remove_stale_sources()?;
                let source = source.insert(TemporaryDirectory::new(&self.root, "source-")?);
                let limit = usable_space(&self.root)?.saturating_sub(KEEP_FREE);
                require(limit > 0, "Not enough disk space to extract the archive")?;
                let limit = limit.min(MAX_SOURCE);
                let active = active.clone();
                let chart = archive::extract_chart_with_audio(chart, &source.0, limit, active)?;
                Some(Input::new(&chart, client)?)
            }
        };
        let local = extracted.as_ref().unwrap_or(&input);
        let mut result = generate(local, client, &job.0, mode, &shared, active)?;
        let validated = Instant::now();
        if let Source::Archive(archived) = &input.source {
            // The extracted copy disappears below. Revalidate later hits against the archive
            // itself.
            let is_unchanged = Archived::read(chart)?.as_ref() == Some(archived);
            require(is_unchanged, "Archive changed")?;
            if let Some(result) = result.as_object_mut() {
                result.remove("dependencies");
                result.remove("absentDependencies");
            }
            result["archive"] = archived.stamp();
        }
        drop(source);
        let metadata = result.to_string();
        require(metadata.len() <= LIMIT, "Oversize metadata")?;
        File::create_new(job.0.join("result.json"))?.write_all(metadata.as_bytes())?;
        require(active(), "Selection changed")?;
        let size = job.0.join("preview.wav").metadata()?.len() + metadata.len() as u64;
        self.prune(size, Some(&self.root.join(input.key("fast"))))?;
        let entry = self.root.join(input.key(mode));
        fs::rename(&job.0, &entry)?;
        let audio = entry.join("preview.wav");
        self.generated = Some((audio.clone(), validated));
        Ok(audio)
    }

    /// A killed process cannot remove its extracted songs. Leaves recent ones: another instance
    /// may be using them.
    fn remove_stale_sources(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let is_source = entry.file_name().to_string_lossy().starts_with("source-");
            if !is_source || !is_directory(&entry.path()) {
                continue;
            }
            let age = entry.metadata()?.modified()?.elapsed();
            if age.is_ok_and(|age| age > STALE_SOURCE) {
                // Retried on the next extraction
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(())
    }

    /// 長く使っていないものから消して、`bytes` 増やせるようにする
    fn prune(&self, mut bytes: u64, keep: Option<&Path>) -> io::Result<()> {
        let mut items = Vec::new();
        for entry in self.entries()? {
            let files = ["preview.wav", "result.json"].map(|name| regular_file(&entry.join(name)));
            if let [Some(audio), Some(result)] = files {
                let size = audio.len() + result.len();
                items.push((entry.metadata()?.modified()?, entry, size));
                bytes += size;
            }
        }
        items.sort();
        for (_, entry, size) in items {
            if bytes <= self.budget {
                return Ok(());
            }
            if keep == Some(&entry) || self.is_playing(&entry.join("preview.wav")) {
                continue;
            }
            remove(&entry)?;
            bytes -= size;
        }
        require(bytes <= self.budget, "Preview cache full")
    }
}

/// `output` に `preview.wav` を作り、確かめた結果を返す
fn generate(
    input: &Input,
    client: &mut BrewerClient,
    output: &Path,
    mode: &str,
    shared: &BTreeMap<String, Shared>,
    active: &Active,
) -> io::Result<Value> {
    let Source::File(sha256) = &input.source else {
        return Err(io::Error::other("The chart is not extracted"));
    };
    let audio = output.join("preview.wav");
    let mut job = Generation {
        chart: &input.chart,
        sha256,
        output,
        mode,
        reuse_keys: shared.keys().map(String::as_str).collect(),
    };
    let mut result = client.generate(&job, active)?;
    if is_truthy(&result["reused"]) {
        let key = result["audioKey"].as_str().unwrap_or_default();
        let shared = shared.get(key).filter(|_| result.get("file").is_none());
        let shared = shared.ok_or_else(|| io::Error::other("Unknown shared preview"))?;
        if read_audio(&shared.audio, &shared.sha256).is_some() {
            if fs::hard_link(&shared.audio, &audio).is_err() {
                fs::copy(&shared.audio, &audio)?;
            }
            result["file"] = "preview.wav".into();
        } else {
            job.reuse_keys = BTreeSet::new();
            result = client.generate(&job, active)?;
        }
    }
    let is_valid = regular_file(&audio).is_some_and(|file| file.len() <= MAX_AUDIO);
    require(is_valid, "Invalid WAV")?;
    result["wavSha256"] = digest(&fs::read(&audio)?).into();
    input.check(mode, &audio, &result)?;
    Ok(result)
}

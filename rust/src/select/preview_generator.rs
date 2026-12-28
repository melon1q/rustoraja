//! 外部ツールによるプレビューの用意。ツールとキャッシュは、このスレッドだけが使う

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::brewer_cache::{BrewerCache, Entry, Playing};
use super::brewer_client::{AbortHandle, BrewerClient, Session};
use super::preview_music_processor::{Command, PLAY_DELAY, Selection, Shared, find_preview};
use crate::Config;
use crate::config::PreviewSetting;
use crate::song::SongResource;
use crate::song::archive::Active;
use crate::tool::strict_json;
use crate::tool::tool_registry;

/// 楽曲が選択されてから、プレビューを作り始めるまでの時間
const GENERATE_DELAY: Duration = Duration::from_millis(120);
/// プレビューが鳴ってから、より良いものを作り始めるまでの時間
const UPGRADE_DELAY: Duration = Duration::from_secs(3);
/// 選択が変わったかどうかを調べる間隔
const POLL: Duration = Duration::from_millis(10);
const CACHE: &str = "cache";
const EXTENSIONS: [&str; 5] = [".bms", ".bme", ".bml", ".pms", ".bmson"];

/// プレビューを作る設定
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Generation {
    pub provider: String,
    mode: String,
    seconds: i32,
    cache_mib: i32,
    upgrades: bool,
    /// 作れなければログに残す
    warns: bool,
}

impl Generation {
    /// 作らない設定なら `None`
    pub fn new(config: &Config) -> Option<Self> {
        config.is_preview_generation_enabled().then(|| Self {
            provider: config.preview_provider().into(),
            mode: config.brewer_quality().into(),
            seconds: config.brewer_seconds(),
            cache_mib: config.brewer_cache_mib(),
            upgrades: config.is_brewer_upgrade(),
            warns: config.preview_mode() == PreviewSetting::On,
        })
    }

    /// `config` から作ったものと同じか。毎フレーム呼ばれる
    pub fn matches(generation: Option<&Self>, config: &Config) -> bool {
        let is_enabled = config.is_preview_generation_enabled();
        generation.map_or(!is_enabled, |it| {
            is_enabled
                && it.provider == config.preview_provider()
                && it.mode == config.brewer_quality()
                && it.seconds == config.brewer_seconds()
                && it.cache_mib == config.brewer_cache_mib()
                && it.upgrades == config.is_brewer_upgrade()
                && it.warns == (config.preview_mode() == PreviewSetting::On)
        })
    }
}

/// 用意ができたプレビュー
pub(super) enum Found {
    /// 待っている間に置かれた、譜面に書かれたファイル
    Included(SongResource),
    Generated {
        audio: PathBuf,
        key: String,
    },
}

pub(super) struct Job {
    number: u64,
    selected: Instant,
    selection: Selection,
    generation: Generation,
}

impl Job {
    /// プレビューを作れない譜面なら `None`
    pub fn new(number: u64, selected: Instant, selection: &Selection) -> Option<Self> {
        let path = selection.path.to_lowercase();
        let is_chart = EXTENSIONS.iter().any(|it| path.ends_with(it));
        let generation = selection.generation.clone().filter(|_| is_chart)?;
        Some(Self {
            number,
            selected,
            selection: selection.clone(),
            generation,
        })
    }
}

pub(super) enum Task {
    /// 選曲画面に入ったか、設定が変わった。使うツールは `None` ならない
    Resume(Option<String>),
    Generate(Job),
    /// 終了したら知らせる
    Close(Sender<()>),
}

/// 選択が変わらずに `deadline` になれば `true`
fn wait_until(deadline: Instant, active: &Active) -> bool {
    while active() {
        let rest = deadline.saturating_duration_since(Instant::now());
        if rest.is_zero() {
            return true;
        }
        thread::sleep(rest.min(POLL));
    }
    false
}

pub(super) struct PreviewGenerator {
    tools: PathBuf,
    cache: PathBuf,
    shared: Arc<Shared>,
    playing: Playing,
    commands: Sender<(u64, Command)>,
    session: Session,
}

impl PreviewGenerator {
    pub fn new(
        root: &Path,
        shared: Arc<Shared>,
        playing: Playing,
        commands: Sender<(u64, Command)>,
    ) -> Self {
        Self {
            tools: root.join(tool_registry::DIRECTORY),
            cache: root.join(CACHE),
            shared,
            playing,
            commands,
            session: Session::new(true),
        }
    }

    pub fn abort_handle(&self) -> AbortHandle {
        self.session.abort_handle()
    }

    pub fn run(mut self, tasks: Receiver<Task>) {
        for task in tasks {
            match task {
                Task::Resume(provider) => self.session.resume(provider.as_deref()),
                Task::Generate(job) => self.prepare(&job),
                Task::Close(closed) => {
                    self.session.close();
                    let _ = closed.send(());
                    return;
                }
            }
        }
    }

    fn prepare(&mut self, job: &Job) {
        let shared = self.shared.clone();
        let number = job.number;
        let active: Active = Arc::new(move || shared.is_latest(number));
        if !active() {
            return;
        }
        let result = self.preview(job, &active);
        if let Err(error) = result
            && active()
        {
            let provider = &job.generation.provider;
            if job.generation.warns {
                log::warn!("{provider}: {error}");
            } else {
                log::debug!("{provider}: {error}");
            }
            self.send(job, Command::Ready(None));
        }
    }

    fn send(&self, job: &Job, command: Command) {
        // 再生スレッドが終わっていれば、届かなくてよい
        let _ = self.commands.send((job.number, command));
    }

    /// 選択が変わるまで、順に進める
    fn preview(&mut self, job: &Job, active: &Active) -> io::Result<()> {
        let Generation {
            provider,
            mode,
            seconds,
            cache_mib,
            upgrades,
            ..
        } = &job.generation;
        let send = |command| {
            let _ = self.commands.send((job.number, command));
        };
        let tool = self.tools.join(provider);
        let mut client = BrewerClient::new(&mut self.session, &tool, *seconds)?;
        let directory = self.cache.join(provider);
        let mut cache = BrewerCache::new(&directory, *cache_mib, self.playing.clone())?;
        let mut source = PathBuf::from(&job.selection.path);

        let mut entry = cache.best(&source, &client, mode)?;
        if entry.is_some() {
            cache.remember(&source)?;
        } else if let Some(sibling) = cache.sibling(&source)? {
            entry = cache.best(&sibling, &client, mode)?;
            // An upgrade has to improve the preview that the whole folder uses.
            if entry.is_some() {
                source = sibling;
            }
        }
        let mut included = None;
        if entry.is_none() {
            send(Command::Generating);
            if !wait_until(job.selected + GENERATE_DELAY, active) {
                return Ok(());
            }
            included = find_preview(&job.selection);
            if included.is_none() {
                let audio = cache.get(&source, &mut client, mode, active)?;
                cache.replace(&source)?;
                let mode = mode.clone();
                entry = Some(Entry { audio, mode });
            }
        }

        if !wait_until(job.selected + PLAY_DELAY, active) {
            return Ok(());
        }
        // A file that was added in the meantime comes first.
        included = find_preview(&job.selection).or(included);
        if let Some(file) = included {
            send(Command::Ready(Some(Found::Included(file))));
            return Ok(());
        }
        let is_valid = match &entry {
            Some(entry) if cache.is_just_validated(entry) => true,
            Some(entry) => cache.best(&source, &client, mode)?.as_ref() == Some(entry),
            None => false,
        };
        let Some(Entry { audio, mode }) = entry.filter(|_| is_valid) else {
            send(Command::Ready(None));
            return Ok(());
        };
        let key = audio_key(&audio)?;
        let key = format!("{provider}:{key}");
        send(Command::Ready(Some(Found::Generated { audio, key })));

        // The preview that plays is never replaced. A later selection prefers the better one.
        let is_upgradable = *upgrades && mode != "quality";
        if is_upgradable
            && wait_until(Instant::now() + UPGRADE_DELAY, active)
            && find_preview(&job.selection).is_none()
            && let Err(error) = cache.get(&source, &mut client, "quality", active)
            && active()
        {
            log::warn!("{provider} QUALITY: {error}");
        }
        Ok(())
    }
}

/// 音声が同じプレビューは、同じ値になる
fn audio_key(audio: &Path) -> io::Result<String> {
    let result = std::fs::read(audio.with_file_name("result.json"))?;
    let result = strict_json::parse(&result)?;
    let key = result["audioKey"].as_str().map(str::to_owned);
    Ok(key.unwrap_or_else(|| audio.to_string_lossy().into_owned()))
}

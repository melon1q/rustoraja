use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::SelectionPreview;
use super::brewer_cache::Playing as PlayingFile;
use super::brewer_client::AbortHandle;
use super::preview_generator::{Found, Generation, Job, PreviewGenerator, Task};
use crate::Config;
use crate::audio::{AudioDriver, SoundFile};
use crate::config::SongPreview;
use crate::song::resource_resolver::resolve_sound;
use crate::song::{DirectoryLookup, SongData, SongResource};

/// 楽曲が選択されてから、プレビューのファイルを探すまでの時間
const LOOKUP_DELAY: Duration = Duration::from_millis(50);
/// 楽曲が選択されてから、プレビューを鳴らすまでの時間
pub(super) const PLAY_DELAY: Duration = Duration::from_millis(400);
/// 音量の変更と、プレビューの終わりを調べる間隔
const POLL: Duration = Duration::from_millis(50);
/// 終了するとき、外部ツールの終了を待つ時間
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const FADE_STEPS: u8 = 10;
const FADE_STEP: Duration = Duration::from_millis(4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Selection {
    pub path: String,
    /// 譜面に書かれたプレビューのファイル名。なければ空
    preview: String,
    playback: SongPreview,
    /// ファイルがないとき、外部ツールで作る設定
    pub generation: Option<Generation>,
}

impl Selection {
    fn new(song: &SongData, config: &Config) -> Option<Self> {
        Some(Self {
            path: song.path()?.into(),
            preview: song.preview.clone(),
            playback: config.song_preview,
            generation: Generation::new(config),
        })
    }

    fn is_for(&self, song: &SongData, config: &Config) -> bool {
        song.path() == Some(&self.path)
            && song.preview == self.preview
            && config.song_preview == self.playback
            && Generation::matches(self.generation.as_ref(), config)
    }

    fn folder(&self) -> Option<PathBuf> {
        Path::new(&self.path).parent().map(Path::to_owned)
    }
}

pub(super) enum Command {
    /// 選曲画面に入る。選曲BGMを鳴らす
    Enter(Option<SoundFile>),
    Select(Option<Selection>, Instant),
    Leave,
    /// 外部ツールで作るので、その間は選曲BGMに戻す
    Generating,
    /// 選択中の曲のプレビューの用意ができた。なければ `None`
    Ready(Option<Found>),
    Close,
}

/// 描画スレッドと共有する値
pub(super) struct Shared {
    /// システム音量(`f32` のビット列)
    volume: AtomicU32,
    /// 描画スレッドが最後に送ったコマンドの番号
    latest: AtomicU64,
}

impl Shared {
    /// その番号のコマンドの後に、描画スレッドが何も送っていないか
    pub fn is_latest(&self, number: u64) -> bool {
        self.latest.load(Ordering::Acquire) == number
    }
}

/// プレビュー再生管理用クラス。選曲BGMも鳴らす
///
/// One worker carries out the commands in order, so a slow file of a screen that was left cannot
/// silence the next one. Another one looks up and generates the previews of an external tool, so
/// it cannot delay the playback either. Nothing waits for them, except for a tool to end when this
/// is dropped.
pub struct PreviewMusicProcessor {
    shared: Arc<Shared>,
    commands: Sender<(u64, Command)>,
    tasks: Sender<Task>,
    abort: AbortHandle,
    is_entered: bool,
    current: Option<Selection>,
    /// 設定で選ばれている外部ツール。使わないなら `None`
    provider: Option<String>,
}

impl PreviewMusicProcessor {
    pub fn new(audio: Arc<dyn AudioDriver>) -> io::Result<Self> {
        Self::with_root(audio, Path::new(""))
    }

    /// `root` は `tools` と `cache` があるフォルダ
    pub fn with_root(audio: Arc<dyn AudioDriver>, root: &Path) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            volume: AtomicU32::new(0),
            latest: AtomicU64::new(0),
        });
        let (commands, receiver) = channel();
        let (tasks, jobs) = channel();
        let playing_file = PlayingFile::default();
        let generator =
            PreviewGenerator::new(root, shared.clone(), playing_file.clone(), commands.clone());
        let abort = generator.abort_handle();
        let player = Player {
            audio,
            shared: shared.clone(),
            tasks: tasks.clone(),
            music: None,
            playing: None,
            playing_file,
            known: HashMap::new(),
            volume: 0.0,
            pending: None,
            held: None,
        };
        thread::Builder::new()
            .name("Preview generator".into())
            .spawn(move || generator.run(jobs))?;
        // After an error the generator ends, because nothing holds `tasks` any more.
        thread::Builder::new()
            .name("Preview music".into())
            .spawn(move || player.run(receiver))?;
        Ok(Self {
            shared,
            commands,
            tasks,
            abort,
            is_entered: false,
            current: None,
            provider: None,
        })
    }

    fn send(&self, command: Command) {
        let number = self.shared.latest.fetch_add(1, Ordering::AcqRel) + 1;
        // The workers only end with this object.
        let _ = self.commands.send((number, command));
    }

    fn set_volume(&self, config: &Config) {
        let volume = config.audio.systemvolume.to_bits();
        self.shared.volume.store(volume, Ordering::Relaxed);
    }

    /// 起動中の外部ツールを、設定が変わったら終わらせる
    fn update_provider(&mut self, config: &Config, is_entering: bool) {
        let is_used =
            config.is_preview_generation_enabled() && config.song_preview != SongPreview::None;
        let provider = is_used.then(|| config.preview_provider());
        if is_entering || self.provider.as_deref() != provider {
            self.provider = provider.map(str::to_owned);
            let _ = self.tasks.send(Task::Resume(self.provider.clone()));
        }
    }
}

impl Drop for PreviewMusicProcessor {
    fn drop(&mut self) {
        self.send(Command::Close);
        let (sender, closed) = channel();
        let _ = self.tasks.send(Task::Close(sender));
        // A tool must not outlive the game.
        if closed.recv_timeout(CLOSE_TIMEOUT).is_err() {
            log::warn!("プレビュー作成ツールを強制的に終了します");
            self.abort.abort();
        }
    }
}

impl SelectionPreview for PreviewMusicProcessor {
    fn enter(&mut self, config: &Config, music: Option<&Path>) {
        self.set_volume(config);
        self.is_entered = true;
        self.current = None;
        self.send(Command::Enter(music.map(SoundFile::from)));
        self.update_provider(config, true);
    }

    fn selection_changed(&mut self, config: &Config, song: Option<&Arc<SongData>>) {
        if !self.is_entered {
            return;
        }
        self.set_volume(config);
        let song = song.filter(|_| config.song_preview != SongPreview::None);
        let is_same = match (&self.current, song) {
            (Some(current), Some(song)) => current.is_for(song, config),
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            let next = song.and_then(|song| Selection::new(song, config));
            if next != self.current {
                self.current.clone_from(&next);
                self.send(Command::Select(next, Instant::now()));
            }
        }
        self.update_provider(config, false);
    }

    fn leave(&mut self) {
        if self.is_entered {
            self.is_entered = false;
            self.current = None;
            self.send(Command::Leave);
        }
    }
}

enum Stage {
    /// まだファイルを探していない
    Lookup,
    /// ファイルが見つかった
    Found(SoundFile),
    /// 外部ツールのプレビューを待っている
    Generating,
}

/// これから鳴らすプレビュー
struct Pending {
    number: u64,
    selected: Instant,
    selection: Selection,
    stage: Stage,
}

impl Pending {
    /// 次に進む時刻。`Command::Ready` を待っていれば `None`
    fn deadline(&self) -> Option<Instant> {
        let delay = match self.stage {
            Stage::Lookup => LOOKUP_DELAY,
            Stage::Found(_) => PLAY_DELAY,
            Stage::Generating => return None,
        };
        Some(self.selected + delay)
    }
}

/// 鳴らしているプレビュー
struct Playing {
    file: SoundFile,
    /// 外部ツールが作った音声の `ツール:音声` 。同じなら、止めずに鳴らし続ける
    key: Option<String>,
}

struct Held {
    selection: Selection,
    key: Option<String>,
}

impl Held {
    fn covers(&self, next: &Selection) -> bool {
        let held = &self.selection;
        held.playback == next.playback
            && held.folder().is_some_and(|it| Some(it) == next.folder())
            && (next.preview.is_empty() || next.preview == held.preview)
            && self.key.as_ref().is_none_or(|key| {
                let provider = next.generation.as_ref().map(|it| it.provider.as_str());
                key.split_once(':').map(|(provider, _)| provider) == provider
            })
    }
}

/// ワーカースレッドの状態
struct Player {
    audio: Arc<dyn AudioDriver>,
    shared: Arc<Shared>,
    tasks: Sender<Task>,
    /// 選曲BGM。プレビュー中も音量0でループしている
    music: Option<SoundFile>,
    playing: Option<Playing>,
    /// 鳴らしている、外部ツールが作ったファイル
    playing_file: PlayingFile,
    /// この選曲画面で鳴らした、譜面のパスごとの [`Playing::key`]
    known: HashMap<String, String>,
    /// 最後に設定した音量
    volume: f32,
    pending: Option<Pending>,
    /// The last preview that started. Charts in its folder keep it, also after it has ended.
    held: Option<Held>,
}

impl Player {
    fn run(mut self, commands: Receiver<(u64, Command)>) {
        loop {
            let deadline = self.pending.as_ref().and_then(Pending::deadline);
            let wait = deadline.map_or(POLL, |deadline| {
                let rest = deadline.saturating_duration_since(Instant::now());
                rest.min(POLL)
            });
            // Outside the select screen, only a command can bring work.
            let command = if self.is_idle() {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                commands.recv_timeout(wait)
            };
            match command {
                Ok((_, Command::Enter(music))) => self.enter(music),
                Ok((number, Command::Select(selection, selected))) => {
                    self.select(number, selection, selected);
                }
                Ok((_, Command::Leave)) => self.leave(),
                Ok((number, Command::Generating)) => {
                    if self.shared.is_latest(number) {
                        self.stop_preview();
                    }
                }
                Ok((number, Command::Ready(found))) => self.ready(number, found),
                Err(RecvTimeoutError::Timeout) => self.update(),
                Ok((_, Command::Close)) | Err(RecvTimeoutError::Disconnected) => {
                    return self.leave();
                }
            }
        }
    }

    fn is_idle(&self) -> bool {
        self.music.is_none() && self.playing.is_none() && self.pending.is_none()
    }

    fn system_volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Ordering::Relaxed))
    }

    fn enter(&mut self, music: Option<SoundFile>) {
        self.leave();
        self.volume = self.system_volume();
        if let Some(music) = &music {
            self.audio.play_file(music, self.volume, true);
        }
        self.music = music;
    }

    fn select(&mut self, number: u64, selection: Option<Selection>, selected: Instant) {
        self.pending = None;
        let Some(next) = selection else {
            self.held = None;
            return self.stop_preview();
        };
        if self.held.as_ref().is_some_and(|held| held.covers(&next)) {
            return;
        }
        self.held = None;
        // The same audio may turn out to belong to this chart too.
        let playing = self.playing.as_ref().and_then(|it| it.key.as_ref());
        let may_continue = playing.is_some()
            && playing == self.known.get(&next.path)
            && next.generation.is_some()
            && next.preview.is_empty();
        if !may_continue {
            self.stop_preview();
        }
        self.pending = Some(Pending {
            number,
            selected,
            selection: next,
            stage: Stage::Lookup,
        });
    }

    fn look_up(&mut self, pending: Pending) {
        let stage = match find_preview(&pending.selection) {
            Some(file) => Stage::Found(file.into()),
            None => {
                let job = Job::new(pending.number, pending.selected, &pending.selection);
                let Some(job) = job else {
                    return self.stop_preview();
                };
                // 作成スレッドがなくなっていれば、選曲BGMのままになる
                let _ = self.tasks.send(Task::Generate(job));
                Stage::Generating
            }
        };
        self.pending = Some(Pending { stage, ..pending });
    }

    fn ready(&mut self, number: u64, found: Option<Found>) {
        let Some(pending) = self.pending.take_if(|pending| pending.number == number) else {
            return;
        };
        match found {
            Some(Found::Included(file)) => self.play(pending, file.into(), None),
            Some(Found::Generated { audio, key }) => {
                let resource = SongResource::local(&audio);
                self.play(pending, resource.into(), Some((audio, key)));
            }
            None => self.stop_preview(),
        }
    }

    fn update(&mut self) {
        let is_due =
            |pending: &mut Pending| pending.deadline().is_some_and(|it| it <= Instant::now());
        if let Some(pending) = self.pending.take_if(is_due) {
            match &pending.stage {
                Stage::Found(file) => {
                    let file = file.clone();
                    self.play(pending, file, None);
                }
                Stage::Lookup | Stage::Generating => self.look_up(pending),
            }
        }
        // プレビュー演奏終了後に選曲BGMに戻す
        if let Some(playing) = &self.playing
            && !self.audio.is_file_playing(&playing.file)
        {
            self.stop_preview();
        }
        let volume = self.system_volume();
        if self.volume != volume {
            self.volume = volume;
            let playing = self.playing.as_ref().map(|playing| &playing.file);
            if let Some(file) = playing.or(self.music.as_ref()) {
                self.audio.set_file_volume(file, volume);
            }
        }
    }

    /// `generated` は、外部ツールが作ったファイルと [`Playing::key`]
    fn play(&mut self, pending: Pending, file: SoundFile, generated: Option<(PathBuf, String)>) {
        let is_stale = || !self.shared.is_latest(pending.number);
        if is_stale() {
            return;
        }
        let selection = pending.selection;
        let (audio, key) = generated.unzip();
        if let Some(key) = &key {
            self.known.insert(selection.path.clone(), key.clone());
        }
        let is_same = |playing: &Playing| key.is_some() && playing.key == key;
        if !self.playing.as_ref().is_some_and(is_same) {
            if self.playing.is_some() {
                self.silence_preview();
            } else {
                self.fade_music_out();
            }
            if !self.shared.is_latest(pending.number) {
                self.restore_music();
                return;
            }
            self.volume = self.system_volume();
            self.set_playing_file(audio);
            let is_looped = selection.playback == SongPreview::Loop;
            self.audio.play_file(&file, self.volume, is_looped);
            let key = key.clone();
            self.playing = Some(Playing { file, key });
        }
        self.held = Some(Held { selection, key });
    }

    fn set_playing_file(&self, audio: Option<PathBuf>) {
        let file = self.playing_file.lock();
        *file.unwrap_or_else(PoisonError::into_inner) = audio;
    }

    // TODO フェードアウトはAudioDriver側で実装したい
    fn fade_music_out(&self) {
        let Some(music) = &self.music else {
            return;
        };
        for step in (0..=FADE_STEPS).rev() {
            let volume = f32::from(step) * 0.1 * self.system_volume();
            self.audio.set_file_volume(music, volume);
            if step > 0 {
                thread::sleep(FADE_STEP);
            }
        }
    }

    fn restore_music(&mut self) {
        self.volume = self.system_volume();
        if let Some(music) = &self.music {
            self.audio.set_file_volume(music, self.volume);
        }
    }

    /// プレビューだけを止める。選曲BGMの音量は0のまま
    fn silence_preview(&mut self) -> bool {
        let playing = self.playing.take();
        if let Some(Playing { file, .. }) = &playing {
            self.audio.stop_file(file);
            self.audio.dispose_file(file);
            self.set_playing_file(None);
        }
        playing.is_some()
    }

    /// プレビュー中なら止めて、選曲BGMに戻す
    fn stop_preview(&mut self) {
        if self.silence_preview() {
            self.restore_music();
        }
    }

    /// プレビューと選曲BGMを両方止める。選曲BGMはプレビュー中もループしているため、残すと溜まっていく
    fn leave(&mut self) {
        self.pending = None;
        self.held = None;
        self.known.clear();
        self.silence_preview();
        if let Some(music) = self.music.take() {
            self.audio.stop_file(&music);
        }
    }
}

/// 譜面に書かれたプレビューのファイル。別の拡張子のファイルでもよい
pub(super) fn find_preview(selection: &Selection) -> Option<SongResource> {
    if selection.preview.is_empty() {
        return None;
    }
    let directory = SongResource::from(Path::new(&selection.path)).parent();
    let lookup = DirectoryLookup::new(directory.clone());
    let found = resolve_sound(&selection.preview, &lookup)
        .and_then(|name| name.map(|name| directory.resolve(&name)).transpose());
    found.unwrap_or_else(|error| {
        log::warn!("{} : {error}", selection.preview);
        None
    })
}

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::SelectionPreview;
use crate::Config;
use crate::audio::{AudioDriver, SoundFile};
use crate::config::SongPreview;
use crate::song::resource_resolver::resolve_sound;
use crate::song::{DirectoryLookup, SongData, SongResource};

/// 楽曲が選択されてから、プレビューのファイルを探すまでの時間
const LOOKUP_DELAY: Duration = Duration::from_millis(50);
/// 楽曲が選択されてから、プレビューを鳴らすまでの時間
const PLAY_DELAY: Duration = Duration::from_millis(400);
/// 音量の変更と、プレビューの終わりを調べる間隔
const POLL: Duration = Duration::from_millis(50);
const FADE_STEPS: u8 = 10;
const FADE_STEP: Duration = Duration::from_millis(4);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Selection {
    path: String,
    /// 譜面に書かれたプレビューのファイル名。なければ空
    preview: String,
    playback: SongPreview,
}

impl Selection {
    fn new(song: &SongData, playback: SongPreview) -> Option<Self> {
        Some(Self {
            path: song.path()?.into(),
            preview: song.preview.clone(),
            playback,
        })
    }

    fn is_for(&self, song: &SongData, playback: SongPreview) -> bool {
        song.path() == Some(&self.path) && song.preview == self.preview && playback == self.playback
    }

    fn folder(&self) -> Option<PathBuf> {
        Path::new(&self.path).parent().map(Path::to_owned)
    }
}

enum Command {
    /// 選曲画面に入る。選曲BGMを鳴らす
    Enter(Option<SoundFile>),
    Select(Option<Selection>, Instant),
    Leave,
}

/// 描画スレッドと共有する値
struct Shared {
    /// システム音量(`f32` のビット列)
    volume: AtomicU32,
    /// 最後に送ったコマンドの番号
    latest: AtomicU64,
}

/// プレビュー再生管理用クラス。選曲BGMも鳴らす
///
/// One worker carries out the commands in order, so a slow file of a screen that was left cannot
/// silence the next one. No method waits for it.
pub struct PreviewMusicProcessor {
    shared: Arc<Shared>,
    commands: Sender<(u64, Command)>,
    is_entered: bool,
    current: Option<Selection>,
}

impl PreviewMusicProcessor {
    pub fn new(audio: Arc<dyn AudioDriver>) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            volume: AtomicU32::new(0),
            latest: AtomicU64::new(0),
        });
        let (commands, receiver) = channel();
        let player = Player {
            audio,
            shared: shared.clone(),
            music: None,
            playing: None,
            volume: 0.0,
            pending: None,
            held: None,
        };
        thread::Builder::new()
            .name("Preview music".into())
            .spawn(move || player.run(receiver))?;
        Ok(Self {
            shared,
            commands,
            is_entered: false,
            current: None,
        })
    }

    fn send(&self, command: Command) {
        let number = self.shared.latest.fetch_add(1, Ordering::AcqRel) + 1;
        // The worker only ends with this object.
        let _ = self.commands.send((number, command));
    }

    fn set_volume(&self, config: &Config) {
        let volume = config.audio.systemvolume.to_bits();
        self.shared.volume.store(volume, Ordering::Relaxed);
    }
}

impl SelectionPreview for PreviewMusicProcessor {
    fn enter(&mut self, config: &Config, music: Option<&Path>) {
        self.set_volume(config);
        self.is_entered = true;
        self.current = None;
        self.send(Command::Enter(music.map(SoundFile::from)));
    }

    fn selection_changed(&mut self, config: &Config, song: Option<&Arc<SongData>>) {
        if !self.is_entered {
            return;
        }
        self.set_volume(config);
        let playback = config.song_preview;
        let song = song.filter(|_| playback != SongPreview::None);
        let is_same = match (&self.current, song) {
            (Some(current), Some(song)) => current.is_for(song, playback),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return;
        }
        let next = song.and_then(|song| Selection::new(song, playback));
        if next != self.current {
            self.current.clone_from(&next);
            self.send(Command::Select(next, Instant::now()));
        }
    }

    fn leave(&mut self) {
        if self.is_entered {
            self.is_entered = false;
            self.current = None;
            self.send(Command::Leave);
        }
    }
}

/// これから鳴らすプレビュー
struct Pending {
    number: u64,
    selected: Instant,
    selection: Selection,
    /// 見つかったファイル。まだ探していなければ `None`
    file: Option<SoundFile>,
}

impl Pending {
    fn deadline(&self) -> Instant {
        let delay = match self.file {
            None => LOOKUP_DELAY,
            Some(_) => PLAY_DELAY,
        };
        self.selected + delay
    }
}

/// ワーカースレッドの状態
struct Player {
    audio: Arc<dyn AudioDriver>,
    shared: Arc<Shared>,
    /// 選曲BGM。プレビュー中も音量0でループしている
    music: Option<SoundFile>,
    playing: Option<SoundFile>,
    /// 最後に設定した音量
    volume: f32,
    pending: Option<Pending>,
    /// The last preview that started. Charts in its folder keep it, also after it has ended.
    held: Option<Selection>,
}

impl Player {
    fn run(mut self, commands: Receiver<(u64, Command)>) {
        loop {
            let wait = self.pending.as_ref().map_or(POLL, |pending| {
                let rest = pending.deadline().saturating_duration_since(Instant::now());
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
                Err(RecvTimeoutError::Timeout) => self.update(),
                Err(RecvTimeoutError::Disconnected) => return self.leave(),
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
        let covers = |held: &Selection, next: &Selection| {
            held.playback == next.playback
                && held.folder().is_some_and(|it| Some(it) == next.folder())
                && (next.preview.is_empty() || next.preview == held.preview)
        };
        let next = selection.as_ref();
        if { self.held.as_ref().zip(next) }.is_some_and(|(held, next)| covers(held, next)) {
            return;
        }
        self.held = None;
        self.stop_preview();
        self.pending = selection.map(|selection| Pending {
            number,
            selected,
            selection,
            file: None,
        });
    }

    fn update(&mut self) {
        let is_due = |pending: &mut Pending| pending.deadline() <= Instant::now();
        if let Some(pending) = self.pending.take_if(is_due) {
            match pending.file {
                Some(_) => self.play(pending),
                None => {
                    self.pending = find_preview(&pending.selection).map(|file| Pending {
                        file: Some(file.into()),
                        ..pending
                    });
                }
            }
        }
        // プレビュー演奏終了後に選曲BGMに戻す
        if let Some(playing) = &self.playing
            && !self.audio.is_file_playing(playing)
        {
            self.stop_preview();
        }
        let volume = self.system_volume();
        if self.volume != volume {
            self.volume = volume;
            if let Some(file) = self.playing.as_ref().or(self.music.as_ref()) {
                self.audio.set_file_volume(file, volume);
            }
        }
    }

    fn play(&mut self, pending: Pending) {
        let Some(file) = pending.file else {
            return;
        };
        let shared = self.shared.clone();
        let is_stale = || shared.latest.load(Ordering::Acquire) != pending.number;
        if is_stale() {
            return;
        }
        self.fade_music_out();
        if is_stale() {
            self.restore_music();
            return;
        }
        self.volume = self.system_volume();
        let is_looped = pending.selection.playback == SongPreview::Loop;
        self.audio.play_file(&file, self.volume, is_looped);
        self.playing = Some(file);
        self.held = Some(pending.selection);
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

    /// プレビュー中なら止めて、選曲BGMに戻す
    fn stop_preview(&mut self) {
        if let Some(playing) = self.playing.take() {
            self.audio.stop_file(&playing);
            self.audio.dispose_file(&playing);
            self.restore_music();
        }
    }

    /// プレビューと選曲BGMを両方止める。選曲BGMはプレビュー中もループしているため、残すと溜まっていく
    fn leave(&mut self) {
        self.pending = None;
        self.held = None;
        if let Some(playing) = self.playing.take() {
            self.audio.stop_file(&playing);
            self.audio.dispose_file(&playing);
        }
        if let Some(music) = self.music.take() {
            self.audio.stop_file(&music);
        }
    }
}

/// 譜面に書かれたプレビューのファイル。別の拡張子のファイルでもよい
fn find_preview(selection: &Selection) -> Option<SongResource> {
    let directory = SongResource::from(Path::new(&selection.path)).parent();
    let lookup = DirectoryLookup::new(directory.clone());
    let found = resolve_sound(&selection.preview, &lookup)
        .and_then(|name| name.map(|name| directory.resolve(&name)).transpose());
    found.unwrap_or_else(|error| {
        log::warn!("{} : {error}", selection.preview);
        None
    })
}

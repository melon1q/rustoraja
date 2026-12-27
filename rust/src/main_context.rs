use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Local, TimeZone};

use crate::audio::AudioDriver;
use crate::download::SongDownloadService;
use crate::graphics::Color;
use crate::input::GameInput;
use crate::ir::IrStatus;
use crate::message_queue::{MessageQueue, MessageScope};
use crate::play::TargetProperty;
use crate::player_resource::ResourceEnvironment;
use crate::select::bar::{Bar, SongLibrary};
use crate::skin::skin_config::SkinOffset;
use crate::skin::skin_property;
use crate::song::{SongData, SongDatabaseAccessor};
use crate::system_sound_manager::{SoundType, SystemSoundManager};
use crate::{Config, MainStateType, PlayerConfig, PlayerResource, RivalDataAccessor, TimerManager};

pub const VERSION: &str = "beatoraja 0.9.0";

/// 画面から出す、アプリ全体に関わる要求。フレームの終わりにまとめて処理する
#[derive(Clone)]
pub enum Request {
    ChangeState(MainStateType),
    ToggleScreenMode,
    ToggleVsync,
    OpenReviewReactions,
    /// フォルダの楽曲データベースを更新する
    UpdateSong(PathBuf),
    /// 難易度表を読み直す
    UpdateTable(Arc<Bar>),
    OpenUri(String),
    OpenPath(PathBuf),
    /// 難易度の評価を IR に送る
    SyncReviewLevel {
        sha256: String,
        level: f64,
        lnmode: i32,
    },
}

/// 表示中のスキンの名前と作者
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkinCredit {
    pub name: String,
    pub author: String,
}

/// 全ての画面が共有するもの
pub struct MainContext {
    pub config: Config,
    pub player: PlayerConfig,
    pub resource: PlayerResource,
    pub timer: TimerManager,
    pub library: SongLibrary,
    pub ir: Vec<IrStatus>,
    pub rivals: Arc<RivalDataAccessor>,
    pub audio: Arc<dyn AudioDriver>,
    pub sounds: SystemSoundManager,
    pub input: GameInput,
    pub messages: MessageQueue,
    pub download: Option<SongDownloadService>,
    /// 選べるターゲットの ID
    pub targets: Vec<String>,
    /// スキンが動かせる位置。添字はオフセットの ID
    pub offsets: Vec<SkinOffset>,
    pub skin: Option<SkinCredit>,
    pub fps: i32,
    /// 起動した時刻(ミリ秒)
    pub boot_time: i64,
    /// 現在の時刻(ミリ秒)
    pub now: i64,
    requests: Vec<Request>,
}

/// [`MainContext`] を作るのに要るもの
pub struct MainContextParts {
    pub config: Config,
    pub player: PlayerConfig,
    pub resource: PlayerResource,
    pub library: SongLibrary,
    pub ir: Vec<IrStatus>,
    pub rivals: Arc<RivalDataAccessor>,
    pub audio: Arc<dyn AudioDriver>,
    pub sounds: SystemSoundManager,
    /// 現在の時刻(ミリ秒)
    pub now: i64,
}

impl MainContext {
    pub fn new(parts: MainContextParts) -> Self {
        Self {
            config: parts.config,
            player: parts.player,
            resource: parts.resource,
            timer: TimerManager::new(),
            library: parts.library,
            ir: parts.ir,
            rivals: parts.rivals,
            audio: parts.audio,
            sounds: parts.sounds,
            input: GameInput::default(),
            messages: MessageQueue::default(),
            download: None,
            targets: Vec::new(),
            offsets: vec![SkinOffset::default(); skin_property::OFFSET_MAX as usize + 1],
            skin: None,
            fps: 0,
            boot_time: parts.now,
            now: parts.now,
            requests: Vec::new(),
        }
    }

    pub fn database(&self) -> &dyn SongDatabaseAccessor {
        &*self.library.database
    }

    /// 起動してからの時間(ミリ秒)
    pub fn uptime(&self) -> i64 {
        self.now - self.boot_time
    }

    pub fn local_time(&self) -> Option<DateTime<Local>> {
        Local.timestamp_millis_opt(self.now).earliest()
    }

    /// 譜面を読むための設定。[`PlayerResource`] と同時に借りられる
    pub fn resource_environment(&mut self) -> (&mut PlayerResource, ResourceEnvironment<'_>) {
        let environment = ResourceEnvironment {
            config: &self.config,
            player: &self.player,
            library: &self.library,
        };
        (&mut self.resource, environment)
    }

    pub fn play(&self, sound: SoundType) {
        self.play_looped(sound, false);
    }

    pub fn play_looped(&self, sound: SoundType, is_looped: bool) {
        let volume = self.config.audio.systemvolume;
        self.sounds.play(&*self.audio, sound, volume, is_looped);
    }

    pub fn stop(&self, sound: SoundType) {
        self.sounds.stop(&*self.audio, sound);
    }

    pub fn show_message(
        &self,
        text: impl Into<String>,
        duration_ms: i64,
        color: Color,
        scope: MessageScope,
    ) {
        self.messages.add(self.now, text, duration_ms, color, scope);
    }

    pub fn request(&mut self, request: Request) {
        self.requests.push(request);
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// ターゲットの表示名
    pub fn target_name(&self, id: &str) -> String {
        let rivals = self.rivals.rivals();
        TargetProperty::from_id(id).name(|index| {
            let rival = rivals.get(index)?;
            rival.information.name.as_deref()
        })
    }

    /// 評価に使うロングノートの種類。譜面で決まっていれば 0
    pub fn review_ln_mode(&self, song: &SongData) -> i32 {
        if song.has_undefined_long_note() {
            let scores = &self.library.play_data;
            scores.last_played_ln_mode(song.sha256(), self.player.lnmode)
        } else {
            0
        }
    }
}

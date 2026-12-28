use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Local, TimeZone};

use crate::audio::AudioDriver;
use crate::download::{DownloadRequest, SongDownloadService, SubmitResult};
use crate::graphics::Color;
use crate::input::{DeviceState, GameInput};
use crate::ir::{IrStatus, RankingDataCache, SharedRanking};
use crate::java_random::JavaRandom;
use crate::message_queue::{MessageQueue, MessageScope};
use crate::play::{PomyuCharaProcessor, TargetProperty};
use crate::player_resource::ResourceEnvironment;
use crate::select::bar::{Bar, SongLibrary};
use crate::skin::object::SkinOffset;
use crate::skin::skin_property;
use crate::skin::text::Fonts;
use crate::skin::{SkinCalls, SkinType};
use crate::song::{SongData, SongDatabaseAccessor};
use crate::system_sound_manager::{SoundType, SystemSoundManager};
use crate::{
    Config, MainStateType, PlaySide, PlayerConfig, PlayerResource, RivalDataAccessor, TimerManager,
};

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
    /// クリップボードにコピーし、できたらメッセージを出す
    CopyText {
        text: String,
        message: String,
    },
    /// 演奏が終わった。録画ソフトに知らせる
    PlayEnded,
    /// 検索する文字を入力してもらう
    OpenSearchInput,
    Exit,
    /// リプレイを保存した。録画ソフトに知らせる
    ReplaySaved,
    /// 難易度の評価を IR に送る
    SyncReviewLevel {
        sha256: String,
        level: f64,
        lnmode: i32,
    },
}

/// プレイスキンの、画面の進み方に関わる設定
#[derive(Debug, Clone)]
pub struct PlaySkinState {
    /// 読み込みを始めるまでと、読み込みの最短の時間(ms)
    pub load_start: i64,
    pub load_end: i64,
    /// READY から演奏を始めるまでの時間(ms)
    pub play_start: i64,
    /// 閉店の時間(ms)
    pub close: i64,
    /// 演奏が終わってからフェードアウトするまでの時間(ms)
    pub finish_margin: i64,
    /// 判定表示の数
    pub judge_regions: usize,
    /// ボムを出す一番下の判定
    pub bomb_judge: usize,
    /// ノートの拡大率(%)。幅と高さ
    pub note_expansion_rate: [i32; 2],
    /// BATTLE で 1P と 2P の入力を入れ替える
    pub is_flip_side: bool,
    /// プラクティスの設定をスキンが描く
    pub has_practice: bool,
    /// 使っている設定の場所。デフォルトのスキンで代用していれば `None`
    pub settings: Option<(SkinType, PlaySide)>,
    pub pomyu: PomyuCharaProcessor,
}

impl Default for PlaySkinState {
    fn default() -> Self {
        Self {
            load_start: 0,
            load_end: 0,
            play_start: 0,
            close: 0,
            finish_margin: 0,
            judge_regions: 0,
            bomb_judge: 1,
            note_expansion_rate: [100, 100],
            is_flip_side: false,
            has_practice: false,
            settings: None,
            pomyu: PomyuCharaProcessor::default(),
        }
    }
}

/// 画面から見える、表示中のスキンの状態
#[derive(Debug, Clone, Default)]
pub struct SkinState {
    /// 名前と作者。スキンがなければ `None`
    pub credit: Option<(String, String)>,
    /// スキンの元の大きさ
    pub source_size: (f32, f32),
    /// 入力を受け付けるまでの時間(ms)
    pub input: i64,
    /// シーンの時間(ms)
    pub scene: i64,
    /// フェードアウトの時間(ms)
    pub fadeout: i64,
    /// リザルト画面で、更新前のスコアを見せる時間(ms)。0 ならすぐに更新後を見せる
    pub rank_time: i64,
    /// スキンの文字を編集中か
    pub is_editing_text: bool,
    /// プレイスキンでなければ `None`
    pub play: Option<PlaySkinState>,
    /// スキン設定画面のスキンでなければ `None`
    pub configuration: Option<ConfigurationSkinState>,
    /// キーコンフィグ画面のスキンでなければ `None`
    pub key_config: Option<KeyConfigSkinState>,
}

/// キーコンフィグ画面のスキンが描けるもの
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyConfigSkinState {
    /// LR2 のスキンか。LR2 にページのない 24KEYS 系のモードを飛ばす
    pub is_lr2_layout: bool,
    /// 描くものがあるか。なければ画面が文字だけで描く
    pub draws_screen: bool,
    /// ショートカットの編集画面も描くか
    pub draws_shortcuts: bool,
}

/// スキン設定画面のスキンの設定
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigurationSkinState {
    /// 見本に使う譜面
    pub sample_bms: Vec<String>,
    /// 最初に選ぶスキンの種類
    pub default_category: i32,
    /// 一度に見せる項目の数
    pub property_count: usize,
    pub offset_style: i32,
}

/// 全ての画面が共有するもの
pub struct MainContext {
    pub config: Config,
    /// 全体の設定を保存するフォルダ。空なら作業フォルダ
    pub config_directory: PathBuf,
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
    pub skin: SkinState,
    pub skin_calls: SkinCalls,
    /// 読み込んだフォント
    pub fonts: Fonts,
    /// スキンの座標でのマウスの位置
    pub mouse: (i32, i32),
    pub devices: DeviceState,
    pub rankings: RankingDataCache<SharedRanking>,
    pub random: JavaRandom,
    /// 画面の更新の頻度(Hz)。分からなければ 0
    pub refresh_rate: i32,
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
            config_directory: PathBuf::new(),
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
            skin: SkinState::default(),
            skin_calls: SkinCalls::default(),
            fonts: Fonts::default(),
            mouse: (0, 0),
            devices: DeviceState::default(),
            rankings: RankingDataCache::default(),
            random: JavaRandom::from_entropy(),
            refresh_rate: 0,
            fps: 0,
            boot_time: parts.now,
            now: parts.now,
            requests: Vec::new(),
        }
    }

    pub fn database(&self) -> &dyn SongDatabaseAccessor {
        &*self.library.database
    }

    /// 設定を保存する。プレイヤーの設定を保存できなければ `false`
    pub fn save_config(&mut self) -> bool {
        self.config.write_to(&self.config_directory);
        let is_saved = self.player.write(&self.config.playerpath);
        if is_saved {
            log::info!("設定情報を保存");
        }
        is_saved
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

    /// 楽曲を外部ダウンローダーへ要求する。ダウンローダーを使えなければ `false`
    pub fn request_song_download(&self, song: &SongData, table_url: Option<&str>) -> bool {
        let Some(download) = &self.download else {
            return false;
        };
        let Some(request) = DownloadRequest::new(song, table_url) else {
            return false;
        };
        let message = format!("download requested: {}", request.display_name());
        let result = download.submit(request);
        if result == SubmitResult::Queued {
            self.show_message(message, 3000, Color::LIME, MessageScope::MusicSelect);
        }
        result != SubmitResult::Unavailable
    }

    /// ターゲットの表示名
    pub fn target_name(&self, id: &str) -> String {
        let rivals = self.rivals.rivals();
        TargetProperty::from_id(id).name(|index| {
            let rival = rivals.get(index)?;
            rival.information.name.as_deref()
        })
    }

    /// 画面の上に設定画面を出している間は、画面に入力を渡さない
    pub fn hold_input(&mut self, is_held: bool) {
        self.input.keys.set_overlay(is_held);
        self.devices.is_overlay = is_held;
        if !is_held {
            // 閉じるのに使ったキーで、画面も閉じない
            let keys = &self.devices.keys;
            self.input.suppress_held_controls(|key| keys.contains(&key));
        }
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

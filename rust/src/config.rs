use std::fs;
use std::path::Path;

use log::{error, warn};
use serde::{Deserialize, Serialize};

use crate::external::{ObsControlCommand, discord_webhook};
use crate::gdx_json::{self, JsonValue, serde_by_name};
use crate::input::controller::ControllerBackend;
use crate::java_text::{is_blank, utf16_len};
use crate::player_config::is_valid_player_id;
use crate::preview::preview_guard;
use crate::tool::tool_registry;
use crate::{AudioConfig, PlayerConfig, Resolution, Validatable, safe_files};

const MAX_CONFIG_FILE_SIZE: u64 = 16 * 1024 * 1024;
const MAX_CONFIG_PATH_LENGTH: usize = 4096;
const MAX_CONFIG_LIST_ENTRIES: usize = 128;

/// 旧コンフィグパス。そのうち削除
const CONFIG_PATH_OLD: &str = "config.json";
/// コンフィグパス(UTF-8)
const CONFIG_PATH: &str = "config_sys.json";

const DEFAULT_FONT: &str = "font/VL-Gothic-Regular.ttf";

const DEFAULT_TABLE_URLS: [&str; 18] = [
    "https://rattoto10.jounin.jp/table.html",
    "https://rattoto10.jounin.jp/table_insane.html",
    "https://rattoto10.jounin.jp/table_overjoy.html",
    "https://miraiscarlet.github.io/bms/table/genocide_normal/normal_bms.html",
    "https://miraiscarlet.github.io/bms/table/genocide_insane/insane_bms.html",
    "http://walkure.net/hakkyou/for_glassist/bms/?lamp=easy",
    "http://walkure.net/hakkyou/for_glassist/bms/?lamp=normal",
    "http://walkure.net/hakkyou/for_glassist/bms/?lamp=hard",
    "http://walkure.net/hakkyou/for_glassist/bms/?lamp=fc",
    "https://stellabms.xyz/sl/table.html",
    "https://stellabms.xyz/st/table.html",
    "https://deltabms.yaruki0.net/table/data/dpdelta_head.json",
    "https://deltabms.yaruki0.net/table/data/insane_head.json",
    "https://stellabms.xyz/dp/table.html",
    "https://stellabms.xyz/dpst/table.html",
    "https://mocha-repository.info/table/ln_header.json",
    "https://pmsdifficulty.xxxxxxxx.jp/_pastoral_insane_table.html",
    "https://excln.github.io/table24k/table.html",
];

/// 各種設定項目。config_sys.jsonで保持される
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// 選択中のプレイヤー名
    pub playername: String,
    /// ディスプレイモード
    pub displaymode: DisplayMode,
    pub controller_backend: ControllerBackend,
    pub ime_bridge_enabled: bool,
    pub use_obs_ws: bool,
    pub obs_ws_host: String,
    pub obs_ws_port: i32,
    pub obs_ws_pass: String,
    pub obs_ws_rec_stop_wait: i32,
    pub obs_ws_rec_mode: i32,
    pub obs_commands: Vec<ObsControlCommand>,
    /// `None` keeps the platform's default startup monitor.
    pub startup_monitor: Option<MonitorSelection>,
    /// 垂直同期
    pub vsync: bool,
    pub note_position_smoothing: bool,
    pub nvidia_wayland_workaround: bool,
    /// 解像度
    pub resolution: Resolution,
    pub use_resolution: bool,
    pub window_width: i32,
    pub window_height: i32,
    /// フォルダランプの有効/無効
    pub folderlamp: bool,
    /// オーディオコンフィグ
    pub audio: AudioConfig,
    /// 最大FPS。垂直同期OFFの時のみ有効
    pub max_frame_per_second: i32,
    pub prepare_frame_per_second: i32,
    /// 検索バー同時表示上限数
    pub max_search_bar_count: i32,
    /// 所持していない楽曲バーを表示するかどうか
    pub show_no_song_existing_bar: bool,
    /// 選曲バー移動速度の最初
    pub scrolldurationlow: i32,
    /// 選曲バー移動速度の2つ目以降
    pub scrolldurationhigh: i32,
    /// 選曲バーとレーンカバーのアナログスクロール
    pub analog_scroll: bool,
    /// 選曲バー移動速度に関連（アナログスクロール）
    pub analog_ticks_per_scroll: i32,
    /// プレビュー再生
    pub song_preview: SongPreview,
    preview_mode: String,
    preview_provider: String,
    brewer_seconds: i32,
    #[serde(rename = "brewerCacheMiB")]
    brewer_cache_mib: i32,
    brewer_quality: String,
    brewer_upgrade: bool,
    /// スキン画像のキャッシュイメージを作成するかどうか
    pub cache_skin_image: bool,
    /// songinfoデータベースを使用するかどうか
    pub use_song_info: bool,
    pub songpath: String,
    pub songinfopath: String,
    pub tablepath: String,
    pub playerpath: String,
    pub skinpath: String,
    pub bgmpath: String,
    pub soundpath: String,
    pub systemfontpath: String,
    pub messagefontpath: String,
    /// BMSルートディレクトリパス
    pub bmsroot: Vec<String>,
    /// 難易度表URL
    #[serde(rename = "tableURL")]
    pub table_url: Vec<String>,
    /// BGA表示
    pub bga: i32,
    /// BGA拡大
    pub bga_expand: i32,
    pub frameskip: i32,
    pub updatesong: bool,
    /// Shows a message on the decide screen when key sound files of the chart are missing.
    pub missing_resource_notice: bool,
    /// Minimum share of sound events (percent) whose #WAV file is missing before
    /// the decide-screen message is shown. 0 shows it for any missing key sound.
    pub missing_resource_notice_threshold: i32,
    /// Whether song database updates also scan charts stored in ZIP or RAR archives.
    pub scan_song_archives: bool,
    /// Controls whether song archives are read directly or expanded into the song
    /// library during a song database update.
    pub song_archive_extract_mode: SongArchiveExtractMode,
    pub skin_pixmap_gen: i32,
    pub stagefile_pixmap_gen: i32,
    pub banner_pixmap_gen: i32,
    pub song_resource_gen: i32,
    /// Enables low-frequency resource summaries at main-state transitions.
    pub memory_diagnostics: bool,
    /// ipfs フォルダを楽曲ルートに加える（従来の IPFS ダウンロード済み楽曲の読み込み用）
    pub enable_ipfs: bool,
    /// 有効にする外部楽曲ダウンローダーの id（tools/）。空なら無効
    downloader: String,
    pub ir_send_count: i32,
    #[serde(rename = "useDiscordRPC")]
    pub use_discord_rpc: bool,
    pub webhook_option: i32,
    pub webhook_name: String,
    pub webhook_avatar: String,
    pub webhook_url: Vec<String>,
    pub set_clipboard_screenshot: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            playername: String::new(),
            displaymode: DisplayMode::Window,
            controller_backend: ControllerBackend::JInput,
            ime_bridge_enabled: true,
            use_obs_ws: false,
            obs_ws_host: "localhost".into(),
            obs_ws_port: 4455,
            obs_ws_pass: String::new(),
            obs_ws_rec_stop_wait: 5000,
            obs_ws_rec_mode: 0,
            obs_commands: Vec::new(),
            startup_monitor: None,
            vsync: false,
            note_position_smoothing: false,
            nvidia_wayland_workaround: false,
            resolution: Resolution::Hd,
            use_resolution: true,
            window_width: 1280,
            window_height: 720,
            folderlamp: true,
            audio: AudioConfig::default(),
            max_frame_per_second: 240,
            prepare_frame_per_second: 0,
            max_search_bar_count: 10,
            show_no_song_existing_bar: true,
            scrolldurationlow: 300,
            scrolldurationhigh: 50,
            analog_scroll: true,
            analog_ticks_per_scroll: 3,
            song_preview: SongPreview::Loop,
            preview_mode: PreviewSetting::Auto.name().into(),
            preview_provider: String::new(),
            brewer_seconds: 30,
            brewer_cache_mib: 512,
            brewer_quality: "fast".into(),
            brewer_upgrade: true,
            cache_skin_image: false,
            use_song_info: true,
            songpath: Self::SONGPATH_DEFAULT.into(),
            songinfopath: Self::SONGINFOPATH_DEFAULT.into(),
            tablepath: Self::TABLEPATH_DEFAULT.into(),
            playerpath: Self::PLAYERPATH_DEFAULT.into(),
            skinpath: Self::SKINPATH_DEFAULT.into(),
            bgmpath: "bgm".into(),
            soundpath: "sound".into(),
            systemfontpath: DEFAULT_FONT.into(),
            messagefontpath: DEFAULT_FONT.into(),
            bmsroot: Vec::new(),
            table_url: DEFAULT_TABLE_URLS.map(Into::into).into(),
            bga: Self::BGA_ON,
            bga_expand: Self::BGAEXPAND_KEEP_ASPECT_RATIO,
            frameskip: 1,
            updatesong: false,
            missing_resource_notice: true,
            missing_resource_notice_threshold: 1,
            scan_song_archives: false,
            song_archive_extract_mode: SongArchiveExtractMode::NoTemporaryFiles,
            skin_pixmap_gen: 4,
            stagefile_pixmap_gen: 2,
            banner_pixmap_gen: 2,
            song_resource_gen: 1,
            memory_diagnostics: false,
            enable_ipfs: true,
            downloader: String::new(),
            ir_send_count: 5,
            use_discord_rpc: false,
            webhook_option: discord_webhook::OFF,
            webhook_name: String::new(),
            webhook_avatar: String::new(),
            webhook_url: Vec::new(),
            set_clipboard_screenshot: false,
        }
    }
}

impl Config {
    pub const MAX_FPS_MIN: i32 = 0;
    pub const MAX_FPS_MAX: i32 = 50_000;
    pub const SCROLL_DURATION_LOW_MIN: i32 = 2;
    pub const SCROLL_DURATION_LOW_MAX: i32 = 1000;
    pub const ANALOG_TICKS_PER_SCROLL_MIN: i32 = 1;
    pub const ANALOG_TICKS_PER_SCROLL_MAX: i32 = 1000;
    pub const SONGPATH_DEFAULT: &str = "songdata.db";
    pub const SONGINFOPATH_DEFAULT: &str = "songinfo.db";
    pub const TABLEPATH_DEFAULT: &str = "table";
    pub const PLAYERPATH_DEFAULT: &str = "player";
    pub const SKINPATH_DEFAULT: &str = "skin";
    pub const BGA_ON: i32 = 0;
    pub const BGA_AUTO: i32 = 1;
    pub const BGA_OFF: i32 = 2;
    pub const BGAEXPAND_FULL: i32 = 0;
    pub const BGAEXPAND_KEEP_ASPECT_RATIO: i32 = 1;
    pub const BGAEXPAND_OFF: i32 = 2;

    /// 知らない値は OFF とみなす
    pub fn preview_mode(&self) -> PreviewSetting {
        PreviewSetting::ALL
            .into_iter()
            .find(|setting| setting.name() == self.preview_mode)
            .unwrap_or(PreviewSetting::Off)
    }

    pub fn preview_provider(&self) -> &str {
        &self.preview_provider
    }

    pub fn is_preview_generation_enabled(&self) -> bool {
        !self.preview_provider.is_empty() && self.preview_mode() != PreviewSetting::Off
    }

    pub fn select_preview(&mut self, id: &str, mode: PreviewSetting) {
        self.preview_provider = valid_tool_id(id);
        self.preview_mode = mode.name().into();
    }

    pub fn is_bms_brewer_enabled(&self) -> bool {
        self.preview_provider == "bmsbrewer" && self.is_preview_generation_enabled()
    }

    pub fn set_bms_brewer_enabled(&mut self, enabled: bool) {
        if enabled {
            self.select_preview("bmsbrewer", PreviewSetting::On);
        } else {
            self.select_preview("", PreviewSetting::Off);
        }
    }

    pub fn brewer_seconds(&self) -> i32 {
        self.brewer_seconds
    }

    pub fn brewer_cache_mib(&self) -> i32 {
        self.brewer_cache_mib
    }

    pub fn brewer_quality(&self) -> &str {
        &self.brewer_quality
    }

    pub fn is_brewer_upgrade(&self) -> bool {
        self.brewer_upgrade
    }

    pub fn set_brewer_options(
        &mut self,
        seconds: i32,
        cache_mib: i32,
        quality: &str,
        upgrade: bool,
    ) {
        self.brewer_seconds = seconds.clamp(5, 30);
        self.brewer_cache_mib = cache_mib.clamp(32, 8192);
        self.brewer_quality = match quality {
            "standard" | "quality" => quality.into(),
            _ => "fast".into(),
        };
        self.brewer_upgrade = upgrade;
    }

    pub fn downloader(&self) -> &str {
        &self.downloader
    }

    pub fn set_downloader(&mut self, id: &str) {
        self.downloader = valid_tool_id(id);
    }

    /// Old configs could select a tool without allowing execution. Carry over only
    /// effective selections. New configs store only the selected IDs.
    fn migrate_tools(&mut self, values: &JsonValue) {
        let is_true = |name| values.get(name).and_then(JsonValue::as_bool) == Some(true);

        self.downloader = valid_tool_id(&self.downloader);
        if let Some(approval) = values.get("downloaderApproval") {
            let approved = format!("tools/{}", self.downloader);
            if approval.as_string().unwrap_or_default() != approved {
                self.downloader.clear();
            }
        }
        if let Some(approvals) = values.get("previewApprovals") {
            let allowed = matches!(approvals, JsonValue::Array(ids)
                if ids.contains(&JsonValue::String(self.preview_provider.clone())));
            if !allowed {
                self.preview_provider.clear();
            }
        } else if !values.has("previewProvider") {
            if values.has("brewerApproved") {
                let approved = is_true("brewerApproved");
                self.preview_provider = if approved {
                    "bmsbrewer".into()
                } else {
                    String::new()
                };
            } else if !values.has("previewMode") && values.has("bmsBrewerEnabled") {
                self.set_bms_brewer_enabled(is_true("bmsBrewerEnabled"));
            }
        }
        self.preview_provider = valid_tool_id(&self.preview_provider);
        self.preview_mode = self.preview_mode().name().into();
    }

    pub fn read() -> Self {
        let mut config = Self::read_system_config();
        PlayerConfig::init(&mut config);
        config
    }

    pub fn read_system_config() -> Self {
        Self::read_from(Path::new(""))
    }

    /// `directory` にある設定を読む。読めなければ初期設定
    fn read_from(directory: &Path) -> Self {
        let path = directory.join(CONFIG_PATH);
        // 旧コンフィグ読み込み。そのうち削除
        let path_old = directory.join(CONFIG_PATH_OLD);
        let config = if path.exists() {
            let config = Self::read_file(&path);
            if config.is_none() {
                // 初期設定で上書きされる前に残す。 / Keep it before the defaults overwrite it.
                safe_files::keep_copy(&path, "config_sys_backup");
            }
            config
        } else if path_old.exists() {
            Self::read_file(&path_old)
        } else {
            None
        };
        let mut config = config.unwrap_or_default();
        config.validate();
        config
    }

    pub fn read_file(path: &Path) -> Option<Self> {
        let size = path.metadata().map(|metadata| metadata.len());
        if !path.is_file() || size.is_ok_and(|size| size > MAX_CONFIG_FILE_SIZE) {
            warn!(
                "System config is not a regular file or exceeds {MAX_CONFIG_FILE_SIZE} bytes: {}",
                path.display()
            );
            return None;
        }
        let config = fs::read_to_string(path)
            .ok()
            .and_then(|text| Self::parse(&text));
        if config.is_none() {
            // JSON parser messages can include raw config values, including webhook tokens.
            warn!("Failed to read system config {}", path.display());
        }
        config
    }

    /// 旧バージョンの設定項目も読み替える。値の検査は [`Self::validate`] で行う
    pub fn parse(json: &str) -> Option<Self> {
        let values = JsonValue::parse(json).ok()?;
        let mut config: Self = values.read().ok()?;
        config.migrate_tools(&values);
        if !values.has("scanSongArchives")
            && let Some(zip) = values.get("zipSongArchives")
        {
            config.scan_song_archives = zip.as_bool().unwrap_or(false);
        }
        Some(config)
    }

    pub fn write(&mut self) {
        self.write_to(Path::new(""));
    }

    /// 指定したフォルダに書く
    pub(crate) fn write_to(&mut self, directory: &Path) {
        if preview_guard::blocks("config write") {
            return;
        }
        self.validate();
        let json = gdx_json::to_string(self);
        if let Err(error) = safe_files::write(&directory.join(CONFIG_PATH), json.as_bytes()) {
            error!("設定ファイルの保存失敗 : {error}");
        }
    }
}

impl Validatable for Config {
    fn validate(&mut self) -> bool {
        let clamp = |value: &mut i32, min, max| *value = (*value).clamp(min, max);

        if !(discord_webhook::OFF..=discord_webhook::SCORE_CARD).contains(&self.webhook_option) {
            self.webhook_option = discord_webhook::OFF;
        }
        if utf16_len(&self.webhook_name) > 80 {
            self.webhook_name.clear();
        }
        self.webhook_avatar = discord_webhook::normalize_avatar(&self.webhook_avatar);
        self.webhook_url.truncate(discord_webhook::MAX_DESTINATIONS);
        let mut urls = Vec::new();
        for url in &self.webhook_url {
            if let Some(url) = discord_webhook::normalize_url(url).filter(|url| !urls.contains(url))
            {
                urls.push(url);
            }
        }
        self.webhook_url = urls;

        if is_blank(&self.obs_ws_host) || utf16_len(&self.obs_ws_host) > 253 {
            self.obs_ws_host = "localhost".into();
        }
        if utf16_len(&self.obs_ws_pass) > 4096 {
            self.obs_ws_pass.clear();
        }
        clamp(&mut self.obs_ws_port, 1, 65535);
        clamp(&mut self.obs_ws_rec_stop_wait, 0, 10_000);
        clamp(&mut self.obs_ws_rec_mode, 0, 2);
        self.obs_commands.retain(ObsControlCommand::is_valid);
        self.obs_commands.truncate(MAX_CONFIG_LIST_ENTRIES);
        if !self
            .startup_monitor
            .as_ref()
            .is_some_and(MonitorSelection::is_valid)
        {
            self.startup_monitor = None;
        }

        let (min, max) = (Resolution::Sd, Resolution::UltraHd);
        clamp(&mut self.window_width, min.width(), max.width());
        clamp(&mut self.window_height, min.height(), max.height());
        self.audio.validate();
        clamp(
            &mut self.max_frame_per_second,
            Self::MAX_FPS_MIN,
            Self::MAX_FPS_MAX,
        );
        clamp(&mut self.prepare_frame_per_second, 0, 100_000);
        clamp(&mut self.max_search_bar_count, 1, 100);
        clamp(
            &mut self.scrolldurationlow,
            Self::SCROLL_DURATION_LOW_MIN,
            Self::SCROLL_DURATION_LOW_MAX,
        );
        clamp(&mut self.scrolldurationhigh, 1, 1000);
        clamp(
            &mut self.analog_ticks_per_scroll,
            Self::ANALOG_TICKS_PER_SCROLL_MIN,
            Self::ANALOG_TICKS_PER_SCROLL_MAX,
        );
        clamp(&mut self.ir_send_count, 1, 100);
        clamp(&mut self.frameskip, 0, 10);
        clamp(&mut self.skin_pixmap_gen, 0, 100);
        clamp(&mut self.stagefile_pixmap_gen, 0, 100);
        clamp(&mut self.banner_pixmap_gen, 0, 100);
        clamp(&mut self.song_resource_gen, 0, 100);
        clamp(&mut self.missing_resource_notice_threshold, 0, 100);
        self.bmsroot.retain(|path| is_usable_path(path));
        self.table_url.truncate(MAX_CONFIG_LIST_ENTRIES);
        self.table_url
            .retain(|url| !is_blank(url) && utf16_len(url) <= MAX_CONFIG_PATH_LENGTH);
        clamp(&mut self.bga, 0, 2);
        clamp(&mut self.bga_expand, 0, 2);

        self.downloader = valid_tool_id(&self.downloader);
        self.preview_provider = valid_tool_id(&self.preview_provider);
        self.preview_mode = self.preview_mode().name().into();
        let quality = std::mem::take(&mut self.brewer_quality);
        self.set_brewer_options(
            self.brewer_seconds,
            self.brewer_cache_mib,
            &quality,
            self.brewer_upgrade,
        );

        // 空のパスは、音声ファイルのフォルダを使わないことを表す
        for (path, default) in [(&mut self.bgmpath, "bgm"), (&mut self.soundpath, "sound")] {
            if !path.is_empty() && !is_usable_path(path) {
                *path = default.into();
            }
        }
        for (path, default) in [
            (&mut self.songpath, Self::SONGPATH_DEFAULT),
            (&mut self.songinfopath, Self::SONGINFOPATH_DEFAULT),
            (&mut self.tablepath, Self::TABLEPATH_DEFAULT),
            (&mut self.playerpath, Self::PLAYERPATH_DEFAULT),
            (&mut self.skinpath, Self::SKINPATH_DEFAULT),
            (&mut self.systemfontpath, DEFAULT_FONT),
            (&mut self.messagefontpath, DEFAULT_FONT),
        ] {
            if !is_usable_path(path) {
                *path = default.into();
            }
        }
        if !is_valid_player_id(&self.playername) {
            self.playername = "player1".into();
        }
        true
    }
}

fn valid_tool_id(id: &str) -> String {
    if tool_registry::is_valid_id(id) {
        id.into()
    } else {
        String::new()
    }
}

pub(crate) fn is_usable_path(path: &str) -> bool {
    !is_blank(path) && utf16_len(path) <= MAX_CONFIG_PATH_LENGTH && !path.contains('\0')
}

/// Persistent hints only; window handles and enumeration indices are process-local.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorSelection {
    pub name: String,
    pub x: i32,
    pub y: i32,
}

impl MonitorSelection {
    pub fn is_valid(&self) -> bool {
        !is_blank(&self.name) && utf16_len(&self.name) <= 1024
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DisplayMode {
    Fullscreen,
    Borderless,
    Window,
}

impl DisplayMode {
    pub const ALL: [Self; 3] = [Self::Fullscreen, Self::Borderless, Self::Window];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Fullscreen => "FULLSCREEN",
            Self::Borderless => "BORDERLESS",
            Self::Window => "WINDOW",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SongPreview {
    None,
    Once,
    Loop,
}

impl SongPreview {
    pub const ALL: [Self; 3] = [Self::None, Self::Once, Self::Loop];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Once => "ONCE",
            Self::Loop => "LOOP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SongArchiveExtractMode {
    NoTemporaryFiles,
    Temporary,
    SongDirectory,
}

impl SongArchiveExtractMode {
    pub const ALL: [Self; 3] = [Self::NoTemporaryFiles, Self::Temporary, Self::SongDirectory];

    pub const fn name(self) -> &'static str {
        match self {
            Self::NoTemporaryFiles => "NO_TEMPORARY_FILES",
            Self::Temporary => "TEMPORARY",
            Self::SongDirectory => "SONG_DIRECTORY",
        }
    }
}

/// 外部ツールで曲のプレビュー音声を作るかどうか
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewSetting {
    Auto,
    On,
    Off,
}

impl PreviewSetting {
    pub const ALL: [Self; 3] = [Self::Auto, Self::On, Self::Off];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::On => "ON",
            Self::Off => "OFF",
        }
    }
}

serde_by_name!(
    DisplayMode,
    SongPreview,
    SongArchiveExtractMode,
    Resolution,
    crate::bms::model::Mode
);

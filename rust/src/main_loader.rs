//! 起動の手順。画面と音声は呼び出し側が用意する

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde_json::Value;
use url::Url;

use crate::audio::AudioDriver;
use crate::download::SongDownloadService;
use crate::ir::{IrStartup, ir_connection_manager};
use crate::main_context::{MainContextParts, VERSION};
use crate::main_controller::Launch;
use crate::play::bga::BgaProcessor;
use crate::rival_data_accessor::RivalSync;
use crate::select::bar::SongLibrary;
use crate::song::sqlite_song_database_accessor::ArchiveOptions;
use crate::song::{
    SongDatabaseAccessor, SongInformationAccessor, SqliteSongDatabaseAccessor, song_utils,
};
use crate::system_sound_manager::SystemSoundManager;
use crate::tool::external_tool_manager;
use crate::{
    BmsPlayerMode, BmsResource, Config, MainContext, PlayDataAccessor, PlayerConfig,
    PlayerResource, RivalDataAccessor,
};

/// ランチャーで中断した楽曲更新をゲームで続ける引数。後ろに再構築の時刻が付く。
/// Continues an update the launcher stopped; followed by its rebuild time.
pub const CONTINUE_SONG_UPDATE: &str = "--continue-song-update=";
const RELEASES: &str = "https://api.github.com/repos/exch-bms2/beatoraja/releases/latest";

/// コマンドライン引数
#[derive(Debug, Clone, Default)]
pub struct Arguments {
    pub launch: Launch,
    /// 譜面がなくてもプレイのしかたが指定されているか、`--game` がある。なければランチャーを開く
    pub starts_game: bool,
}

impl Arguments {
    pub fn parse(arguments: impl IntoIterator<Item = String>) -> Self {
        let mut chart = None;
        let mut mode = None;
        let mut result = Self::default();
        for argument in arguments {
            if let Some(time) = argument.strip_prefix(CONTINUE_SONG_UPDATE) {
                let time = time.parse().ok().filter(|&time: &i64| time != 0);
                result.launch.continued_song_update = Some(time);
                continue;
            }
            match argument.as_str() {
                "--game" => result.starts_game = true,
                "--song-updated" => result.launch.is_song_updated = true,
                "-a" => mode = Some(BmsPlayerMode::AUTOPLAY),
                "-p" => mode = Some(BmsPlayerMode::PRACTICE),
                "-r" | "-r1" => mode = Some(BmsPlayerMode::REPLAY_1),
                "-r2" => mode = Some(BmsPlayerMode::REPLAY_2),
                "-r3" => mode = Some(BmsPlayerMode::REPLAY_3),
                "-r4" => mode = Some(BmsPlayerMode::REPLAY_4),
                "-s" => mode = Some(BmsPlayerMode::PLAY),
                path if !path.starts_with('-') => {
                    chart = Some(PathBuf::from(path));
                    mode = mode.or(Some(BmsPlayerMode::PLAY));
                }
                _ => {}
            }
        }
        result.starts_game |= mode.is_some();
        result.launch.is_song_updated |= chart.is_some();
        result.launch.chart = chart.zip(Some(mode.unwrap_or(BmsPlayerMode::PLAY)));
        result
    }
}

/// 起動できない理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// 所持してはいけない譜面の数
    IllegalSongs(usize),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Self::IllegalSongs(count) = self;
        write!(
            f,
            "This Application detects {count} illegal BMS songs. Remove them, update song \
             database and restart."
        )
    }
}

impl std::error::Error for LaunchError {}

pub fn open_song_database(config: &Config, player: &str) -> SqliteSongDatabaseAccessor {
    let reviews = Path::new(&config.playerpath)
        .join(player)
        .join("songreview.db");
    let archives = ArchiveOptions {
        scan: config.scan_song_archives,
        extract_mode: config.song_archive_extract_mode,
    };
    SqliteSongDatabaseAccessor::new(Path::new(&config.songpath), Some(&reviews), archives)
}

fn illegal_songs(database: &dyn SongDatabaseAccessor, startup: &IrStartup) -> usize {
    let mut hashes: BTreeSet<String> = song_utils::illegal_songs().into_iter().collect();
    startup.collect_illegal_songs(|songs| hashes.extend(songs));
    let hashes: Vec<&str> = { hashes.iter() }
        .map(String::as_str)
        .filter(|hash| hash.len() == 64)
        .collect();
    if hashes.is_empty() {
        return 0;
    }
    let songs = database.songs_by_hashes(&hashes);
    let found: BTreeSet<_> = songs.iter().map(|song| song.sha256()).collect();
    found.len()
}

/// データベースを開き、IR にログインして、画面が共有するものを作る。
/// `root` は外部ツールを探すフォルダ
pub fn open(
    mut config: Config,
    mut player: PlayerConfig,
    audio: Arc<dyn AudioDriver>,
    bga: BgaProcessor,
    root: &Path,
) -> Result<MainContext, LaunchError> {
    let id = player.id.clone().unwrap_or_default();
    let database = open_song_database(&config, &id);
    let startup = IrStartup::new(&player.irconfig);
    match illegal_songs(&database, &startup) {
        0 => {}
        count => return Err(LaunchError::IllegalSongs(count)),
    }
    player.select_controller_backend(config.controller_backend);
    if config.enable_ipfs {
        add_ipfs_folder(&mut config);
    }
    let information_path = { config.use_song_info }.then(|| PathBuf::from(&config.songinfopath));
    let information = { &information_path }.as_ref();
    let library = SongLibrary {
        database: Arc::new(database),
        information: information.map(|path| Arc::new(SongInformationAccessor::new(path))),
        information_path,
        play_data: Arc::new(PlayDataAccessor::new(&config)),
        scores: Arc::default(),
    };
    let ir = startup.login();
    let rivals = Arc::new(RivalDataAccessor::new("rival"));
    let sync = ir.first().and_then(|status| {
        let configured = player.irconfig.get_mut(status.slot)?;
        // スコアの取り込みは一度だけ
        let imports_scores = std::mem::take(&mut configured.importscore);
        let scores = Path::new(&config.playerpath).join(&config.playername);
        Some(RivalSync {
            ir: status.clone(),
            import_rivals: configured.importrival,
            import_scores: imports_scores.then(|| scores.join("score.db")),
        })
    });
    rivals.update(sync);
    let sounds = SystemSoundManager::new(&config.bgmpath, &config.soundpath);
    let bms = BmsResource::new(audio.clone(), bga);
    let mut main = MainContext::new(MainContextParts {
        resource: PlayerResource::new(bms, &player),
        library,
        ir,
        rivals,
        audio,
        sounds,
        now: Utc::now().timestamp_millis(),
        config,
        player,
    });
    start_downloader(&mut main, root);
    Ok(main)
}

fn add_ipfs_folder(config: &mut Config) {
    let folder = std::path::absolute("ipfs");
    let folder = folder.and_then(|folder| std::fs::create_dir_all(&folder).map(|()| folder));
    match folder {
        Ok(folder) => {
            let folder = folder.to_string_lossy().into_owned();
            if !config.bmsroot.contains(&folder) {
                config.bmsroot.push(folder);
            }
        }
        Err(error) => log::warn!("ipfs フォルダを作れません : {error}"),
    }
}

fn start_downloader(main: &mut MainContext, root: &Path) {
    let config = &main.config;
    if config.is_preview_generation_enabled() {
        external_tool_manager::warn_if_unavailable(root, config);
    }
    if config.downloader().is_empty() {
        return;
    }
    let Some(tool) = external_tool_manager::selected_downloader(root, config) else {
        let id = config.downloader();
        log::warn!("ダウンローダーが利用できません: {id}");
        return;
    };
    let roots = config.bmsroot.clone();
    let version = VERSION.trim_start_matches("beatoraja ");
    let download = SongDownloadService::new(tool, move || roots.clone(), version);
    download.start();
    main.download = Some(download);
}

/// 新しい版の案内
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionNotice {
    pub message: String,
    pub download_url: Option<String>,
}

impl VersionNotice {
    fn new(message: impl Into<String>, download_url: Option<String>) -> Self {
        Self {
            message: message.into(),
            download_url,
        }
    }

    fn latest() -> Self {
        Self::new("最新版を利用中です", None)
    }

    /// GitHub の答えから作る。読めなければ `None`
    fn from_release(json: &str) -> Option<Self> {
        let release: Value = serde_json::from_str(json).ok()?;
        let name = release["name"].as_str()?;
        if VERSION.contains(name) {
            return Some(Self::latest());
        }
        let url = format!("https://mocha-repository.info/download/beatoraja{name}.zip");
        Some(Self::new(newer_version(name), Some(url)))
    }

    /// IR の案内があれば、それを優先する。通信が終わるまで戻らない
    pub fn fetch(player: &PlayerConfig) -> Self {
        Self::from_ir(player).unwrap_or_else(|| {
            let json = fetch_release().inspect_err(|error| {
                log::warn!("最新版URL取得時例外:{error}");
            });
            let notice = json.ok().and_then(|json| Self::from_release(&json));
            notice.unwrap_or_else(|| Self::new("バージョン情報を取得できませんでした", None))
        })
    }

    fn from_ir(player: &PlayerConfig) -> Option<Self> {
        let names = player.irconfig.iter().map(|config| config.irname.as_str());
        let names = names.filter(|name| !name.is_empty());
        let information = names
            .filter_map(ir_connection_manager::connect)
            .find_map(|ir| {
                let information = ir.version_info(VERSION);
                information
                    .inspect_err(|error| log::warn!("IR version取得失敗 : {error}"))
                    .ok()?
            })?;
        let is_given = |text: &String| !text.is_empty();
        let message = match (information.message, information.version) {
            (Some(message), _) if is_given(&message) => message,
            (_, Some(version)) if is_given(&version) && !VERSION.contains(&version) => {
                newer_version(&version)
            }
            _ => Self::latest().message,
        };
        Some(Self::new(message, information.download_url))
    }
}

fn newer_version(name: &str) -> String {
    format!("最新版[{name}]を利用可能です。")
}

fn fetch_release() -> io::Result<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .user_agent("beatoraja-version-checker")
        .build()
        .into();
    let url = Url::parse(RELEASES).map_err(io::Error::other)?;
    let request = agent
        .get(url.as_str())
        .header("Accept", "application/vnd.github+json");
    let response = request.call().map_err(ureq::Error::into_io)?;
    let mut json = String::new();
    let body = response.into_body().into_reader();
    body.take(1024 * 1024).read_to_string(&mut json)?;
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Arguments {
        Arguments::parse(arguments.iter().map(ToString::to_string))
    }

    #[test]
    fn arguments() {
        let none = parse(&[]);
        assert!(!none.starts_game && none.launch.chart.is_none());
        let game = parse(&["--game", "--song-updated", "--continue-song-update=12"]);
        assert!(game.starts_game && game.launch.is_song_updated);
        assert_eq!(game.launch.continued_song_update, Some(Some(12)));
        let chart = parse(&["-r2", "a.bms", "--continue-song-update=x"]);
        let expected = (PathBuf::from("a.bms"), BmsPlayerMode::REPLAY_2);
        assert_eq!(chart.launch.chart, Some(expected));
        assert!(chart.starts_game && chart.launch.is_song_updated);
        assert_eq!(chart.launch.continued_song_update, Some(None));
        let chart = parse(&["a.bms"]);
        assert_eq!(chart.launch.chart.unwrap().1, BmsPlayerMode::PLAY);
    }

    #[test]
    fn version_notices() {
        let notice = |json| VersionNotice::from_release(json);
        let current = VERSION.trim_start_matches("beatoraja ");
        let json = format!(r#"{{"name":"{current}"}}"#);
        assert_eq!(notice(&json), Some(VersionNotice::latest()));
        let newer = notice(r#"{"author":{"name":"x"},"name":"9.9"}"#).unwrap();
        assert_eq!(newer.message, "最新版[9.9]を利用可能です。");
        assert!(newer.download_url.unwrap().ends_with("beatoraja9.9.zip"));
        assert_eq!(notice("{}"), None);
    }
}

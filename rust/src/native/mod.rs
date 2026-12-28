mod audio;
mod display_scale;
mod game;
mod ime;
mod input;
mod ir;
mod ir_smoke;
mod launcher;
mod midi;
mod monitors;
mod movie;
mod panel;
mod render;
mod review_panel;
mod skin_panel;
mod text_field;

use std::path::{Path, PathBuf};

use beatoraja::audio_config::DriverType;
use beatoraja::ir::ir_connection_manager;
use beatoraja::main_loader::Arguments;
use beatoraja::skin::{SkinConfig, SkinType};
use beatoraja::{Config, IrConfig, PlaySide, PlayerConfig};
use sha2::{Digest, Sha256};

struct Logger;
static LOGGER: Logger = Logger;

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::max_level()
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!(
                "[{}] {}: {}",
                record.level(),
                record.target(),
                record.args()
            );
        }
    }
    fn flush(&self) {}
}

fn install_logger() {
    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(log::LevelFilter::Warn);
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(filter));
}

fn asset_root(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    let has_assets = |path: &Path| path.join("skin/default").is_dir() && path.join("font").is_dir();
    if let Some(path) = explicit {
        let path = std::path::absolute(path).map_err(|error| error.to_string())?;
        if has_assets(&path) {
            return Ok(path);
        }
        return Err(format!("Asset directory not found: {}", path.display()));
    }
    let current = std::env::current_dir().map_err(|error| error.to_string())?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    current
        .ancestors()
        .chain(executable.ancestors())
        .find(|path| has_assets(path))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            "Cannot find skin/default and font. Run from the project directory or use --root PATH."
                .to_owned()
        })
}

fn profile(config: &mut Config) -> Result<PlayerConfig, String> {
    PlayerConfig::init(config);
    PlayerConfig::read(
        &config.playerpath,
        &config.playername,
        config.controller_backend,
    )
    .ok_or_else(|| format!("Cannot open player profile {}", config.playername))
}

fn smoke(
    sdl: &sdl2::Sdl,
    video: &sdl2::VideoSubsystem,
    audio: &sdl2::AudioSubsystem,
    root: &Path,
) -> Result<(), String> {
    // No production player settings, scores, song database or download tools
    // are touched by the smoke test.
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let previous = std::env::current_dir().map_err(|error| error.to_string())?;
    std::env::set_current_dir(dir.path()).map_err(|error| error.to_string())?;
    let result = (|| {
        let mut config = Config::default();
        config.displaymode = beatoraja::config::DisplayMode::Window;
        config.use_song_info = false;
        config.enable_ipfs = false;
        config.updatesong = false;
        config.table_url.clear();
        config.skinpath = root.join("skin").to_string_lossy().into_owned();
        config.systemfontpath = root
            .join("font/VL-Gothic-Regular.ttf")
            .to_string_lossy()
            .into_owned();
        config.messagefontpath = config.systemfontpath.clone();
        config.audio.driver = DriverType::AudioDevice;
        let mut player = profile(&mut config)?;
        for kind in SkinType::ALL {
            let mut skin = SkinConfig::default_for(kind.id());
            if let Some(path) = &mut skin.path {
                *path = root.join(&*path).to_string_lossy().into_owned();
            }
            player.set_skin_config(kind, PlaySide::P1, Some(skin));
        }
        // One IR without a server, and an account whose plugin is missing
        let server = ir_smoke::register();
        player.irconfig = [ir_smoke::NAME, "Other IR"]
            .map(|name| {
                let mut ir = IrConfig::new(name);
                ir.set_userid("smoke");
                ir.set_password("smoke");
                ir.sync_favorite = true;
                ir
            })
            .into();
        launcher::smoke(video, audio, config.clone(), player.clone())?;
        game::run(
            sdl,
            video,
            audio,
            config.clone(),
            player.clone(),
            Default::default(),
            root,
            true,
        )?;

        // The generated non-musical PCM test pulse exercises audio submission
        // as the chart runs through the play and result screens. An autoplay has no
        // score, so only a normal play with some key presses shows a result.
        let chart = dir.path().join("smoke.bms");
        let samples = 256_u32;
        let mut wave = Vec::new();
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16_u32.to_le_bytes());
        wave.extend_from_slice(&1_u16.to_le_bytes());
        wave.extend_from_slice(&1_u16.to_le_bytes());
        wave.extend_from_slice(&44100_u32.to_le_bytes());
        wave.extend_from_slice(&88200_u32.to_le_bytes());
        wave.extend_from_slice(&2_u16.to_le_bytes());
        wave.extend_from_slice(&16_u16.to_le_bytes());
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(samples * 2).to_le_bytes());
        for sample in 0..samples {
            let value =
                (sample as f32 * 0.1).sin() * 1000.0 * (1.0 - sample as f32 / samples as f32);
            wave.extend_from_slice(&(value as i16).to_le_bytes());
        }
        std::fs::write(dir.path().join("test.wav"), wave).map_err(|error| error.to_string())?;
        std::fs::write(&chart, "#PLAYER 1\n#TITLE Native smoke test\n#BPM 120\n#PLAYLEVEL 1\n#RANK 2\n#TOTAL 100\n#WAV01 test.wav\n#00111:0100\n#00211:0100\n").map_err(|error| error.to_string())?;
        let data = std::fs::read(&chart).map_err(|error| error.to_string())?;
        let sha256 = format!("{:x}", Sha256::digest(data));
        let launch = beatoraja::main_controller::Launch {
            chart: Some((chart, beatoraja::BmsPlayerMode::PLAY)),
            is_song_updated: true,
            ..Default::default()
        };
        game::run(sdl, video, audio, config, player, launch, root, true)?;
        server.check(&sha256)
    })();
    std::env::set_current_dir(previous).map_err(|error| error.to_string())?;
    result
}

pub fn run() -> Result<(), String> {
    install_logger();
    let mut args = std::env::args().skip(1);
    let mut root = None;
    let mut smoke_test = false;
    let mut rest = Vec::new();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--help" | "-h" => {
                println!(
                    "rustoraja — native beatoraja\nUsage: rustoraja [--root PATH] [--game | [-a|-p|-r1|-r2|-r3|-r4] CHART]\n       rustoraja --smoke-test\nWithout a chart or --game, opens the launcher."
                );
                return Ok(());
            }
            "--version" => {
                println!("rustoraja {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--root" => root = Some(PathBuf::from(args.next().ok_or("--root requires a path")?)),
            "--smoke-test" => smoke_test = true,
            _ => rest.push(argument),
        }
    }
    let mut arguments = Arguments::parse(rest);
    if let Some((path, _)) = &mut arguments.launch.chart {
        *path = std::path::absolute(&*path).map_err(|error| error.to_string())?;
    }
    let root = asset_root(root)?;
    std::env::set_current_dir(&root).map_err(|error| error.to_string())?;
    // The plugin of an account may only be missing now.
    ir_connection_manager::keep_unknown_accounts();
    ime::show_candidates();
    display_scale::use_pixels();
    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    let audio = sdl.audio()?;
    if smoke_test {
        return smoke(&sdl, &video, &audio, &root);
    }
    ir::register(&root);
    let mut config = Config::read_system_config();
    config.audio.driver = DriverType::AudioDevice;
    let player = profile(&mut config)?;
    let (config, player, launch) = if arguments.starts_game {
        (config, player, arguments.launch)
    } else {
        let Some(settings) = launcher::show(&sdl, &video, &audio, config, player)? else {
            return Ok(());
        };
        settings
    };
    game::run(&sdl, &video, &audio, config, player, launch, &root, false)
}

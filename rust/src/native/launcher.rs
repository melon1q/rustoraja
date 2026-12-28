use std::path::PathBuf;
use std::time::Duration;

use beatoraja::audio_config::DriverType;
use beatoraja::bms::model::Mode;
use beatoraja::config::DisplayMode;
use beatoraja::graphics::{Color, Rectangle};
use beatoraja::input::keyboard::keys;
use beatoraja::main_controller::Launch;
use beatoraja::skin::text::{Fonts, SystemFont};
use beatoraja::skin::{SkinConfig, SkinType};
use beatoraja::{BmsPlayerMode, Config, PlaySide, PlayerConfig, Resolution};
use sdl2::event::Event;
use sdl2::keyboard::Scancode;
use sdl2::mouse::MouseButton;
use sdl2::{AudioSubsystem, Sdl, VideoSubsystem};

use super::input::keycode;
use super::render::Renderer;

const SIZE: (u32, u32) = (980, 680);

fn color(value: u32) -> Color {
    Color::new(
        ((value >> 16) & 255) as f32 / 255.0,
        ((value >> 8) & 255) as f32 / 255.0,
        (value & 255) as f32 / 255.0,
        1.0,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    Display,
    Controls,
}

#[derive(Clone, Copy)]
enum Binding {
    Lane(usize),
    Start,
    Select,
}

struct Launcher {
    config: Config,
    player: PlayerConfig,
    profiles: Vec<String>,
    page: Page,
    folder: usize,
    mode: Mode,
    skin: SkinType,
    chart: Option<PathBuf>,
    status: String,
    capture: Option<Binding>,
    profile_text: Option<String>,
    audio_devices: Vec<String>,
}

struct Ui<'a, 'b> {
    renderer: &'a mut Renderer<'b>,
    fonts: &'a Fonts,
    font_path: &'a str,
    mouse: (f32, f32),
    click: bool,
}

impl Ui<'_, '_> {
    fn area(&self, x: f32, y: f32, w: f32, h: f32) -> Rectangle {
        Rectangle::new(x, self.renderer.size.1 as f32 - y - h, w, h)
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, value: u32) {
        self.renderer.fill(self.area(x, y, w, h), color(value));
    }

    fn font(&self, size: i32) -> Option<SystemFont> {
        self.fonts.system(self.font_path, size)
    }

    fn text(&mut self, x: f32, y: f32, text: &str, size: i32, value: u32) {
        let top = self.renderer.size.1 as f32 - y;
        if let Some(font) = self.font(size) {
            font.draw(self.renderer, text, (x, top), color(value));
        }
    }

    fn fit_text(&mut self, x: f32, y: f32, width: f32, text: &str, size: i32, value: u32) {
        let Some(font) = self.font(size) else { return };
        let mut text = text.to_owned();
        if font.layout(&text).width > width {
            while !text.is_empty() && font.layout(&(text.clone() + "…")).width > width {
                text.pop();
            }
            text.push('…');
        }
        self.text(x, y, &text, size, value);
    }

    fn button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, active: bool) -> bool {
        let hover =
            self.mouse.0 >= x && self.mouse.0 < x + w && self.mouse.1 >= y && self.mouse.1 < y + h;
        self.rect(
            x,
            y,
            w,
            h,
            if active {
                if hover { 0x39a9d0 } else { 0x2486ac }
            } else if hover {
                0x3b4a5b
            } else {
                0x273644
            },
        );
        self.fit_text(
            x + 12.0,
            y + (h - 17.0) / 2.0,
            w - 24.0,
            label,
            17,
            0xf3f6fa,
        );
        let clicked = self.click && hover;
        if clicked {
            self.click = false;
        }
        clicked
    }

    fn value(&mut self, y: f32, label: &str, current: &str) -> bool {
        self.text(276.0, y + 10.0, label, 17, 0xc2ccd6);
        self.button(552.0, y, 374.0, 39.0, current, false)
    }

    fn adjust(&mut self, y: f32, label: &str, current: &str) -> i32 {
        self.text(276.0, y + 11.0, label, 17, 0xc2ccd6);
        let decrease = self.button(552.0, y, 48.0, 39.0, "−", false);
        self.rect(608.0, y, 262.0, 39.0, 0x192733);
        self.fit_text(625.0, y + 11.0, 233.0, current, 17, 0xe4eaf0);
        let increase = self.button(878.0, y, 48.0, 39.0, "+", false);
        i32::from(increase) - i32::from(decrease)
    }
}

fn cycle<T: Copy + PartialEq>(items: &[T], value: T, step: i32) -> T {
    let index = items.iter().position(|&item| item == value).unwrap_or(0);
    items[(index as i32 + step).rem_euclid(items.len() as i32) as usize]
}

impl Launcher {
    fn new(config: Config, player: PlayerConfig, audio: &AudioSubsystem) -> Self {
        let profiles = PlayerConfig::read_all_player_id(&config.playerpath);
        let audio_devices = (0..audio.num_audio_playback_devices().unwrap_or(0))
            .filter_map(|index| audio.audio_playback_device_name(index).ok())
            .collect();
        Self {
            config,
            player,
            profiles,
            page: Page::Library,
            folder: 0,
            mode: Mode::Beat7K,
            skin: SkinType::MusicSelect,
            chart: None,
            status: String::new(),
            capture: None,
            profile_text: None,
            audio_devices,
        }
    }

    fn save(&mut self) {
        self.config.audio.driver = DriverType::AudioDevice;
        self.config.write();
        self.status = if self.player.write(&self.config.playerpath) {
            "Settings saved"
        } else {
            "Could not save player settings"
        }
        .to_owned();
    }

    fn select_profile(&mut self, id: String) {
        if let Some(player) =
            PlayerConfig::read(&self.config.playerpath, &id, self.config.controller_backend)
        {
            self.player.write(&self.config.playerpath);
            self.player = player;
            self.config.playername = id;
        }
    }

    fn create_profile(&mut self) {
        let Some(name) = self.profile_text.take() else {
            return;
        };
        if name.trim().is_empty()
            || self.profiles.contains(&name)
            || !beatoraja::is_valid_player_id(&name)
        {
            self.status = "Enter a unique valid profile name".into();
            return;
        }
        PlayerConfig::create(&self.config.playerpath, &name);
        self.profiles = PlayerConfig::read_all_player_id(&self.config.playerpath);
        self.select_profile(name);
    }

    fn library(&mut self, ui: &mut Ui<'_, '_>) -> Option<Launch> {
        ui.text(276.0, 108.0, "Library & player", 27, 0xf3f6fa);
        let id = self.config.playername.clone();
        if ui.value(155.0, "Active profile", &format!("{id}   ›")) && !self.profiles.is_empty() {
            let index = self
                .profiles
                .iter()
                .position(|profile| *profile == id)
                .unwrap_or(0);
            self.select_profile(self.profiles[(index + 1) % self.profiles.len()].clone());
        }
        if ui.button(552.0, 200.0, 374.0, 35.0, "Create profile", false) {
            self.profile_text = Some(String::new());
        }
        ui.text(276.0, 255.0, "BMS folders", 19, 0xe4eaf0);
        ui.rect(276.0, 286.0, 650.0, 190.0, 0x15232f);
        let first = self.folder.saturating_sub(3);
        if self.config.bmsroot.is_empty() {
            ui.text(
                292.0,
                304.0,
                "Add a folder containing your BMS charts.",
                17,
                0x9aabb8,
            );
        }
        for (row, folder) in self.config.bmsroot.iter().enumerate().skip(first).take(4) {
            if ui.button(
                288.0,
                296.0 + (row - first) as f32 * 42.0,
                626.0,
                36.0,
                folder,
                row == self.folder,
            ) {
                self.folder = row;
            }
        }
        if ui.button(276.0, 488.0, 160.0, 37.0, "+ Add folder", false) {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Select a BMS folder")
                .pick_folder()
            {
                let folder = folder.to_string_lossy().into_owned();
                if !self.config.bmsroot.contains(&folder) {
                    self.config.bmsroot.push(folder);
                    self.folder = self.config.bmsroot.len() - 1;
                }
                self.config.updatesong = true;
            }
        }
        if ui.button(444.0, 488.0, 148.0, 37.0, "Remove entry", false)
            && self.folder < self.config.bmsroot.len()
        {
            self.config.bmsroot.remove(self.folder);
            self.folder = self.folder.min(self.config.bmsroot.len().saturating_sub(1));
        }
        if ui.button(600.0, 488.0, 72.0, 37.0, "Up", false) {
            self.folder = self.folder.saturating_sub(1);
        }
        if ui.button(678.0, 488.0, 78.0, 37.0, "Down", false) {
            self.folder = (self.folder + 1).min(self.config.bmsroot.len().saturating_sub(1));
        }
        if ui.button(
            764.0,
            488.0,
            162.0,
            37.0,
            if self.config.updatesong {
                "Scan: on"
            } else {
                "Scan: off"
            },
            self.config.updatesong,
        ) {
            self.config.updatesong = !self.config.updatesong;
        }
        let chart = self
            .chart
            .as_ref()
            .map_or("Choose a chart…".into(), |path| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        if ui.button(276.0, 545.0, 374.0, 39.0, &chart, false) {
            self.chart = rfd::FileDialog::new()
                .add_filter("BMS charts", &["bms", "bme", "bml", "pms", "bmson"])
                .pick_file()
                .or(self.chart.take());
        }
        if ui.button(
            658.0,
            545.0,
            130.0,
            39.0,
            "Play chart",
            self.chart.is_some(),
        ) {
            if let Some(path) = &self.chart {
                return Some(Launch {
                    chart: Some((path.clone(), BmsPlayerMode::PLAY)),
                    is_song_updated: true,
                    ..Launch::default()
                });
            }
        }
        if ui.button(796.0, 545.0, 130.0, 39.0, "Autoplay", false) {
            if let Some(path) = &self.chart {
                return Some(Launch {
                    chart: Some((path.clone(), BmsPlayerMode::AUTOPLAY)),
                    is_song_updated: true,
                    ..Launch::default()
                });
            }
        }
        None
    }

    fn display(&mut self, ui: &mut Ui<'_, '_>) {
        ui.text(276.0, 108.0, "Display & audio", 27, 0xf3f6fa);
        let step = ui.adjust(155.0, "Resolution", self.config.resolution.name());
        if step != 0 {
            self.config.resolution = cycle(&Resolution::ALL, self.config.resolution, step);
        }
        if ui.value(204.0, "Window mode", self.config.displaymode.name()) {
            self.config.displaymode = cycle(&DisplayMode::ALL, self.config.displaymode, 1);
        }
        if ui.value(
            253.0,
            "Vertical synchronization",
            if self.config.vsync { "On" } else { "Off" },
        ) {
            self.config.vsync = !self.config.vsync;
        }
        let step = ui.adjust(
            302.0,
            "Frame limit",
            &self.config.max_frame_per_second.to_string(),
        );
        if step != 0 {
            self.config.max_frame_per_second =
                (self.config.max_frame_per_second + step * 30).clamp(30, 1000);
        }
        let device = self
            .config
            .audio
            .driver_name
            .as_deref()
            .unwrap_or("System default")
            .to_owned();
        if ui.value(351.0, "SDL audio output", &device) {
            let index = self.audio_devices.iter().position(|name| name == &device);
            self.config.audio.driver_name = match index {
                Some(index) => self.audio_devices.get(index + 1).cloned(),
                None => self.audio_devices.first().cloned(),
            };
        }
        let rates = [0, 44100, 48000, 96000];
        let step = ui.adjust(
            400.0,
            "Sample rate",
            if self.config.audio.sample_rate == 0 {
                "Default"
            } else {
                match self.config.audio.sample_rate {
                    44100 => "44,100 Hz",
                    48000 => "48,000 Hz",
                    96000 => "96,000 Hz",
                    _ => "Custom",
                }
            },
        );
        if step != 0 {
            self.config.audio.sample_rate = cycle(&rates, self.config.audio.sample_rate, step);
        }
        let step = ui.adjust(
            449.0,
            "Audio buffer (frames)",
            &self.config.audio.device_buffer_size.to_string(),
        );
        if step != 0 {
            self.config.audio.device_buffer_size =
                (self.config.audio.device_buffer_size + step * 128).clamp(64, 4096);
        }
        let step = ui.adjust(
            498.0,
            "Key sound volume",
            &format!("{}%", (self.config.audio.keyvolume * 100.0).round()),
        );
        self.config.audio.keyvolume =
            (self.config.audio.keyvolume + step as f32 * 0.05).clamp(0.0, 1.0);
        let step = ui.adjust(
            547.0,
            "Background volume",
            &format!("{}%", (self.config.audio.bgvolume * 100.0).round()),
        );
        self.config.audio.bgvolume =
            (self.config.audio.bgvolume + step as f32 * 0.05).clamp(0.0, 1.0);
    }

    fn controls(&mut self, ui: &mut Ui<'_, '_>) {
        ui.text(276.0, 108.0, "Controls & skins", 27, 0xf3f6fa);
        let step = ui.adjust(155.0, "Keyboard layout", self.mode.name());
        if step != 0 {
            self.mode = cycle(&Mode::ALL, self.mode, step);
        }
        let config = &self.player.play_config(self.mode).keyboard;
        for (index, &key) in config.keys.iter().enumerate().take(54) {
            let column = index % 9;
            let row = index / 9;
            let label = format!("{}:{}", index + 1, keys::name(key).unwrap_or("—"));
            if ui.button(
                276.0 + column as f32 * 73.0,
                205.0 + row as f32 * 34.0,
                68.0,
                28.0,
                &label,
                matches!(self.capture, Some(Binding::Lane(lane)) if lane == index),
            ) {
                self.capture = Some(Binding::Lane(index));
            }
        }
        if ui.button(
            276.0,
            420.0,
            206.0,
            38.0,
            &format!("Start: {}", keys::name(config.start).unwrap_or("—")),
            matches!(self.capture, Some(Binding::Start)),
        ) {
            self.capture = Some(Binding::Start);
        }
        if ui.button(
            490.0,
            420.0,
            206.0,
            38.0,
            &format!("Select: {}", keys::name(config.select).unwrap_or("—")),
            matches!(self.capture, Some(Binding::Select)),
        ) {
            self.capture = Some(Binding::Select);
        }
        if ui.button(704.0, 420.0, 222.0, 38.0, "Reset keys", false) {
            self.player
                .play_config_mut(self.mode)
                .keyboard
                .set_key_assign(self.mode, true);
        }
        let step = ui.adjust(472.0, "Skin type", self.skin.name());
        if step != 0 {
            self.skin = cycle(&SkinType::ALL, self.skin, step);
        }
        let skin_path = self
            .player
            .skin(self.skin)
            .and_then(|skin| skin.path.as_deref())
            .unwrap_or("Default")
            .to_owned();
        if ui.button(276.0, 521.0, 510.0, 39.0, &skin_path, false) {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Skin", &["lr2skin", "json", "luaskin"])
                .pick_file()
            {
                if beatoraja::skin::load_header(&path, &self.config.skinpath).is_some() {
                    self.player.set_skin_config(
                        self.skin,
                        PlaySide::P1,
                        Some(SkinConfig {
                            path: Some(path.to_string_lossy().into_owned()),
                            ..SkinConfig::default()
                        }),
                    );
                } else {
                    self.status = "Could not read this skin".to_owned();
                }
            }
        }
        if ui.button(794.0, 521.0, 132.0, 39.0, "Default", false) {
            self.player.set_skin_config(
                self.skin,
                PlaySide::P1,
                Some(SkinConfig::default_for(self.skin.id())),
            );
        }
        if self.capture.is_some() {
            ui.text(
                276.0,
                572.0,
                "Press a key to bind it (Escape cancels, Delete clears).",
                16,
                0x77cdec,
            );
        }
    }

    fn draw(&mut self, ui: &mut Ui<'_, '_>) -> Option<Launch> {
        ui.renderer.begin(color(0x101a25));
        if self.profile_text.is_some() {
            ui.click = false;
        }
        ui.rect(0.0, 0.0, 238.0, SIZE.1 as f32, 0x172431);
        ui.text(28.0, 38.0, "rustoraja", 32, 0xf0f6fb);
        ui.text(29.0, 79.0, "Native BMS player", 16, 0x90a8ba);
        for (index, (page, label)) in [
            (Page::Library, "Library"),
            (Page::Display, "Display & audio"),
            (Page::Controls, "Controls & skins"),
        ]
        .into_iter()
        .enumerate()
        {
            if ui.button(
                22.0,
                145.0 + index as f32 * 54.0,
                194.0,
                44.0,
                label,
                self.page == page,
            ) {
                self.page = page;
            }
        }
        ui.text(27.0, 635.0, "Rust · SDL2", 15, 0x879eaf);
        ui.text(276.0, 39.0, "Settings", 19, 0x9fb2c2);
        ui.rect(276.0, 77.0, 650.0, 1.0, 0x334655);
        let launch = match self.page {
            Page::Library => self.library(ui),
            Page::Display => {
                self.display(ui);
                None
            }
            Page::Controls => {
                self.controls(ui);
                None
            }
        };
        if let Some(text) = &self.profile_text {
            ui.rect(276.0, 240.0, 650.0, 142.0, 0x324656);
            ui.text(296.0, 258.0, "New profile name", 19, 0xf3f6fa);
            ui.rect(296.0, 288.0, 610.0, 38.0, 0x101923);
            ui.text(308.0, 298.0, text, 18, 0xffffff);
            ui.text(
                296.0,
                342.0,
                "Enter to create, Escape to cancel",
                16,
                0xbdd1df,
            );
        }
        ui.rect(238.0, 604.0, 742.0, 76.0, 0x192735);
        ui.fit_text(276.0, 630.0, 325.0, &self.status, 16, 0xaac6d5);
        if ui.button(614.0, 622.0, 118.0, 43.0, "Save", false) {
            self.save();
        }
        if ui.button(744.0, 622.0, 182.0, 43.0, "Start game  ›", true) {
            return Some(Launch::default());
        }
        launch
    }

    fn event(&mut self, event: &Event) {
        match event {
            Event::DropFile { filename, .. } => {
                let path = PathBuf::from(filename);
                if path.is_file() {
                    self.chart = Some(path);
                    self.page = Page::Library;
                } else if path.is_dir() {
                    let path = path.to_string_lossy().into_owned();
                    if !self.config.bmsroot.contains(&path) {
                        self.config.bmsroot.push(path);
                        self.config.updatesong = true;
                    }
                }
            }
            Event::TextInput { text, .. } => {
                if let Some(profile) = &mut self.profile_text {
                    profile.push_str(text);
                }
            }
            Event::KeyDown {
                scancode: Some(key),
                repeat: false,
                ..
            } => {
                if self.profile_text.is_some() {
                    match key {
                        Scancode::Escape => self.profile_text = None,
                        Scancode::Return => self.create_profile(),
                        Scancode::Backspace => {
                            self.profile_text.as_mut().unwrap().pop();
                        }
                        _ => {}
                    }
                } else if let Some(binding) = self.capture.take() {
                    if *key == Scancode::Escape {
                        return;
                    }
                    let Some(key) = (if *key == Scancode::Delete {
                        Some(-1)
                    } else {
                        keycode(*key)
                    }) else {
                        return;
                    };
                    let keyboard = &mut self.player.play_config_mut(self.mode).keyboard;
                    match binding {
                        Binding::Lane(index) => keyboard.keys[index] = key,
                        Binding::Start => keyboard.start = key,
                        Binding::Select => keyboard.select = key,
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn show(
    sdl: &Sdl,
    video: &VideoSubsystem,
    audio: &AudioSubsystem,
    config: Config,
    player: PlayerConfig,
) -> Result<Option<(Config, PlayerConfig, Launch)>, String> {
    let window = video
        .window("rustoraja settings", SIZE.0, SIZE.1)
        .position_centered()
        .allow_highdpi()
        .build()
        .map_err(|error| error.to_string())?;
    let canvas = window
        .into_canvas()
        .present_vsync()
        .build()
        .map_err(|error| error.to_string())?;
    let creator = canvas.texture_creator();
    let mut renderer = Renderer::new(canvas, &creator, SIZE)?;
    let fonts = Fonts::default();
    let mut events = sdl.event_pump()?;
    let mut launcher = Launcher::new(config, player, audio);
    let mut mouse = (0.0, 0.0);
    video.text_input().start();
    loop {
        let mut click = false;
        for event in events.poll_iter() {
            match &event {
                Event::Quit { .. } => {
                    video.text_input().stop();
                    return Ok(None);
                }
                Event::MouseMotion { x, y, .. } => mouse = (*x as f32, *y as f32),
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    mouse = (*x as f32, *y as f32);
                    click = true;
                }
                _ => {}
            }
            launcher.event(&event);
        }
        let font_path = launcher.config.systemfontpath.clone();
        let mut ui = Ui {
            renderer: &mut renderer,
            fonts: &fonts,
            font_path: &font_path,
            mouse,
            click,
        };
        let launch = launcher.draw(&mut ui);
        renderer.present();
        if let Some(launch) = launch {
            launcher.save();
            video.text_input().stop();
            return Ok(Some((launcher.config, launcher.player, launch)));
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

pub fn smoke(
    video: &VideoSubsystem,
    audio: &AudioSubsystem,
    config: Config,
    player: PlayerConfig,
) -> Result<(), String> {
    let window = video
        .window("rustoraja launcher smoke test", SIZE.0, SIZE.1)
        .hidden()
        .build()
        .map_err(|error| error.to_string())?;
    let canvas = window
        .into_canvas()
        .software()
        .build()
        .map_err(|error| error.to_string())?;
    let creator = canvas.texture_creator();
    let mut renderer = Renderer::new(canvas, &creator, SIZE)?;
    let fonts = Fonts::default();
    let mut launcher = Launcher::new(config, player, audio);
    let font_path = launcher.config.systemfontpath.clone();
    if fonts.system(&font_path, 17).is_none() {
        return Err("Launcher font did not load".to_owned());
    }
    let mut ui = Ui {
        renderer: &mut renderer,
        fonts: &fonts,
        font_path: &font_path,
        mouse: (0.0, 0.0),
        click: false,
    };
    let _ = launcher.draw(&mut ui);
    let pixels = renderer
        .canvas
        .read_pixels(None, sdl2::pixels::PixelFormatEnum::RGBA32)?;
    if pixels.chunks_exact(4).all(|pixel| pixel == &pixels[..4]) {
        return Err("Launcher rendered an empty frame".to_owned());
    }
    if let Some(path) = std::env::var_os("RUSTORAJA_SMOKE_PREVIEW") {
        let size = renderer.canvas.output_size()?;
        image::save_buffer(path, &pixels, size.0, size.1, image::ColorType::Rgba8)
            .map_err(|error| error.to_string())?;
    }
    renderer.present();
    Ok(())
}

//! The window with the settings, shown before a game starts

mod connect;
mod display;
mod input;
mod job;
mod other;
mod play;
mod resource;
mod skin;
mod smoke;
mod table_editor;
pub(super) mod ui;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use beatoraja::audio_config::DriverType;
use beatoraja::bms::model::Mode;
use beatoraja::launcher::{Monitor, continued_update, progress_text, result_text};
use beatoraja::main_controller::Launch;
use beatoraja::skin::text::Fonts;
use beatoraja::song::{SongUpdateQueue, SongUpdateTask};
use beatoraja::{Config, PlaySide, PlayerConfig};
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod, Scancode};
use sdl2::mouse::MouseButton;
use sdl2::{AudioSubsystem, Sdl, VideoSubsystem};

use self::connect::{DiscordPage, IrPage, ObsPage};
use self::input::Binding;
use self::job::{Job, finished};
use self::other::ToolsPage;
use self::resource::ResourcePage;
use self::skin::SkinPage;
pub use self::smoke::smoke;
use self::table_editor::TableEditor;
use self::ui::{Input, Key, NOTE, State, Ui, WARNING, area};
use super::display_scale::{display_scale, fitting_scale, scaled};
use super::monitors;
use super::render::Renderer;

const SIZE: (u32, u32) = (1080, 680);
const SIDEBAR: f32 = 186.0;
const HEADER: f32 = 58.0;
const FOOTER: f32 = 60.0;

/// The modes with settings of their own
const MODES: [(Mode, &str); 7] = [
    (Mode::Beat5K, "5KEYS"),
    (Mode::Beat7K, "7KEYS"),
    (Mode::Beat10K, "10KEYS"),
    (Mode::Beat14K, "14KEYS"),
    (Mode::Popn9K, "9KEYS"),
    (Mode::Keyboard24K, "24KEYS"),
    (Mode::Keyboard24KDouble, "24KEYS DOUBLE"),
];

type InputSlot = (Mode, PlaySide);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Resource,
    Play,
    Skin,
    Input,
    Video,
    Audio,
    MusicSelect,
    Ir,
    Obs,
    Discord,
    Stream,
    Tools,
    Other,
}

impl Page {
    const ALL: [(Self, &'static str); 13] = [
        (Self::Resource, "Resource"),
        (Self::Play, "Play Option"),
        (Self::Skin, "Skin"),
        (Self::Input, "Input"),
        (Self::Video, "Video"),
        (Self::Audio, "Audio"),
        (Self::MusicSelect, "Music Select"),
        (Self::Ir, "IR"),
        (Self::Obs, "OBS"),
        (Self::Discord, "Discord"),
        (Self::Stream, "Stream"),
        (Self::Tools, "External Tools"),
        (Self::Other, "Other"),
    ];
}

/// Shows the result of background work.
type Finish = Box<dyn FnOnce(&mut Launcher) + Send>;

enum Dialog {
    /// Nothing else can be done until the job ends.
    Busy(&'static str, Option<Job<Finish>>),
    /// The name of a new profile, and why it cannot be used
    Profile(String, &'static str),
    /// Load the songs again; `true` for a rebuild
    UpdateSongs(bool),
    /// Delete the previews that this tool has generated
    ClearPreviews(String),
    /// Songs are still being loaded.
    Exit,
}

/// How the launcher ends
enum End {
    Exit,
    Start(Launch),
}

struct Launcher {
    config: Config,
    player: PlayerConfig,
    profiles: Vec<String>,
    page: Page,
    play_mode: Mode,
    input_slot: InputSlot,
    chart: Option<PathBuf>,
    status: String,
    capture: Option<Binding>,
    audio_devices: Vec<String>,
    monitors: Vec<Monitor>,
    resource: ResourcePage,
    skins: SkinPage,
    ir: IrPage,
    obs: ObsPage,
    discord: DiscordPage,
    tools: ToolsPage,
    updates: SongUpdateQueue,
    /// The text for each finished song update, and whether it was completed
    update_results: Receiver<(String, bool)>,
    song_updated: bool,
    dialog: Option<Dialog>,
    editor: Option<TableEditor>,
    /// What to do as soon as no songs are being loaded
    end: Option<End>,
}

impl Launcher {
    fn new(
        config: Config,
        player: PlayerConfig,
        audio: &AudioSubsystem,
        monitors: Vec<Monitor>,
    ) -> Self {
        let audio_devices = (0..audio.num_audio_playback_devices().unwrap_or(0))
            .filter_map(|index| audio.audio_playback_device_name(index).ok())
            .collect();
        let (sender, update_results) = mpsc::channel();
        let updates = SongUpdateQueue::new(move |task: &SongUpdateTask, is_completed| {
            // The launcher may already be closed.
            let _ = sender.send((result_text(task, is_completed), is_completed));
        });
        Self {
            profiles: PlayerConfig::read_all_player_id(&config.playerpath),
            page: Page::Resource,
            play_mode: Mode::Beat7K,
            input_slot: (Mode::Beat7K, PlaySide::P1),
            chart: None,
            status: String::new(),
            capture: None,
            audio_devices,
            monitors,
            resource: ResourcePage::default(),
            skins: SkinPage::new(&config.skinpath),
            ir: IrPage::new(&player),
            obs: ObsPage::default(),
            discord: DiscordPage::default(),
            tools: ToolsPage::default(),
            updates,
            update_results,
            song_updated: false,
            dialog: None,
            editor: None,
            end: None,
            config,
            player,
        }
    }

    /// Puts what the pages hold into the settings of the player.
    fn commit_player(&mut self) {
        self.ir.commit(&mut self.player);
        if self.skins.is_ready() {
            self.skins.save_history(&mut self.player);
        }
    }

    /// Writes all settings.
    fn commit(&mut self) {
        self.commit_player();
        self.discord.add(&mut self.config);
        let trim = |text: &mut String| *text = text.trim().to_owned();
        trim(&mut self.config.obs_ws_host);
        trim(&mut self.config.webhook_name);
        trim(&mut self.config.webhook_avatar);
        // The game always plays through SDL.
        self.config.audio.driver = DriverType::AudioDevice;
        self.config.write();
        self.status = if self.player.write(&self.config.playerpath) {
            "Settings saved"
        } else {
            "Could not save player settings"
        }
        .into();
    }

    fn select_profile(&mut self, id: String) {
        self.commit_player();
        self.player.write(&self.config.playerpath);
        let backend = self.config.controller_backend;
        let Some(player) = PlayerConfig::read(&self.config.playerpath, &id, backend) else {
            self.status = format!("Could not read the settings of {id}");
            return;
        };
        self.player = player;
        self.config.playername = id;
        self.player_changed();
    }

    /// Resets the pages that show settings of the player.
    fn player_changed(&mut self) {
        self.capture = None;
        self.input_slot.1 = PlaySide::P1;
        self.ir = IrPage::new(&self.player);
        if self.skins.is_ready() {
            self.skins.refresh(&mut self.player);
        }
    }

    /// Creates a profile. Returns why the name cannot be used.
    fn create_profile(&mut self, name: &str) -> Result<(), &'static str> {
        if !beatoraja::is_valid_player_id(name) {
            return Err("This name cannot be used.");
        }
        if self
            .profiles
            .iter()
            .any(|other| other.eq_ignore_ascii_case(name))
        {
            return Err("This player already exists.");
        }
        PlayerConfig::create(&self.config.playerpath, name);
        self.profiles = PlayerConfig::read_all_player_id(&self.config.playerpath);
        self.select_profile(name.into());
        Ok(())
    }

    /// Ends the launcher once the songs are no longer being loaded.
    fn finish(&mut self, end: End) {
        self.commit();
        let is_busy = self.updates.is_busy();
        match end {
            End::Exit if is_busy => self.dialog = Some(Dialog::Exit),
            End::Exit => self.end = Some(End::Exit),
            End::Start(mut launch) => {
                launch.is_song_updated |= self.song_updated;
                if is_busy {
                    // The game continues what is left.
                    launch.continued_song_update = continued_update(&self.updates.cancel_all());
                    launch.is_song_updated |= launch.continued_song_update.is_some();
                }
                self.end = Some(End::Start(launch));
            }
        }
    }

    /// The window is to be closed.
    fn request_exit(&mut self) {
        let is_editing = self.editor.as_mut().is_some_and(|editor| !editor.close());
        let is_blocked = self.end.is_some() || matches!(self.dialog, Some(Dialog::Busy(..)));
        if !is_editing && !is_blocked {
            self.editor = None;
            self.finish(End::Exit);
        }
    }

    /// Picks up the results of background work.
    fn update(&mut self) {
        while let Ok((text, is_completed)) = self.update_results.try_recv() {
            self.song_updated |= is_completed;
            self.status = text;
        }
        self.skins.update(&mut self.player);
        self.obs.update();
        self.tools.update();
        if let Some(editor) = &mut self.editor {
            editor.update();
        }
        let result = match &mut self.dialog {
            Some(Dialog::Busy(_, job)) => finished(job),
            _ => None,
        };
        if let Some(result) = result {
            self.dialog = None;
            match result {
                Some(finish) => finish(self),
                None => self.status = "The operation failed. See the log for details.".into(),
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<'_, '_>) {
        ui.background(0x101a25);
        if let Some(mut editor) = self.editor.take() {
            if editor.draw(ui) {
                self.editor = Some(editor);
            }
            return;
        }
        let has_dialog = self.dialog.is_some() || self.end.is_some();
        let input = has_dialog.then(|| ui.suspend());
        self.draw_sidebar(ui);
        self.draw_header(ui);
        let (width, height) = (SIZE.0 as f32, SIZE.1 as f32);
        let view = area(
            SIDEBAR + 24.0,
            HEADER + 4.0,
            width - SIDEBAR - 36.0,
            height - HEADER - FOOTER - 8.0,
        );
        let name = Page::ALL.iter().find(|(page, _)| *page == self.page);
        ui.begin_page(name.map_or("", |(_, name)| name), view);
        match self.page {
            Page::Resource => self.resource_page(ui),
            Page::Play => self.play_page(ui),
            Page::Skin => self.skin_page(ui),
            Page::Input => self.input_page(ui),
            Page::Video => self.video_page(ui),
            Page::Audio => self.audio_page(ui),
            Page::MusicSelect => self.select_page(ui),
            Page::Ir => self.ir_page(ui),
            Page::Obs => self.obs_page(ui),
            Page::Discord => self.discord_page(ui),
            Page::Stream => self.stream_page(ui),
            Page::Tools => self.tools_page(ui),
            Page::Other => self.other_page(ui),
        }
        ui.end_page();
        ui.scope = "footer".into();
        self.draw_footer(ui);
        if let Some(input) = input {
            ui.resume(input);
            self.draw_dialog(ui);
        }
    }

    fn draw_sidebar(&mut self, ui: &mut Ui<'_, '_>) {
        ui.rect(area(0.0, 0.0, SIDEBAR, SIZE.1 as f32), 0x172431);
        ui.text(18.0, 18.0, "rustoraja", 26, 0xf0f6fb);
        for (index, (page, name)) in Page::ALL.into_iter().enumerate() {
            let place = area(12.0, 66.0 + index as f32 * 42.0, SIDEBAR - 24.0, 36.0);
            if ui.button_at(place, name, self.page == page) {
                self.page = page;
                self.capture = None;
            }
        }
        let version = concat!("version ", env!("CARGO_PKG_VERSION"));
        ui.text(18.0, SIZE.1 as f32 - 30.0, version, 14, NOTE);
    }

    fn draw_header(&mut self, ui: &mut Ui<'_, '_>) {
        let view = area(SIDEBAR + 24.0, 12.0, SIZE.0 as f32 - SIDEBAR - 36.0, 42.0);
        ui.begin_page("header", view);
        ui.columns(3);
        let id = &self.config.playername;
        let current = self.profiles.iter().position(|profile| profile == id);
        let mut profiles = self.profiles.clone();
        profiles.push("+ New player…".into());
        if let Some(index) = ui.select("Player ID", current, &profiles) {
            if index < self.profiles.len() {
                self.select_profile(profiles.swap_remove(index));
            } else {
                let mut numbers = 1..1000;
                let is_free = |name: &String| !self.profiles.contains(name);
                let name = numbers.find_map(|it| Some(format!("player{it}")).filter(is_free));
                let name = name.unwrap_or_default();
                ui.scope = "profile".into();
                ui.focus("Player ID", &name);
                ui.scope = "header".into();
                self.dialog = Some(Dialog::Profile(name, ""));
            }
        }
        ui.text_field("Name", &mut self.player.name);
        let mut is_independent = self.player.is_independent_play_sides();
        if ui.toggle("Separate 1P / 2P settings", &mut is_independent) {
            if self.skins.is_ready() {
                self.skins.save_history(&mut self.player);
            }
            self.player.set_independent_play_sides(is_independent);
            self.input_slot.1 = PlaySide::P1;
            self.capture = None;
            if self.skins.is_ready() {
                self.skins.refresh(&mut self.player);
            }
        }
        ui.end_page();
    }

    fn draw_footer(&mut self, ui: &mut Ui<'_, '_>) {
        let (width, top) = (SIZE.0 as f32, SIZE.1 as f32 - FOOTER);
        ui.rect(area(SIDEBAR, top, width - SIDEBAR, FOOTER), 0x192735);
        let left = SIDEBAR + 16.0;
        let task = self.updates.current();
        let is_busy = self.updates.is_busy();
        if let Some(task) = &task {
            ui.text(left, top + 10.0, &progress_text(task), 15, 0xaac6d5);
            let bar = area(left, top + 36.0, 300.0, 8.0);
            ui.progress_at(bar, task.progress().ratio());
            ui.enabled = !task.is_cancelled();
            if ui.button_at(area(left + 310.0, top + 14.0, 60.0, 32.0), "Stop", false) {
                self.updates.cancel_all();
            }
            ui.enabled = true;
        } else {
            let place = area(left, top + 12.0, 372.0, 36.0);
            ui.status_at(place, &self.status);
        }
        let y = top + 12.0;
        let mut x = width - 12.0;
        let mut button = |ui: &mut Ui<'_, '_>, w: f32, label: &str, is_active: bool| {
            x -= w;
            let clicked = ui.button_at(area(x, y, w, 36.0), label, is_active);
            x -= 8.0;
            clicked
        };
        if button(ui, 110.0, "Play  ›", true) {
            self.finish(End::Start(Launch::default()));
        }
        if button(ui, 70.0, "Save", false) {
            self.commit();
        }
        ui.enabled = !is_busy;
        if button(ui, 130.0, "Rebuild songs", false) {
            self.dialog = Some(Dialog::UpdateSongs(true));
        }
        if button(ui, 126.0, "Update songs", false) {
            self.dialog = Some(Dialog::UpdateSongs(false));
        }
        ui.enabled = true;
    }

    fn draw_dialog(&mut self, ui: &mut Ui<'_, '_>) {
        if self.end.is_some() {
            let outer = ui.begin_dialog("end", "", 420.0, 60.0);
            ui.note("Loading songs: stopping…", NOTE);
            ui.end_dialog(outer);
            return;
        }
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let is_open = match &mut dialog {
            Dialog::Busy(text, _) => {
                let outer = ui.begin_dialog("busy", "", 460.0, 96.0);
                ui.note(text, NOTE);
                let place = ui.block(10.0);
                ui.progress_at(place, None);
                ui.end_dialog(outer);
                true
            }
            Dialog::Profile(name, error) => {
                let outer = ui.begin_dialog("profile", "New player", 480.0, 174.0);
                let is_entered = ui.text_field("Player ID", name);
                if !error.is_empty() {
                    ui.note(error, WARNING);
                }
                let clicked = ui.buttons(&[("Create", true), ("Cancel", true)]);
                ui.end_dialog(outer);
                if is_entered || clicked == Some(0) {
                    match self.create_profile(name.trim()) {
                        Ok(()) => false,
                        Err(reason) => {
                            *error = reason;
                            true
                        }
                    }
                } else {
                    clicked.is_none() && !ui.take_key(&Key::Escape)
                }
            }
            Dialog::UpdateSongs(is_rebuild) => {
                let title = if *is_rebuild {
                    "Rebuild BMS Database"
                } else {
                    "Update BMS database"
                };
                let outer = ui.begin_dialog("update", title, 520.0, 132.0);
                let text = "Do you want to update BMS Database? (It may take some time.)";
                ui.note(text, NOTE);
                let clicked = ui.buttons(&[("OK", true), ("Cancel", true)]);
                ui.end_dialog(outer);
                if clicked == Some(0) {
                    let time = is_rebuild.then(SongUpdateTask::new_rebuild_time);
                    self.update_songs(None, time);
                }
                clicked.is_none() && !ui.take_key(&Key::Escape)
            }
            Dialog::ClearPreviews(id) => {
                let outer = ui.begin_dialog("clear", "Clear generated previews", 520.0, 132.0);
                ui.note(&format!("Delete cached previews in cache/{id}?"), NOTE);
                let clicked = ui.buttons(&[("OK", true), ("Cancel", true)]);
                ui.end_dialog(outer);
                if clicked == Some(0) {
                    self.tools.clear_previews(id);
                }
                clicked.is_none() && !ui.take_key(&Key::Escape)
            }
            Dialog::Exit => {
                let outer = ui.begin_dialog("exit", "Exit", 460.0, 132.0);
                ui.note("Songs are still being loaded. Stop and exit?", WARNING);
                let clicked = ui.buttons(&[("Stop and exit", true), ("Cancel", true)]);
                ui.end_dialog(outer);
                if clicked == Some(0) {
                    self.updates.cancel_all();
                    self.end = Some(End::Exit);
                }
                clicked.is_none() && !ui.take_key(&Key::Escape)
            }
        };
        // Creating a profile or finishing may already have opened another dialog.
        if is_open && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    /// Takes the events that are not for a widget. Returns whether it was one.
    fn event(&mut self, event: &Event) -> bool {
        match event {
            Event::DropFile { filename, .. } => {
                let path = PathBuf::from(filename);
                if self.dialog.is_none() && self.editor.is_none() && self.end.is_none() {
                    if path.is_dir() {
                        self.page = Page::Resource;
                        self.add_root(&path);
                    } else if path.is_file() {
                        self.page = Page::Resource;
                        self.chart = Some(path);
                    }
                }
                true
            }
            Event::KeyDown {
                scancode: Some(key),
                repeat: false,
                ..
            } => match self.capture.take() {
                Some(binding) => {
                    self.bind(binding, *key);
                    true
                }
                None => false,
            },
            _ => false,
        }
    }
}

/// Collects the events of a frame for the widgets.
struct Events {
    mouse: (f32, f32),
    held: bool,
}

impl Events {
    fn key(
        video: &VideoSubsystem,
        key: Keycode,
        scancode: Option<Scancode>,
        mods: Mod,
    ) -> Option<Key> {
        let is_command =
            mods.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LGUIMOD | Mod::RGUIMOD);
        Some(match key {
            Keycode::V if is_command => Key::Text(video.clipboard().clipboard_text().ok()?),
            Keycode::A if is_command => Key::SelectAll,
            Keycode::C if is_command => Key::Copy,
            _ => match scancode? {
                Scancode::Backspace => Key::Backspace,
                Scancode::Delete => Key::Delete,
                Scancode::Left => Key::Left,
                Scancode::Right => Key::Right,
                Scancode::Home => Key::Home,
                Scancode::End => Key::End,
                Scancode::Return | Scancode::KpEnter => Key::Enter,
                Scancode::Escape => Key::Escape,
                _ => return None,
            },
        })
    }

    fn collect(&mut self, video: &VideoSubsystem, event: &Event, input: &mut Input) {
        match event {
            Event::MouseMotion { x, y, .. } => self.mouse = (*x as f32, *y as f32),
            Event::MouseButtonDown {
                mouse_btn: MouseButton::Left,
                x,
                y,
                clicks,
                ..
            } => {
                self.mouse = (*x as f32, *y as f32);
                self.held = true;
                input.pressed = true;
                input.double = *clicks == 2;
            }
            Event::MouseButtonUp {
                mouse_btn: MouseButton::Left,
                ..
            } => {
                self.held = false;
                input.released = true;
            }
            Event::MouseWheel { precise_y, .. } => input.wheel += precise_y,
            Event::TextInput { text, .. } => input.keys.push(Key::Text(text.clone())),
            Event::KeyDown {
                keycode: Some(key),
                scancode,
                keymod,
                ..
            } => input
                .keys
                .extend(Self::key(video, *key, *scancode, *keymod)),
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
    // The title bar and the borders need some room, too.
    let room = video.display_usable_bounds(0).map_or(SIZE, |bounds| {
        (bounds.width(), bounds.height().saturating_sub(48))
    });
    let scale = fitting_scale(display_scale(video, 0), SIZE, room);
    let (width, height) = scaled(SIZE, scale);
    let window = video
        .window("rustoraja settings", width, height)
        .position_centered()
        .resizable()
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
    let fonts = Fonts::with_system_hangul();
    let mut pump = sdl.event_pump()?;
    let mut launcher = Launcher::new(config, player, audio, monitors::list(video));
    let mut state = State::default();
    let mut events = Events {
        mouse: (-1.0, -1.0),
        held: false,
    };
    video.text_input().start();
    loop {
        let start = Instant::now();
        let mut input = Input::default();
        for event in pump.poll_iter() {
            if matches!(event, Event::Quit { .. }) {
                launcher.request_exit();
            } else if !launcher.event(&event) {
                events.collect(video, &event, &mut input);
            }
        }
        let mods = sdl.keyboard().mod_state();
        input.mouse = events.mouse;
        input.held = events.held;
        input.shift = mods.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        input.ctrl = mods.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);

        launcher.update();
        let font_path = launcher.config.systemfontpath.clone();
        let mut ui = Ui::new(&mut renderer, &fonts, &font_path, &mut state, input);
        launcher.draw(&mut ui);
        ui.finish();
        renderer.present();
        if let Some(text) = state.copied.take()
            && let Err(error) = video.clipboard().set_clipboard_text(&text)
        {
            launcher.status = format!("Could not copy: {error}");
        }
        if launcher.end.is_some() && !launcher.updates.is_busy() {
            video.text_input().stop();
            return Ok(match launcher.end.take() {
                Some(End::Start(launch)) => Some((launcher.config, launcher.player, launch)),
                _ => None,
            });
        }
        if let Some(rest) = Duration::from_millis(8).checked_sub(start.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

use std::path::PathBuf;
use std::time::{Duration, Instant};

use beatoraja::bms::model::Mode;
use beatoraja::skin::SkinType;
use beatoraja::skin::text::Fonts;
use beatoraja::{Config, PlaySide, PlayerConfig};
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod, Scancode};
use sdl2::{AudioSubsystem, VideoSubsystem};

use super::resource::LoadTables;
use super::ui::{Input, Key, State, Ui};
use super::{Dialog, End, Launcher, Page, SIZE};
use crate::native::input::keycode;
use crate::native::monitors;
use crate::native::render::Renderer;

/// A launcher that is used without a window
struct Smoke<'a> {
    launcher: Launcher,
    renderer: Renderer<'a>,
    fonts: Fonts,
    state: State,
    folder: Option<PathBuf>,
}

fn expect(is_met: bool, text: &str) -> Result<(), String> {
    { is_met.then_some(()) }.ok_or_else(|| format!("Launcher: {text} did not work"))
}

impl Smoke<'_> {
    fn frame(&mut self, input: Input) {
        self.launcher.update();
        let font_path = self.launcher.config.systemfontpath.clone();
        let (renderer, state) = (&mut self.renderer, &mut self.state);
        let mut ui = Ui::new(renderer, &self.fonts, &font_path, state, input);
        self.launcher.draw(&mut ui);
        ui.finish();
    }

    /// Checks and saves what is shown.
    fn show(&mut self, name: &str) -> Result<(), String> {
        self.frame(Input::default());
        let format = sdl2::pixels::PixelFormatEnum::RGBA32;
        let pixels = self.renderer.canvas.read_pixels(None, format)?;
        if pixels.chunks_exact(4).all(|pixel| pixel == &pixels[..4]) {
            return Err(format!("Launcher rendered an empty frame: {name}"));
        }
        if let Some(folder) = &self.folder {
            let size = self.renderer.canvas.output_size()?;
            let path = folder.join(format!("{name}.png"));
            image::save_buffer(path, &pixels, size.0, size.1, image::ColorType::Rgba8)
                .map_err(|error| error.to_string())?;
        }
        self.renderer.present();
        Ok(())
    }

    /// Opens a page. It is drawn at its new scroll position from the next frame on.
    fn open(&mut self, page: Page) {
        self.launcher.page = page;
        self.frame(Input::default());
    }

    /// Presses the mouse button at one place and releases it at another one.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        for (mouse, pressed, released) in
            [(from, true, false), (to, false, false), (to, false, true)]
        {
            self.frame(Input {
                mouse,
                pressed,
                released,
                held: !released,
                ..Input::default()
            });
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        self.drag((x, y), (x, y));
    }

    fn press(&mut self, keys: &[Key]) {
        self.frame(Input {
            keys: keys.to_vec(),
            ..Input::default()
        });
    }

    fn write(&mut self, text: &str) {
        self.press(&[Key::Text(text.into()), Key::Enter]);
    }

    fn wait_until(&mut self, is_met: impl Fn(&Launcher) -> bool, text: &str) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !is_met(&self.launcher) && Instant::now() < deadline {
            self.launcher.update();
            std::thread::sleep(Duration::from_millis(5));
        }
        expect(is_met(&self.launcher), text)
    }

    fn show_pages(&mut self) -> Result<(), String> {
        let (config, player) = (self.launcher.config.clone(), self.launcher.player.clone());
        for (page, name) in Page::ALL {
            self.launcher.page = page;
            let name = name.to_lowercase().replace(' ', "-");
            self.show(&name)?;
            for part in 2..=3 {
                self.frame(Input {
                    mouse: (SIZE.0 as f32 / 2.0, SIZE.1 as f32 / 2.0),
                    wheel: -7.0,
                    ..Input::default()
                });
                self.show(&format!("{name}-{part}"))?;
            }
        }
        if self.launcher.config != config || self.launcher.player != player {
            return Err("Showing the launcher changed the settings".to_owned());
        }
        for (name, dialog) in [
            ("dialog-profile", Dialog::Profile("player2".into(), "")),
            ("dialog-update", Dialog::UpdateSongs(false)),
            (
                "dialog-clear",
                Dialog::ClearPreviews("bmsbrewer".to_owned()),
            ),
            ("dialog-exit", Dialog::Exit),
        ] {
            self.launcher.dialog = Some(dialog);
            self.show(name)?;
        }
        self.launcher.dialog = None;
        for (name, editor) in self.launcher.sample_editors() {
            self.launcher.editor = Some(editor);
            self.show(name)?;
        }
        self.launcher.editor = None;
        Ok(())
    }

    /// Uses the widgets as a player does.
    fn use_pages(&mut self) -> Result<(), String> {
        let launcher =
            |smoke: &Self| (smoke.launcher.config.clone(), smoke.launcher.player.clone());
        // The Video button of the sidebar
        self.click(90.0, 250.0);
        expect(self.launcher.page == Page::Video, "opening a page")?;
        let (config, _) = launcher(self);
        self.click(220.0, 238.0);
        expect(self.launcher.config.vsync != config.vsync, "a check box")?;
        self.click(700.0, 398.0);
        self.show("used-list")?;
        expect(self.launcher.config.bga == config.bga, "opening a list")?;
        self.click(700.0, 480.0);
        expect(self.launcher.config.bga == Config::BGA_OFF, "a choice")?;
        self.click(1035.0, 314.0);
        let fps = config.max_frame_per_second + 1;
        expect(self.launcher.config.max_frame_per_second == fps, "a step")?;
        self.click(700.0, 314.0);
        self.write("99999999");
        let fps = Config::MAX_FPS_MAX;
        expect(self.launcher.config.max_frame_per_second == fps, "a number")?;

        // The header and the footer
        self.click(695.0, 30.0);
        self.write("Smoke");
        expect(self.launcher.player.name == "Smoke", "a text")?;
        self.click(914.0, 650.0);
        let (config, player) = launcher(self);
        let backend = config.controller_backend;
        let saved = PlayerConfig::read(&config.playerpath, "player1", backend);
        expect(saved.as_ref() == Some(&player), "saving the player")?;
        expect(Config::read_system_config().vsync == config.vsync, "saving")?;

        self.click(400.0, 30.0);
        self.click(400.0, 88.0);
        self.show("used-profile")?;
        expect(self.launcher.dialog.is_some(), "the player dialog")?;
        self.press(&[Key::Enter]);
        let config = &self.launcher.config;
        expect(config.playername == "player2", "a new player")?;
        expect(self.launcher.player.name != "Smoke", "changing the player")
    }

    fn use_keys_and_skins(&mut self) -> Result<(), String> {
        self.open(Page::Input);
        // Showing the pages has scrolled down.
        self.frame(Input {
            mouse: (SIZE.0 as f32 / 2.0, SIZE.1 as f32 / 2.0),
            wheel: 100.0,
            ..Input::default()
        });
        self.click(266.0, 243.0);
        expect(self.launcher.capture.is_some(), "waiting for a key")?;
        self.show("used-key")?;
        let event = Event::KeyDown {
            timestamp: 0,
            window_id: 0,
            keycode: Some(Keycode::A),
            scancode: Some(Scancode::A),
            keymod: Mod::NOMOD,
            repeat: false,
        };
        self.launcher.event(&event);
        let keyboard = &self
            .launcher
            .player
            .play_input(Mode::Beat7K, PlaySide::P1)
            .keyboard;
        expect(
            Some(keyboard.keys[0]) == keycode(Scancode::A),
            "binding a key",
        )?;

        self.open(Page::Skin);
        let skin = |smoke: &mut Self| {
            let player = &mut smoke.launcher.player;
            player
                .skin_config(SkinType::Play7Keys, PlaySide::P1)
                .cloned()
        };
        // The new player uses a skin that is not in the temporary directory.
        let before = skin(self);
        self.click(700.0, 162.0);
        self.show("used-skins")?;
        self.click(700.0, 192.0);
        expect(skin(self) != before, "choosing a skin")?;
        let before = skin(self);
        // Another value for the first option of the skin
        self.click(700.0, 322.0);
        self.show("used-skin")?;
        self.click(700.0, 380.0);
        expect(skin(self) != before, "an option of a skin")
    }

    fn use_songs_and_table(&mut self) -> Result<(), String> {
        let folder = std::env::current_dir().map_err(|error| error.to_string())?;
        let folder = folder.join("launcher songs");
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        for (name, title) in [("a.bms", "Alpha"), ("b.bms", "Beta")] {
            let chart = format!("#PLAYER 1\n#TITLE {title}\n#BPM 120\n#00111:01\n");
            std::fs::write(folder.join(name), chart).map_err(|error| error.to_string())?;
        }
        self.open(Page::Resource);
        self.launcher.add_root(&folder);
        self.wait_until(|launcher| launcher.song_updated, "loading songs")?;
        self.show("used-songs")?;
        let is_busy = |launcher: &Launcher| matches!(launcher.dialog, Some(Dialog::Busy(..)));
        self.launcher.load_tables(LoadTables::CheckOnly);
        expect(is_busy(&self.launcher), "a job")?;
        self.wait_until(move |launcher| !is_busy(launcher), "the end of a job")?;

        self.launcher.open_editor();
        expect(self.launcher.editor.is_some(), "opening the table editor")?;
        self.click(74.0, 536.0);
        self.click(840.0, 102.0);
        self.write("a");
        let found = |launcher: &Launcher| {
            let editor = launcher.editor.as_ref();
            editor.is_some_and(|editor| editor.sample_titles().1.len() == 2)
        };
        self.wait_until(found, "searching charts")?;
        self.drag((760.0, 152.0), (460.0, 300.0));
        self.drag((760.0, 178.0), (460.0, 300.0));
        self.show("used-table")?;
        let titles = |smoke: &Self| {
            let editor = smoke.launcher.editor.as_ref();
            editor
                .map(|editor| editor.sample_titles())
                .unwrap_or_default()
        };
        let (charts, found) = titles(self);
        expect(charts == found, "adding charts to a table")?;
        // The first chart goes behind the second one.
        self.drag((340.0, 124.0), (340.0, 163.0));
        let reversed: Vec<_> = found.into_iter().rev().collect();
        expect(titles(self).0 == reversed, "moving a chart")?;
        self.click(60.0, 652.0);
        self.show("used-table-saved")?;
        self.click(158.0, 652.0);
        expect(self.launcher.editor.is_none(), "closing the table editor")?;
        self.launcher.open_editor();
        expect(titles(self).0 == reversed, "saving a table")?;
        self.launcher.editor = None;

        // A game that starts while songs are loaded takes over the rest.
        self.launcher.update_songs(None, None);
        let is_busy = self.launcher.updates.is_busy();
        self.click(1012.0, 650.0);
        self.wait_until(|launcher| !launcher.updates.is_busy(), "stopping an update")?;
        let launch = match &self.launcher.end {
            Some(End::Start(launch)) => launch,
            _ => return Err("Launcher: starting a game did not work".to_owned()),
        };
        let is_continued = launch.continued_song_update.is_some();
        expect(launch.is_song_updated, "reporting updated songs")?;
        expect(is_busy || !is_continued, "continuing an update")
    }
}

/// Draws every page and uses some widgets, without a window. This writes settings, so the working
/// directory has to be a temporary one. `RUSTORAJA_SMOKE_PREVIEW` names a folder for the images.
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
    let fonts = Fonts::default();
    if fonts.system(&config.systemfontpath, 17).is_none() {
        return Err("Launcher font did not load".to_owned());
    }
    let mut smoke = Smoke {
        launcher: Launcher::new(config, player, audio, monitors::list(video)),
        renderer: Renderer::new(canvas, &creator, SIZE)?,
        fonts,
        state: State::default(),
        folder: std::env::var_os("RUSTORAJA_SMOKE_PREVIEW").map(PathBuf::from),
    };
    smoke.wait_until(|launcher| launcher.skins.is_ready(), "loading skins")?;
    smoke.show_pages()?;
    smoke.use_pages()?;
    smoke.use_keys_and_skins()?;
    smoke.use_songs_and_table()
}

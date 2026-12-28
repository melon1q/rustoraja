use std::path::Path;
use std::time::{Duration, Instant};

use beatoraja::config::DisplayMode;
use beatoraja::external::screen_shot;
use beatoraja::graphics::{Color, Pixmap, Rectangle};
use beatoraja::input::keyboard::{ControlKey, KeyboardShortcut, keys};
use beatoraja::main_context::Request;
use beatoraja::main_controller::{Host, Launch};
use beatoraja::main_state::{Screen, StateMut, StateRef};
use beatoraja::message_queue::MessageScope;
use beatoraja::play::bga::BgaProcessor;
use beatoraja::select::BarManager;
use beatoraja::select::bar_manager::BarEnvironment;
use beatoraja::skin::property::Writer;
use beatoraja::skin::text::SkinText;
use beatoraja::skin::{self, Skin, SkinConfig, SkinType};
use beatoraja::{
    Config, MainContext, MainController, MainStateType, PlayerConfig, ScoreData, ScoreDataProperty,
};
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::Scancode;
use sdl2::mouse::MouseButton;
use sdl2::pixels::PixelFormatEnum;
use sdl2::render::Canvas as SdlCanvas;
use sdl2::video::{FullscreenType, Window};
use sdl2::{Sdl, VideoSubsystem};

use super::audio::NativeAudio;
use super::input::{Input, keycode};
use super::movie;
use super::render::Renderer;

struct SettingsScreen {
    kind: MainStateType,
    score: ScoreDataProperty,
}

impl Screen for SettingsScreen {
    fn kind(&self) -> MainStateType {
        self.kind
    }
    fn score(&self) -> &ScoreDataProperty {
        &self.score
    }
    fn score_data(&self) -> Option<&ScoreData> {
        None
    }
    fn input(&mut self, main: &mut MainContext) {
        if main.input.take_control_press(ControlKey::Escape) {
            main.request(Request::ChangeState(MainStateType::MusicSelect));
        }
    }
}

fn make_canvas(
    video: &VideoSubsystem,
    config: &Config,
    hidden: bool,
) -> Result<SdlCanvas<Window>, String> {
    let size = if config.use_resolution {
        (config.resolution.width(), config.resolution.height())
    } else {
        (config.window_width, config.window_height)
    };
    let make_window = || {
        let mut builder = video.window("rustoraja", size.0.max(320) as u32, size.1.max(240) as u32);
        builder.position_centered().resizable().allow_highdpi();
        if hidden {
            builder.hidden();
        }
        builder.build().map_err(|error| error.to_string())
    };
    let mut builder = make_window()?.into_canvas().accelerated();
    if config.vsync {
        builder = builder.present_vsync();
    }
    match builder.build() {
        Ok(canvas) => Ok(canvas),
        Err(error) => {
            log::warn!("Accelerated renderer unavailable: {error}; using SDL software renderer");
            make_window()?
                .into_canvas()
                .software()
                .build()
                .map_err(|error| error.to_string())
        }
    }
}

fn fullscreen(mode: DisplayMode) -> FullscreenType {
    match mode {
        DisplayMode::Window => FullscreenType::Off,
        DisplayMode::Borderless => FullscreenType::Desktop,
        DisplayMode::Fullscreen => FullscreenType::True,
    }
}

/// A key event as SDL would send it, for the smoke test.
fn key_event(key: Scancode, pressed: bool) -> Event {
    let (timestamp, window_id) = (0, 0);
    let (keycode, scancode) = (None, Some(key));
    let (keymod, repeat) = (sdl2::keyboard::Mod::NOMOD, false);
    if pressed {
        Event::KeyDown {
            timestamp,
            window_id,
            keycode,
            scancode,
            keymod,
            repeat,
        }
    } else {
        Event::KeyUp {
            timestamp,
            window_id,
            keycode,
            scancode,
            keymod,
            repeat,
        }
    }
}

fn button_id(button: MouseButton) -> Option<usize> {
    Some(match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::X1 => 3,
        MouseButton::X2 => 4,
        _ => return None,
    })
}

enum EditAction {
    Search,
    Skin(Writer<String>),
}
struct Editor {
    text: String,
    action: EditAction,
}

struct NativeHost<'a> {
    renderer: Renderer<'a>,
    video: VideoSubsystem,
    skin: Option<Skin>,
    kind: Option<MainStateType>,
    quit: bool,
    mouse: (i32, i32),
    mouse_buttons: [bool; 5],
    clicks: Vec<(usize, i32, i32)>,
    drag: bool,
    show_fps: bool,
    screenshot_taken: bool,
    editor: Option<Editor>,
    edit_result: Option<(EditAction, String)>,
    settings_mode: beatoraja::bms::model::Mode,
    settings_skin: SkinType,
    capture_key: Option<usize>,
    captured: Option<i32>,
}

impl NativeHost<'_> {
    fn event(&mut self, event: &Event, main: &mut MainContext) {
        match event {
            Event::Quit { .. } => self.quit = true,
            Event::MouseMotion { x, y, .. } => {
                self.mouse = (*x, *y);
                self.drag = self.mouse_buttons[0];
            }
            Event::MouseButtonDown {
                mouse_btn, x, y, ..
            } => {
                if let Some(button) = button_id(*mouse_btn) {
                    self.mouse = (*x, *y);
                    self.mouse_buttons[button] = true;
                    main.devices.buttons[button] = true;
                    main.devices.just_pressed_buttons[button] = true;
                    self.clicks.push((button, *x, *y));
                }
            }
            Event::MouseButtonUp { mouse_btn, .. } => {
                if let Some(button) = button_id(*mouse_btn) {
                    self.mouse_buttons[button] = false;
                    main.devices.buttons[button] = false;
                }
            }
            Event::Window {
                win_event: WindowEvent::FocusLost,
                ..
            } => {
                self.mouse_buttons.fill(false);
                self.clicks.clear();
                self.drag = false;
            }
            Event::Window {
                win_event: WindowEvent::Resized(w, h),
                ..
            } if main.config.displaymode == DisplayMode::Window => {
                main.config.window_width = *w;
                main.config.window_height = *h;
                main.config.use_resolution = false;
            }
            Event::TextInput { text, .. } => {
                if let Some(editor) = &mut self.editor {
                    editor.text.push_str(text);
                }
            }
            Event::KeyDown {
                scancode: Some(key),
                keymod,
                ..
            } => {
                if let Some(editor) = &mut self.editor {
                    match key {
                        Scancode::Escape => self.close_editor(main, false),
                        Scancode::Return | Scancode::KpEnter => self.close_editor(main, true),
                        Scancode::Backspace => {
                            editor.text.pop();
                        }
                        Scancode::V
                            if keymod.intersects(
                                sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD,
                            ) =>
                        {
                            if let Ok(text) = self.video.clipboard().clipboard_text() {
                                editor.text.push_str(&text);
                            }
                        }
                        _ => {}
                    }
                } else if self.capture_key.is_some() {
                    if *key == Scancode::Escape {
                        self.capture_key = None;
                    } else {
                        self.captured = if *key == Scancode::Delete {
                            Some(-1)
                        } else {
                            keycode(*key)
                        };
                    }
                }
            }
            _ => {}
        }
        main.devices.cursor = self.mouse;
        main.devices.screen = (self.renderer.size.0 as i32, self.renderer.size.1 as i32);
        main.mouse = self.renderer.logical_mouse(self.mouse.0, self.mouse.1);
    }

    fn open_editor(&mut self, main: &mut MainContext, text: String, action: EditAction) {
        self.editor = Some(Editor { text, action });
        self.video.text_input().start();
        main.skin.is_editing_text = true;
        main.input.keys.set_overlay(true);
        main.devices.is_overlay = true;
    }

    fn close_editor(&mut self, main: &mut MainContext, accept: bool) {
        if let Some(editor) = self.editor.take() {
            if accept {
                self.edit_result = Some((editor.action, editor.text));
            }
        }
        self.video.text_input().stop();
        main.skin.is_editing_text = false;
        main.input.keys.set_overlay(false);
        main.devices.is_overlay = false;
    }

    fn apply_screen_mode(&mut self, main: &mut MainContext) {
        let mode = match main.config.displaymode {
            DisplayMode::Window => DisplayMode::Borderless,
            _ => DisplayMode::Window,
        };
        if let Err(error) = self
            .renderer
            .canvas
            .window_mut()
            .set_fullscreen(fullscreen(mode))
        {
            main.show_message(error, 2500, Color::RED, MessageScope::Everywhere);
        } else {
            main.config.displaymode = mode;
        }
    }

    fn screenshot(&mut self, main: &mut MainContext, screen: &dyn Screen) {
        let pixels = self
            .renderer
            .canvas
            .read_pixels(None, PixelFormatEnum::RGBA32);
        let size = self.renderer.canvas.output_size();
        let image = match (pixels, size) {
            (Ok(pixels), Ok((width, height))) => Pixmap::from_rgba(width, height, pixels),
            _ => None,
        };
        if let Some(image) = image {
            let name = screen_shot::name(StateRef { main, screen }, chrono::Local::now());
            if let Ok(path) = screen_shot::save(Path::new(screen_shot::DIRECTORY), &name, &image) {
                main.show_message(
                    format!("Screenshot: {}", path.display()),
                    2500,
                    Color::WHITE,
                    MessageScope::Everywhere,
                );
                self.screenshot_taken = true;
            }
        }
    }

    fn draw_text(
        &mut self,
        main: &MainContext,
        text: &str,
        x: f32,
        top: f32,
        size: i32,
        color: Color,
    ) {
        if let Some(font) = main.fonts.system(&main.config.systemfontpath, size) {
            font.draw(&mut self.renderer, text, (x, top), color);
        }
    }

    fn draw_settings(&mut self, main: &mut MainContext, kind: MainStateType) {
        let (width, height) = (self.renderer.size.0 as f32, self.renderer.size.1 as f32);
        self.renderer.fill(
            Rectangle::new(width * 0.1, height * 0.1, width * 0.8, height * 0.8),
            Color::new(0.12, 0.19, 0.26, 1.0),
        );
        let header = if kind == MainStateType::Config {
            "Keyboard settings"
        } else {
            "Skin settings"
        };
        self.draw_text(main, header, width * 0.14, height * 0.85, 29, Color::WHITE);
        self.draw_text(
            main,
            "Escape returns to song select",
            width * 0.14,
            height * 0.79,
            18,
            Color::GRAY,
        );
        let clicks = std::mem::take(&mut self.clicks);
        let clicked = |area: Rectangle| {
            clicks
                .iter()
                .any(|(button, x, y)| *button == 0 && area.contains(*x as f32, height - *y as f32))
        };
        let switch = Rectangle::new(width * 0.14, height * 0.68, width * 0.55, 38.0);
        self.renderer
            .fill(switch, Color::new(0.19, 0.36, 0.47, 1.0));
        if kind == MainStateType::Config {
            let modes = beatoraja::bms::model::Mode::ALL;
            if clicked(switch) {
                let index = modes
                    .iter()
                    .position(|mode| *mode == self.settings_mode)
                    .unwrap_or(0);
                self.settings_mode = modes[(index + 1) % modes.len()];
                self.capture_key = None;
            }
            self.draw_text(
                main,
                &format!("{}  ›", self.settings_mode.name()),
                switch.x + 12.0,
                switch.y + 29.0,
                20,
                Color::WHITE,
            );
            if let (Some(index), Some(key)) = (self.capture_key, self.captured.take()) {
                let keyboard = &mut main.player.play_config_mut(self.settings_mode).keyboard;
                if let Some(binding) = keyboard.keys.get_mut(index) {
                    *binding = key;
                }
                self.capture_key = None;
            }
            let bindings = main
                .player
                .play_config(self.settings_mode)
                .keyboard
                .keys
                .clone();
            for (index, key) in bindings.into_iter().enumerate() {
                let w = width * 0.078;
                let area = Rectangle::new(
                    width * 0.14 + (index % 9) as f32 * w,
                    height * 0.58 - (index / 9) as f32 * 42.0,
                    w - 5.0,
                    36.0,
                );
                if clicked(area) {
                    self.capture_key = Some(index);
                }
                self.renderer.fill(
                    area,
                    if self.capture_key == Some(index) {
                        Color::BLUE
                    } else {
                        Color::new(0.18, 0.27, 0.35, 1.0)
                    },
                );
                self.draw_text(
                    main,
                    &format!("{} {}", index + 1, keys::name(key).unwrap_or("—")),
                    area.x + 5.0,
                    area.y + 26.0,
                    16,
                    Color::WHITE,
                );
            }
            if self.capture_key.is_some() {
                self.draw_text(
                    main,
                    "Press a key to assign it, or Escape to cancel",
                    width * 0.14,
                    height * 0.16,
                    17,
                    Color::CYAN,
                );
            }
        } else {
            if clicked(switch) {
                self.settings_skin =
                    SkinType::ALL[(self.settings_skin.id() as usize + 1) % SkinType::ALL.len()];
            }
            self.draw_text(
                main,
                &format!("{}  ›", self.settings_skin.name()),
                switch.x + 12.0,
                switch.y + 29.0,
                20,
                Color::WHITE,
            );
            let file = Rectangle::new(width * 0.14, height * 0.55, width * 0.55, 42.0);
            self.renderer.fill(file, Color::new(0.18, 0.27, 0.35, 1.0));
            let path = main
                .player
                .skin(self.settings_skin)
                .and_then(|skin| skin.path.as_deref())
                .unwrap_or("Choose skin")
                .to_owned();
            self.draw_text(main, &path, file.x + 12.0, file.y + 30.0, 17, Color::WHITE);
            if clicked(file) {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Skin", &["lr2skin", "json", "luaskin"])
                    .pick_file()
                {
                    if skin::load_header(&path, &main.config.skinpath).is_some() {
                        main.player.set_skin_config(
                            self.settings_skin,
                            beatoraja::PlaySide::P1,
                            Some(SkinConfig {
                                path: Some(path.to_string_lossy().into_owned()),
                                ..SkinConfig::default()
                            }),
                        );
                    }
                }
            }
        }
    }
}

impl Host for NativeHost<'_> {
    fn load_skin(&mut self, main: &mut MainContext, screen: &mut dyn Screen, kind: SkinType) {
        self.close_editor(main, false);
        let side = main.resource.effective_play_side(&main.player);
        let chosen = main.player.skin_config(kind, side).cloned();
        let fallback = SkinConfig::default_for(kind.battle_fallback().unwrap_or(kind).id());
        let try_load = |config: &SkinConfig| {
            let path = Path::new(config.path.as_deref()?);
            skin::load(path, kind, &config.properties, StateRef { main, screen })
        };
        let loaded = chosen
            .as_ref()
            .and_then(try_load)
            .or_else(|| try_load(&fallback));
        self.skin = loaded.map(|mut skin| {
            skin.state.credit = Some((skin.header.name.clone(), skin.header.author.clone()));
            main.skin = skin.state.clone();
            skin.prepare(&mut StateMut { main, screen });
            skin
        });
        if self.skin.is_none() {
            main.show_message(
                format!("Unable to load {} skin", kind.name()),
                5000,
                Color::RED,
                MessageScope::Everywhere,
            );
        }
        self.kind = Some(screen.kind());
        self.clicks.clear();
    }

    fn draw(&mut self, main: &mut MainContext, screen: &mut dyn Screen) {
        self.renderer.begin(Color::BLACK);
        if self.kind != Some(screen.kind()) {
            self.skin = None;
            self.kind = Some(screen.kind());
            self.capture_key = None;
            self.close_editor(main, false);
        }
        if main
            .input
            .shortcuts
            .take(KeyboardShortcut::SwitchScreenMode)
        {
            self.apply_screen_mode(main);
        }
        if main.input.shortcuts.take(KeyboardShortcut::ShowFps) {
            self.show_fps = !self.show_fps;
        }
        if let Some((action, text)) = self.edit_result.take() {
            match action {
                EditAction::Search => {
                    if let Some(select) = screen.select_mut() {
                        select.search(main, &text);
                    }
                }
                EditAction::Skin(writer) => writer(&mut StateMut { main, screen }, text),
            }
        }
        if matches!(
            screen.kind(),
            MainStateType::Config | MainStateType::SkinConfig
        ) {
            self.draw_settings(main, screen.kind());
        } else if let Some(mut skin) = self.skin.take() {
            let transform = skin.transform(StateRef { main, screen });
            self.renderer
                .transform(transform.x, transform.y, transform.w, transform.h);
            main.mouse = self.renderer.logical_mouse(self.mouse.0, self.mouse.1);
            {
                let mut state = StateMut { main, screen };
                skin.update_custom_objects(&mut state);
                skin.prepare_objects(&mut state);
            }
            let clicks = std::mem::take(&mut self.clicks);
            for (button, x, y) in clicks {
                if self.editor.is_some() {
                    continue;
                }
                let (x, y) = self.renderer.logical_mouse(x, y);
                let editable = if button == 0 {
                    skin.objects_of::<SkinText>()
                        .find(|text| {
                            text.is_editable
                                && text.writer.is_some()
                                && text.input_bounds().contains(x as f32, y as f32)
                        })
                        .and_then(|text| Some((text.text().to_owned(), text.writer.clone()?)))
                } else {
                    None
                };
                if let Some((text, writer)) = editable {
                    self.open_editor(main, text, EditAction::Skin(writer));
                } else {
                    skin.mouse_pressed(&mut StateMut { main, screen }, button as i32, x, y);
                }
            }
            if self.drag && self.editor.is_none() {
                let (x, y) = main.mouse;
                skin.mouse_dragged(&mut StateMut { main, screen }, 0, x, y);
            }
            self.drag = false;
            skin.draw(&mut self.renderer, &mut StateMut { main, screen });
            self.skin = Some(skin);
            self.renderer.transform(0.0, 0.0, 1.0, 1.0);
        } else {
            self.draw_text(
                main,
                "Skin unavailable",
                30.0,
                self.renderer.size.1 as f32 - 30.0,
                24,
                Color::WHITE,
            );
        }
        if let Some(editor) = &self.editor {
            let text = editor.text.clone();
            let title = match editor.action {
                EditAction::Search => "Search songs",
                EditAction::Skin(_) => "Edit text",
            };
            let (w, h) = (self.renderer.size.0 as f32, self.renderer.size.1 as f32);
            self.renderer.fill(
                Rectangle::new(w * 0.15, h * 0.38, w * 0.7, h * 0.24),
                Color::new(0.12, 0.18, 0.26, 0.98),
            );
            self.draw_text(main, title, w * 0.19, h * 0.58, 24, Color::WHITE);
            self.draw_text(main, &text, w * 0.19, h * 0.51, 20, Color::WHITE);
            self.draw_text(
                main,
                "Enter to confirm / Escape to cancel",
                w * 0.19,
                h * 0.43,
                16,
                Color::GRAY,
            );
        }
        if let Some(font) = main.fonts.system(&main.config.messagefontpath, 18) {
            let top = self.renderer.size.1 as f32 - 10.0;
            for line in main
                .messages
                .lines(main.now, screen.kind() == MainStateType::MusicSelect)
            {
                font.draw(
                    &mut self.renderer,
                    &line.text,
                    (10.0, top - line.offset as f32),
                    line.color,
                );
            }
        }
        if self.show_fps {
            self.draw_text(
                main,
                &format!("{} FPS", main.fps),
                12.0,
                26.0,
                17,
                Color::WHITE,
            );
        }
        if main.input.shortcuts.take(KeyboardShortcut::SaveScreenshot) {
            self.screenshot(main, screen);
        }
        self.renderer.present();
    }

    fn handle(&mut self, main: &mut MainContext, request: Request) {
        match request {
            Request::Exit => self.quit = true,
            Request::ToggleScreenMode => self.apply_screen_mode(main),
            Request::ToggleVsync => {
                let value = !main.config.vsync;
                // SDL_RenderSetVSync takes the renderer's valid handle on the main thread.
                let result = unsafe {
                    sdl2::sys::SDL_RenderSetVSync(self.renderer.canvas.raw(), i32::from(value))
                };
                if result == 0 {
                    main.config.vsync = value;
                }
            }
            Request::CopyText { text, message } => {
                if self.video.clipboard().set_clipboard_text(&text).is_ok() {
                    main.show_message(message, 2000, Color::WHITE, MessageScope::Everywhere);
                }
            }
            Request::OpenSearchInput => self.open_editor(main, String::new(), EditAction::Search),
            Request::OpenReviewReactions => main.show_message(
                "Review editor is not available in the native host",
                2500,
                Color::WHITE,
                MessageScope::Everywhere,
            ),
            _ => {}
        }
    }
}

pub fn run(
    sdl: &Sdl,
    video: &VideoSubsystem,
    audio: &sdl2::AudioSubsystem,
    config: Config,
    player: PlayerConfig,
    launch: Launch,
    root: &Path,
    smoke: bool,
) -> Result<(), String> {
    let smoke_chart = smoke && launch.chart.is_some();
    let mut canvas = make_canvas(video, &config, smoke)?;
    if !smoke {
        canvas
            .window_mut()
            .set_fullscreen(fullscreen(config.displaymode))?;
    }
    let creator = canvas.texture_creator();
    let size = (
        config.resolution.width() as u32,
        config.resolution.height() as u32,
    );
    let renderer = Renderer::new(canvas, &creator, size)?;
    let native_audio = NativeAudio::open(audio, &config)?;
    let bga = BgaProcessor::new(&config, Some(movie::loader()));
    let mut main = match beatoraja::main_loader::open(
        config,
        player,
        native_audio.driver.clone(),
        bga,
        root,
    ) {
        Ok(main) => main,
        Err(error) => {
            native_audio.close();
            return Err(error.to_string());
        }
    };
    if let Ok(mode) = renderer.canvas.window().display_mode() {
        main.refresh_rate = mode.refresh_rate;
    }
    let mut bars = BarManager::new();
    bars.init(
        &BarEnvironment {
            library: &main.library,
            config: &main.config,
            player: &mut main.player,
            rival: None,
        },
        root,
    );
    let host = NativeHost {
        renderer,
        video: video.clone(),
        skin: None,
        kind: None,
        quit: false,
        mouse: (0, 0),
        mouse_buttons: [false; 5],
        clicks: Vec::new(),
        drag: false,
        show_fps: false,
        screenshot_taken: false,
        editor: None,
        edit_result: None,
        settings_mode: beatoraja::bms::model::Mode::Beat7K,
        settings_skin: SkinType::MusicSelect,
        capture_key: None,
        captured: None,
    };
    let mut controller = MainController::new(main, host, bars, &launch);
    for kind in [MainStateType::Config, MainStateType::SkinConfig] {
        controller.config_screens.push(Box::new(SettingsScreen {
            kind,
            score: ScoreDataProperty::default(),
        }));
    }
    let mut input = Input::new(sdl.joystick()?);
    let mut events = sdl.event_pump()?;
    let timer = sdl.timer()?;
    let start = Instant::now();
    let start_millis = controller.main.now;
    let mut fps_start = start;
    let mut fps_frames = 0;
    let mut frames = 0;
    let mut result_frames = 0;
    let event_sender = sdl.event()?;
    while !controller.host.quit {
        let frame_start = Instant::now();
        // The smoke test plays its chart through the real event queue. A play without
        // a single judged note has no result.
        if smoke_chart && controller.current_kind() == Some(MainStateType::Play) && frames % 4 == 0
        {
            event_sender.push_event(key_event(Scancode::Z, frames % 8 == 0))?;
        }
        if let Some(kind) = controller.current_kind() {
            input.configure(&mut controller.main, kind);
        }
        input.begin_frame(&mut controller.main);
        for event in events.poll_iter() {
            controller.host.event(&event, &mut controller.main);
            input.event(&mut controller.main, &event, timer.ticks());
        }
        input.end_frame(&mut controller.main);
        controller.frame(start_millis + start.elapsed().as_millis() as i64);
        if controller.host.screenshot_taken {
            controller.host.screenshot_taken = false;
            controller.screenshot_taken();
        }
        fps_frames += 1;
        let elapsed = fps_start.elapsed();
        if elapsed >= Duration::from_secs(1) {
            controller.main.fps = (fps_frames as f64 / elapsed.as_secs_f64()).round() as i32;
            fps_frames = 0;
            fps_start = Instant::now();
        }
        frames += 1;
        if smoke_chart {
            if controller.current_kind() == Some(MainStateType::Result) {
                result_frames += 1;
            }
            if result_frames >= 12 || start.elapsed() >= Duration::from_secs(20) {
                break;
            }
        } else if smoke && frames >= 12 {
            break;
        }
        let fps = controller.main.config.max_frame_per_second;
        if fps > 0 {
            let period = Duration::from_secs_f64(1.0 / fps as f64);
            if let Some(remaining) = period.checked_sub(frame_start.elapsed()) {
                std::thread::sleep(remaining);
            }
        }
    }
    let loaded = controller.host.skin.is_some();
    controller.close();
    native_audio.close();
    if smoke && !loaded {
        return Err("Native smoke test: default skin did not load".to_owned());
    }
    if smoke_chart && result_frames == 0 {
        return Err("Native smoke test: the chart did not reach the result screen".to_owned());
    }
    if smoke {
        println!("Native smoke test passed ({frames} frames)");
    }
    Ok(())
}

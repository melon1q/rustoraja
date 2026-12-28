use std::path::Path;
use std::time::{Duration, Instant};

use beatoraja::config::DisplayMode;
use beatoraja::configuration::{KeyConfiguration, SkinConfiguration};
use beatoraja::external::{desktop_actions, discord_webhook, screen_shot};
use beatoraja::graphics::{Color, Pixmap, Rectangle};
use beatoraja::input::keyboard::KeyboardShortcut;
use beatoraja::input::keyboard::keyboard_shortcut::MASK_SHIFT;
use beatoraja::ir::review_editor::ReviewEditor;
use beatoraja::launcher::startup_monitor;
use beatoraja::main_context::Request;
use beatoraja::main_controller::{Host, Launch};
use beatoraja::main_state::{Screen, StateMut, StateRef};
use beatoraja::message_queue::MessageScope;
use beatoraja::play::bga::BgaProcessor;
use beatoraja::select::BarManager;
use beatoraja::select::bar_manager::BarEnvironment;
use beatoraja::skin::object::SkinObject;
use beatoraja::skin::property::Writer;
use beatoraja::skin::text::{Fonts, SkinText, TextAlign};
use beatoraja::skin::{Skin, SkinType, skin_loader};
use beatoraja::{Config, MainContext, MainController, MainStateType, PlayerConfig};
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::Scancode;
use sdl2::mouse::MouseButton;
use sdl2::pixels::PixelFormatEnum;
use sdl2::render::Canvas as SdlCanvas;
use sdl2::video::{FullscreenType, Window};
use sdl2::{Sdl, VideoSubsystem};

use super::audio::NativeAudio;
use super::ime::Ime;
use super::input::Input;
use super::render::Renderer;
use super::review_panel::ReviewPanel;
use super::skin_panel::SkinPanel;
use super::text_field::TextField;
use super::{monitors, movie};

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
    let monitors = monitors::list(video);
    let monitor = startup_monitor(config.startup_monitor.as_ref(), &monitors);
    let make_window = || {
        let mut builder = video.window("rustoraja", size.0.max(320) as u32, size.1.max(240) as u32);
        builder.position_centered().resizable().allow_highdpi();
        if let Some(monitor) = monitor.map(|index| &monitors[index]) {
            // The top left corner stays visible when the window is larger than the monitor.
            let x = monitor.x + ((monitor.width - size.0) / 2).max(0);
            let y = monitor.y + ((monitor.height - size.1) / 2).max(0);
            builder.position(x, y);
        }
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

/// The screens the smoke test shows, and for how many frames.
const SMOKE_SCREENS: [MainStateType; 4] = [
    MainStateType::MusicSelect,
    MainStateType::Config,
    MainStateType::SkinConfig,
    MainStateType::MusicSelect,
];
const SMOKE_FRAMES: usize = 12;

/// How long the cursor stays visible during a play without moving.
const CURSOR_TIME: Duration = Duration::from_secs(5);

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

const SEARCH_FONT: i32 = 20;

enum EditAction {
    Search,
    /// `object` is the index among the texts of the skin.
    Skin {
        object: usize,
        writer: Writer<String>,
    },
}
struct Editor {
    field: TextField,
    action: EditAction,
}

struct NativeHost<'a> {
    renderer: Renderer<'a>,
    video: VideoSubsystem,
    ime: Ime,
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
    panel: Option<SkinPanel>,
    review: Option<ReviewPanel>,
}

impl NativeHost<'_> {
    fn event(&mut self, event: &Event, main: &mut MainContext) {
        if let Some(panel) = &mut self.panel {
            panel.event(event);
        }
        if let Some(review) = &mut self.review {
            review.event(event);
        }
        if let Some(editor) = &mut self.editor {
            editor.field.event(event, &self.video);
        }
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
            _ => {}
        }
        main.devices.cursor = self.mouse;
        main.devices.screen = (self.renderer.size.0 as i32, self.renderer.size.1 as i32);
        main.mouse = self.renderer.logical_mouse(self.mouse.0, self.mouse.1);
    }

    fn open_editor(&mut self, main: &mut MainContext, text: &str, action: EditAction) {
        self.editor = Some(Editor {
            field: TextField::new(text),
            action,
        });
        self.ime.start();
        main.skin.is_editing_text = true;
        main.input.keys.set_overlay(true);
        main.devices.is_overlay = true;
    }

    fn close_editor(&mut self, main: &mut MainContext, accept: bool) {
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        if accept {
            editor.field.editor.commit_preedit();
            let text = editor.field.editor.text().to_owned();
            self.edit_result = Some((editor.action, text));
        }
        self.ime.stop();
        main.skin.is_editing_text = false;
        main.input.keys.set_overlay(false);
        main.devices.is_overlay = false;
        // The key that closed the editor is not meant for the screen.
        let keys = &main.devices.keys;
        main.input.suppress_held_controls(|key| keys.contains(&key));
    }

    /// Ends the editing after the last event of a frame.
    fn finish_events(&mut self, main: &mut MainContext) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if let Some(accept) = editor.field.end() {
            self.close_editor(main, accept);
        } else if editor.field.end_events() {
            self.ime.cancel();
        }
    }

    fn apply_edit(&mut self, main: &mut MainContext, screen: &mut dyn Screen) {
        let Some((action, text)) = self.edit_result.take() else {
            return;
        };
        match action {
            EditAction::Search => {
                if let Some(select) = screen.select_mut() {
                    select.search(main, &text);
                }
            }
            EditAction::Skin { writer, .. } => writer(&mut StateMut { main, screen }, text),
        }
    }

    /// A click moves the caret, or accepts the text of a skin when it is somewhere else.
    /// Returns whether the click was used.
    fn click_editor(
        &mut self,
        main: &mut MainContext,
        screen: &mut dyn Screen,
        skin: &mut Skin,
        button: usize,
        position: (i32, i32),
    ) -> bool {
        let Some(editor) = &mut self.editor else {
            return false;
        };
        let (x, y) = (position.0 as f32, position.1 as f32);
        let bounds = match editor.action {
            EditAction::Search => None,
            EditAction::Skin { object, .. } => skin
                .objects_of::<SkinText>()
                .nth(object)
                .map(|text| text.input_bounds()),
        };
        if bounds.is_some_and(|bounds| !bounds.contains(x, y)) {
            self.close_editor(main, true);
            self.apply_edit(main, screen);
            return false;
        }
        if button == 0 {
            if editor.field.editor.is_composing() {
                editor.field.editor.commit_preedit();
                self.ime.cancel();
            }
            let selects = main.input.modifiers & MASK_SHIFT != 0;
            editor.field.press(x, selects);
        }
        true
    }

    /// The index of the text of the skin that is edited.
    fn edited_object(&self) -> Option<usize> {
        match self.editor.as_ref()?.action {
            EditAction::Skin { object, .. } => Some(object),
            EditAction::Search => None,
        }
    }

    /// Draws the text over the skin, in the place of the text of the skin.
    fn draw_skin_editor(&mut self, main: &MainContext, skin: &mut Skin) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let EditAction::Skin { object, .. } = editor.action else {
            return;
        };
        let Some(text) = skin.objects_of::<SkinText>().nth(object) else {
            return;
        };
        let (area, color) = (text.input_bounds(), text.placement().color);
        let size = (area.height.round() as i32).max(1);
        let system = main.fonts.system(&main.config.systemfontpath, size);
        let layout = |value: &str| {
            let layout = text.input_layout(value);
            layout.unwrap_or_else(|| {
                let layout = system.as_ref().map(|font| font.layout(value));
                layout.unwrap_or_default()
            })
        };
        let renderer = &mut self.renderer;
        let caret = editor.field.draw(renderer, area, text.align, color, layout);
        self.ime.place(self.renderer.window_area(caret));
    }

    fn draw_search(&mut self, main: &MainContext) {
        if self.editor.is_none() || self.edited_object().is_some() {
            return;
        }
        let (w, h) = (self.renderer.size.0 as f32, self.renderer.size.1 as f32);
        self.renderer.fill(
            Rectangle::new(w * 0.15, h * 0.38, w * 0.7, h * 0.24),
            Color::new(0.12, 0.18, 0.26, 0.98),
        );
        self.draw_text(main, "Search songs", w * 0.19, h * 0.58, 24, Color::WHITE);
        let hint = "Enter to confirm / Escape to cancel";
        self.draw_text(main, hint, w * 0.19, h * 0.43, 16, Color::GRAY);
        let area = Rectangle::new(w * 0.19, h * 0.51 - SEARCH_FONT as f32, w * 0.62, 20.0);
        let Some(font) = main.fonts.system(&main.config.systemfontpath, SEARCH_FONT) else {
            return;
        };
        if let Some(editor) = &mut self.editor {
            let (renderer, align) = (&mut self.renderer, TextAlign::Left);
            let layout = |text: &str| font.layout(text);
            let field = &mut editor.field;
            let caret = field.draw(renderer, area, align, Color::WHITE, layout);
            self.ime.place(self.renderer.window_area(caret));
        }
    }

    /// The skin of another screen does not know the adjusted offsets, and another screen shows
    /// another chart.
    fn cancel_panels(&mut self, main: &mut MainContext) {
        if let Some(panel) = self.panel.take() {
            panel.close(main, None, false);
        }
        if let Some(review) = self.review.take() {
            review.close(main);
        }
    }

    /// Opens, closes or draws the panel for adjusting the skin.
    fn update_panel(&mut self, main: &mut MainContext, screen: &mut dyn Screen) {
        let is_toggled = main.input.shortcuts.take(KeyboardShortcut::AdjustSkin);
        let Some(skin) = &mut self.skin else {
            return;
        };
        match self.panel.take() {
            Some(panel) if is_toggled => panel.close(main, Some(skin), false),
            Some(panel) => self.panel = panel.frame(main, screen, skin, &mut self.renderer),
            None if is_toggled && self.editor.is_none() && self.review.is_none() => {
                self.panel = SkinPanel::open(main, &*screen, skin);
            }
            None => {}
        }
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
            let post = discord_webhook::Post::capture(StateRef { main, screen });
            if let Ok(path) = screen_shot::save(Path::new(screen_shot::DIRECTORY), &name, &image) {
                main.show_message(
                    format!("Screenshot: {}", path.display()),
                    2500,
                    Color::WHITE,
                    MessageScope::Everywhere,
                );
                self.screenshot_taken = true;
                if main.config.set_clipboard_screenshot {
                    // The desktop helper takes a moment; the game goes on.
                    let path = path.clone();
                    std::thread::spawn(move || desktop_actions::copy_image(&path));
                }
                if let Some(post) = post {
                    post.send(path);
                }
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
}

impl Host for NativeHost<'_> {
    fn load_skin(&mut self, main: &mut MainContext, screen: &mut dyn Screen, kind: SkinType) {
        self.close_editor(main, false);
        self.cancel_panels(main);
        self.skin = skin_loader::load_for(main, &*screen, kind);
        if let Some(skin) = &mut self.skin {
            skin_loader::start(skin, main, screen);
        }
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
            self.close_editor(main, false);
            self.cancel_panels(main);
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
        self.apply_edit(main, screen);
        if !screen.draws_skin(main) {
            self.clicks.clear();
            self.drag = false;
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
                if self.is_blocking_input() {
                    continue;
                }
                let (x, y) = self.renderer.logical_mouse(x, y);
                if self.click_editor(main, screen, &mut skin, button, (x, y)) {
                    continue;
                }
                let editable = if button == 0 {
                    skin.objects_of::<SkinText>()
                        .enumerate()
                        .find(|(_, text)| {
                            text.is_editable
                                && text.writer.is_some()
                                && text.input_bounds().contains(x as f32, y as f32)
                        })
                        .and_then(|(object, text)| {
                            let writer = text.writer.clone()?;
                            Some((text.text().to_owned(), EditAction::Skin { object, writer }))
                        })
                } else {
                    None
                };
                if let Some((text, action)) = editable {
                    self.open_editor(main, &text, action);
                } else {
                    skin.mouse_pressed(&mut StateMut { main, screen }, button as i32, x, y);
                }
            }
            if let Some(editor) = &mut self.editor {
                if !self.mouse_buttons[0] {
                    editor.field.release();
                } else if self.drag {
                    editor.field.drag(main.mouse.0 as f32);
                }
            } else if self.drag && !self.is_blocking_input() {
                let (x, y) = main.mouse;
                skin.mouse_dragged(&mut StateMut { main, screen }, 0, x, y);
            }
            self.drag = false;
            let edited = self.edited_object();
            for (index, text) in skin.objects_of::<SkinText>().enumerate() {
                text.is_being_edited = edited == Some(index);
            }
            skin.draw(&mut self.renderer, &mut StateMut { main, screen });
            self.draw_skin_editor(main, &mut skin);
            self.skin = Some(skin);
            self.renderer.transform(0.0, 0.0, 1.0, 1.0);
        } else if screen.kind() != MainStateType::Config {
            self.draw_text(
                main,
                "Skin unavailable",
                30.0,
                self.renderer.size.1 as f32 - 30.0,
                24,
                Color::WHITE,
            );
        }
        screen.draw_fallback(main, &mut self.renderer);
        self.update_panel(main, screen);
        if let Some(review) = self.review.take() {
            self.review = review.frame(main, &mut self.renderer);
        }
        self.draw_search(main);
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

    fn is_blocking_input(&self) -> bool {
        self.panel.is_some() || self.review.is_some()
    }

    fn open_review(&mut self, main: &mut MainContext, editor: ReviewEditor) {
        self.review = Some(ReviewPanel::open(main, editor));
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
            Request::OpenSearchInput => self.open_editor(main, "", EditAction::Search),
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
    main.fonts = Fonts::with_system_hangul();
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
    let ime = Ime::new(video, renderer.canvas.window());
    let host = NativeHost {
        renderer,
        ime,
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
        panel: None,
        review: None,
    };
    let mut controller = MainController::new(main, host, bars, &launch);
    controller.config_screens = vec![
        Box::new(KeyConfiguration::new()),
        Box::new(SkinConfiguration::new()),
    ];
    let can_move_cursor = video.current_video_driver() != "wayland";
    let mut input = Input::new(sdl.joystick()?, can_move_cursor);
    let mouse = sdl.mouse();
    let mut mouse_moved = Instant::now();
    let mut events = sdl.event_pump()?;
    let timer = sdl.timer()?;
    let start = Instant::now();
    let start_millis = controller.main.now;
    let mut fps_start = start;
    let mut fps_frames = 0;
    let mut frames = 0;
    let mut result_frames = 0;
    let mut is_loaded = true;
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
        controller.host.finish_events(&mut controller.main);
        let window = controller.host.renderer.canvas.window();
        input.end_frame(&mut controller.main, window, &mouse);
        let devices = &controller.main.devices;
        let is_playing = controller.current_kind() == Some(MainStateType::Play);
        if !is_playing || devices.is_overlay || devices.cursor_delta != (0, 0) {
            mouse_moved = Instant::now();
        }
        let shows_cursor = mouse_moved.elapsed() <= CURSOR_TIME;
        if mouse.is_cursor_showing() != shows_cursor {
            mouse.show_cursor(shows_cursor);
        }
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
                if controller.host.review.is_some() {
                    result_frames += 1;
                } else {
                    // The reactions can be opened once the score is sent.
                    controller.main.request(Request::OpenReviewReactions);
                }
            }
            if result_frames >= 12 || start.elapsed() >= Duration::from_secs(20) {
                break;
            }
        } else if smoke && frames % SMOKE_FRAMES == 0 {
            // Without a chart, the smoke test visits the menu and the settings.
            let shown = controller.current_kind();
            let expected = SMOKE_SCREENS[frames / SMOKE_FRAMES - 1];
            is_loaded &= controller.host.skin.is_some() && shown == Some(expected);
            match SMOKE_SCREENS.get(frames / SMOKE_FRAMES) {
                Some(&next) => controller.change_state(next),
                None => break,
            }
        }
        let fps = controller.main.config.max_frame_per_second;
        if fps > 0 {
            let period = Duration::from_secs_f64(1.0 / fps as f64);
            if let Some(remaining) = period.checked_sub(frame_start.elapsed()) {
                std::thread::sleep(remaining);
            }
        }
    }
    is_loaded &= controller.host.skin.is_some();
    controller.close();
    native_audio.close();
    if smoke && !is_loaded {
        return Err("Native smoke test: a screen or its skin did not load".to_owned());
    }
    if smoke_chart && result_frames == 0 {
        return Err(
            "Native smoke test: the chart did not reach the reactions of the result screen"
                .to_owned(),
        );
    }
    if smoke {
        println!("Native smoke test passed ({frames} frames)");
    }
    Ok(())
}

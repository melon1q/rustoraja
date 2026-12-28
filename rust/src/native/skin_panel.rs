//! The panel for adjusting the skin during a play: draws a [`SkinAdjustment`] and takes the mouse.

use beatoraja::MainContext;
use beatoraja::input::keyboard::keys;
use beatoraja::main_state::Screen;
use beatoraja::play::skin_adjustment::{AXES, SkinAdjustment};
use beatoraja::skin::Skin;
use sdl2::event::Event;
use sdl2::mouse::MouseButton;

use super::launcher::ui::{Input, State, Ui, WARNING, area};
use super::render::Renderer;

const BACKGROUND: u32 = 0x182126;
const TEXT: u32 = 0xffffff;
const FONT: i32 = 15;
const MARGIN: f32 = 12.0;
const WIDTH: f32 = 294.0;
/// The space above, below and between the parts of the panel
const PADDING: f32 = 12.0;
const GAP: f32 = 6.0;
const STEP: f32 = 24.0;
const BUTTON: f32 = 28.0;
const MAX_SETTINGS: f32 = 380.0;
const MIN_SETTINGS: f32 = 30.0;

enum Command {
    Skin(i32),
    Offset(usize, usize, i32),
    Choice(usize, i32),
    Preview,
    Close { saves: bool },
}

pub struct SkinPanel {
    adjustment: SkinAdjustment,
    state: State,
    /// In the logical coordinates of the game
    mouse: (i32, i32),
    held: bool,
    pressed: bool,
    released: bool,
    wheel: f32,
    /// The height of all settings in the last frame
    content: f32,
}

/// `<` or `-`, a value, and `>` or `+`
fn stepper(ui: &mut Ui<'_, '_>, label: &str, value: &str, signs: [&str; 2]) -> i32 {
    let row = ui.block(STEP);
    let label_width = 88.0;
    ui.fit_text(area(row.x, row.y, label_width, STEP), label, FONT, TEXT);
    step_buttons(ui, row.x + label_width + GAP, row, value, signs)
}

fn step_buttons(
    ui: &mut Ui<'_, '_>,
    left: f32,
    row: super::launcher::ui::Area,
    value: &str,
    signs: [&str; 2],
) -> i32 {
    let right = row.x + row.w - STEP;
    let mut step = 0;
    if ui.button_at(area(left, row.y, STEP, STEP), signs[0], false) {
        step = -1;
    }
    let text = left + STEP + GAP;
    ui.fit_text(
        area(text, row.y, right - GAP - text, STEP),
        value,
        FONT,
        TEXT,
    );
    if ui.button_at(area(right, row.y, STEP, STEP), signs[1], false) {
        step = 1;
    }
    step
}

impl SkinPanel {
    pub fn open(main: &mut MainContext, screen: &dyn Screen, skin: &Skin) -> Option<Self> {
        let adjustment = SkinAdjustment::open(main, screen, skin)?;
        Some(Self {
            adjustment,
            state: State::default(),
            mouse: (-1, -1),
            held: false,
            pressed: false,
            released: false,
            wheel: 0.0,
            content: MAX_SETTINGS,
        })
    }

    pub fn event(&mut self, event: &Event) {
        match event {
            Event::MouseMotion { x, y, .. } => self.mouse = (*x, *y),
            Event::MouseButtonDown {
                mouse_btn: MouseButton::Left,
                x,
                y,
                ..
            } => {
                self.mouse = (*x, *y);
                self.held = true;
                self.pressed = true;
            }
            Event::MouseButtonUp {
                mouse_btn: MouseButton::Left,
                ..
            } => {
                self.held = false;
                self.released = true;
            }
            Event::MouseWheel { precise_y, .. } => self.wheel += precise_y,
            _ => {}
        }
    }

    /// Closes the panel. Without `saves`, the skin looks as before.
    pub fn close(self, main: &mut MainContext, skin: Option<&mut Skin>, saves: bool) {
        self.adjustment.finish(main, skin, saves);
    }

    /// Draws the panel and does what was clicked. Returns `None` if that closed it.
    pub fn frame(
        mut self,
        main: &mut MainContext,
        screen: &mut dyn Screen,
        skin: &mut Skin,
        renderer: &mut Renderer<'_>,
    ) -> Option<Self> {
        if main.devices.just_pressed_keys.contains(&keys::ESCAPE) {
            self.close(main, Some(skin), false);
            return None;
        }
        match self.draw(main, renderer) {
            Some(Command::Skin(step)) => self.adjustment.step_skin(main, step),
            Some(Command::Offset(index, axis, step)) => {
                self.adjustment.change_offset(main, skin, index, axis, step);
            }
            Some(Command::Choice(index, step)) => self.adjustment.step_choice(index, step),
            Some(Command::Preview) => {
                if self.adjustment.preview(main, screen, skin) {
                    return None;
                }
            }
            Some(Command::Close { saves }) => {
                self.close(main, Some(skin), saves);
                return None;
            }
            None => {}
        }
        Some(self)
    }

    /// The panel keeps its size in window pixels, whatever the resolution of the skin.
    fn draw(&mut self, main: &MainContext, renderer: &mut Renderer<'_>) -> Option<Command> {
        let game = renderer.size;
        let window = renderer.canvas.window().size();
        if window.0 == 0 || window.1 == 0 {
            return None;
        }
        let input = Input {
            mouse: to_window(self.mouse, game, window),
            held: self.held,
            pressed: std::mem::take(&mut self.pressed),
            released: std::mem::take(&mut self.released),
            wheel: std::mem::take(&mut self.wheel),
            ..Input::default()
        };
        if let Err(error) = renderer.resize_logical(window) {
            log::warn!("The skin panel cannot be drawn: {error}");
            return None;
        }
        let path = &main.config.systemfontpath;
        let mut ui = Ui::new(renderer, &main.fonts, path, &mut self.state, input);
        let size = (window.0 as f32, window.1 as f32);
        let command = widgets(&mut ui, &self.adjustment, &mut self.content, size);
        ui.finish();
        if let Err(error) = renderer.resize_logical(game) {
            log::error!("The size of the game cannot be restored: {error}");
        }
        command
    }
}

/// SDL gives mouse positions in the logical coordinates of the game, which fills the window except
/// for bars at two sides.
fn to_window((x, y): (i32, i32), game: (u32, u32), window: (u32, u32)) -> (f32, f32) {
    let (width, height) = (game.0 as f32, game.1 as f32);
    let (window_width, window_height) = (window.0 as f32, window.1 as f32);
    let scale = (window_width / width).min(window_height / height);
    (
        x as f32 * scale + (window_width - width * scale) / 2.0,
        y as f32 * scale + (window_height - height * scale) / 2.0,
    )
}

fn widgets(
    ui: &mut Ui<'_, '_>,
    adjustment: &SkinAdjustment,
    content: &mut f32,
    (width, height): (f32, f32),
) -> Option<Command> {
    let mut command = None;
    let has_settings = adjustment.is_current_skin() && *content > 0.0;
    let mut fixed = 2.0 * PADDING + BUTTON;
    if adjustment.can_preview {
        // The skin above the settings, and the button and the status below
        fixed += STEP + GAP + BUTTON + GAP + 20.0 + GAP;
    }
    let mut settings = 0.0;
    if has_settings {
        let room = height - 2.0 * MARGIN - fixed - GAP;
        settings = content.min(MAX_SETTINGS).min(room.max(MIN_SETTINGS));
        fixed += GAP;
    }
    let left = (width - MARGIN - WIDTH).max(0.0);
    ui.rect(area(left, MARGIN, WIDTH, fixed + settings), BACKGROUND);
    let inner = area(
        left + PADDING,
        MARGIN + PADDING,
        WIDTH - 2.0 * PADDING,
        STEP,
    );
    let mut y = inner.y;
    if adjustment.can_preview {
        let name = adjustment.skin_name();
        match step_buttons(ui, inner.x, inner, &name, ["<", ">"]) {
            0 => {}
            step => command = Some(Command::Skin(step)),
        }
        y += STEP + GAP;
    }
    if has_settings && y < height && left < width {
        let page = area(inner.x, y, inner.w, settings);
        ui.begin_page("skin adjustment", page);
        command = rows(ui, adjustment).or(command);
        *content = ui.end_page();
        y += settings + GAP;
    }
    ui.scope = "skin adjustment buttons".into();
    let center = |width: f32| inner.x + (inner.w - width) / 2.0;
    if adjustment.can_preview {
        if ui.button_at(
            area(center(180.0), y, 180.0, BUTTON),
            "Apply & Preview",
            false,
        ) {
            command = Some(Command::Preview);
        }
        y += BUTTON + GAP;
        ui.fit_text(
            area(inner.x, y, inner.w, 20.0),
            adjustment.status,
            FONT,
            WARNING,
        );
        y += 20.0 + GAP;
    }
    let half = inner.w / 2.0;
    let x = inner.x + (half - 88.0) / 2.0;
    if ui.button_at(area(x, y, 88.0, BUTTON), "Cancel", false) {
        command = Some(Command::Close { saves: false });
    }
    ui.enabled = adjustment.is_current_skin();
    if ui.button_at(area(x + half, y, 88.0, BUTTON), "Save", false) {
        command = Some(Command::Close { saves: true });
    }
    ui.enabled = true;
    command
}

fn rows(ui: &mut Ui<'_, '_>, adjustment: &SkinAdjustment) -> Option<Command> {
    let mut command = None;
    if adjustment.has_legacy_adjustment {
        let text =
            "Legacy note adjustment was not applied.\nOriginal values are kept in the config.";
        ui.note(text, WARNING);
    }
    for (index, offset) in adjustment.offsets.iter().enumerate() {
        if offset.axes().next().is_none() {
            continue;
        }
        let row = ui.block(STEP);
        ui.fit_text(row, &offset.name, FONT, TEXT);
        for (axis, value) in offset.axes() {
            match stepper(ui, AXES[axis], &value.to_string(), ["-", "+"]) {
                0 => {}
                step => command = Some(Command::Offset(index, axis, step)),
            }
        }
    }
    if !adjustment.choices.is_empty() {
        let row = ui.block(STEP);
        ui.fit_text(row, "Skin settings (next launch)", FONT, TEXT);
    }
    for (index, choice) in adjustment.choices.iter().enumerate() {
        match stepper(ui, &choice.name, choice.value(), ["<", ">"]) {
            0 => {}
            step => command = Some(Command::Choice(index, step)),
        }
    }
    command
}

#[cfg(test)]
mod tests {
    use super::to_window;

    #[test]
    fn mouse_positions_skip_the_bars_beside_the_game() {
        let game = (1920, 1080);
        assert_eq!(to_window((1920, 0), game, (1280, 720)), (1280.0, 0.0));
        assert_eq!(to_window((0, 1080), game, (960, 740)), (0.0, 640.0));
    }
}

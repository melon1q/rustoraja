//! A panel above the game. It keeps its size in window pixels, whatever the resolution of the skin.

use beatoraja::MainContext;
use sdl2::event::Event;
use sdl2::mouse::MouseButton;

use super::display_scale::{display_scale, fitting_scale, scaled};
use super::launcher::ui::{Input, State, Ui};
use super::render::Renderer;

/// The mouse and the widgets of a panel
pub struct Panel {
    state: State,
    /// In the logical coordinates of the game
    mouse: (i32, i32),
    held: bool,
    pressed: bool,
    released: bool,
    wheel: f32,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            state: State::default(),
            mouse: (-1, -1),
            held: false,
            pressed: false,
            released: false,
            wheel: 0.0,
        }
    }
}

/// What the panels need at least, which a small window has only without the scale
const ROOM: (u32, u32) = (960, 540);

impl Panel {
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

    /// `widgets` gets the size of the window in units that grow with the scale of the display. Returns `None` if nothing can be drawn.
    pub fn draw<T>(
        &mut self,
        main: &MainContext,
        renderer: &mut Renderer<'_>,
        widgets: impl FnOnce(&mut Ui<'_, '_>, (f32, f32)) -> T,
    ) -> Option<T> {
        let game = renderer.size;
        let window = renderer.canvas.window();
        let (size, display) = (window.size(), window.display_index().unwrap_or(0));
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let scale = display_scale(window.subsystem(), display);
        let window = scaled(size, 1.0 / fitting_scale(scale, ROOM, size));
        let input = Input {
            mouse: to_window(self.mouse, game, window),
            held: self.held,
            pressed: std::mem::take(&mut self.pressed),
            released: std::mem::take(&mut self.released),
            wheel: std::mem::take(&mut self.wheel),
            ..Input::default()
        };
        if let Err(error) = renderer.resize_logical(window) {
            log::warn!("The panel cannot be drawn: {error}");
            return None;
        }
        let path = &main.config.systemfontpath;
        let mut ui = Ui::new(renderer, &main.fonts, path, &mut self.state, input);
        let result = widgets(&mut ui, (window.0 as f32, window.1 as f32));
        ui.finish();
        if let Err(error) = renderer.resize_logical(game) {
            log::error!("The size of the game cannot be restored: {error}");
        }
        Some(result)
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

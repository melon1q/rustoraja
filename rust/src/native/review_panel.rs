//! The panel for the reactions to a chart: draws a [`ReviewEditor`] and takes the mouse.

use beatoraja::MainContext;
use beatoraja::input::keyboard::keys;
use beatoraja::ir::review_editor::{REACTIONS, ReviewEditor};
use sdl2::event::Event;

use super::launcher::ui::{Area, Ui, area};
use super::panel::Panel;
use super::render::Renderer;

const BACKGROUND: u32 = 0x0c0e11;
const TEXT: u32 = 0xffffff;
const WIDTH: f32 = 564.0;
const BUTTON: f32 = 46.0;
const GAP: f32 = 14.0;
/// The room for the scroll bar, which the widgets of a page leave free
const BAR: f32 = 16.0;

enum Command {
    Toggle(usize),
    Refresh,
    Close,
}

pub struct ReviewPanel {
    editor: ReviewEditor,
    panel: Panel,
    /// The height of everything in the last frame
    content: f32,
}

impl ReviewPanel {
    pub fn open(main: &mut MainContext, editor: ReviewEditor) -> Self {
        main.hold_input(true);
        Self {
            editor,
            panel: Panel::default(),
            content: 0.0,
        }
    }

    pub fn event(&mut self, event: &Event) {
        self.panel.event(event);
    }

    /// Closes the panel. A change that was already sent is not taken back.
    pub fn close(self, main: &mut MainContext) {
        main.hold_input(false);
    }

    /// Draws the panel and does what was clicked. Returns `None` if that closed it.
    pub fn frame(mut self, main: &mut MainContext, renderer: &mut Renderer<'_>) -> Option<Self> {
        if main.devices.just_pressed_keys.contains(&keys::ESCAPE) {
            self.close(main);
            return None;
        }
        self.editor.update();
        let (editor, content) = (&self.editor, &mut self.content);
        let command = self.panel.draw(main, renderer, |ui, size| {
            widgets(ui, editor, content, size)
        });
        match command.flatten() {
            Some(Command::Toggle(reaction)) => self.editor.toggle(reaction),
            Some(Command::Refresh) => self.editor.refresh(),
            Some(Command::Close) => {
                self.close(main);
                return None;
            }
            None => {}
        }
        Some(self)
    }
}

/// Splits a row in two.
fn halves(row: Area) -> [Area; 2] {
    let width = (row.w - GAP) / 2.0;
    [0.0, width + GAP].map(|x| area(row.x + x, row.y, width, row.h))
}

fn widgets(
    ui: &mut Ui<'_, '_>,
    editor: &ReviewEditor,
    content: &mut f32,
    (width, height): (f32, f32),
) -> Option<Command> {
    let mut command = None;
    ui.rect(area(0.0, 0.0, width, height), BACKGROUND);
    let page_width = (WIDTH + BAR).min(width);
    let left = (width - page_width) / 2.0;
    let top = ((height - *content) / 2.0).max(0.0).floor();
    ui.begin_page("reactions", area(left, top, page_width, height - top));
    ui.title("ここが好き");
    ui.note(&editor.title, TEXT);
    ui.enabled = editor.can_change();
    for (row, labels) in REACTIONS.chunks(2).enumerate() {
        let places = halves(ui.block(BUTTON));
        for (column, (label, place)) in labels.iter().zip(places).enumerate() {
            let reaction = row * 2 + column;
            let is_selected = editor.is_selected(reaction);
            let mark = if is_selected { "●" } else { "○" };
            if ui.button_at(place, &format!("{mark} {label}"), is_selected) {
                command = Some(Command::Toggle(reaction));
            }
        }
    }
    ui.enabled = true;
    ui.note(&editor.status, TEXT);
    let [refresh, close] = halves(ui.block(BUTTON));
    ui.enabled = editor.can_refresh();
    if ui.button_at(refresh, "再取得", false) {
        command = Some(Command::Refresh);
    }
    ui.enabled = true;
    if ui.button_at(close, "閉じる", false) {
        command = Some(Command::Close);
    }
    *content = ui.end_page();
    command
}

//! Immediate-mode widgets: every frame draws the whole window, and each widget edits its value in
//! place. What lasts longer than a frame (focus, open lists, scroll positions) is kept in [`State`].

use std::collections::{BTreeSet, HashMap};
use std::ops::{Range, RangeInclusive};
use std::time::{Duration, Instant};

use beatoraja::graphics::{Color, Rectangle};
use beatoraja::skin::object::Canvas;
use beatoraja::skin::text::{Fonts, SystemFont};

use crate::native::render::Renderer;

const TEXT: u32 = 0xe4eaf0;
const LABEL: u32 = 0xc2ccd6;
const DIM: u32 = 0x64727f;
pub const NOTE: u32 = 0x90a8ba;
pub const WARNING: u32 = 0xf0b45c;
const FIELD: u32 = 0x192733;
const BUTTON: u32 = 0x273644;
const HOVER: u32 = 0x3b4a5b;
const ACCENT: u32 = 0x2486ac;

const ROW: f32 = 38.0;
const CONTROL: f32 = 32.0;
const LIST_ROW: f32 = 26.0;
const COLUMN_GAP: f32 = 24.0;
const FONT: i32 = 15;
const POPUP_ROWS: usize = 12;
/// How long a button is held before it repeats, and the time between repeats
const REPEAT_DELAY: Duration = Duration::from_millis(400);
const REPEAT: Duration = Duration::from_millis(40);

fn color(value: u32) -> Color {
    let channel = |shift: u32| ((value >> shift) & 255) as f32 / 255.0;
    Color::new(channel(16), channel(8), channel(0), 1.0)
}

/// A rectangle whose origin is the top left corner of the window
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn area(x: f32, y: f32, w: f32, h: f32) -> Area {
    Area { x, y, w, h }
}

impl Area {
    fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn intersects(&self, other: &Self) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }

    fn inset(self, x: f32, y: f32) -> Self {
        area(self.x + x, self.y + y, self.w - 2.0 * x, self.h - 2.0 * y)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Text(String),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Enter,
    Escape,
    SelectAll,
    Copy,
}

/// What happened since the previous frame
#[derive(Default)]
pub struct Input {
    pub mouse: (f32, f32),
    pub pressed: bool,
    pub released: bool,
    pub held: bool,
    pub double: bool,
    pub wheel: f32,
    pub shift: bool,
    pub ctrl: bool,
    pub keys: Vec<Key>,
}

impl Input {
    /// Input for something behind an open dialog
    fn nothing() -> Self {
        Self {
            mouse: (-1.0, -1.0),
            ..Self::default()
        }
    }
}

/// The text field being edited
struct Edit {
    id: String,
    text: String,
    /// In characters
    caret: usize,
    is_all_selected: bool,
}

struct Popup {
    id: String,
    anchor: Area,
    items: Vec<String>,
    current: Option<usize>,
    first: usize,
}

struct RowDrag {
    list: String,
    row: usize,
    start: (f32, f32),
    is_moving: bool,
    /// Whether the row was already selected, so that several rows can be dragged
    was_selected: bool,
}

#[derive(Default)]
pub struct State {
    edit: Option<Edit>,
    popup: Option<Popup>,
    picked: Option<(String, usize)>,
    scroll: HashMap<String, f32>,
    /// The slider or scroll bar being dragged
    drag: Option<String>,
    row_drag: Option<RowDrag>,
    repeat: Option<(String, Instant)>,
    /// Text to put on the clipboard
    pub copied: Option<String>,
}

impl State {
    pub fn focus(&mut self, id: &str, text: &str) {
        self.edit = Some(Edit {
            id: id.into(),
            text: text.into(),
            caret: text.chars().count(),
            is_all_selected: true,
        });
    }
}

/// The selected rows of a list
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub rows: BTreeSet<usize>,
    anchor: usize,
}

impl Selection {
    pub fn first(&self) -> Option<usize> {
        self.rows.first().copied()
    }

    pub fn set(&mut self, row: usize) {
        self.set_range(row..row + 1);
    }

    pub fn set_range(&mut self, rows: Range<usize>) {
        self.anchor = rows.start;
        self.rows = rows.collect();
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.anchor = 0;
    }

    fn click(&mut self, row: usize, input: &Input) {
        if input.shift {
            self.rows = (self.anchor.min(row)..=self.anchor.max(row)).collect();
        } else if input.ctrl {
            if !self.rows.remove(&row) {
                self.rows.insert(row);
            }
            self.anchor = row;
        } else {
            self.set(row);
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum ListEvent {
    /// A row was double-clicked.
    Open(usize),
    /// The dragged rows of the list `from` were dropped before the row `index`.
    Dropped { from: String, index: usize },
}

/// How to show a list
pub struct List<'a> {
    pub id: &'a str,
    /// Titles and widths, as shares of the list. Without titles there is no header.
    pub columns: &'a [(&'a str, f32)],
    pub rows: usize,
    pub is_multiple: bool,
    /// The lists whose rows can be dropped here
    pub accepts: &'a [&'a str],
}

#[derive(Clone, Copy)]
struct Cursor {
    left: f32,
    width: f32,
    y: f32,
    columns: usize,
    column: usize,
    /// The share of a cell taken by the label
    label: f32,
}

struct ScreenFont {
    font: SystemFont,
    density: f32,
}

impl ScreenFont {
    fn width(&self, text: &str) -> f32 {
        self.font.layout(text).width / self.density
    }
}

/// A closed dialog restores this.
pub struct Outer(Cursor);

pub struct Ui<'a, 'b> {
    renderer: &'a mut Renderer<'b>,
    fonts: &'a Fonts,
    font_path: &'a str,
    state: &'a mut State,
    pub input: Input,
    /// The mouse over an open list; the widgets below do not see it.
    popup_mouse: (f32, f32),
    /// The mouse button went down, and no text field was there.
    leaves_field: bool,
    tooltip: Option<String>,
    clips: Vec<Area>,
    cursor: Cursor,
    /// The last cell, for [`Ui::tip`]
    cell: Area,
    page: Option<(String, Area, f32)>,
    /// Widgets of different parts with the same label need different scopes.
    pub scope: String,
    pub enabled: bool,
}

/// Breaks lines between words, and words that do not fit into a line, such as Japanese sentences,
/// anywhere.
fn wrap(text: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            let next = format!("{line}{word}");
            if fits(next.trim_end()) {
                line = next;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if fits(word.trim_end()) {
                line = word.into();
                continue;
            }
            for character in word.chars() {
                line.push(character);
                if !fits(line.trim_end()) && line.chars().count() > 1 {
                    line.pop();
                    lines.push(std::mem::replace(&mut line, character.into()));
                }
            }
        }
        lines.push(line);
    }
    for line in &mut lines {
        line.truncate(line.trim_end().len());
    }
    lines
}

impl<'a, 'b> Ui<'a, 'b> {
    pub fn new(
        renderer: &'a mut Renderer<'b>,
        fonts: &'a Fonts,
        font_path: &'a str,
        state: &'a mut State,
        mut input: Input,
    ) -> Self {
        let popup_mouse = input.mouse;
        state.picked = None;
        let size = (renderer.size.0 as f32, renderer.size.1 as f32);
        if let Some(popup) = &mut state.popup {
            let rows = popup.items.len().min(POPUP_ROWS);
            let last = popup.items.len() - rows;
            let first = popup.first as f32 - input.wheel * 3.0;
            popup.first = first.clamp(0.0, last as f32) as usize;
            let list = popup_area(popup, size);
            let closes = input.pressed || input.keys.contains(&Key::Escape);
            if input.pressed && list.contains(input.mouse) {
                let row = popup.first + ((input.mouse.1 - list.y) / LIST_ROW) as usize;
                state.picked = Some((popup.id.clone(), row.min(popup.items.len() - 1)));
            }
            if closes {
                state.popup = None;
            }
            input = Input::nothing();
        }
        if !input.held {
            state.drag = None;
            state.repeat = None;
        }
        Self {
            leaves_field: input.pressed,
            renderer,
            fonts,
            font_path,
            state,
            input,
            popup_mouse,
            tooltip: None,
            clips: Vec::new(),
            cursor: Cursor {
                left: 0.0,
                width: size.0,
                y: 0.0,
                columns: 1,
                column: 0,
                label: 0.4,
            },
            cell: Area::default(),
            page: None,
            scope: String::new(),
            enabled: true,
        }
    }

    pub fn background(&mut self, value: u32) {
        self.renderer.begin(color(value));
    }

    /// Draws what lies above everything else.
    pub fn finish(mut self) {
        if self.leaves_field {
            self.state.edit = None;
        }
        if self.input.released {
            self.state.row_drag = None;
        }
        self.enabled = true;
        self.draw_popup();
        if let Some(text) = self.tooltip.take() {
            self.draw_tooltip(&text);
        }
    }

    fn size(&self) -> (f32, f32) {
        (self.renderer.size.0 as f32, self.renderer.size.1 as f32)
    }

    pub fn focus(&mut self, id: &str, text: &str) {
        let id = self.id(id);
        self.state.focus(&id, text);
        self.leaves_field = false;
    }

    /// Takes a key that no text field wanted.
    pub fn take_key(&mut self, key: &Key) -> bool {
        let index = self.input.keys.iter().position(|other| other == key);
        index.map(|index| self.input.keys.remove(index)).is_some()
    }

    // Input below dialogs

    /// Hides the input from what is drawn until [`Self::resume`].
    pub fn suspend(&mut self) -> Input {
        std::mem::replace(&mut self.input, Input::nothing())
    }

    pub fn resume(&mut self, input: Input) {
        self.input = input;
    }

    // Drawing

    fn is_visible(&self, area: &Area) -> bool {
        self.clips.last().is_none_or(|clip| clip.intersects(area))
    }

    fn rectangle(&self, area: Area) -> Rectangle {
        let y = self.renderer.size.1 as f32 - area.y - area.h;
        Rectangle::new(area.x, y, area.w, area.h)
    }

    pub fn rect(&mut self, area: Area, value: u32) {
        if self.is_visible(&area) {
            self.renderer.fill(self.rectangle(area), color(value));
        }
    }

    /// The font in the pixels of the screen, so that an enlarged window has sharp text
    fn font(&self, size: i32) -> Option<ScreenFont> {
        let density = self.renderer.density();
        let pixels = (size as f32 * density).round().max(1.0) as i32;
        let font = self.fonts.system(self.font_path, pixels)?;
        Some(ScreenFont { font, density })
    }

    fn text_width(&self, text: &str, size: i32) -> f32 {
        self.font(size).map_or(0.0, |font| font.width(text))
    }

    pub fn text(&mut self, x: f32, y: f32, text: &str, size: i32, value: u32) {
        let height = size as f32 * 1.5;
        if text.is_empty() || !self.is_visible(&area(x, y, f32::MAX / 4.0, height)) {
            return;
        }
        let top = self.renderer.size.1 as f32 - y;
        if let Some(font) = self.font(size) {
            let color = color(value);
            let draw = |canvas: &mut Renderer<'_>| font.font.draw(canvas, text, (0.0, 0.0), color);
            self.renderer.in_pixels((x, top), draw);
        }
    }

    /// Text shortened to the width of the area. Returns whether it was shortened.
    pub fn fit_text(&mut self, area: Area, text: &str, size: i32, value: u32) -> bool {
        if !self.is_visible(&area) {
            return false;
        }
        let Some(font) = self.font(size) else {
            return false;
        };
        let y = area.y + (area.h - size as f32) / 2.0;
        if font.width(text) <= area.w {
            self.text(area.x, y, text, size, value);
            return false;
        }
        let ends: Vec<_> = text.char_indices().map(|(index, _)| index).collect();
        let shortened = |end: usize| format!("{}…", &text[..end]);
        let fits = ends.partition_point(|&end| font.width(&shortened(end)) <= area.w);
        let end = ends[fits.saturating_sub(1)];
        self.text(area.x, y, &shortened(end), size, value);
        true
    }

    fn push_clip(&mut self, area: Area) -> bool {
        self.clips.push(area);
        self.renderer.push_clip(self.rectangle(area))
    }

    fn pop_clip(&mut self, is_pushed: bool) {
        self.clips.pop();
        if is_pushed {
            self.renderer.pop_clip();
        }
    }

    fn hovers(&self, area: &Area) -> bool {
        let is_shown = |clip: &Area| clip.contains(self.input.mouse);
        area.contains(self.input.mouse) && self.clips.iter().all(is_shown)
    }

    /// Whether the area was clicked. A click counts only once.
    fn clicks(&mut self, area: &Area) -> bool {
        let clicked = self.enabled && self.input.pressed && self.hovers(area);
        if clicked {
            self.input.pressed = false;
        }
        clicked
    }

    fn id(&self, name: &str) -> String {
        format!("{}/{name}", self.scope)
    }

    // Layout

    /// Starts a scrolling page.
    pub fn begin_page(&mut self, id: &str, area: Area) {
        let scroll = self.state.scroll.get(id).copied().unwrap_or(0.0);
        let is_clipped = self.push_clip(area);
        debug_assert!(is_clipped, "a page lies inside the window");
        self.cursor = Cursor {
            left: area.x,
            width: area.w - 16.0,
            y: area.y - scroll,
            columns: 1,
            column: 0,
            label: 0.4,
        };
        self.page = Some((id.into(), area, scroll));
        self.scope = id.into();
        self.enabled = true;
    }

    /// Returns the height of what was drawn on the page.
    pub fn end_page(&mut self) -> f32 {
        self.columns(1);
        self.enabled = true;
        let Some((id, area, scroll)) = self.page.take() else {
            return 0.0;
        };
        self.pop_clip(true);
        let content = self.cursor.y + scroll - area.y;
        let mut height = content;
        // Some room below the last widget, but not if everything fits
        if height > area.h {
            height += 12.0;
        }
        self.scroll_bar(&id, area, height, scroll, 60.0);
        content
    }

    /// Scrolls with the wheel and draws the bar at the right edge.
    fn scroll_bar(&mut self, id: &str, view: Area, height: f32, scroll: f32, step: f32) {
        let last = (height - view.h).max(0.0);
        let mut next = scroll;
        if last > 0.0 {
            if self.hovers(&view) && self.input.wheel != 0.0 {
                next -= self.input.wheel * step;
                self.input.wheel = 0.0;
            }
            let track = area(view.x + view.w - 8.0, view.y, 8.0, view.h);
            let bar = (view.h * view.h / height).max(24.0);
            let drag = format!("scroll {id}");
            if self.clicks(&track) {
                self.state.drag = Some(drag.clone());
            }
            let is_dragged = self.state.drag.as_ref() == Some(&drag);
            if is_dragged {
                let position = self.input.mouse.1 - view.y - bar / 2.0;
                next = position / (view.h - bar).max(1.0) * last;
            }
            next = next.clamp(0.0, last);
            self.rect(track, 0x15212c);
            let y = view.y + (view.h - bar) * next / last;
            let value = if is_dragged { ACCENT } else { HOVER };
            self.rect(area(track.x + 1.0, y, 6.0, bar), value);
        } else {
            next = 0.0;
        }
        if next != scroll {
            self.state.scroll.insert(id.into(), next);
        }
    }

    fn end_row(&mut self) {
        if self.cursor.column > 0 {
            self.cursor.column = 0;
            self.cursor.y += ROW;
        }
    }

    /// How many widgets are next to each other from here on
    pub fn columns(&mut self, columns: usize) {
        self.end_row();
        self.cursor.columns = columns;
        self.cursor.label = if columns == 1 { 0.4 } else { 0.5 };
    }

    pub fn space(&mut self, height: f32) {
        self.end_row();
        self.cursor.y += height;
    }

    fn next_cell(&mut self) -> Area {
        let cursor = &mut self.cursor;
        let gaps = COLUMN_GAP * (cursor.columns - 1) as f32;
        let width = (cursor.width - gaps) / cursor.columns as f32;
        let x = cursor.left + cursor.column as f32 * (width + COLUMN_GAP);
        self.cell = area(x, cursor.y, width, ROW);
        cursor.column += 1;
        if cursor.column == cursor.columns {
            cursor.column = 0;
            cursor.y += ROW;
        }
        self.cell
    }

    /// An area over the full width
    pub fn block(&mut self, height: f32) -> Area {
        self.end_row();
        let cursor = &mut self.cursor;
        self.cell = area(cursor.left, cursor.y, cursor.width, height);
        cursor.y += height + 6.0;
        self.cell
    }

    /// Draws the label of a new cell and returns the area of its control.
    fn labeled(&mut self, label: &str) -> Area {
        let cell = self.next_cell();
        if label.is_empty() {
            return area(cell.x, cell.y + 3.0, cell.w, CONTROL);
        }
        let split = (cell.w * self.cursor.label).floor();
        let value = if self.enabled { LABEL } else { DIM };
        let place = area(cell.x, cell.y + 3.0, split - 10.0, CONTROL);
        if self.fit_text(place, label, FONT, value) && self.hovers(&place) {
            self.tooltip = Some(label.into());
        }
        area(cell.x + split, cell.y + 3.0, cell.w - split, CONTROL)
    }

    /// Explains the last widget while the mouse is over it.
    pub fn tip(&mut self, text: &str) {
        if self.hovers(&self.cell.clone()) {
            self.tooltip = Some(text.into());
        }
    }

    // Widgets

    pub fn title(&mut self, text: &str) {
        let place = self.block(38.0);
        self.fit_text(place, text, 25, 0xf3f6fa);
    }

    pub fn heading(&mut self, text: &str) {
        self.space(10.0);
        let place = self.block(30.0);
        self.fit_text(area(place.x, place.y, place.w, 24.0), text, 18, 0x77cdec);
        self.rect(area(place.x, place.y + 28.0, place.w, 1.0), 0x334655);
    }

    /// Text over the full width, on as many lines as needed
    pub fn note(&mut self, text: &str, value: u32) {
        self.end_row();
        self.cursor.y += 4.0;
        let width = self.cursor.width;
        for line in wrap(text, |line| self.text_width(line, FONT) <= width) {
            let place = self.block(16.0);
            self.fit_text(place, &line, FONT, value);
        }
        self.cursor.y += 4.0;
    }

    /// A value that cannot be changed
    pub fn show(&mut self, label: &str, value: &str) {
        let place = self.labeled(label);
        if self.fit_text(place, value, FONT, TEXT) {
            self.tip(value);
        }
    }

    pub fn button_at(&mut self, place: Area, label: &str, is_active: bool) -> bool {
        let hover = self.enabled && self.hovers(&place);
        let value = match (is_active, hover) {
            (true, true) => 0x39a9d0,
            (true, false) => ACCENT,
            (false, true) => HOVER,
            (false, false) => BUTTON,
        };
        let is_drawn = self.enabled || !is_active;
        self.rect(place, if is_drawn { value } else { BUTTON });
        let width = self.text_width(label, FONT).min(place.w - 12.0);
        let text = area(
            place.x + (place.w - width) / 2.0,
            place.y,
            width + 1.0,
            place.h,
        );
        let value = if self.enabled { 0xf3f6fa } else { DIM };
        if self.fit_text(text, label, FONT, value) && self.hovers(&place) {
            self.tooltip = Some(label.into());
        }
        self.clicks(&place)
    }

    /// A row of buttons, and whether each can be used. Returns the clicked one.
    pub fn buttons(&mut self, labels: &[(&str, bool)]) -> Option<usize> {
        self.end_row();
        let was_enabled = self.enabled;
        let mut clicked = None;
        let (mut x, right) = (self.cursor.left, self.cursor.left + self.cursor.width);
        for (index, &(label, is_enabled)) in labels.iter().enumerate() {
            let width = self.text_width(label, FONT) + 28.0;
            if x > self.cursor.left && x + width > right {
                x = self.cursor.left;
                self.cursor.y += ROW;
            }
            self.enabled = was_enabled && is_enabled;
            let place = area(x, self.cursor.y + 3.0, width, CONTROL);
            if self.button_at(place, label, false) {
                clicked = Some(index);
            }
            x += width + 8.0;
        }
        self.enabled = was_enabled;
        self.cursor.y += ROW;
        clicked
    }

    pub fn button(&mut self, label: &str) -> bool {
        self.buttons(&[(label, true)]).is_some()
    }

    pub fn toggle(&mut self, label: &str, value: &mut bool) -> bool {
        let cell = self.next_cell();
        let hover = self.enabled && self.hovers(&cell);
        let frame = area(cell.x, cell.y + 10.0, 18.0, 18.0);
        self.rect(frame, if hover { 0x5a6d80 } else { 0x44566a });
        self.rect(frame.inset(1.0, 1.0), FIELD);
        if *value {
            let mark = if self.enabled { 0x39a9d0 } else { DIM };
            self.rect(frame.inset(4.0, 4.0), mark);
        }
        let text = area(cell.x + 28.0, cell.y, cell.w - 28.0, cell.h);
        let shade = if self.enabled { LABEL } else { DIM };
        if self.fit_text(text, label, FONT, shade) && self.hovers(&cell) {
            self.tooltip = Some(label.into());
        }
        let clicked = self.clicks(&cell);
        if clicked {
            *value = !*value;
        }
        clicked
    }

    fn select_at(
        &mut self,
        id: String,
        place: Area,
        current: Option<usize>,
        items: &[impl AsRef<str>],
    ) -> Option<usize> {
        let hover = self.enabled && self.hovers(&place);
        self.rect(place, if hover { HOVER } else { BUTTON });
        let text = current.and_then(|index| items.get(index));
        let text = text.map_or("—", AsRef::as_ref);
        let shade = if self.enabled { TEXT } else { DIM };
        let inner = area(place.x + 10.0, place.y, place.w - 36.0, place.h);
        if self.fit_text(inner, text, FONT, shade) && self.hovers(&place) {
            self.tooltip = Some(text.into());
        }
        let arrow = area(place.x + place.w - 20.0, place.y, 16.0, place.h);
        self.fit_text(arrow, "▾", FONT, shade);
        if self.clicks(&place) && !items.is_empty() {
            let rows = items.len().min(POPUP_ROWS);
            let first = current.unwrap_or(0).saturating_sub(rows / 2);
            self.state.popup = Some(Popup {
                id: id.clone(),
                anchor: place,
                items: items.iter().map(|item| item.as_ref().into()).collect(),
                current,
                first: first.min(items.len() - rows),
            });
        }
        let picked = self.state.picked.take_if(|(picked, _)| *picked == id);
        let picked = picked.map(|(_, index)| index)?;
        (picked < items.len() && Some(picked) != current).then_some(picked)
    }

    /// A list that opens on a click. Returns a newly chosen item.
    pub fn select(
        &mut self,
        label: &str,
        current: Option<usize>,
        items: &[impl AsRef<str>],
    ) -> Option<usize> {
        let place = self.labeled(label);
        self.select_at(self.id(label), place, current, items)
    }

    /// Chooses the number of an item.
    pub fn index(&mut self, label: &str, value: &mut i32, items: &[&str]) -> bool {
        let current = usize::try_from(*value).ok();
        let picked = self.select(label, current, items);
        if let Some(index) = picked {
            *value = index as i32;
        }
        picked.is_some()
    }

    /// Chooses one of the named values.
    pub fn choice<T: Clone + PartialEq>(
        &mut self,
        label: &str,
        value: &mut T,
        items: &[(T, &str)],
    ) -> bool {
        let names: Vec<_> = items.iter().map(|(_, name)| *name).collect();
        let current = items.iter().position(|(item, _)| item == value);
        let picked = self.select(label, current, &names);
        if let Some(index) = picked {
            *value = items[index].0.clone();
        }
        picked.is_some()
    }

    fn repeat_button(&mut self, id: String, place: Area, label: &str) -> bool {
        let now = Instant::now();
        if self.button_at(place, label, false) {
            self.state.repeat = Some((id, now + REPEAT_DELAY));
            return true;
        }
        let is_over = self.enabled && self.input.held && self.hovers(&place);
        let mut repeat = self.state.repeat.as_mut();
        let repeat = repeat
            .as_mut()
            .filter(|(held, next)| *held == id && *next <= now);
        if let Some((_, next)) = repeat.filter(|_| is_over) {
            *next = now + REPEAT;
            return true;
        }
        false
    }

    /// Returns the text when it changed, and whether Enter was pressed.
    fn field_at(
        &mut self,
        id: &str,
        place: Area,
        value: &str,
        is_secret: bool,
    ) -> (Option<String>, bool) {
        if self.clicks(&place) {
            self.leaves_field = false;
            if self.state.edit.as_ref().is_none_or(|edit| edit.id != id) {
                self.state.focus(id, value);
            } else if let Some(edit) = &mut self.state.edit {
                edit.is_all_selected = false;
            }
        }
        let is_focused = self.enabled && matches!(&self.state.edit, Some(edit) if edit.id == id);
        let (mut changed, mut is_entered) = (false, false);
        if is_focused && let Some(edit) = &mut self.state.edit {
            for key in std::mem::take(&mut self.input.keys) {
                match key {
                    Key::Enter => is_entered = true,
                    // Closes the field here and nothing else.
                    Key::Escape => self.leaves_field = true,
                    Key::Copy if !is_secret => self.state.copied = Some(edit.text.clone()),
                    key => changed |= edit.press(key),
                }
            }
        }
        self.leaves_field |= is_entered;
        let edit = self.state.edit.as_ref().filter(|_| is_focused);
        let (text, caret, is_all) = match edit {
            Some(edit) => (edit.text.clone(), edit.caret, edit.is_all_selected),
            None => (value.to_owned(), 0, false),
        };
        let shown = if is_secret {
            "•".repeat(text.chars().count())
        } else {
            text.clone()
        };
        let border = if is_focused { 0x39a9d0 } else { 0x334655 };
        self.rect(place, border);
        self.rect(
            place.inset(1.0, 1.0),
            if self.enabled { FIELD } else { 0x15212c },
        );
        let inner = place.inset(9.0, 1.0);
        if is_focused {
            if self.is_visible(&inner) {
                let before: String = shown.chars().take(caret).collect();
                let caret_x = self.text_width(&before, FONT);
                let shift = (caret_x - inner.w + 2.0).max(0.0);
                let is_clipped = self.push_clip(inner);
                let y = inner.y + (inner.h - FONT as f32) / 2.0;
                if is_all && !shown.is_empty() {
                    let width = self.text_width(&shown, FONT);
                    let marked = area(inner.x - shift, inner.y + 4.0, width, inner.h - 8.0);
                    self.rect(marked, 0x2a5a74);
                }
                self.text(inner.x - shift, y, &shown, FONT, 0xffffff);
                let x = inner.x + caret_x - shift;
                self.rect(area(x, inner.y + 5.0, 1.0, inner.h - 10.0), 0xffffff);
                self.pop_clip(is_clipped);
            }
        } else {
            let shade = if self.enabled { TEXT } else { DIM };
            if self.fit_text(inner, &shown, FONT, shade) && !is_secret && self.hovers(&place) {
                self.tooltip = Some(shown);
            }
        }
        (changed.then_some(text), is_entered)
    }

    /// Returns whether Enter was pressed.
    pub fn text_field(&mut self, label: &str, value: &mut String) -> bool {
        let place = self.labeled(label);
        let (text, is_entered) = self.field_at(&self.id(label), place, value, false);
        if let Some(text) = text {
            *value = text;
        }
        is_entered
    }

    /// A field whose label stands elsewhere
    pub fn unlabeled_field(&mut self, id: &str, value: &mut String) {
        let place = self.labeled("");
        if let (Some(text), _) = self.field_at(&self.id(id), place, value, false) {
            *value = text;
        }
    }

    /// A field that does not show what is typed
    pub fn secret_field(&mut self, label: &str, value: &mut String) -> bool {
        let place = self.labeled(label);
        let (text, is_entered) = self.field_at(&self.id(label), place, value, true);
        if let Some(text) = text {
            *value = text;
        }
        is_entered
    }

    /// A text field with a button next to it. Returns whether the button was clicked or Enter pressed.
    pub fn field_with_button(&mut self, label: &str, value: &mut String, button: &str) -> bool {
        let place = self.labeled(label);
        let width = self.text_width(button, FONT) + 28.0;
        let field = area(place.x, place.y, place.w - width - 6.0, place.h);
        let (text, is_entered) = self.field_at(&self.id(label), field, value, false);
        if let Some(text) = text {
            *value = text;
        }
        let side = area(place.x + place.w - width, place.y, width, place.h);
        self.button_at(side, button, false) || is_entered
    }

    fn number(
        &mut self,
        label: &str,
        value: f64,
        range: RangeInclusive<f64>,
        step: f64,
        decimals: usize,
    ) -> Option<f64> {
        let id = self.id(label);
        let place = self.labeled(label);
        let side = CONTROL;
        let less = area(place.x, place.y, side, place.h);
        let more = area(place.x + place.w - side, place.y, side, place.h);
        let field = area(
            place.x + side + 4.0,
            place.y,
            place.w - 2.0 * side - 8.0,
            place.h,
        );
        let decrease = self.repeat_button(format!("{id} -"), less, "−");
        let increase = self.repeat_button(format!("{id} +"), more, "+");
        let direction = f64::from(i8::from(increase) - i8::from(decrease));
        let shown = format!("{value:.decimals$}");
        let (text, is_entered) = self.field_at(&id, field, &shown, false);
        let (first, last) = range.into_inner();
        if direction != 0.0 {
            let scale = 10f64.powi(decimals as i32);
            let next = ((value + direction * step) * scale).round() / scale;
            return Some(next.clamp(first, last));
        }
        let parse = |text: &str| {
            text.trim()
                .parse::<f64>()
                .ok()
                .filter(|typed| !typed.is_nan())
        };
        if is_entered && let Some(edit) = &self.state.edit {
            return parse(&edit.text).map(|typed| typed.clamp(first, last));
        }
        // What is typed counts as soon as it is allowed.
        let typed = text.and_then(|text| parse(&text));
        typed.filter(|typed| (first..=last).contains(typed))
    }

    pub fn int(
        &mut self,
        label: &str,
        value: &mut i32,
        range: RangeInclusive<i32>,
        step: i32,
    ) -> bool {
        let range = f64::from(*range.start())..=f64::from(*range.end());
        let next = self.number(label, f64::from(*value), range, f64::from(step), 0);
        if let Some(next) = next {
            *value = next as i32;
        }
        next.is_some()
    }

    pub fn float(&mut self, label: &str, value: &mut f32, range: RangeInclusive<f32>, step: f64) {
        let range = f64::from(*range.start())..=f64::from(*range.end());
        if let Some(next) = self.number(label, f64::from(*value), range, step, 2) {
            *value = next as f32;
        }
    }

    /// Edits a value from 0 to 1 in thousandths.
    pub fn thousandths(&mut self, label: &str, value: &mut f32) {
        let shown = f64::from((*value * 1000.0).round());
        if let Some(next) = self.number(label, shown, 0.0..=1000.0, 1.0, 0) {
            *value = next as f32 / 1000.0;
        }
    }

    /// `step`: 0 to allow any value
    pub fn slider(
        &mut self,
        label: &str,
        value: f32,
        range: RangeInclusive<f32>,
        step: f32,
        shown: &str,
    ) -> Option<f32> {
        let id = self.id(label);
        let place = self.labeled(label);
        let (first, last) = range.into_inner();
        let track = area(place.x, place.y, place.w - 92.0, place.h);
        if self.clicks(&track) {
            self.state.drag = Some(id.clone());
        }
        let is_dragged = self.enabled && self.state.drag.as_ref() == Some(&id);
        let mut next = value;
        if is_dragged {
            let rate = ((self.input.mouse.0 - track.x - 6.0) / (track.w - 12.0)).clamp(0.0, 1.0);
            next = first + rate * (last - first);
            if step > 0.0 {
                next = (next / step).round() * step;
            }
        }
        let rate = ((next - first) / (last - first)).clamp(0.0, 1.0);
        let middle = track.y + track.h / 2.0;
        self.rect(area(track.x, middle - 3.0, track.w, 6.0), FIELD);
        let shade = if self.enabled { ACCENT } else { DIM };
        let width = (track.w - 12.0) * rate;
        self.rect(area(track.x, middle - 3.0, width + 6.0, 6.0), shade);
        let is_bright = self.enabled && (is_dragged || self.hovers(&track));
        let knob = if is_bright { 0xffffff } else { 0x9fb2c2 };
        self.rect(area(track.x + width, middle - 9.0, 12.0, 18.0), knob);
        let text = area(place.x + place.w - 80.0, place.y, 80.0, place.h);
        self.fit_text(text, shown, FONT, if self.enabled { TEXT } else { DIM });
        (next != value).then_some(next)
    }

    /// `cell`: the text of a row and column
    pub fn list_at(
        &mut self,
        place: Area,
        list: &List,
        selection: &mut Selection,
        cell: impl Fn(usize, usize) -> String,
    ) -> Option<ListEvent> {
        let id = self.id(list.id);
        self.rect(place, 0x15232f);
        let has_header = list.columns.iter().any(|(title, _)| !title.is_empty());
        let mut view = place;
        let width = place.w - 10.0;
        if has_header {
            self.rect(area(place.x, place.y, place.w, LIST_ROW), 0x1e2f3d);
            let mut x = place.x;
            for &(title, share) in list.columns {
                let head = area(x + 8.0, place.y, share * width - 12.0, LIST_ROW);
                self.fit_text(head, title, FONT, NOTE);
                x += share * width;
            }
            view = area(place.x, place.y + LIST_ROW, place.w, place.h - LIST_ROW);
        }
        let scroll = self.state.scroll.get(&id).copied().unwrap_or(0.0);
        let mut event = None;

        let is_over = self.hovers(&view) && self.input.mouse.0 < view.x + width;
        let row_at = (self.input.mouse.1 - view.y + scroll) / LIST_ROW;
        let clicked = is_over && row_at < list.rows as f32 && self.clicks(&view);
        if clicked {
            let row = row_at as usize;
            let was_selected = selection.rows.contains(&row);
            let extends = list.is_multiple && (self.input.shift || self.input.ctrl);
            if extends {
                selection.click(row, &self.input);
            } else if !was_selected {
                selection.set(row);
            }
            if self.input.double {
                event = Some(ListEvent::Open(row));
            } else if selection.rows.contains(&row) {
                self.state.row_drag = Some(RowDrag {
                    list: id.clone(),
                    row,
                    start: self.input.mouse,
                    is_moving: false,
                    was_selected: was_selected && !extends,
                });
            }
        }
        let mut insertion = None;
        if let Some(drag) = &mut self.state.row_drag {
            let (dx, dy) = (
                self.input.mouse.0 - drag.start.0,
                self.input.mouse.1 - drag.start.1,
            );
            drag.is_moving |= self.input.held && dx.hypot(dy) > 6.0;
            let from = drag.list.rsplit('/').next().unwrap_or_default();
            if drag.is_moving && is_over && list.accepts.contains(&from) {
                insertion = Some((row_at.round() as usize).min(list.rows));
            }
            if self.input.released {
                if let Some(index) = insertion {
                    let from = from.to_owned();
                    event = Some(ListEvent::Dropped { from, index });
                } else if !drag.is_moving && drag.was_selected && drag.list == id {
                    selection.set(drag.row);
                }
            }
        }

        let is_clipped = self.push_clip(view);
        let first = (scroll / LIST_ROW) as usize;
        let count = (view.h / LIST_ROW) as usize + 2;
        for row in first..list.rows.min(first + count) {
            let y = view.y + row as f32 * LIST_ROW - scroll;
            if selection.rows.contains(&row) {
                self.rect(area(view.x, y, width, LIST_ROW - 1.0), 0x24576f);
            } else if is_over && row == row_at as usize {
                self.rect(area(view.x, y, width, LIST_ROW - 1.0), 0x1e2f3d);
            }
            let mut x = view.x;
            for (column, &(_, share)) in list.columns.iter().enumerate() {
                let text = cell(row, column);
                let place = area(x + 8.0, y, share * width - 12.0, LIST_ROW);
                if self.fit_text(place, &text, FONT, TEXT) && self.hovers(&place) {
                    self.tooltip = Some(text);
                }
                x += share * width;
            }
        }
        if let Some(index) = insertion {
            let y = view.y + index as f32 * LIST_ROW - scroll;
            self.rect(area(view.x, y - 1.0, width, 2.0), 0x77cdec);
        }
        self.pop_clip(is_clipped);
        self.scroll_bar(
            &id,
            view,
            list.rows as f32 * LIST_ROW,
            scroll,
            3.0 * LIST_ROW,
        );
        event
    }

    /// A list over the full width
    pub fn list(
        &mut self,
        height: f32,
        list: &List,
        selection: &mut Selection,
        cell: impl Fn(usize, usize) -> String,
    ) -> Option<ListEvent> {
        let place = self.block(height);
        self.list_at(place, list, selection, cell)
    }

    /// A message that may be too long for its place
    pub fn status_at(&mut self, place: Area, text: &str) {
        if self.fit_text(place, text, FONT, 0xaac6d5) && self.hovers(&place) {
            self.tooltip = Some(text.into());
        }
    }

    pub fn progress_at(&mut self, place: Area, ratio: Option<f64>) {
        self.rect(place, FIELD);
        let bar = match ratio {
            Some(ratio) => area(
                place.x,
                place.y,
                place.w * ratio.clamp(0.0, 1.0) as f32,
                place.h,
            ),
            None => {
                // The end is unknown: a block moves to and fro.
                let time = std::time::SystemTime::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default();
                let phase = (time.as_millis() % 2400) as f32 / 1200.0;
                let phase = if phase > 1.0 { 2.0 - phase } else { phase };
                area(
                    place.x + place.w * 0.75 * phase,
                    place.y,
                    place.w * 0.25,
                    place.h,
                )
            }
        };
        self.rect(bar, 0x39a9d0);
    }

    /// Opens a box in the middle of the window; widgets go there until [`Self::end_dialog`].
    pub fn begin_dialog(&mut self, id: &str, title: &str, width: f32, height: f32) -> Outer {
        let (w, h) = self.size();
        let shade = Color::new(0.0, 0.0, 0.0, 0.55);
        let window = self.rectangle(area(0.0, 0.0, w, h));
        self.renderer.fill(window, shade);
        let place = area((w - width) / 2.0, (h - height) / 2.0, width, height);
        self.rect(place, 0x4a6275);
        self.rect(place.inset(1.0, 1.0), 0x1c2a37);
        let outer = Outer(self.cursor);
        self.scope = id.into();
        self.enabled = true;
        self.cursor = Cursor {
            left: place.x + 20.0,
            width: width - 40.0,
            y: place.y + 14.0,
            columns: 1,
            column: 0,
            label: 0.4,
        };
        if !title.is_empty() {
            let line = self.block(30.0);
            self.fit_text(line, title, 19, 0xf3f6fa);
        }
        outer
    }

    pub fn end_dialog(&mut self, outer: Outer) {
        self.enabled = true;
        self.cursor = outer.0;
    }

    fn draw_popup(&mut self) {
        let Some(popup) = self.state.popup.take() else {
            return;
        };
        let place = popup_area(&popup, self.size());
        self.rect(
            area(place.x - 1.0, place.y - 1.0, place.w + 2.0, place.h + 2.0),
            0x5a6d80,
        );
        self.rect(place, 0x1c2a37);
        for (row, item) in popup
            .items
            .iter()
            .enumerate()
            .skip(popup.first)
            .take(POPUP_ROWS)
        {
            let y = place.y + (row - popup.first) as f32 * LIST_ROW;
            let line = area(place.x, y, place.w, LIST_ROW);
            if line.contains(self.popup_mouse) {
                self.rect(line, HOVER);
            } else if popup.current == Some(row) {
                self.rect(line, 0x24576f);
            }
            self.fit_text(line.inset(10.0, 0.0), item, FONT, TEXT);
        }
        if popup.items.len() > POPUP_ROWS {
            let count = popup.items.len() as f32;
            let bar = area(
                place.x + place.w - 5.0,
                place.y + place.h * popup.first as f32 / count,
                4.0,
                place.h * POPUP_ROWS as f32 / count,
            );
            self.rect(bar, 0x77909f);
        }
        self.state.popup = Some(popup);
    }

    fn draw_tooltip(&mut self, text: &str) {
        let (width, height) = self.size();
        let limit = 460.0;
        let mut lines = vec![String::new()];
        for word in text.split_inclusive([' ', '/', '\\']) {
            let line = lines.last_mut().unwrap();
            let next = format!("{line}{word}");
            if !line.is_empty() && self.text_width(next.trim_end(), 14) > limit {
                lines.push(word.into());
            } else {
                *line = next;
            }
        }
        let widths = lines.iter().map(|line| self.text_width(line, 14));
        let w = widths.fold(0.0, f32::max).min(width - 40.0) + 16.0;
        let h = lines.len() as f32 * 19.0 + 10.0;
        let x = (self.input.mouse.0 + 14.0).min(width - w - 4.0).max(4.0);
        let below = self.input.mouse.1 + 20.0;
        let y = if below + h > height {
            self.input.mouse.1 - h - 8.0
        } else {
            below
        };
        self.rect(area(x - 1.0, y - 1.0, w + 2.0, h + 2.0), 0x5a6d80);
        self.rect(area(x, y, w, h), 0x0c141c);
        for (index, line) in lines.iter().enumerate() {
            self.text(x + 8.0, y + 6.0 + index as f32 * 19.0, line, 14, TEXT);
        }
    }
}

fn popup_area(popup: &Popup, (_, height): (f32, f32)) -> Area {
    let anchor = popup.anchor;
    let h = popup.items.len().min(POPUP_ROWS) as f32 * LIST_ROW;
    let below = anchor.y + anchor.h + 2.0;
    let y = if below + h <= height {
        below
    } else {
        (anchor.y - h - 2.0).max(0.0)
    };
    area(anchor.x, y, anchor.w, h)
}

impl Edit {
    /// Returns whether the text changed.
    fn press(&mut self, key: Key) -> bool {
        let count = self.text.chars().count();
        self.caret = self.caret.min(count);
        let was_all_selected = std::mem::take(&mut self.is_all_selected);
        let clears = was_all_selected && !self.text.is_empty();
        let byte = |text: &str, index: usize| {
            text.char_indices()
                .nth(index)
                .map_or(text.len(), |(byte, _)| byte)
        };
        match key {
            Key::Text(added) => {
                let added: String = added.chars().filter(|c| !c.is_control()).collect();
                if added.is_empty() {
                    return false;
                }
                if clears {
                    self.text.clear();
                    self.caret = 0;
                }
                self.text.insert_str(byte(&self.text, self.caret), &added);
                self.caret += added.chars().count();
                true
            }
            Key::Backspace | Key::Delete if clears => {
                self.text.clear();
                self.caret = 0;
                true
            }
            Key::Backspace if self.caret > 0 => {
                self.caret -= 1;
                self.text.remove(byte(&self.text, self.caret));
                true
            }
            Key::Delete if self.caret < count => {
                self.text.remove(byte(&self.text, self.caret));
                true
            }
            Key::Left => {
                self.caret = if was_all_selected {
                    0
                } else {
                    self.caret.saturating_sub(1)
                };
                false
            }
            Key::Right => {
                self.caret = if was_all_selected {
                    count
                } else {
                    (self.caret + 1).min(count)
                };
                false
            }
            Key::Home => {
                self.caret = 0;
                false
            }
            Key::End => {
                self.caret = count;
                false
            }
            Key::SelectAll => {
                self.caret = count;
                self.is_all_selected = true;
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_between_words_or_inside_long_ones() {
        let lines = |text| wrap(text, |line| line.chars().count() <= 5);
        assert_eq!(lines("ab cd ef\n\ngh"), ["ab cd", "ef", "", "gh"]);
        assert_eq!(lines("ab あいうえおかき c"), ["ab", "あいうえお", "かき c"]);
        assert_eq!(wrap("あい", |_| false), ["あ", "い"]);
    }

    #[test]
    fn text_is_edited_at_the_caret() {
        let mut state = State::default();
        state.focus("name", "あb");
        let edit = state.edit.as_mut().unwrap();
        assert!(!edit.press(Key::Right));
        assert!(!edit.press(Key::Left));
        assert!(edit.press(Key::Text("x\n".into())));
        assert_eq!(edit.text, "あxb");
        assert!(edit.press(Key::Backspace) && edit.press(Key::Backspace));
        assert_eq!((edit.text.as_str(), edit.caret), ("b", 0));
        assert!(!edit.press(Key::Backspace));
        assert!(edit.press(Key::Delete) && !edit.press(Key::Delete));
        edit.press(Key::Text("abc".into()));
        edit.press(Key::SelectAll);
        assert!(edit.press(Key::Text("d".into())));
        assert_eq!(edit.text, "d", "typing replaces the selected text");
    }

    #[test]
    fn rows_are_selected_together() {
        let mut selection = Selection::default();
        let (shift, ctrl) = (true, true);
        let plain = Input::default();
        let shift = Input {
            shift,
            ..Input::default()
        };
        let ctrl = Input {
            ctrl,
            ..Input::default()
        };
        selection.click(3, &plain);
        selection.click(1, &shift);
        assert_eq!(selection.rows, [1, 2, 3].into());
        selection.click(2, &ctrl);
        selection.click(5, &ctrl);
        assert_eq!(selection.rows, [1, 3, 5].into());
        selection.click(4, &plain);
        assert_eq!(selection.first(), Some(4));
    }
}

//! The field for a text of the game, such as the search on the music selection.

use std::time::Instant;

use beatoraja::graphics::{Color, Rectangle};
use beatoraja::input::text_editor::{Motion, TextEditor};
use beatoraja::skin::object::{Canvas, Paint};
use beatoraja::skin::text::{Layout, TextAlign};
use sdl2::VideoSubsystem;
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::{Keycode, Mod, Scancode};

use super::render::Renderer;

const CARET_WIDTH: f32 = 2.0;
/// How long the caret is shown and hidden, in milliseconds.
const BLINK: u128 = 320;

pub struct TextField {
    pub editor: TextEditor,
    /// Whether the text was accepted. The events that came with the key still belong to the
    /// text, since an input method may deliver the last syllable after it.
    end: Option<bool>,
    /// What was being composed when the window lost the focus in this frame.
    left_behind: Option<String>,
    changed: Instant,
    scroll: f32,
    /// The left edges of the characters in the last frame, and the end of the text.
    edges: Vec<(usize, f32)>,
    is_dragging: bool,
}

impl TextField {
    pub fn new(text: &str) -> Self {
        Self {
            editor: TextEditor::new(text),
            end: None,
            left_behind: None,
            changed: Instant::now(),
            scroll: 0.0,
            edges: Vec::new(),
            is_dragging: false,
        }
    }

    pub fn end(&self) -> Option<bool> {
        self.end
    }

    /// Ends the events of a frame. Returns whether the input method has to forget what it was
    /// composing, since the text has it already.
    pub fn end_events(&mut self) -> bool {
        self.left_behind.take().is_some()
    }

    fn text_event(&mut self, event: &Event) {
        match event {
            // The input method may still deliver the text after the window lost the focus.
            Event::TextInput { text, .. } if self.left_behind.as_ref() == Some(text) => {}
            Event::TextInput { text, .. } => self.editor.insert(text),
            Event::TextEditing { text, start, .. } => {
                let start = usize::try_from(*start).unwrap_or(0);
                self.editor.set_preedit(text, start);
            }
            // SDL drops what is being composed right after this event.
            Event::Window {
                win_event: WindowEvent::FocusLost,
                ..
            } if self.editor.is_composing() => {
                self.left_behind = Some(self.editor.preedit().to_owned());
                self.editor.commit_preedit();
            }
            _ => {}
        }
    }

    pub fn event(&mut self, event: &Event, video: &VideoSubsystem) {
        match event {
            Event::TextInput { .. } | Event::TextEditing { .. } | Event::Window { .. } => {
                self.text_event(event);
            }
            Event::KeyDown {
                keycode,
                scancode: Some(scancode),
                keymod,
                ..
            } if self.end.is_none() => self.key(*keycode, *scancode, *keymod, video),
            _ => return,
        }
        self.changed = Instant::now();
    }

    fn key(
        &mut self,
        keycode: Option<Keycode>,
        scancode: Scancode,
        mods: Mod,
        video: &VideoSubsystem,
    ) {
        let is_enter = matches!(scancode, Scancode::Return | Scancode::KpEnter);
        if self.editor.is_composing() {
            // The keys belong to the input method. On macOS SDL also reports the ones it used.
            match scancode {
                Scancode::Escape => self.editor.cancel_preedit(),
                _ if is_enter && !cfg!(target_os = "macos") => self.end = Some(true),
                _ => {}
            }
            return;
        }
        let command = Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LGUIMOD | Mod::RGUIMOD;
        // AltGr is Ctrl and Alt.
        let is_command = mods.intersects(command) && !mods.intersects(Mod::RALTMOD);
        let selects = mods.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        let by_word = |word, character| if is_command { word } else { character };
        let left = by_word(Motion::WordLeft, Motion::Left);
        let right = by_word(Motion::WordRight, Motion::Right);
        match keycode {
            Some(Keycode::A) if is_command => return self.editor.select_all(),
            Some(Keycode::C) if is_command => {
                self.copy(video);
                return;
            }
            Some(Keycode::X) if is_command => return self.cut(video),
            Some(Keycode::V) if is_command => return self.paste(video),
            _ => {}
        }
        match scancode {
            Scancode::Escape => self.end = Some(false),
            _ if is_enter => self.end = Some(true),
            Scancode::Insert if is_command => {
                self.copy(video);
            }
            Scancode::Insert if selects => self.paste(video),
            Scancode::Delete if selects => self.cut(video),
            Scancode::Backspace => self.editor.delete(left),
            Scancode::Delete => self.editor.delete(right),
            Scancode::Left => self.editor.move_caret(left, selects),
            Scancode::Right => self.editor.move_caret(right, selects),
            Scancode::Home => self.editor.move_caret(Motion::Start, selects),
            Scancode::End => self.editor.move_caret(Motion::End, selects),
            _ => {}
        }
    }

    fn copy(&self, video: &VideoSubsystem) -> bool {
        let text = self.editor.selected();
        if text.is_empty() {
            return false;
        }
        let copied = video.clipboard().set_clipboard_text(text);
        if let Err(error) = &copied {
            log::warn!("Could not copy the text: {error}");
        }
        copied.is_ok()
    }

    /// Keeps the text if it cannot be copied.
    fn cut(&mut self, video: &VideoSubsystem) {
        if self.copy(video) {
            self.editor.delete_selected();
        }
    }

    fn paste(&mut self, video: &VideoSubsystem) {
        match video.clipboard().clipboard_text() {
            Ok(text) => self.editor.insert(&text),
            Err(error) => log::warn!("Could not paste the text: {error}"),
        }
    }

    /// `x` is in the units of the last [`Self::draw`].
    pub fn press(&mut self, x: f32, selects: bool) {
        self.is_dragging = true;
        self.move_to(x, selects);
    }

    pub fn drag(&mut self, x: f32) {
        if self.is_dragging {
            self.move_to(x, true);
        }
    }

    pub fn release(&mut self) {
        self.is_dragging = false;
    }

    fn move_to(&mut self, x: f32, selects: bool) {
        let distance = |edge: &(usize, f32)| (edge.1 - x).abs();
        let edges = self.edges.iter();
        let nearest = edges.min_by(|a, b| distance(a).total_cmp(&distance(b)));
        if let Some(&(index, _)) = nearest {
            self.editor.set_caret(index, selects);
            self.changed = Instant::now();
        }
    }

    /// Returns the place of the caret. `area` has the height of the text.
    pub fn draw(
        &mut self,
        renderer: &mut Renderer,
        area: Rectangle,
        align: TextAlign,
        color: Color,
        layout: impl Fn(&str) -> Layout,
    ) -> Rectangle {
        let text = self.editor.display();
        let layout = layout(&text);
        let pens = layout.pens();
        let indices = text.char_indices().map(|(index, _)| index);
        let offsets: Vec<_> = indices.chain([text.len()]).zip(pens).collect();
        let offset = |index: usize| {
            let found = offsets.iter().find(|(start, _)| *start >= index);
            found.or(offsets.last()).map_or(0.0, |(_, x)| *x)
        };
        let caret = offset(self.editor.display_caret());
        let end = offset(text.len());
        self.scroll = scroll(self.scroll, caret, end, area.width);
        let space = (area.width - CARET_WIDTH - end).max(0.0);
        let shift = match align {
            TextAlign::Left => 0.0,
            TextAlign::Center => space / 2.0,
            TextAlign::Right => space,
        };
        let left = area.x + shift - self.scroll;
        self.edges = { offsets.iter() }
            .map(|(index, x)| (*index, left + x))
            .collect();

        // Letters may reach above and below the line.
        let margin = area.height / 2.0;
        let clip = Rectangle::new(
            area.x,
            area.y - margin,
            area.width,
            area.height + margin * 2.0,
        );
        let is_clipped = renderer.push_clip(clip);
        let range = self.editor.display_selection();
        if !range.is_empty() {
            let (start, end) = (offset(range.start), offset(range.end));
            let marked = Rectangle::new(left + start, area.y, end - start, area.height);
            renderer.fill(marked, Color::new(0.2, 0.5, 0.8, 0.7));
        }
        let paint = Paint::new(color);
        layout.draw(renderer, (left, area.y + area.height), |_| Some(paint));
        let range = self.editor.display_preedit();
        if !range.is_empty() {
            let (start, end) = (offset(range.start), offset(range.end));
            let line = Rectangle::new(left + start, area.y - 2.0, end - start, 1.0);
            renderer.fill(line, color);
        }
        let caret = Rectangle::new(left + caret, area.y, CARET_WIDTH, area.height);
        if self.changed.elapsed().as_millis() / BLINK % 2 == 0 {
            renderer.fill(caret, color);
        }
        if is_clipped {
            renderer.pop_clip();
        }
        caret
    }
}

/// Moves the text no further than needed to show the caret.
fn scroll(old: f32, caret: f32, end: f32, width: f32) -> f32 {
    let width = (width - CARET_WIDTH).max(0.0);
    let old = old.clamp(0.0, (end - width).max(0.0));
    old.min(caret).max(caret - width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_scrolls_to_the_caret() {
        assert_eq!(scroll(0.0, 50.0, 50.0, 102.0), 0.0);
        assert_eq!(scroll(0.0, 150.0, 150.0, 102.0), 50.0);
        assert_eq!(scroll(50.0, 60.0, 150.0, 102.0), 50.0);
        assert_eq!(scroll(50.0, 20.0, 150.0, 102.0), 20.0);
        assert_eq!(scroll(50.0, 90.0, 90.0, 102.0), 0.0);
    }

    #[test]
    fn a_composed_syllable_survives_the_loss_of_the_focus() {
        let (timestamp, window_id) = (0, 0);
        let editing = |text: &str| Event::TextEditing {
            timestamp,
            window_id,
            text: text.into(),
            start: 1,
            length: 0,
        };
        let input = |text: &str| Event::TextInput {
            timestamp,
            window_id,
            text: text.into(),
        };
        let lost = Event::Window {
            timestamp,
            window_id,
            win_event: WindowEvent::FocusLost,
        };
        // SDL clears the composition, or the input method commits it, before or after
        for events in [
            vec![editing("가"), lost.clone(), editing("")],
            vec![editing("가"), lost.clone(), input("가")],
            vec![editing("가"), editing(""), input("가"), lost.clone()],
        ] {
            let mut field = TextField::new("a");
            events.iter().for_each(|event| field.text_event(event));
            field.end_events();
            assert_eq!(field.editor.text(), "a가", "{events:?}");
            field.text_event(&input("가"));
            assert_eq!(field.editor.text(), "a가가");
        }
    }

    #[test]
    fn dragging_selects_the_text() {
        let mut field = TextField::new("한ab");
        field.edges = vec![(0, 10.0), (3, 30.0), (4, 40.0), (5, 50.0)];
        field.drag(12.0);
        assert_eq!(field.editor.display_caret(), 5);
        field.press(27.0, false);
        field.drag(99.0);
        assert_eq!(field.editor.selected(), "ab");
        field.release();
        field.press(0.0, true);
        assert_eq!(field.editor.selected(), "한");
    }
}

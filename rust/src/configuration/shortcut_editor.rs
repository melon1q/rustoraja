//! キーコンフィグ画面の、ショートカットの編集

use super::key_assignment::{conflicts_with_layout, keyboard_key_name};
use crate::PlayerConfig;
use crate::input::keyboard::KeyboardShortcut;
use crate::input::keyboard::keyboard_shortcut::{self, MASK_ALT, MASK_CTRL, MASK_SHIFT};
use crate::main_state::key_config::SHORTCUT_VISIBLE_ROWS;

#[derive(Debug, Default)]
pub struct ShortcutEditor {
    pub is_open: bool,
    /// キーの入力待ち
    pub is_capturing: bool,
    pub status: String,
    cursor: usize,
    scroll: usize,
}

pub fn binding_text(binding: i32) -> String {
    if binding == KeyboardShortcut::DISABLED {
        return "Disabled".into();
    }
    let modifiers = keyboard_shortcut::modifiers(binding);
    let mut text = String::new();
    for (mask, name) in [
        (MASK_CTRL, "Ctrl+"),
        (MASK_SHIFT, "Shift+"),
        (MASK_ALT, "Alt+"),
    ] {
        if modifiers & mask != 0 {
            text.push_str(name);
        }
    }
    text + keyboard_key_name(keyboard_shortcut::key(binding))
}

impl ShortcutEditor {
    /// 操作を受け付けるか
    pub fn is_idle(&self) -> bool {
        self.is_open && !self.is_capturing
    }

    pub fn selected(&self) -> KeyboardShortcut {
        KeyboardShortcut::ALL[self.cursor]
    }

    /// 一覧の行の操作
    pub fn row(&self, line: usize) -> Option<KeyboardShortcut> {
        let row = self.scroll + line;
        { KeyboardShortcut::ALL.get(row) }
            .copied()
            .filter(|_| line < SHORTCUT_VISIBLE_ROWS)
    }

    pub fn position(&self) -> String {
        format!("{} / {}", self.cursor + 1, KeyboardShortcut::ALL.len())
    }

    /// 選択中の操作が一覧に入るように動かす
    fn select(&mut self, cursor: usize) {
        self.cursor = cursor;
        let top = (cursor + 1).saturating_sub(SHORTCUT_VISIBLE_ROWS);
        self.scroll = self.scroll.clamp(top, cursor);
    }

    pub fn move_cursor(&mut self, direction: i32) {
        let count = KeyboardShortcut::ALL.len();
        let step = if direction >= 0 { 1 } else { count - 1 };
        self.select((self.cursor + step) % count);
    }

    /// 行を選ぶ。選択中の行をもう一度選ぶと、キーの入力待ちにする
    pub fn select_row(&mut self, line: usize) {
        match self.row(line) {
            Some(action) if action == self.selected() => self.start_capture(),
            Some(_) => self.select(self.scroll + line),
            None => {}
        }
    }

    pub fn start_capture(&mut self) {
        self.is_capturing = true;
        self.status = "Press a key with optional Ctrl, Shift or Alt (Esc to cancel)".into();
    }

    pub fn cancel_capture(&mut self) {
        self.is_capturing = false;
        self.status = "Assignment cancelled".into();
    }

    /// 選択中の操作に割り当てる。割り当てられなければ理由を出し、入力待ちのままにして `false`
    pub fn assign(&mut self, player: &mut PlayerConfig, binding: i32) -> bool {
        let action = self.selected();
        self.status = if let Some(other) = player.shortcut_conflict(action, binding) {
            format!("Already assigned: {}", other.label())
        } else if binding >= 0
            && conflicts_with_layout(player, action, keyboard_shortcut::key(binding))
        {
            "Already used by a keyboard layout in this screen".into()
        } else if player.set_shortcut_binding(action, binding) {
            self.is_capturing = false;
            let is_disabled = binding == KeyboardShortcut::DISABLED;
            self.status = if is_disabled {
                "Shortcut disabled"
            } else {
                "Shortcut updated"
            }
            .into();
            return true;
        } else {
            "This key is reserved".into()
        };
        false
    }
}

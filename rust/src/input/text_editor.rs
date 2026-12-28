use std::ops::Range;

/// カーソルの動かしかた
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

/// 1行の文字の編集。位置はすべてバイト数で、文字の境目にある
#[derive(Debug, Clone, Default)]
pub struct TextEditor {
    text: String,
    /// 選択を始めた位置。カーソルと同じなら選択していない
    anchor: usize,
    caret: usize,
    /// IME で変換中の文字。確定するまで `text` には入れない
    preedit: String,
    preedit_caret: usize,
}

impl TextEditor {
    pub fn new(text: &str) -> Self {
        let mut editor = Self::default();
        editor.insert(text);
        editor
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 変換中の文字
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    pub fn is_composing(&self) -> bool {
        !self.preedit.is_empty()
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    /// 確定した文字を入れる。選択していた文字と変換中の文字は置き換える
    pub fn insert(&mut self, text: &str) {
        self.cancel_preedit();
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            self.replace(self.selection(), &text);
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        self.caret = range.start + text.len();
        self.anchor = self.caret;
        self.text.replace_range(range, text);
    }

    /// `caret` は変換中の文字の先頭から数えた文字数
    pub fn set_preedit(&mut self, text: &str, caret: usize) {
        self.preedit = text.chars().filter(|c| !c.is_control()).collect();
        let mut positions = self.preedit.char_indices().map(|(index, _)| index);
        self.preedit_caret = positions.nth(caret).unwrap_or(self.preedit.len());
    }

    pub fn cancel_preedit(&mut self) {
        self.preedit.clear();
        self.preedit_caret = 0;
    }

    /// 変換中の文字を、そのまま確定する
    pub fn commit_preedit(&mut self) {
        let preedit = std::mem::take(&mut self.preedit);
        self.insert(&preedit);
    }

    /// 選択していた文字があれば消す
    pub fn delete_selected(&mut self) -> bool {
        let range = self.selection();
        let is_selected = !range.is_empty();
        self.replace(range, "");
        is_selected
    }

    /// 選択していた文字か、`motion` で動く範囲の文字を消す
    pub fn delete(&mut self, motion: Motion) {
        if !self.delete_selected() {
            self.anchor = self.target(motion);
            self.delete_selected();
        }
    }

    fn target(&self, motion: Motion) -> usize {
        let (before, after) = self.text.split_at(self.caret);
        let is_blank = char::is_whitespace;
        match motion {
            Motion::Left => before.char_indices().next_back().map_or(0, |(i, _)| i),
            Motion::Right => self.caret + after.chars().next().map_or(0, char::len_utf8),
            Motion::WordLeft => {
                let word = before.trim_end_matches(is_blank);
                word.trim_end_matches(|c| !is_blank(c)).len()
            }
            Motion::WordRight => {
                let rest = after.trim_start_matches(|c| !is_blank(c));
                self.text.len() - rest.trim_start_matches(is_blank).len()
            }
            Motion::Start => 0,
            Motion::End => self.text.len(),
        }
    }

    /// `selects` なら、選択する範囲を動かす
    pub fn move_caret(&mut self, motion: Motion, selects: bool) {
        let range = self.selection();
        let caret = match motion {
            // 選択をやめるときは、その端に動かす
            Motion::Left if !selects && !range.is_empty() => range.start,
            Motion::Right if !selects && !range.is_empty() => range.end,
            _ => self.target(motion),
        };
        self.set_caret(caret, selects);
    }

    /// 文字の境目でなければ、その前の境目にする
    pub fn set_caret(&mut self, position: usize, selects: bool) {
        self.caret = self.text.floor_char_boundary(position);
        if !selects {
            self.anchor = self.caret;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// 画面に出す文字。変換中の文字を含む
    pub fn display(&self) -> String {
        let mut text = self.text.clone();
        if self.is_composing() {
            text.replace_range(self.selection(), &self.preedit);
        }
        text
    }

    /// [`Self::display`] でのカーソルの位置
    pub fn display_caret(&self) -> usize {
        match self.is_composing() {
            true => self.selection().start + self.preedit_caret,
            false => self.caret,
        }
    }

    /// [`Self::display`] で選択している範囲
    pub fn display_selection(&self) -> Range<usize> {
        match self.is_composing() {
            true => 0..0,
            false => self.selection(),
        }
    }

    /// [`Self::display`] で変換中の範囲
    pub fn display_preedit(&self) -> Range<usize> {
        let start = self.selection().start;
        start..start + self.preedit.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangul_is_composed_at_the_caret() {
        let mut editor = TextEditor::new("ab");
        editor.move_caret(Motion::Left, false);
        editor.set_preedit("ㅎ", 1);
        editor.set_preedit("한", 0);
        assert_eq!((editor.text(), &*editor.display()), ("ab", "a한b"));
        assert_eq!(
            (editor.display_caret(), editor.display_preedit()),
            (1, 1..4)
        );
        // 次の文字を打つと、前の文字が確定する
        editor.set_preedit("", 0);
        editor.insert("한");
        editor.set_preedit("ㄱ", 1);
        assert_eq!((editor.text(), &*editor.display()), ("a한b", "a한ㄱb"));
        editor.set_preedit("글", 9);
        assert_eq!(editor.display_caret(), 7);
        editor.commit_preedit();
        assert_eq!((editor.text(), editor.display_caret()), ("a한글b", 7));
        assert!(!editor.is_composing());
    }

    #[test]
    fn cancelled_composition_keeps_the_selected_text() {
        let mut editor = TextEditor::new("abc");
        editor.select_all();
        editor.set_preedit("か", 1);
        assert_eq!(editor.display(), "か");
        assert!(editor.display_selection().is_empty());
        editor.cancel_preedit();
        assert_eq!((editor.text(), editor.selected()), ("abc", "abc"));
        editor.set_preedit("か", 1);
        editor.insert("蚊");
        assert_eq!(editor.text(), "蚊");
    }

    #[test]
    fn text_is_selected_and_deleted() {
        let mut editor = TextEditor::new("あ😀 bc\n");
        assert_eq!(editor.text(), "あ😀 bc");
        editor.move_caret(Motion::WordLeft, true);
        assert_eq!(editor.selected(), "bc");
        editor.move_caret(Motion::Left, false);
        assert_eq!((editor.selected(), editor.display_caret()), ("", 8));
        editor.move_caret(Motion::Left, false);
        editor.delete(Motion::Left);
        assert_eq!(editor.text(), "あ bc");
        editor.move_caret(Motion::Start, true);
        editor.delete(Motion::Right);
        assert_eq!((editor.text(), editor.display_caret()), (" bc", 0));
        editor.move_caret(Motion::WordRight, false);
        editor.move_caret(Motion::End, true);
        editor.insert("d");
        assert_eq!(editor.text(), " d");
        editor.delete(Motion::Right);
        editor.delete(Motion::WordLeft);
        assert_eq!(editor.text(), " ");
        editor.set_caret(9, false);
        editor.insert("あ");
        editor.set_caret(2, false);
        assert_eq!(editor.display_caret(), 1);
    }
}

//! キーコンフィグ画面で割り当てる対象の並び

use crate::PlaySide;
use crate::bms::model::Mode;
use crate::skin::skin_property::{
    BUTTON_KEYCONFIG_1P_KEY1, BUTTON_KEYCONFIG_1P_SELECT, BUTTON_KEYCONFIG_2P_KEY1,
    BUTTON_KEYCONFIG_2P_SELECT,
};

/// 編集するモード。1P と 2P を別に設定するときは、1P の設定
const MODES: [(&str, Mode); 7] = [
    ("5 KEYS", Mode::Beat5K),
    ("7 KEYS", Mode::Beat7K),
    ("9 KEYS", Mode::Popn9K),
    ("10 KEYS", Mode::Beat10K),
    ("14 KEYS", Mode::Beat14K),
    ("24 KEYS", Mode::Keyboard24K),
    ("24 KEYS DOUBLE", Mode::Keyboard24KDouble),
];

/// 1P と 2P を別に設定するときの並び。2P の設定なら `true`
const INDEPENDENT_ORDER: [(usize, bool); 10] = [
    (0, false),
    (0, true),
    (1, false),
    (1, true),
    (2, false),
    (3, false),
    (4, false),
    (5, false),
    (5, true),
    (6, false),
];

/// LR2 のページ(7KEY、9KEY、5KEY)ごとの割り当て対象のボタン。
/// 並びは選択中のキーの画像(140-142)のコマ順で、先頭の NONE を除く
const LR2_PAGES: [&[i32]; 3] = [
    &[
        101, 102, 103, 104, 105, 106, 107, 110, 111, 112, 113, 121, 122, 123, 124, 125, 126, 127,
        130, 131, 132, 133,
    ],
    &[101, 102, 103, 104, 105, 106, 107, 108, 109, 112, 113],
    &[
        101, 102, 103, 104, 105, 110, 111, 112, 113, 121, 122, 123, 124, 125, 130, 131, 132, 133,
    ],
];

/// 割り当てる対象
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// 入力キーの番号
    Key(usize),
    Start,
    Select,
}

/// 編集中のモードと、どちら側の設定か
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyLayout {
    /// モードの番号
    pub index: usize,
    pub is_right_side: bool,
}

impl KeyLayout {
    /// 切り替える順での数
    pub fn count(is_independent: bool) -> usize {
        if is_independent {
            INDEPENDENT_ORDER.len()
        } else {
            MODES.len()
        }
    }

    pub fn at(slot: usize, is_independent: bool) -> Self {
        let (index, is_right_side) = if is_independent {
            INDEPENDENT_ORDER[slot]
        } else {
            (slot, false)
        };
        Self {
            index,
            is_right_side,
        }
    }

    pub fn modes() -> impl Iterator<Item = Mode> {
        MODES.into_iter().map(|(_, mode)| mode)
    }

    pub fn name(self) -> String {
        let side = if self.is_right_side { " (2P)" } else { "" };
        format!("{}{side}", MODES[self.index].0)
    }

    pub fn mode(self) -> Mode {
        MODES[self.index].1
    }

    pub fn side(self) -> PlaySide {
        if self.is_right_side {
            PlaySide::P2
        } else {
            PlaySide::P1
        }
    }

    /// 一人分の鍵盤の数
    fn keys(self) -> usize {
        match self.mode() {
            Mode::Beat5K | Mode::Beat10K => 5,
            Mode::Beat7K | Mode::Beat14K | Mode::Popn5K => 7,
            Mode::Popn9K => 9,
            Mode::Keyboard24K | Mode::Keyboard24KDouble => 24,
        }
    }

    /// 一人分の入力キーの数。鍵盤の後に、スクラッチかホイールの 2 つが並ぶ
    fn side_keys(self) -> usize {
        self.keys() + if self.mode() == Mode::Popn9K { 0 } else { 2 }
    }

    /// 対象の数。最後の 2 つは START と SELECT
    pub fn rows(self) -> usize {
        self.side_keys() * self.mode().player() + 2
    }

    pub fn target(self, row: usize) -> Option<Target> {
        match self.rows().checked_sub(row)? {
            0 => None,
            1 => Some(Target::Select),
            2 => Some(Target::Start),
            _ => Some(Target::Key(row)),
        }
    }

    pub fn label(self, row: usize) -> String {
        let key = match self.target(row) {
            Some(Target::Key(key)) => key,
            Some(Target::Start) => return "START".into(),
            Some(Target::Select) => return "SELECT".into(),
            None => return String::new(),
        };
        const NOTES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let (side, key) = (key / self.side_keys(), key % self.side_keys());
        let is_keyboard = self.keys() == 24;
        let name = match key.checked_sub(self.keys()) {
            None if is_keyboard => format!("{}{}", NOTES[key % 12], key / 12 + 1),
            None => format!("{} KEY", key + 1),
            Some(0) if is_keyboard => "WHEEL-UP".into(),
            Some(_) if is_keyboard => "WHEEL-DOWN".into(),
            Some(0) => "F-SCR".into(),
            Some(_) => "R-SCR".into(),
        };
        if self.mode().player() > 1 {
            format!("{}P-{name}", side + 1)
        } else {
            name
        }
    }

    /// LR2 のページ。0 は 7KEY、1 は 9KEY、2 は 5KEY
    pub fn lr2_page(self) -> Option<usize> {
        match self.mode() {
            Mode::Beat7K | Mode::Beat14K | Mode::Popn5K => Some(0),
            Mode::Popn9K => Some(1),
            Mode::Beat5K | Mode::Beat10K => Some(2),
            Mode::Keyboard24K | Mode::Keyboard24KDouble => None,
        }
    }

    pub fn lr2_buttons(self) -> &'static [i32] {
        self.lr2_page().map_or(&[], |page| LR2_PAGES[page])
    }

    /// LR2 の割り当て対象のボタン(101-113、121-133)が指す対象。今のモードで使わないボタンは `None`。
    ///
    /// 一人用のモードでは 1P 側のボタンだけを、独立した 2P 側の編集中は 2P 側のボタンだけを使う
    pub fn lr2_row(self, button: i32) -> Option<usize> {
        self.lr2_page()?;
        let (player, first) = match button {
            BUTTON_KEYCONFIG_1P_KEY1..=BUTTON_KEYCONFIG_1P_SELECT => (0, BUTTON_KEYCONFIG_1P_KEY1),
            BUTTON_KEYCONFIG_2P_KEY1..=BUTTON_KEYCONFIG_2P_SELECT => (1, BUTTON_KEYCONFIG_2P_KEY1),
            _ => return None,
        };
        let is_double = self.mode().player() > 1;
        if !is_double && player != usize::from(self.is_right_side) {
            return None;
        }
        let button = (button - first) as usize;
        let key = match button {
            11 => return Some(self.rows() - 2),
            12 => return Some(self.rows() - 1),
            9 | 10 if self.mode() != Mode::Popn9K => self.keys() + button - 9,
            _ if button < self.keys() => button,
            _ => return None,
        };
        Some(if is_double {
            player * self.side_keys() + key
        } else {
            key
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(index: usize) -> KeyLayout {
        KeyLayout::at(index, false)
    }

    #[test]
    fn labels() {
        let labels = |index: usize| {
            let layout = layout(index);
            (0..layout.rows())
                .map(|row| layout.label(row))
                .collect::<Vec<_>>()
                .join(",")
        };
        assert_eq!(
            labels(0),
            "1 KEY,2 KEY,3 KEY,4 KEY,5 KEY,F-SCR,R-SCR,START,SELECT"
        );
        assert_eq!(
            labels(2),
            "1 KEY,2 KEY,3 KEY,4 KEY,5 KEY,6 KEY,7 KEY,8 KEY,9 KEY,START,SELECT"
        );
        assert_eq!(
            labels(3),
            "1P-1 KEY,1P-2 KEY,1P-3 KEY,1P-4 KEY,1P-5 KEY,1P-F-SCR,1P-R-SCR,\
             2P-1 KEY,2P-2 KEY,2P-3 KEY,2P-4 KEY,2P-5 KEY,2P-F-SCR,2P-R-SCR,START,SELECT"
        );
        let rows: Vec<_> = (0..MODES.len()).map(|i| layout(i).rows()).collect();
        assert_eq!(rows, [9, 11, 11, 16, 20, 28, 54]);
        let double = layout(6);
        assert_eq!(double.label(0), "1P-C1");
        assert_eq!(double.label(13), "1P-C#2");
        assert_eq!(double.label(25), "1P-WHEEL-DOWN");
        assert_eq!(double.label(26), "2P-C1");
        assert_eq!(double.label(50), "2P-WHEEL-UP");
        assert_eq!(double.label(53), "SELECT");
        assert_eq!(double.label(54), "");
        assert_eq!(KeyLayout::at(8, true).name(), "24 KEYS (2P)");
    }

    #[test]
    fn lr2_buttons_select_targets() {
        let row = |index, is_right_side, button| {
            let layout = KeyLayout {
                index,
                is_right_side,
            };
            layout.lr2_row(button).map_or(-1, |row| row as i32)
        };
        let table = [
            (1, false, 101, 0),
            (1, false, 107, 6),
            (1, false, 110, 7),
            (1, false, 111, 8),
            (1, false, 112, 9),
            (1, false, 113, 10),
            (1, false, 108, -1),
            (1, false, 121, -1),
            (1, true, 121, 0),
            (1, true, 101, -1),
            (1, true, 133, 10),
            (4, false, 121, 9),
            (4, false, 127, 15),
            (4, false, 130, 16),
            (4, false, 131, 17),
            (4, false, 132, 18),
            (4, false, 133, 19),
            (4, false, 112, 18),
            (0, false, 105, 4),
            (0, false, 110, 5),
            (0, false, 111, 6),
            (0, false, 106, -1),
            (0, false, 112, 7),
            (3, false, 121, 7),
            (3, false, 130, 12),
            (3, false, 131, 13),
            (3, false, 132, 14),
            (3, false, 133, 15),
            (2, false, 109, 8),
            (2, false, 110, -1),
            (2, false, 112, 9),
            (2, false, 113, 10),
            (2, false, 121, -1),
            (5, false, 101, -1),
            (6, false, 121, -1),
            (1, false, 114, -1),
            (1, false, 140, -1),
        ];
        for (mode, side, button, expected) in table {
            assert_eq!(row(mode, side, button), expected, "{button} in mode {mode}");
        }
    }
}

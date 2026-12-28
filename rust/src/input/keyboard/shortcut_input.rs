use std::collections::BTreeSet;

use super::keyboard_shortcut::{
    KeyboardShortcut, chord, is_recovery_chord, key, legacy_chord, modifiers,
};
use super::keys;
use crate::{MainStateType, PlayerConfig};

const KEYS: usize = 256;

/// One action per physical press, independent of the gameplay FIFO.
#[derive(Debug, Clone)]
pub struct ShortcutInput {
    /// 使える割り当て。キー、修飾キーと操作
    bindings: Vec<(i32, KeyboardShortcut)>,
    /// 変更されていない割り当て。余分な修飾キーを許す
    defaults: Vec<(i32, KeyboardShortcut)>,
    /// 割り当てのあるキー
    keys: BTreeSet<i32>,
    down: [bool; KEYS],
    /// 押している間の操作
    active: [Option<KeyboardShortcut>; KEYS],
    /// 押されてから、まだ処理していない操作
    pressed: BTreeSet<usize>,
}

impl Default for ShortcutInput {
    fn default() -> Self {
        Self {
            bindings: Vec::new(),
            defaults: Vec::new(),
            keys: BTreeSet::new(),
            down: [false; KEYS],
            active: [None; KEYS],
            pressed: BTreeSet::new(),
        }
    }
}

impl ShortcutInput {
    /// 画面で使える割り当てを設定する。`is_allowed` が `false` を返すキーは使わない
    pub fn configure(
        &mut self,
        config: &PlayerConfig,
        screen: MainStateType,
        is_allowed: impl Fn(i32) -> bool,
        is_down: impl Fn(i32) -> bool,
    ) {
        self.bindings.clear();
        self.defaults.clear();
        self.keys.clear();
        for action in KeyboardShortcut::ALL {
            let binding = config.shortcut_binding(action);
            if binding == KeyboardShortcut::DISABLED
                || !action.active_in(screen)
                || !is_allowed(key(binding))
            {
                continue;
            }
            // 同じ割り当てなら後の操作を使う
            self.bindings.insert(0, (binding, action));
            if binding == action.default_binding() {
                self.defaults.insert(0, (binding, action));
            }
            self.keys.insert(key(binding));
        }
        self.reset(is_down);
    }

    /// 割り当てのあるキーか
    pub fn owns(&self, key: i32) -> bool {
        self.keys.contains(&key)
    }

    /// 押したままのキーは、押し直すまで操作とみなさない
    pub fn reset(&mut self, is_down: impl Fn(i32) -> bool) {
        self.active.fill(None);
        self.pressed.clear();
        for &key in &self.keys {
            self.down[key as usize] = is_down(key);
        }
    }

    fn legacy_action(&self, key: i32, modifiers: i32) -> Option<KeyboardShortcut> {
        find(&self.defaults, legacy_chord(key, modifiers))
    }

    pub fn action(&self, key: i32, modifiers: i32) -> Option<KeyboardShortcut> {
        if !self.owns(key) || is_recovery_chord(key, modifiers) {
            return None;
        }
        find(&self.bindings, chord(key, modifiers)).or_else(|| self.legacy_action(key, modifiers))
    }

    /// `is_editing_text`: 文字の入力中は、変更されていないファンクションキーだけを使う
    pub fn poll(&mut self, is_down: impl Fn(i32) -> bool, modifiers: i32, is_editing_text: bool) {
        for key in self.keys.clone() {
            let index = key as usize;
            let is_down = is_down(key);
            if is_down == self.down[index] {
                continue;
            }
            self.down[index] = is_down;
            if is_down {
                let is_usable = |action: &KeyboardShortcut| {
                    !is_editing_text
                        || ((keys::F1..=keys::F12).contains(&key)
                            && self.legacy_action(key, modifiers) == Some(*action))
                };
                let action = self.action(key, modifiers).filter(is_usable);
                self.active[index] = action;
                self.pressed.extend(action.map(|action| action as usize));
            } else if let Some(action) = self.active[index].take() {
                self.pressed.remove(&(action as usize));
            }
        }
    }

    pub fn is_held(&self, action: KeyboardShortcut) -> bool {
        self.active.contains(&Some(action))
    }

    /// 前に呼んだときより後に押されたか
    pub fn take(&mut self, action: KeyboardShortcut) -> bool {
        self.pressed.remove(&(action as usize))
    }
}

fn find(bindings: &[(i32, KeyboardShortcut)], chord: i32) -> Option<KeyboardShortcut> {
    debug_assert!(modifiers(chord) >= 0);
    let mut bindings = bindings.iter();
    bindings
        .find(|(binding, _)| *binding == chord)
        .map(|&(_, action)| action)
}

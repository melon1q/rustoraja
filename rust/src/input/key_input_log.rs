use serde::{Deserialize, Serialize};

use crate::Validatable;
use crate::bms::model::BmsModel;

/// キー入力ログ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyInputLog {
    /// キー入力時間(us)
    presstime: i64,
    /// キーコード
    pub keycode: i32,
    /// キー押し離し
    pub pressed: bool,
    /// キー入力時間(ms)。旧データとの互換性維持用
    time: i64,
}

impl KeyInputLog {
    pub fn new(press_time: i64, keycode: i32, pressed: bool) -> Self {
        Self {
            presstime: press_time,
            keycode,
            pressed,
            time: 0,
        }
    }

    /// キー入力時間(us)
    pub fn time(&self) -> i64 {
        match self.presstime {
            0 => self.time.wrapping_mul(1000),
            time => time,
        }
    }

    /// AUTOPLAY 用の `KeyInputLog` を生成する
    // TODO 地雷を確実に回避するアルゴリズム
    pub fn create_autoplay_log(model: &BmsModel) -> Vec<Self> {
        // Java 版の BSS 処理(反対側の皿キーの入力)は、判定が常に偽になるため実行されない
        let mut log = Vec::new();
        let mut held = vec![false; model.mode().key()];
        for tl in &model.timelines {
            let time = tl.time().into();
            for (lane, held) in held.iter_mut().enumerate() {
                let note = tl.note(lane).map(|note| &model.notes[note]);
                let pressed = match note {
                    Some(note) if note.is_long() => {
                        *held = !note.is_long_end();
                        *held
                    }
                    Some(note) if note.is_normal() => true,
                    None if !*held => false,
                    _ => continue,
                };
                log.push(Self::new(time, lane as i32, pressed));
            }
        }
        log
    }
}

impl Validatable for KeyInputLog {
    fn validate(&mut self) -> bool {
        if self.time > 0 {
            self.presstime = self.time.wrapping_mul(1000);
            self.time = 0;
        }
        self.presstime >= 0 && self.keycode >= 0
    }
}

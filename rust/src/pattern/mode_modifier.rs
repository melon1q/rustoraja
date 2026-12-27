use super::{
    AssistLevel, AutoplayModifier, ConvertSetting, KeyModeConvert, LaneShuffleModifier,
    PatternModifier,
};
use crate::bms::model::{BmsModel, Mode};

/// KEY MODE CONVERT: 譜面のキーモードを変換する
#[derive(Debug, Clone)]
pub struct ModeModifier {
    setting: ConvertSetting,
    /// 連打しきい値(ms)(7to9 連打回避用)
    hran_threshold: i32,
}

impl ModeModifier {
    /// `hran_threshold_bpm` は 7to9 連打回避のしきい値 BPM。0 以下で連打回避の判定をしない
    pub fn new(setting: ConvertSetting, hran_threshold_bpm: i32) -> Self {
        let hran_threshold = if hran_threshold_bpm <= 0 {
            0
        } else {
            (15000.0 / hran_threshold_bpm as f32).ceil() as i32
        };
        Self {
            setting,
            hran_threshold,
        }
    }

    pub fn assist_level(&self) -> AssistLevel {
        self.setting.assist()
    }

    /// 7KEYS を 9KEYS に並べ直す
    fn convert_seven_to_nine(&self, model: &mut BmsModel) {
        /// 各レーンの状態
        #[derive(Clone, Copy)]
        struct Lane {
            /// 押しているロングノートの移動元
            held: Option<usize>,
            last_note_time: i32,
            end_time: i32,
        }

        model.set_mode(Mode::Popn9K);
        // 皿と鍵盤1と余ったレーンの位置
        let (scratch, key, rest) = match self.setting.seven_to_nine_pattern() {
            1 => (0, 1, 8),
            2 => (0, 2, 1),
            4 => (7, 0, 8),
            5 => (8, 0, 7),
            6 => (8, 1, 0),
            _ => (1, 2, 0),
        };
        let mut lanes = [Lane {
            held: None,
            last_note_time: -100,
            end_time: -1,
        }; 9];
        for tl in &mut model.timelines {
            if !(tl.has_notes() || tl.has_hidden_notes()) {
                continue;
            }
            let time = tl.time();
            let is_in_order = if lanes[scratch].held.is_some() || lanes[rest].held.is_some() {
                lanes[scratch].held == Some(7)
            } else {
                let elapsed = |lane: usize| time - lanes[lane].last_note_time;
                let is_alternated = elapsed(scratch) >= elapsed(rest);
                match self.setting.seven_to_nine_type() {
                    1 => elapsed(scratch) > self.hran_threshold || is_alternated,
                    2 => is_alternated,
                    _ => true,
                }
            };
            let mut sources = [0; 9];
            for i in 0..7 {
                sources[key + i] = i;
            }
            (sources[scratch], sources[rest]) = if is_in_order { (7, 8) } else { (8, 7) };

            let notes = sources.map(|source| (tl.note(source), tl.hidden_note(source)));
            for (lane, (note, hidden)) in notes.into_iter().enumerate() {
                tl.set_note(&mut model.notes, lane, note);
                tl.set_hidden_note(&mut model.notes, lane, hidden);
                let Some(note) = note else { continue };
                let state = &mut lanes[lane];
                let long = model.notes[note].long_note();
                if long.is_some_and(|long| long.end) && time == state.end_time {
                    state.held = None;
                    state.end_time = -1;
                    continue;
                }
                if let Some(long) = long {
                    state.held = Some(sources[lane]);
                    if let Some(end) = long.pair.filter(|_| !long.end) {
                        state.end_time = model.notes[end].time();
                    }
                }
                state.last_note_time = time;
            }
        }
    }
}

impl PatternModifier for ModeModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let Some(mode) = self.setting.target(model.mode()) else {
            return self.assist_level();
        };
        match self.setting.convert {
            KeyModeConvert::Off => {}
            KeyModeConvert::SevenToNine => self.convert_seven_to_nine(model),
            KeyModeConvert::DoubleMirror | KeyModeConvert::Battle => {
                model.set_mode(mode);
                // 1P 側のレーンを 2P 側に複製する
                LaneShuffleModifier::battle().modify(model);
                if self.setting.double_mirror_scratch() == 1 {
                    AutoplayModifier::new(mode.scratch_key(), 0).modify(model);
                }
            }
        }
        self.assist_level()
    }
}

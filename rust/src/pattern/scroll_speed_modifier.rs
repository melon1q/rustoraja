use super::{AssistLevel, PatternModifier};
use crate::bms::model::BmsModel;
use crate::java_random::JavaRandom;

/// スクロールスピード変更に関するオプション
#[derive(Debug, Clone)]
pub enum ScrollSpeedModifier {
    /// スクロールスピード変更、ストップシーケンス無効化
    Remove,
    Add {
        /// スクロールを変更する小節単位
        section: i32,
        /// 変更するスクロール幅
        rate: f64,
        random: JavaRandom,
    },
}

impl ScrollSpeedModifier {
    /// `mode` は 0:REMOVE 1:ADD。それ以外の場合は `None`
    pub fn new(mode: i32, section: i32, rate: f64, random: JavaRandom) -> Option<Self> {
        match mode {
            0 => Some(Self::Remove),
            1 => Some(Self::Add {
                section,
                rate,
                random,
            }),
            _ => None,
        }
    }
}

impl PatternModifier for ScrollSpeedModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let Some(first) = model.timelines.first() else {
            return AssistLevel::None;
        };
        let (bpm, scroll) = (first.bpm, first.scroll);
        let mut assist = AssistLevel::None;
        match self {
            Self::Remove => {
                for tl in &mut model.timelines {
                    if tl.bpm != bpm || tl.scroll != scroll || tl.stop() != 0 {
                        assist = AssistLevel::LightAssist;
                    }
                    let section = bpm * tl.micro_time() as f64 / 240_000_000.0;
                    tl.set_section(&mut model.notes, section);
                    tl.micro_stop = 0;
                    tl.bpm = bpm;
                    tl.scroll = scroll;
                }
            }
            Self::Add {
                section,
                rate,
                random,
            } => {
                let mut current = scroll;
                let mut count = 0;
                for tl in &mut model.timelines {
                    if tl.section_line {
                        count += 1;
                        if count == *section {
                            current = scroll * (1.0 + random.next_double() * *rate * 2.0 - *rate);
                            count = 0;
                        }
                    }
                    tl.scroll = current;
                }
            }
        }
        assist
    }
}

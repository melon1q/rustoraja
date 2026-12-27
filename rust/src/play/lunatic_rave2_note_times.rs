use std::collections::HashMap;

use crate::bms::model::{BmsModel, TimeLine};

const STOP_UNIT_US: f64 = 240_000_000.0 / 192.0;

/// The notes that LR2 places in another millisecond than beatoraja.
///
/// LR2 rounds the position within a measure to single precision and adds up milliseconds in double
/// precision, while beatoraja keeps whole microseconds. Both are within a microsecond or so, but LR2
/// judges by the truncated millisecond.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LunaticRave2NoteTimes {
    /// Time in the chart as decoded -> a time in the millisecond that LR2 uses.
    moved: HashMap<i64, i64>,
    lead_ms: i64,
}

impl LunaticRave2NoteTimes {
    /// Needs the chart as decoded, before a margin is added at its start.
    pub fn new(model: &BmsModel) -> Self {
        Self::try_new(model).unwrap_or_default()
    }

    fn try_new(model: &BmsModel) -> Option<Self> {
        let timelines = &model.timelines;
        // LR2 puts an empty measure before a note at the very start. Its whole milliseconds only move the chart, but
        // the fraction decides when the notes reach the next millisecond.
        let lead = if starts_with_note(model) {
            240.0 / model.bpm * measure_length(timelines, 0) * 1000.0
        } else {
            0.0
        };
        if !lead.is_finite() {
            return None;
        }
        let lead_ms = lead as i64;

        let mut moved = HashMap::new();
        let mut measure: Option<i32> = None;
        let mut start = 0.0;
        let mut length = 1.0;
        let mut position = 0.0;
        let mut time_ms = lead;
        let mut stop = 0.0;
        let mut bpm = 0.0;
        for (i, timeline) in timelines.iter().enumerate() {
            let previous_length = length;
            if timeline.section_line {
                measure = Some(measure.map_or(0, |measure| measure + 1));
                start = timeline.section();
                length = measure_length(timelines, i);
            }
            let in_measure = ((timeline.section() - start) / length) as f32;
            let next = f64::from(measure?) + f64::from(in_measure);
            // The order of operations is LR2's: the last bit decides whether a whole millisecond is reached.
            if i > 0 {
                time_ms += 240.0 / bpm * previous_length * (next - position) * 1000.0 + stop;
            }
            position = next;
            bpm = timeline.bpm;
            if !(bpm > 0.0 && time_ms.is_finite()) {
                return None;
            }
            stop = stop_ms(timeline.micro_stop, bpm);
            let us = timeline.micro_time();
            let ms = time_ms as i64 - lead_ms;
            // Anything larger than rounding would separate the judging from the sound and the display.
            if ms != us / 1_000 && ((time_ms - lead) * 1_000.0 - us as f64).abs() < 1_000.0 {
                let last = if ms < us / 1_000 { 999 } else { 0 };
                moved.insert(us, ms * 1_000 + last);
            }
        }
        Some(Self { moved, lead_ms })
    }

    /// Whole milliseconds by which LR2 starts the chart later because of an empty first measure.
    pub fn lead_ms(&self) -> i64 {
        self.lead_ms
    }

    /// `margin_us`: time that was added at the start of the chart after decoding, in whole milliseconds
    pub fn get(&self, note_us: i64, margin_us: i64) -> i64 {
        let time = self.moved.get(&note_us.wrapping_sub(margin_us));
        time.map_or(note_us, |time| time.wrapping_add(margin_us))
    }
}

/// LR2 counts playable notes, #LNOBJ heads and invisible notes, but neither mines nor LNs of the LN channels.
fn starts_with_note(model: &BmsModel) -> bool {
    let first = &model.timelines[0];
    (0..first.lane_count()).any(|lane| {
        first.hidden_note(lane).is_some()
            || first.note(lane).is_some_and(|note| {
                let note = &model.notes[note];
                note.is_normal() || note.is_long() && model.lnobj > 0
            })
    })
}

/// The model only has the start of each measure. The length of the last one is unknown, and rarely anything but 1.
fn measure_length(timelines: &[TimeLine], index: usize) -> f64 {
    let next = timelines[index + 1..]
        .iter()
        .find(|timeline| timeline.section_line);
    next.map_or(1.0, |next| {
        let length = next.section() - timelines[index].section();
        // Drop the error of the subtraction to get the number written in the chart.
        let written = (length * 1e9).round_ties_even() / 1e9;
        if (written - length).abs() < 1e-10 {
            written
        } else {
            length
        }
    })
}

/// LR2 calculates with the #STOP value; beatoraja only keeps the resulting whole microseconds.
fn stop_ms(stop_us: i64, bpm: f64) -> f64 {
    let stop_us = stop_us as f64;
    let units = (stop_us * bpm / STOP_UNIT_US).round_ties_even();
    if (units * STOP_UNIT_US / bpm - stop_us).abs() <= 1.0 {
        units / 192.0 * (240_000.0 / bpm)
    } else {
        stop_us / 1_000.0
    }
}

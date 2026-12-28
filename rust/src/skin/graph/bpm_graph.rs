use std::sync::Arc;

use super::{draw_revealed, rgb};
use crate::bms::model::BmsModel;
use crate::graphics::{Color, Pixmap, TextureRegion};
use crate::java_hash::{hash_f64, sort_as_hash_map};
use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{Canvas, Placement, SkinObject, placed};
use crate::song::SongData;

/// 表示する、主なBPMに対する比率の範囲
const RATIOS: (f64, f64) = (1.0 / 8.0, 8.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BpmGraphColors {
    pub main: Color,
    pub min: Color,
    pub max: Color,
    pub other: Color,
    pub stop: Color,
    pub transition: Color,
}

impl Default for BpmGraphColors {
    fn default() -> Self {
        Self {
            main: rgb(0x00ff00),
            min: rgb(0x0000ff),
            max: rgb(0xff0000),
            other: rgb(0xffff00),
            stop: rgb(0xff00ff),
            transition: rgb(0x7f7f7f),
        }
    }
}

impl BpmGraphColors {
    /// 空の項目はもとの色のままにする
    pub fn parse([main, min, max, other, stop, transition]: [&str; 6]) -> Self {
        let read = |text: &str, default: Color| {
            let digits = text.chars().filter(char::is_ascii_hexdigit).take(6);
            Color::from_hex(&digits.collect::<String>()).unwrap_or(default)
        };
        let default = Self::default();
        Self {
            main: read(main, default.main),
            min: read(min, default.min),
            max: read(max, default.max),
            other: read(other, default.other),
            stop: read(stop, default.stop),
            transition: read(transition, default.transition),
        }
    }
}

/// BPMの変化
#[derive(Debug, Clone, Default)]
struct Speeds {
    /// BPM(停止中は 0)と、その始まりの時間(ms)
    changes: Vec<[f64; 2]>,
    main: f64,
    min: f64,
    max: f64,
}

impl Speeds {
    fn new(model: &BmsModel, previous_main: f64) -> Self {
        let mut speed = model.bpm;
        let mut changes = vec![[speed, 0.0]];
        let mut counts: Vec<(f64, usize)> = Vec::new();
        for timeline in &model.timelines {
            let notes = timeline.total_notes(&model.notes, model.lntype());
            let bits = timeline.bpm.to_bits();
            match counts.iter_mut().find(|(bpm, _)| bpm.to_bits() == bits) {
                Some((_, count)) => *count += notes,
                None => counts.push((timeline.bpm, notes)),
            }
            let next = if timeline.stop() > 0 {
                0.0
            } else {
                timeline.bpm * timeline.scroll
            };
            if speed != next {
                speed = next;
                changes.push([speed, f64::from(timeline.time())]);
            }
        }
        sort_as_hash_map(&mut counts, |(bpm, _)| hash_f64(*bpm));
        let (mut main, mut most) = (previous_main, 0);
        for (bpm, count) in counts {
            if count > most {
                (main, most) = (bpm, count);
            }
        }
        let end = model.timelines.last().map(|timeline| timeline.time());
        let end = end.map(f64::from);
        if let Some(end) = end.filter(|end| changes[changes.len() - 1][1] != *end) {
            changes.push([speed, end]);
        }
        Self {
            changes,
            main,
            min: model.min_bpm(),
            max: model.max_bpm(),
        }
    }
}

/// BPM推移のグラフ
pub struct SkinBpmGraph {
    placement: Placement,
    /// 全部表示するまでの時間(ms)
    delay: i64,
    line_width: i32,
    colors: BpmGraphColors,
    time: i64,
    song: Option<Arc<SongData>>,
    has_model: bool,
    main_bpm: f64,
    image: Option<TextureRegion>,
}

impl SkinBpmGraph {
    pub fn new(delay: i32, line_width: i32, colors: BpmGraphColors) -> Self {
        Self {
            placement: Placement::default(),
            delay: delay.max(0).into(),
            line_width: if line_width > 0 { line_width } else { 2 },
            colors,
            time: 0,
            song: None,
            has_model: false,
            main_bpm: 0.0,
            image: None,
        }
    }

    fn update(&mut self, state: StateRef) {
        let song = &state.main.resource.song;
        let is_same_song = match (&self.song, song) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        let model = song.as_ref().and_then(|song| song.model());
        if self.image.is_some() && is_same_song && (self.has_model || model.is_none()) {
            return;
        }
        self.song.clone_from(song);
        self.has_model = model.is_some();
        let information = song.as_ref().and_then(|song| song.information());
        let speeds = match (information, model) {
            (Some(information), _) => {
                let changes = information.speedchange_values().to_vec();
                let speeds = || changes.iter().map(|[speed, _]| *speed);
                Speeds {
                    main: information.mainbpm,
                    min: speeds().filter(|s| *s > 0.0).fold(f64::MAX, f64::min),
                    max: speeds().fold(0.0, f64::max),
                    changes,
                }
            }
            (None, Some(model)) => Speeds::new(model, self.main_bpm),
            (None, None) => Speeds::default(),
        };
        self.main_bpm = speeds.main;
        let length = song.as_ref().map(|song| song.length);
        self.image = Some(TextureRegion::from_pixmap(self.render(&speeds, length)));
    }

    fn render(&self, speeds: &Speeds, length: Option<i32>) -> Pixmap {
        let changes = &speeds.changes;
        if changes.len() < 2 || speeds.main <= 0.0 {
            return Pixmap::new(1, 1);
        }
        let region = self.placement.region;
        let (width, height) = (region.width.abs() as i32, region.height.abs() as i32);
        let mut pixmap = Pixmap::new(width as u32, height as u32);
        let end = changes[changes.len() - 1][1] as i32;
        let end = f64::from(length.map_or(end, |length| length.min(end)) + 1000);
        let line = self.line_width;
        let (low, high) = (RATIOS.0.log10(), RATIOS.1.log10());
        let x = |time: f64| (f64::from(width) * time / end) as i32;
        let y = |speed: f64| {
            let ratio = (speed / speeds.main).max(RATIOS.0).min(RATIOS.1);
            ((ratio.log10() - low) / (high - low) * f64::from(height - line)) as i32
        };
        let color = |speed: f64| {
            let colors = &self.colors;
            if speed == speeds.main {
                colors.main
            } else if speed == speeds.min {
                colors.min
            } else if speed == speeds.max {
                colors.max
            } else if speed <= 0.0 {
                colors.stop
            } else {
                colors.other
            }
        };
        for (index, [speed, start]) in changes.iter().enumerate() {
            let (start, bottom) = (x(*start), y(*speed));
            let next = changes.get(index + 1);
            if let Some([next, time]) = next {
                let next = y(*next);
                let length = (next - bottom).abs() - line;
                if length > 0 {
                    let from = bottom.min(next) + line;
                    pixmap.fill_rectangle(x(*time), from, line, length, self.colors.transition);
                }
            }
            let until = next.map_or(width, |[_, time]| x(*time));
            pixmap.fill_rectangle(start, bottom, until - start + line, line, color(*speed));
        }
        pixmap
    }
}

impl SkinObject for SkinBpmGraph {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.time = time;
        self.placement.prepare(time, state, (0.0, 0.0));
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        self.update(state.as_ref());
        let rate = if self.time >= self.delay {
            1.0
        } else {
            self.time as f32 / self.delay as f32
        };
        let width = (self.placement.region.width * rate).trunc();
        if let Some(image) = &self.image {
            draw_revealed(&self.placement, canvas, image, rate, width);
        }
    }
}

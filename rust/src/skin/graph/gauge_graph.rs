use super::{draw_revealed, rgb};
use crate::graphics::{Color, Pixmap, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::play::secondary_judging_group::GaugeHistory;
use crate::play::{Gauge, GrooveGauge};
use crate::player_resource::GaugeLog;
use crate::skin::object::{Canvas, Placement, SkinObject, placed};

/// 全部表示するまでの時間(ms)
const DELAY: i64 = 1500;
/// グラフ線の太さ
const LINE_WIDTH: i32 = 2;
/// ゲージの種類ごとの、色の番号
const COLOR_INDEXES: [usize; 10] = [0, 1, 2, 3, 4, 5, 3, 4, 5, 3];

/// ゲージの種類ごとの色
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaugeGraphColors {
    /// ボーダーより上の線
    pub upper_line: Color,
    /// ボーダーより上の背景
    pub upper: Color,
    /// ボーダーより下の線
    pub lower_line: Color,
    /// ボーダーより下の背景
    pub lower: Color,
}

impl GaugeGraphColors {
    pub const DEFAULT: [Self; 6] = [
        Self::new(rgb(0xff0000), rgb(0x440000), rgb(0xff00ff), rgb(0x440044)),
        Self::new(rgb(0xff0000), rgb(0x440000), rgb(0x00ffff), rgb(0x004444)),
        Self::new(rgb(0xff0000), rgb(0x440000), rgb(0x00ff00), rgb(0x004400)),
        Self::new(rgb(0xff0000), rgb(0x440000), rgb(0), rgb(0)),
        Self::new(rgb(0xffff00), rgb(0x444400), rgb(0), rgb(0)),
        Self::new(rgb(0xcccccc), rgb(0x444444), rgb(0), rgb(0)),
    ];

    pub const fn new(upper_line: Color, upper: Color, lower_line: Color, lower: Color) -> Self {
        Self {
            upper_line,
            upper,
            lower_line,
            lower,
        }
    }
}

/// 描いたゲージ
#[derive(Clone, PartialEq)]
struct Source {
    gauge_type: usize,
    /// 値の置き場所と数。別の記録に変わったことを見分ける
    values: (*const f32, usize),
    size: (i32, i32),
}

/// ゲージ遷移描画オブジェクト
pub struct SkinGaugeGraph {
    placement: Placement,
    colors: [GaugeGraphColors; 6],
    /// 表示するプレイヤー側 0:1P 1:2P(BATTLE の 2P。BATTLE 以外は表示しない)
    pub player: usize,
    line_width: i32,
    delay: i64,
    rate: f32,
    source: Option<Source>,
    images: Option<(TextureRegion, TextureRegion)>,
}

/// 描くゲージの記録
struct Record<'a> {
    gauge: &'a Gauge,
    gauge_type: usize,
    values: &'a [f32],
    timed: Option<&'a GaugeHistory>,
    /// コースの曲ごとの記録
    course: Option<&'a [GaugeLog]>,
}

impl<'a> Record<'a> {
    fn new(
        gauge: &'a GrooveGauge,
        log: &'a GaugeLog,
        gauge_type: usize,
        timed: Option<&'a GaugeHistory>,
        course: Option<&'a [GaugeLog]>,
    ) -> Option<Self> {
        Some(Self {
            gauge: gauge.gauges().get(gauge_type)?,
            gauge_type,
            values: log.get(gauge_type)?,
            timed,
            course,
        })
    }

    fn find(player: usize, state: StateRef<'a>) -> Option<Self> {
        let resource = &state.main.resource;
        if player == 1 {
            let gauge = resource.battle_groove_gauge.as_ref()?;
            let log = resource.battle_gauge.as_ref()?;
            return Self::new(gauge, log, gauge.gauge_type(), None, None);
        }
        let result = state.screen.result();
        let timed = result.and_then(|result| result.display_gauge_history());
        let (gauge, log) = match timed {
            Some(timed) => (&timed.gauge, &timed.values),
            None => (resource.groove_gauge.as_ref()?, resource.gauge.as_ref()?),
        };
        let gauge_type = match result {
            Some(result) => usize::try_from(result.gauge_type()).ok()?,
            None => gauge.gauge_type(),
        };
        let is_course = state.screen.kind() == crate::MainStateType::CourseResult;
        let course = is_course.then_some(&resource.course_gauges[..]);
        Self::new(gauge, log, gauge_type, timed, course)
    }
}

impl SkinGaugeGraph {
    /// `player`: 0 か 1
    pub fn new(colors: [GaugeGraphColors; 6], player: usize) -> Self {
        Self {
            placement: Placement::default(),
            colors,
            player: player.min(1),
            line_width: LINE_WIDTH,
            delay: DELAY,
            rate: 1.0,
            source: None,
            images: None,
        }
    }

    pub fn set_timing(&mut self, line_width: i32, delay: i32) {
        self.line_width = line_width.max(1);
        self.delay = i64::from(delay.max(0));
        self.images = None;
    }

    fn update(&mut self, record: &Record) {
        let region = self.placement.region;
        let source = Source {
            gauge_type: record.gauge_type,
            values: (record.values.as_ptr(), record.values.len()),
            size: (region.width as i32, region.height as i32),
        };
        if self.images.is_some() && self.source.as_ref() == Some(&source) {
            return;
        }
        let (width, height) = source.size;
        self.source = Some(source);
        let new_pixmap = || Pixmap::new(width.max(0) as u32, height.max(0) as u32);
        let colors = self.colors[COLOR_INDEXES.get(record.gauge_type).copied().unwrap_or(3)];
        let element = record.gauge.property();
        let mut background = new_pixmap();
        background.fill(colors.lower);
        let border = (region.height * element.border / element.max) as i32;
        let upper = (region.height * (element.max - element.border) / element.max) as i32;
        background.fill_rectangle(0, border, width, upper, colors.upper);
        let mut graph = GraphPen {
            pixmap: new_pixmap(),
            size: (region.width, region.height),
            colors,
            border: element.border,
            max: element.max,
            line_width: self.line_width,
        };
        if let Some(timed) = record.timed {
            graph.draw_timed(record.values, timed);
        } else if let Some(course) = record.course {
            let logs = course.iter().filter_map(|log| log.get(record.gauge_type));
            let logs: Vec<_> = logs.collect();
            let ends = logs.iter().scan(0, |end, log| {
                *end += log.len();
                Some(*end)
            });
            let ends: Vec<_> = ends.collect();
            let values: Vec<_> = logs.into_iter().flatten().copied().collect();
            graph.draw_samples(&values, &ends);
        } else {
            graph.draw_samples(record.values, &[]);
        }
        self.images = Some((
            TextureRegion::from_pixmap(background),
            TextureRegion::from_pixmap(graph.pixmap),
        ));
    }
}

struct GraphPen {
    pixmap: Pixmap,
    size: (f32, f32),
    colors: GaugeGraphColors,
    border: f32,
    max: f32,
    line_width: i32,
}

impl GraphPen {
    fn fill(&mut self, (x, y): (i32, i32), width: i32, height: i32, is_upper: bool) {
        let colors = self.colors;
        let color = if is_upper {
            colors.upper_line
        } else {
            colors.lower_line
        };
        self.pixmap.fill_rectangle(x, y, width, height, color);
    }

    /// 同じ間隔で記録した値。`ends` は曲の終わり
    fn draw_samples(&mut self, values: &[f32], ends: &[usize]) {
        let line_width = self.line_width;
        let (width, height) = self.size;
        let count = values.len() as f32;
        let x = |index: usize| (width * index as f32 / count) as i32;
        let max = self.max;
        let y = |value: f32| ((value / max) * (height - line_width as f32)) as i32;
        let border = y(self.border);
        for (index, value) in values.iter().enumerate() {
            let Some(before) = index.checked_sub(1) else {
                continue;
            };
            let left = x(before);
            if ends.contains(&index) {
                self.pixmap
                    .draw_line(left, 0, left, height as i32, Color::WHITE);
            }
            let (from, to) = (y(values[before]), y(*value));
            let was_upper = values[before] >= self.border;
            let is_upper = *value >= self.border;
            if was_upper == is_upper {
                let length = (to - from).abs() + line_width;
                self.fill((left, from.min(to)), line_width, length, is_upper);
            } else if is_upper {
                self.fill((left, from), line_width, border - from, false);
                self.fill((left, border), line_width, to - border + line_width, true);
            } else {
                self.fill((left, border), line_width, from - border + line_width, true);
                self.fill((left, to), line_width, border - to, false);
            }
            self.fill((left, to), x(index) - left, line_width, is_upper);
        }
        if let [_, .., last] = values
            && *last != -1.0
        {
            let left = x(values.len() - 1);
            let rest = (width - left as f32) as i32;
            self.fill((left, y(*last)), rest, line_width, *last >= self.border);
        }
    }

    /// 時間の付いた記録
    fn draw_timed(&mut self, values: &[f32], history: &GaugeHistory) {
        let line_width = self.line_width;
        let Some(first) = values.first() else {
            return;
        };
        let (width, height) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let max = self.max;
        let y = |value: f32| (value / max * (height - line_width) as f32) as i32;
        let border = y(self.border);
        let (mut last, mut left, mut bottom) = (*first, 0, y(*first));
        self.fill((0, bottom), 1, line_width, last >= self.border);
        for (value, time) in values.iter().zip(&history.times_us).skip(1) {
            let rate = *time as f64 / history.duration_us as f64;
            let x = (rate * f64::from(width - 1)) as i32;
            let next = y(*value);
            let is_upper = last >= self.border;
            self.fill((left, bottom), x - left, line_width, is_upper);
            let start = (x - line_width + 1).max(0);
            let thickness = x - start + 1;
            let (low, high) = (next.min(bottom), next.max(bottom) + line_width);
            if low < border {
                self.fill((start, low), thickness, high.min(border) - low, false);
            }
            if high > border {
                let from = low.max(border);
                self.fill((start, from), thickness, high - from, true);
            }
            (left, bottom, last) = (x, next, *value);
        }
    }
}

impl SkinObject for SkinGaugeGraph {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.rate = if self.delay == 0 || time >= self.delay {
            1.0
        } else {
            time as f32 / self.delay as f32
        };
        self.placement.prepare(time, state, (0.0, 0.0));
        if Record::find(self.player, state).is_none() {
            self.placement.is_visible = false;
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        if let Some(record) = Record::find(self.player, state.as_ref()) {
            self.update(&record);
        }
        let Some((background, graph)) = &self.images else {
            return;
        };
        let width = self.placement.region.width;
        draw_revealed(&self.placement, canvas, background, 1.0, width);
        let revealed = (width * self.rate).trunc();
        draw_revealed(&self.placement, canvas, graph, self.rate, revealed);
    }
}

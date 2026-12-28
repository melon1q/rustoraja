use super::color_or_red;
use crate::graphics::{Color, Pixmap, Rectangle, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{Canvas, Placement, SkinObject, placed};

/// 判定ごとの色
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JudgeColors(pub [Color; 5]);

impl JudgeColors {
    /// `is_transparent`: POOR を透過する
    pub fn parse(colors: [&str; 5], is_transparent: bool) -> Self {
        let mut colors = colors.map(color_or_red);
        if is_transparent {
            colors[4] = Color::CLEAR;
        }
        Self(colors)
    }

    /// 判定の幅を塗る。`center` は 0 ms の横の位置
    pub(super) fn draw(self, pixmap: &mut Pixmap, center: i32, area: &[[i32; 2]; 5]) {
        let height = pixmap.height() as i32;
        let (mut left, mut right) = (center, center + 1);
        for (color, [late, early]) in self.0.into_iter().zip(area) {
            let start = center + late.clamp(&-center, &center);
            let end = center + early.clamp(&-center, &center) + 1;
            if left > start {
                pixmap.fill_rectangle(start, 0, left - start, height, color);
                left = start;
            }
            if end > right {
                pixmap.fill_rectangle(right, 0, end - right, height, color);
                right = end;
            }
        }
    }
}

/// 10 ms ごとの目盛り
pub(super) fn draw_ticks(pixmap: &mut Pixmap, center: i32, width: i32) {
    for x in (center % 10..width).step_by(10) {
        pixmap.draw_line(x, 0, x, 1, Color::new(0.0, 0.0, 0.0, 0.25));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimingVisualizerSettings {
    /// スキン描画幅
    pub width: i32,
    /// 判定描画幅(ms)
    pub judge_width_millis: i32,
    /// 入力線の幅
    pub line_width: i32,
    pub line_color: String,
    pub center_color: String,
    pub judge_colors: JudgeColors,
    /// 線を減衰させる
    pub decays: bool,
}

/// 判定タイミングの可視化
pub struct SkinTimingVisualizer {
    placement: Placement,
    settings: TimingVisualizerSettings,
    line_color: Color,
    line: TextureRegion,
    /// 背景と、その判定の幅
    background: Option<([[i32; 2]; 5], TextureRegion)>,
}

impl SkinTimingVisualizer {
    pub fn new(mut settings: TimingVisualizerSettings) -> Self {
        settings.line_width = settings.line_width.clamp(1, 4);
        let mut line = Pixmap::new(settings.line_width as u32, 1);
        line.fill(Color::WHITE);
        Self {
            placement: Placement::default(),
            line_color: color_or_red(&settings.line_color),
            line: TextureRegion::from_pixmap(line),
            settings,
            background: None,
        }
    }

    fn render(&self, area: &[[i32; 2]; 5]) -> TextureRegion {
        let center = self.settings.judge_width_millis;
        let width = center * 2 + 1;
        let mut pixmap = Pixmap::new(width as u32, 1);
        let color = color_or_red(&self.settings.center_color);
        pixmap.fill_rectangle(center, 0, 1, 1, color);
        self.settings.judge_colors.draw(&mut pixmap, center, area);
        draw_ticks(&mut pixmap, center, width);
        TextureRegion::from_pixmap(pixmap)
    }
}

impl SkinObject for SkinTimingVisualizer {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        let Some(play) = state.screen.play().and_then(|play| play.parts()) else {
            self.placement.is_visible = false;
            return;
        };
        self.placement.prepare(time, state, (0.0, 0.0));
        let area = play.judge.timing_judge_area();
        if self.background.as_ref().is_none_or(|(old, _)| *old != area) {
            self.background = Some((area, self.render(&area)));
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let Some(play) = state.screen.play().and_then(|play| play.parts()) else {
            return;
        };
        if let Some((_, background)) = &self.background {
            self.placement.draw(canvas, background);
        }
        let center = i64::from(self.settings.judge_width_millis);
        let line_width = self.settings.line_width as f32;
        let judge_width = (self.settings.judge_width_millis * 2 + 1) as f32;
        let rate = self.settings.width as f32 / judge_width;
        let (recent, newest) = play.judge.recent_judges();
        let count = recent.len();
        let region = self.placement.region;
        for index in 0..count {
            let judge = recent[(newest + index + 1) % count];
            let judge = judge.map(|judge| judge / 1000);
            let Some(judge) = judge.filter(|judge| (-center..=center).contains(judge)) else {
                continue;
            };
            let mut area = Rectangle {
                x: region.x + (region.width - line_width) / 2.0 + judge as f32 * rate,
                width: line_width,
                ..region
            };
            if self.settings.decays {
                let count = count as f32;
                area.y += region.height * (count - index as f32) / count / 2.0;
                area.height = region.height * index as f32 / count;
            }
            let mut color = self.line_color;
            color.a = color.a / 100.0 * (index + 1) as f32;
            self.placement.draw_with(canvas, &self.line, area, color, 0);
        }
    }
}

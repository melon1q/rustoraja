use super::color_or_red;
use super::timing_visualizer::{JudgeColors, draw_ticks};
use crate::graphics::{Pixmap, TextureRegion};
use crate::java_math::round_half_up;
use crate::main_state::{StateMut, StateRef};
use crate::result::TimingDistribution;
use crate::skin::object::{Canvas, Placement, SkinObject, placed};

#[derive(Debug, Clone, PartialEq)]
pub struct TimingDistributionSettings {
    pub width: i32,
    /// 1 ms の幅
    pub line_width: i32,
    pub graph_color: String,
    pub average_color: String,
    pub deviation_color: String,
    pub judge_colors: JudgeColors,
    pub shows_average: bool,
    pub shows_deviation: bool,
}

/// 判定タイミング分布のグラフ
pub struct SkinTimingDistributionGraph {
    placement: Placement,
    settings: TimingDistributionSettings,
    source: Option<(TimingDistribution, [[i32; 2]; 5])>,
    image: Option<TextureRegion>,
}

impl SkinTimingDistributionGraph {
    pub fn new(settings: TimingDistributionSettings) -> Self {
        Self {
            placement: Placement::default(),
            settings,
            source: None,
            image: None,
        }
    }

    fn render(&self, distribution: &TimingDistribution, area: &[[i32; 2]; 5]) -> Pixmap {
        let settings = &self.settings;
        let width = settings.width.max(1);
        let width = width / settings.line_width.min(settings.width).max(1);
        let center = width / 2;
        let counts = distribution.counts();
        let most = counts.iter().copied();
        let height = most.fold(10, |max, count| {
            if max < count {
                count / 10 * 10 + 10
            } else {
                max
            }
        });
        let mut pixmap = Pixmap::new(width as u32, height as u32);
        // グラフエリア描画
        pixmap.fill_rectangle(center, 0, 1, height, settings.judge_colors.0[0]);
        settings.judge_colors.draw(&mut pixmap, center, area);
        draw_ticks(&mut pixmap, center, center * 2 + 1);
        let average = distribution.average();
        let deviation = distribution.standard_deviation();
        let round = |value: f32| round_half_up(value.into()) as i32;
        // 平均描画
        if settings.shows_average && average != f32::MAX {
            let x = center + round(average);
            pixmap.draw_line(x, 0, x, height, color_or_red(&settings.average_color));
        }
        // 偏差エリア描画
        if settings.shows_deviation && deviation != -1.0 {
            for deviation in [round(deviation), -round(deviation)] {
                let x = center
                    .saturating_add(round(average))
                    .saturating_add(deviation);
                pixmap.draw_line(x, 0, x, height, color_or_red(&settings.deviation_color));
            }
        }
        // グラフ描画
        let color = color_or_red(&settings.graph_color);
        let range = distribution.center();
        for time in (-center..width - center).filter(|time| time.abs() < range) {
            let count = counts[(range + time) as usize];
            pixmap.fill_rectangle(center + time, height - count, 1, count, color);
        }
        pixmap
    }
}

impl SkinObject for SkinTimingDistributionGraph {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        let result = state.screen.result();
        let area = result.and_then(|result| result.display_timing_judge_area(state.main));
        let (Some(result), Some(area)) = (result, area) else {
            self.placement.is_visible = false;
            return;
        };
        let distribution = result.timing_distribution();
        let is_same =
            |source: &(TimingDistribution, _)| (&source.0, &source.1) == (distribution, &area);
        if !self.source.as_ref().is_some_and(is_same) {
            self.source = Some((distribution.clone(), area));
            self.image = None;
        }
        self.placement.prepare(time, state, (0.0, 0.0));
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        if let (None, Some((distribution, area))) = (&self.image, &self.source) {
            self.image = Some(TextureRegion::from_pixmap(self.render(distribution, area)));
        }
        if let Some(image) = &self.image {
            self.placement.draw(canvas, image);
        }
    }
}

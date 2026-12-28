use super::color_or_red;
use super::timing_visualizer::JudgeColors;
use crate::graphics::{Color, Pixmap, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{Canvas, Placement, SkinObject, placed};

/// 平均の表示のしかた
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmaMode {
    Line,
    Triangle,
    Both,
}

impl EmaMode {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::Line),
            2 => Some(Self::Triangle),
            3 => Some(Self::Both),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HitErrorSettings {
    pub width: i32,
    /// 判定描画幅(ms)
    pub judge_width_millis: i32,
    pub line_width: i32,
    /// 線に判定の色を使うか
    pub uses_judge_colors: bool,
    /// ノーツごとの線を表示するか
    pub shows_errors: bool,
    pub ema_mode: Option<EmaMode>,
    pub line_color: String,
    pub center_color: String,
    pub judge_colors: JudgeColors,
    pub ema_color: String,
    /// 平均に新しい値を反映する割合
    pub alpha: f32,
    /// 表示するノーツの数
    pub window_length: i32,
    /// 古い線を短くするか
    pub decays: bool,
}

/// Early/Late HitError Visualization with EMA
pub struct SkinHitErrorVisualizer {
    placement: Placement,
    settings: HitErrorSettings,
    line_color: Color,
    center_color: Color,
    ema_color: Color,
    judge_area: Option<[[i32; 2]; 5]>,
    ema: i64,
    /// 画像と、描いたときの最新の判定の位置
    image: Option<(usize, TextureRegion)>,
}

impl SkinHitErrorVisualizer {
    pub fn new(mut settings: HitErrorSettings) -> Self {
        settings.line_width = settings.line_width.clamp(1, 4);
        settings.window_length = settings.window_length.clamp(1, 100);
        Self {
            placement: Placement::default(),
            line_color: color_or_red(&settings.line_color),
            center_color: color_or_red(&settings.center_color),
            ema_color: color_or_red(&settings.ema_color),
            settings,
            judge_area: None,
            ema: 0,
            image: None,
        }
    }

    fn color(&self, judge: i64, age: i32) -> Color {
        let settings = &self.settings;
        if !settings.uses_judge_colors {
            // 濃さは1を超えると0に戻る
            let newness = (settings.window_length - age) as f32;
            let alpha = self.line_color.a * newness / (settings.window_length as f32 / 2.0);
            let [red, green, blue, _] = self.line_color.to_rgba8();
            return Color::from_rgba8([red, green, blue, (alpha * 255.0) as i32 as u8]);
        }
        let area = self.judge_area.unwrap_or_default();
        let kind = area[..4]
            .iter()
            .position(|[late, early]| (i64::from(*late) + 1..i64::from(*early)).contains(&judge));
        settings.judge_colors.0[kind.unwrap_or(4)]
    }

    fn render(&mut self, recent: &[Option<i64>], newest: usize) -> Pixmap {
        let settings = &self.settings;
        let (length, line) = (settings.window_length, settings.line_width);
        let height = length * 2;
        let center = i64::from(settings.judge_width_millis);
        let judge_width = (settings.judge_width_millis * 2 + 1) as f32;
        let rate = settings.width as f32 / judge_width;
        let middle = (settings.width - line) / 2;
        let position = |judge: i64| middle + (judge.clamp(-center, center) as f32 * -rate) as i32;
        let mut pixmap = Pixmap::new(settings.width.max(0) as u32, height as u32);
        for age in (0..length).filter(|_| settings.shows_errors) {
            let index = (newest as i32 - age).rem_euclid(recent.len() as i32);
            let Some(judge) = recent[index as usize].map(|judge| judge / 1000) else {
                continue;
            };
            let (color, x) = (self.color(judge, age), position(judge));
            if settings.decays {
                pixmap.fill_rectangle(x, age, line, (length - age) * 2, color);
            } else {
                pixmap.fill_rectangle(x, 0, line, recent.len() as i32 * 2, color);
            }
        }
        pixmap.fill_rectangle(middle, 0, line, height, self.center_color);
        let Some(mode) = settings.ema_mode else {
            return pixmap;
        };
        let [late, early] = self.judge_area.unwrap_or_default()[3];
        let range = i64::from(late) + 1..i64::from(early);
        // 見逃しは無視する
        let last = recent[newest].map(|judge| judge / 1000);
        if let Some(last) = last.filter(|last| range.contains(last)) {
            self.ema += (settings.alpha * (last - self.ema) as f32) as i64;
        }
        let x = position(self.ema);
        if mode != EmaMode::Triangle {
            pixmap.fill_rectangle(x, 0, line, height, self.ema_color);
        }
        if mode != EmaMode::Line {
            let half_width = (f64::from(settings.width) * 0.01) as i32;
            let half_width = half_width + half_width % 2;
            pixmap.fill_pointer(x + line / 2, height / 3, half_width, self.ema_color);
        }
        pixmap
    }
}

impl SkinObject for SkinHitErrorVisualizer {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        let Some(play) = state.screen.play().and_then(|play| play.parts()) else {
            self.placement.is_visible = false;
            return;
        };
        self.placement.prepare(time, state, (0.0, 0.0));
        let area = Some(play.judge.timing_judge_area());
        if self.judge_area != area {
            self.judge_area = area;
            self.image = None;
            self.ema = 0;
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let Some(play) = state.screen.play().and_then(|play| play.parts()) else {
            return;
        };
        let (recent, newest) = play.judge.recent_judges();
        if self
            .image
            .as_ref()
            .is_none_or(|(drawn, _)| *drawn != newest)
        {
            let pixmap = self.render(recent, newest);
            self.image = Some((newest, TextureRegion::from_pixmap(pixmap)));
        }
        if let Some((_, image)) = &self.image {
            self.placement.draw(canvas, image);
        }
    }
}

//! 譜面や判定を画像にして表示するオブジェクト

mod bpm_graph;
mod gauge_graph;
mod hit_error_visualizer;
mod note_distribution_graph;
mod timing_distribution_graph;
mod timing_visualizer;

pub use bpm_graph::{BpmGraphColors, SkinBpmGraph};
pub use gauge_graph::{GaugeGraphColors, SkinGaugeGraph};
pub use hit_error_visualizer::{EmaMode, HitErrorSettings, SkinHitErrorVisualizer};
pub use note_distribution_graph::{
    NoteDistributionKind, NoteDistributionStyle, PlayedRange, SkinNoteDistributionGraph,
};
pub use timing_distribution_graph::{SkinTimingDistributionGraph, TimingDistributionSettings};
pub use timing_visualizer::{JudgeColors, SkinTimingVisualizer, TimingVisualizerSettings};

use crate::graphics::{Color, Rectangle, TextureRegion};
use crate::skin::object::{Canvas, Placement};

/// 読めない色は、異常を示す赤
pub(super) fn color_or_red(text: &str) -> Color {
    let is_hex = text.len() >= 6 && text.chars().all(|c| c.is_ascii_hexdigit());
    let color = is_hex.then(|| Color::from_hex(text)).flatten();
    color.unwrap_or(Color::RED)
}

const fn rgb(code: u32) -> Color {
    Color::new(
        ((code >> 16) & 0xff) as f32 / 255.0,
        ((code >> 8) & 0xff) as f32 / 255.0,
        (code & 0xff) as f32 / 255.0,
        1.0,
    )
}

/// 上下を逆にして、左から `rate` だけ描く。画像は切り詰め、幅は `width` にする
fn draw_revealed(
    placement: &Placement,
    canvas: &mut dyn Canvas,
    image: &TextureRegion,
    rate: f32,
    width: f32,
) {
    let mut image = image.clone();
    image.width = (image.texture.width() as f32 * rate) as i32;
    let region = placement.region;
    let area = Rectangle::new(region.x, region.y + region.height, width, -region.height);
    placement.draw_at(canvas, &image, area);
}

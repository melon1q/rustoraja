use crate::graphics::{Color, Pixmap, Rectangle, Texture, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::select::bar::{BarKind, DirectoryBar};
use crate::skin::object::{Canvas, Frame, Placement, SkinObject, SkinSource, placed};

const LAMP_COLORS: [u32; 11] = [
    0x404040, 0x800000, 0x800080, 0xff00ff, 0x40ff40, 0xf0c000, 0xffffff, 0xffff88, 0x88ffff,
    0xff8888, 0xff0000,
];
const RANK_COLORS: [u32; 28] = [
    0x404040, 0x400040, 0x400040, 0x400040, 0x400040, 0x400040, 0x400000, 0x400000, 0x400000,
    0x404000, 0x404000, 0x404000, 0x00c000, 0x00c000, 0x00c000, 0x00c080, 0x00c080, 0x00c080,
    0xf08000, 0xf08000, 0xf08000, 0xe0e0e0, 0xe0e0e0, 0xe0e0e0, 0xffff44, 0xffff44, 0xffff44,
    0xffffcc,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistributionKind {
    /// クリアランプ
    Lamp,
    /// スコアランク
    Rank,
}

impl DistributionKind {
    fn colors(self) -> &'static [u32] {
        match self {
            Self::Lamp => &LAMP_COLORS,
            Self::Rank => &RANK_COLORS,
        }
    }

    /// 必要な画像の数
    pub fn image_count(self) -> usize {
        self.colors().len()
    }

    fn default_images(self) -> Vec<SkinSource> {
        let colors = self.colors();
        let mut pixmap = Pixmap::new(colors.len() as u32, 1);
        for (x, color) in (0..).zip(colors) {
            let [_, red, green, blue] = color.to_be_bytes();
            pixmap.set_pixel(x, 0, [red, green, blue, 0xff]);
        }
        let texture = Texture::new(pixmap);
        let regions =
            (0..colors.len() as i32).map(|x| TextureRegion::new(texture.clone(), x, 0, 1, 1));
        regions.map(SkinSource::from).collect()
    }
}

/// フォルダのランプ分布、ランク分布に使用される棒グラフ
pub struct SkinDistributionGraph {
    placement: Placement,
    kind: DistributionKind,
    images: Vec<SkinSource>,
    current: Vec<Frame>,
}

impl SkinDistributionGraph {
    /// `images` を省けば、決まった色を使う
    pub fn new(kind: DistributionKind, images: Option<Vec<SkinSource>>) -> Self {
        Self {
            placement: Placement::default(),
            kind,
            images: images.unwrap_or_else(|| kind.default_images()),
            current: Vec::new(),
        }
    }

    pub fn draw_directory(&self, canvas: &mut dyn Canvas, bar: &DirectoryBar, offset: (f32, f32)) {
        let counts = match self.kind {
            DistributionKind::Lamp => bar.lamps().to_vec(),
            DistributionKind::Rank => bar.ranks().to_vec(),
        };
        let total: i32 = bar.lamps().iter().sum();
        if total == 0 {
            return;
        }
        let region = self.placement.region;
        let width = |count: i32| count as f32 * region.width / total as f32;
        let mut before = 0;
        for (count, image) in counts.into_iter().zip(&self.current).rev() {
            let area = Rectangle {
                x: region.x + width(before) + offset.0,
                y: region.y + offset.1,
                width: width(count),
                ..region
            };
            if let Some(image) = image {
                self.placement.draw_plain(canvas, image, area, Color::WHITE);
            }
            before += count;
        }
    }
}

impl SkinObject for SkinDistributionGraph {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        if !state.main.config.folderlamp {
            self.placement.is_visible = false;
            return;
        }
        self.placement.prepare(time, state, (0.0, 0.0));
        let images = self.images.iter_mut();
        self.current = images.map(|image| image.image(time, state)).collect();
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let select = state.screen.select();
        if let Some(bar) = select.and_then(|select| select.selected_bar())
            && let BarKind::Directory(directory) = &bar.kind
        {
            self.draw_directory(canvas, directory, (0.0, 0.0));
        }
    }
}

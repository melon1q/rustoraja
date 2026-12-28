use super::{Canvas, Digits, Placement, SkinOffset};
use crate::graphics::{Rectangle, TextureRegion};

/// 桁が余るときの寄せ方
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Align {
    /// 余りを残す
    #[default]
    None,
    /// 余りの分だけ寄せる
    Full,
    /// 余りの半分だけ寄せる
    Half,
}

impl Align {
    pub fn from_id(id: i32) -> Self {
        match id {
            0 => Self::None,
            1 => Self::Full,
            _ => Self::Half,
        }
    }
}

/// 数字を並べた画像
#[derive(Default)]
pub(super) struct NumberImages {
    /// 桁ごとの画像。空白は `None`
    pub images: Vec<Option<TextureRegion>>,
    pub align: Align,
    pub space: i32,
    pub space_scale: f32,
    /// 桁ごとの位置と大きさの調整
    pub offsets: Vec<SkinOffset>,
    /// 今の表示幅
    pub length: f32,
    shift: f32,
}

impl NumberImages {
    pub fn new(align: Align, space: i32) -> Self {
        Self {
            align,
            space,
            space_scale: 1.0,
            ..Self::default()
        }
    }

    /// 桁ごとの画像の番号を決める。用意されていない番号があれば `false`
    pub fn set(&mut self, digits: &Digits, indices: &[Option<usize>]) -> bool {
        self.images.clear();
        for &index in indices {
            let image = match index {
                None => None,
                Some(index) => match digits.get(index) {
                    Some(image) => image.clone(),
                    None => return false,
                },
            };
            self.images.push(image);
        }
        true
    }

    /// 1桁の幅
    fn pitch(&self, region: Rectangle) -> f32 {
        region.width + self.space as f32 * self.space_scale
    }

    /// `blanks`: 空白の桁の数
    pub fn arrange(&mut self, region: Rectangle, blanks: usize) {
        let pitch = self.pitch(region);
        self.length = pitch * (self.images.len() as f32 - blanks as f32);
        self.shift = match self.align {
            Align::None => 0.0,
            Align::Full => pitch * blanks as f32,
            Align::Half => pitch * 0.5 * blanks as f32,
        };
    }

    /// `direction`: 寄せる向き。左なら -1
    pub fn draw(&self, canvas: &mut dyn Canvas, placement: &Placement, direction: f32) {
        let region = placement.region;
        let pitch = self.pitch(region);
        for (index, image) in self.images.iter().enumerate() {
            let Some(image) = image else {
                continue;
            };
            let mut area = region;
            area.x = region.x + pitch * index as f32 + self.shift * direction;
            if let Some(offset) = self.offsets.get(index) {
                area.x += offset.x;
                area.y += offset.y;
                area.width += offset.w;
                area.height += offset.h;
            }
            placement.draw_at(canvas, image, area);
        }
    }
}

use std::rc::Rc;

use crate::graphics::TextureRegion;

/// 1文字の形。大きさは拡大する前の値
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub character: char,
    /// 空白なら `None`
    pub image: Option<TextureRegion>,
    pub width: i32,
    pub height: i32,
    pub xoffset: i32,
    /// 大文字の上端から画像の下端まで。上が正
    pub yoffset: i32,
    pub xadvance: i32,
    /// 画像に距離を収めている
    pub is_distance_field: bool,
    /// 主フォントではなく、代替フォントのもの
    pub is_fallback: bool,
}

/// フォント全体の寸法
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Metrics {
    pub pad_top: f32,
    pub pad_right: f32,
    pub pad_bottom: f32,
    pub pad_left: f32,
    pub line_height: f32,
    pub cap_height: f32,
    pub ascent: f32,
    pub descent: f32,
    /// 次の行までの距離。下向きなので負
    pub down: f32,
    pub space_xadvance: f32,
    pub x_height: f32,
}

impl Metrics {
    /// 拡大した寸法。文字の幅に使うものは横に、高さに使うものは縦に合わせる
    pub fn scaled(self, (x, y): (f32, f32)) -> Self {
        Self {
            pad_top: self.pad_top * y,
            pad_right: self.pad_right * x,
            pad_bottom: self.pad_bottom * y,
            pad_left: self.pad_left * x,
            line_height: self.line_height * y,
            cap_height: self.cap_height * y,
            ascent: self.ascent * y,
            descent: self.descent * y,
            down: self.down * y,
            space_xadvance: self.space_xadvance * x,
            x_height: self.x_height * y,
        }
    }
}

/// 文字の形の供給元
pub trait Typeface {
    fn metrics(&self) -> Metrics;
    /// 使える文字の形。どのフォントにもなければ欠落記号、それもなければ `None`
    fn glyph(&self, character: char) -> Option<Rc<Glyph>>;
    fn kerning(&self, first: &Glyph, second: &Glyph) -> i32;
    /// 画像を整数の位置に合わせて描くか
    fn uses_integer_positions(&self) -> bool;
}

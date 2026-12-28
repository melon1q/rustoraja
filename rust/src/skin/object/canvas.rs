use crate::graphics::{Color, Rectangle, Shader, Texture, TextureRegion};

/// 合成のしかた。番号はスキンに書く値
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    #[default]
    Normal,
    /// 加算
    Additive,
    /// 減算。今のところ加算と同じ描画になる
    Subtractive,
    /// 乗算
    Multiply,
    /// 反転
    Invert,
}

impl Blend {
    /// 知らない番号は通常の合成
    pub fn from_id(id: i32) -> Self {
        match id {
            2 => Self::Additive,
            3 => Self::Subtractive,
            4 => Self::Multiply,
            9 => Self::Invert,
            _ => Self::Normal,
        }
    }
}

/// 距離を収めたフォントの、縁取りと影
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outline {
    pub outline_distance: f32,
    pub outline_color: Color,
    pub shadow_color: Color,
    pub shadow_smoothing: f32,
    /// テクスチャの大きさに対する比率
    pub shadow_offset: (f32, f32),
}

/// 画像の塗り方
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub color: Color,
    pub blend: Blend,
    pub shader: Shader,
    pub outline: Option<Outline>,
}

impl Default for Paint {
    fn default() -> Self {
        Self::new(Color::WHITE)
    }
}

impl Paint {
    pub const fn new(color: Color) -> Self {
        Self {
            color,
            blend: Blend::Normal,
            shader: Shader::Normal,
            outline: None,
        }
    }
}

/// 回転。中心は左下を (0, 0)、右上を (1, 1) とした位置。角度は反時計回り(度)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rotation {
    pub center: (f32, f32),
    pub angle: f32,
}

/// 描画先。座標は左下から
pub trait Canvas {
    fn draw(
        &mut self,
        image: &TextureRegion,
        area: Rectangle,
        rotation: Option<Rotation>,
        paint: &Paint,
    );

    /// 画像全体を描く
    fn draw_texture(&mut self, texture: &Texture, area: Rectangle, paint: &Paint) {
        self.draw(&texture.clone().into(), area, None, paint);
    }

    /// 範囲の外を描かないようにする。描ける部分がなければ `false` で、[`pop_clip`](Self::pop_clip) は要らない
    fn push_clip(&mut self, area: Rectangle) -> bool;

    fn pop_clip(&mut self);
}

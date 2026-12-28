use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use unicode_normalization::UnicodeNormalization;

use super::bitmap_font::BitmapTypeface;
use super::font_file::Style;
use super::layout::{Fit, Layout, TextAlign};
use super::typeface::{Glyph, Typeface};
use super::vector_typeface::VectorTypeface;
use crate::graphics::{Color, Rectangle, Shader};
use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{Canvas, Outline, Paint, Placement, SkinObject, placed};
use crate::skin::property::{StringProperty, Writer};

/// 覚えておく文字列の数。超えたら全部忘れる
const MAX_LAYOUTS: usize = 512;

/// 幅に収まらない文字の扱い
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Overflow {
    #[default]
    Overflow,
    /// 横に縮める
    Shrink,
    Truncate,
}

impl Overflow {
    pub fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Shrink,
            2 => Self::Truncate,
            _ => Self::Overflow,
        }
    }
}

/// 文字のフォント
pub enum TextFont {
    Vector(VectorTypeface),
    /// LR2 image fonts scale with the destination height.
    Image(BitmapTypeface),
    /// `size` は描く大きさ
    Bitmap {
        typeface: BitmapTypeface,
        size: f32,
    },
}

impl TextFont {
    fn typeface(&self) -> &dyn Typeface {
        match self {
            Self::Vector(typeface) => typeface,
            Self::Image(typeface) => typeface,
            Self::Bitmap { typeface, .. } => typeface,
        }
    }

    fn scale(&self, region: Rectangle) -> f32 {
        match self {
            Self::Vector(typeface) if region.height > 0.0 && typeface.size() > 0 => {
                region.height / typeface.size() as f32
            }
            Self::Vector(_) => 1.0,
            Self::Image(typeface) => region.height / typeface.font().original_size,
            Self::Bitmap { typeface, size } => size / original_size(typeface, *size),
        }
    }

    fn is_distance_field(&self) -> bool {
        matches!(self, Self::Bitmap { typeface, .. } if typeface.font().font_type.is_distance_field())
    }
}

fn original_size(typeface: &BitmapTypeface, size: f32) -> f32 {
    let original = typeface.font().original_size;
    if original == 0.0 { size } else { original }
}

/// 縁取りと影
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextEffects {
    pub outline_color: Color,
    pub outline_width: f32,
    pub shadow_color: Color,
    pub shadow_offset: (f32, f32),
    pub shadow_smoothness: f32,
}

impl Default for TextEffects {
    fn default() -> Self {
        Self {
            outline_color: Color::CLEAR,
            outline_width: 0.0,
            shadow_color: Color::CLEAR,
            shadow_offset: (0.0, 0.0),
            shadow_smoothness: 0.0,
        }
    }
}

/// 並べ方を決めた条件
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Arrangement {
    width: f32,
    scale: f32,
    align: TextAlign,
    overflow: Overflow,
    is_wrapping: bool,
}

#[derive(Default)]
struct Layouts {
    arrangement: Arrangement,
    layouts: HashMap<Box<str>, Rc<Layout>>,
}

/// テキストオブジェクト
pub struct SkinText {
    placement: Placement,
    font: TextFont,
    property: Option<StringProperty>,
    /// `property` がなければ、いつもこの文字列を描く
    pub constant: String,
    pub align: TextAlign,
    pub overflow: Overflow,
    pub is_wrapping: bool,
    pub is_editable: bool,
    pub writer: Option<Writer<String>>,
    /// 文字を入力している間は、入力欄が代わりに描く
    pub is_being_edited: bool,
    effects: TextEffects,
    text: String,
    layouts: RefCell<Layouts>,
}

impl SkinText {
    pub fn new(font: TextFont, property: Option<StringProperty>) -> Self {
        Self {
            placement: Placement::default(),
            font,
            property,
            constant: String::new(),
            align: TextAlign::Left,
            overflow: Overflow::Overflow,
            is_wrapping: false,
            is_editable: false,
            writer: None,
            is_being_edited: false,
            effects: TextEffects::default(),
            text: String::new(),
            layouts: RefCell::default(),
        }
    }

    pub fn font(&self) -> &TextFont {
        &self.font
    }

    pub fn effects(&self) -> &TextEffects {
        &self.effects
    }

    pub fn set_effects(&mut self, effects: TextEffects) {
        self.effects = effects;
        let is_distance_field = self.font.is_distance_field();
        let TextFont::Bitmap { typeface, size } = &mut self.font else {
            return;
        };
        let size = original_size(typeface, *size).trunc().max(1.0);
        let border_width = if effects.outline_width > 0.0 {
            effects.outline_width.max(1.0)
        } else if is_distance_field {
            // 暗い背景でも見えるようにする
            (size * 0.05).round().max(1.0)
        } else {
            0.0
        };
        let (x, y) = effects.shadow_offset;
        typeface.set_style(Style {
            border_width,
            border_color: effects.outline_color,
            shadow_offset: (x as i32, y as i32),
            shadow_color: effects.shadow_color,
        });
        *self.layouts.borrow_mut() = Layouts::default();
    }

    /// 今の文字列
    pub fn text(&self) -> &str {
        &self.text
    }

    /// 文字を入力する欄
    pub fn input_bounds(&self) -> Rectangle {
        Rectangle {
            x: self.left(),
            ..self.placement.region
        }
    }

    /// 入力中の文字の並べ方。拡大縮小できないフォントなら `None`
    pub fn input_layout(&self, text: &str) -> Option<Layout> {
        let TextFont::Vector(typeface) = &self.font else {
            return None;
        };
        let scale = self.font.scale(self.placement.region);
        let (align, fit) = (TextAlign::Left, Fit::Overflow);
        Some(Layout::new(typeface, text, (scale, scale), 0.0, align, fit))
    }

    fn left(&self) -> f32 {
        let region = self.placement.region;
        match self.align {
            TextAlign::Left => region.x,
            TextAlign::Center => region.x - region.width / 2.0,
            TextAlign::Right => region.x - region.width,
        }
    }

    fn layout(&self, text: &str) -> Rc<Layout> {
        let arrangement = Arrangement {
            width: self.placement.region.width,
            scale: self.font.scale(self.placement.region),
            align: self.align,
            overflow: self.overflow,
            is_wrapping: self.is_wrapping,
        };
        let mut layouts = self.layouts.borrow_mut();
        if layouts.arrangement != arrangement || layouts.layouts.len() >= MAX_LAYOUTS {
            layouts.arrangement = arrangement;
            layouts.layouts.clear();
        }
        if let Some(layout) = layouts.layouts.get(text) {
            return layout.clone();
        }
        let layout = Rc::new(self.make_layout(text, arrangement));
        layouts.layouts.insert(text.into(), layout.clone());
        layout
    }

    fn make_layout(&self, text: &str, arrangement: Arrangement) -> Layout {
        let text: String = text.nfc().collect();
        let Arrangement { width, scale, .. } = arrangement;
        let fit = match self.overflow {
            _ if self.is_wrapping => Fit::Wrap,
            Overflow::Truncate => Fit::Truncate,
            Overflow::Overflow | Overflow::Shrink => Fit::Overflow,
        };
        let shrinks = !self.is_wrapping && self.overflow == Overflow::Shrink;
        let layout =
            |scale| Layout::new(self.font.typeface(), &text, scale, width, self.align, fit);
        if shrinks
            && width <= 0.0
            && matches!(self.font, TextFont::Bitmap { .. } | TextFont::Image(_))
        {
            return Layout::default();
        }
        let natural = layout((scale, scale));
        if shrinks && natural.width > width {
            return layout((scale * (width / natural.width), scale));
        }
        natural
    }

    /// 今の設定での文字列の幅
    pub fn width_of(&self, text: &str) -> f32 {
        self.layout(text).width
    }

    /// 決まった文字列を描く。`offset` は描画先からのずれ
    pub fn draw_text(&self, canvas: &mut dyn Canvas, text: &str, offset: (f32, f32)) {
        if text.is_empty() {
            return;
        }
        let layout = self.layout(text);
        let region = self.placement.region;
        let x = self.left() + offset.0;
        let y = region.y + offset.1 + region.height;
        let color = self.placement.color;
        let (dx, dy) = self.effects.shadow_offset;
        let is_distance_field = self.font.is_distance_field();
        if (dx, dy) != (0.0, 0.0) && !is_distance_field {
            let shadow = Color::new(color.r / 2.0, color.g / 2.0, color.b / 2.0, color.a);
            layout.draw(canvas, (x + dx, y - dy), |glyph| self.paint(glyph, shadow));
        } else if (dx, dy) != (0.0, 0.0) {
            // 距離を収めた文字の影は、文字と一緒に描く
            let mut shadow = self.effects.shadow_color;
            shadow.a *= color.a;
            let (scale_x, scale_y) = layout.scale();
            let position = (x + dx * scale_x, y - dy * scale_y);
            layout.draw(canvas, position, |glyph| {
                let is_plain = glyph.is_fallback && !glyph.is_distance_field;
                self.paint(glyph, shadow).filter(|_| is_plain)
            });
        }
        layout.draw(canvas, (x, y), |glyph| self.paint(glyph, color));
    }

    fn paint(&self, glyph: &Glyph, color: Color) -> Option<Paint> {
        let mut paint = Paint::new(color);
        let TextFont::Bitmap { typeface, .. } = &self.font else {
            if self.placement.filter != 0 {
                paint.shader = Shader::Linear;
            }
            return Some(paint);
        };
        paint.shader = Shader::Bilinear;
        if glyph.is_distance_field && self.font.is_distance_field() {
            let effects = &self.effects;
            let (width, height) = typeface.font().page_size;
            paint.shader = Shader::DistanceField;
            paint.outline = Some(Outline {
                outline_distance: (0.5 - effects.outline_width / 2.0).max(0.1),
                outline_color: effects.outline_color,
                shadow_color: effects.shadow_color,
                shadow_smoothing: effects.shadow_smoothness / 2.0,
                shadow_offset: (
                    effects.shadow_offset.0 / width.max(1.0),
                    effects.shadow_offset.1 / height.max(1.0),
                ),
            });
        }
        Some(paint)
    }
}

impl SkinObject for SkinText {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        self.text = match &self.property {
            Some(property) => property(state),
            None => self.constant.clone(),
        };
        if self.text.is_empty() && !(self.is_editable && self.writer.is_some()) {
            self.placement.is_visible = false;
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        if !self.is_being_edited {
            self.draw_text(canvas, &self.text, (0.0, 0.0));
        }
    }
}

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::font_file::{FontFile, Style};
use super::typeface::{Glyph, Metrics, Typeface};
use crate::graphics::{Pixmap, TextureRegion};

/// 欠落記号の候補 (□, ▢, ☐, ■, ?)。順序が優先順位
pub(super) const MISSING_MARKERS: [char; 5] = ['□', '▢', '☐', '■', '?'];

/// 主フォントと代替フォント
#[derive(Clone, Default)]
pub struct FontChain {
    pub(super) primary: Option<Rc<FontFile>>,
    /// スキンの指定したもの、共通のものの順
    pub(super) fallbacks: Rc<[Rc<FontFile>]>,
}

impl FontChain {
    /// 寸法の基準にするフォント
    pub fn base(&self) -> Option<&Rc<FontFile>> {
        self.primary.as_ref().or(self.fallbacks.first())
    }

    fn fonts(&self) -> impl Iterator<Item = &Rc<FontFile>> {
        self.primary.iter().chain(self.fallbacks.iter())
    }

    /// 最初に作れた形を返す。作り方は `make` が決める
    pub(super) fn find(
        &self,
        character: char,
        mut make: impl FnMut(&FontFile) -> Option<Glyph>,
    ) -> Option<Glyph> {
        let mut fonts = self.fonts().filter(|font| font.has(character));
        fonts.find_map(|font| make(font))
    }
}

/// 拡大縮小できるフォントを、決まった大きさで使う
pub struct VectorTypeface {
    chain: FontChain,
    base: Rc<FontFile>,
    size: i32,
    metrics: Metrics,
    glyphs: RefCell<HashMap<char, Rc<Glyph>>>,
}

impl VectorTypeface {
    /// 使えるフォントがなければ `None`
    pub fn new(chain: FontChain, size: i32) -> Option<Self> {
        let base = chain.base()?.clone();
        let metrics = base.metrics(size);
        Some(Self {
            chain,
            base,
            size,
            metrics,
            glyphs: RefCell::default(),
        })
    }

    pub fn size(&self) -> i32 {
        self.size
    }

    fn make(&self, character: char) -> Glyph {
        let find = |character| {
            self.chain.find(character, |font| {
                font.glyph(character, self.size, &self.base, &Style::PLAIN)
            })
        };
        let glyph = find(character).or_else(|| MISSING_MARKERS.into_iter().find_map(find));
        Glyph {
            character,
            ..glyph.unwrap_or_else(|| missing_box(self.size))
        }
    }
}

/// どのフォントにもない文字の、中抜きの四角
fn missing_box(size: i32) -> Glyph {
    let height = size.max(8);
    let width = ((height as f32 * 0.75).round() as i32).max(6);
    let stroke = (height / 12).max(1);
    let mut pixmap = Pixmap::new(width as u32, height as u32);
    for y in 0..height {
        for x in 0..width {
            let edge = x.min(y).min(width - 1 - x).min(height - 1 - y);
            if edge < stroke {
                pixmap.set_pixel(x, y, [0xff; 4]);
            }
        }
    }
    Glyph {
        character: '□',
        image: Some(TextureRegion::from_pixmap(pixmap)),
        width,
        height,
        xoffset: 0,
        yoffset: -height,
        xadvance: width + stroke,
        is_distance_field: false,
        is_fallback: true,
    }
}

impl Typeface for VectorTypeface {
    fn metrics(&self) -> Metrics {
        self.metrics
    }

    fn glyph(&self, character: char) -> Option<Rc<Glyph>> {
        let mut glyphs = self.glyphs.borrow_mut();
        let glyph = glyphs.entry(character);
        Some(
            glyph
                .or_insert_with(|| Rc::new(self.make(character)))
                .clone(),
        )
    }

    fn kerning(&self, first: &Glyph, second: &Glyph) -> i32 {
        if first.is_fallback || second.is_fallback {
            return 0;
        }
        self.base
            .kerning(first.character, second.character, self.size)
    }

    fn uses_integer_positions(&self) -> bool {
        true
    }
}

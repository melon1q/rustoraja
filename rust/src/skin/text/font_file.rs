use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{fs, io};

use ab_glyph::{Font as _, FontVec, GlyphId, OutlinedGlyph, VariableFont as _};
use owned_ttf_parser::{Face, Tag};

use super::fallback_font_policy::{Languages, Script};
use super::typeface::{Glyph, Metrics};
use crate::graphics::{Color, Pixmap, TextureRegion};

/// 大文字の高さの基準にする文字
const CAPITALS: &str = "MNBDCEFKAGHIJLOPQRSTUVWXYZ";
/// 小文字の高さの基準にする文字
const LOWER: &str = "xeaonsrcumvwz";
/// 濃さの補正
const GAMMA: f32 = 1.8;
/// 文字の形の生成に使う、可変フォントの太さの軸
const WEIGHT: &[u8; 4] = b"wght";

/// 文字の縁取りと影
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub border_width: f32,
    pub border_color: Color,
    pub shadow_offset: (i32, i32),
    pub shadow_color: Color,
}

impl Style {
    pub const PLAIN: Self = Self {
        border_width: 0.0,
        border_color: Color::BLACK,
        shadow_offset: (0, 0),
        shadow_color: Color::BLACK,
    };
}

/// 開いた TrueType / OpenType フォント
pub struct FontFile {
    font: FontVec,
    languages: Languages,
    /// カーニング表があるか
    has_kerning: bool,
    baselines: RefCell<HashMap<i32, i32>>,
}

fn table_languages(face: &Face, kind: &[u8; 4]) -> Vec<String> {
    let read = || {
        let table = face.raw_face().table(Tag::from_bytes(b"meta"))?;
        let word = |at: usize| {
            let bytes = table.get(at..at + 4)?;
            Some(u32::from_be_bytes(bytes.try_into().ok()?) as usize)
        };
        let count = word(12)?;
        let record = (0..count.min(table.len() / 12)).map(|index| 16 + index * 12);
        let record = record
            .into_iter()
            .find(|at| table.get(*at..at + 4) == Some(kind))?;
        let start = word(record + 4)?;
        std::str::from_utf8(table.get(start..start.checked_add(word(record + 8)?)?)?).ok()
    };
    let tags = read().unwrap_or_default().split(',');
    tags.map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

impl FontFile {
    /// `weight`: 可変フォントを開く太さ。最も近い名前付きの太さを使う
    pub fn open(path: &Path, weight: Option<f32>) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let invalid = |error| io::Error::new(io::ErrorKind::InvalidData, error);
        let parsed = &Face::parse(&bytes, 0).map_err(invalid)?;
        let has = |character: char| parsed.glyph_index(character).is_some();
        let scripts = Script::ALL.into_iter().filter(|script| {
            let assigned = script.characters().count();
            script.characters().filter(|c| has(*c)).count() * 2 >= assigned
        });
        let languages = Languages {
            design: table_languages(parsed, b"dlng"),
            supported: table_languages(parsed, b"slng"),
            scripts: scripts.collect(),
            has_latin: ('A'..='Z').chain('a'..='z').any(has),
        };
        let has_kerning = parsed.tables().kern.is_some();
        let nearest = weight.and_then(|weight| named_weight(parsed, weight));
        let mut font = FontVec::try_from_vec(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if let Some(weight) = nearest {
            font.set_variation(WEIGHT, weight);
        }
        Ok(Self {
            font,
            languages,
            has_kerning,
            baselines: RefCell::default(),
        })
    }

    pub fn languages(&self) -> &Languages {
        &self.languages
    }

    fn id(&self, character: char) -> Option<GlyphId> {
        let id = self.font.glyph_id(character);
        (id.0 != 0).then_some(id)
    }

    pub fn has(&self, character: char) -> bool {
        self.id(character).is_some()
    }

    /// フォントの単位から画素への比率
    fn scale(&self, size: i32) -> f32 {
        size as f32 / self.font.units_per_em().unwrap_or(1000.0)
    }

    fn outline(&self, character: char, size: i32) -> Option<OutlinedGlyph> {
        let scale = self.scale(size) * self.font.height_unscaled();
        let glyph = self.id(character)?.with_scale(scale);
        self.font.outline_glyph(glyph)
    }

    /// 基準線の上の、最初に見つかった文字の高さ
    fn height_of(&self, characters: &str, size: i32) -> Option<f32> {
        let mut glyphs = characters.chars().filter_map(|c| self.outline(c, size));
        glyphs.next().map(|glyph| glyph.px_bounds().height())
    }

    /// 大文字の上端から基準線まで
    fn baseline(&self, size: i32) -> i32 {
        let mut baselines = self.baselines.borrow_mut();
        *baselines
            .entry(size)
            .or_insert_with(|| (self.font.ascent_unscaled() * self.scale(size)).ceil() as i32)
    }

    pub fn metrics(&self, size: i32) -> Metrics {
        let scale = self.scale(size);
        let ascender = (self.font.ascent_unscaled() * scale).ceil();
        let gap = self.font.line_gap_unscaled();
        let line_height = ((self.font.height_unscaled() + gap) * scale).ceil();
        let cap_height = self.height_of(CAPITALS, size).unwrap_or(1.0);
        let space = self.id(' ').map(|id| self.font.h_advance_unscaled(id));
        Metrics {
            line_height,
            cap_height,
            ascent: ascender - cap_height,
            descent: (self.font.descent_unscaled() * scale).ceil(),
            down: -line_height,
            space_xadvance: (space.unwrap_or(0.0) * scale).ceil(),
            x_height: self.height_of(LOWER, size).unwrap_or(0.0),
            ..Metrics::default()
        }
    }

    pub fn kerning(&self, first: char, second: char, size: i32) -> i32 {
        if !self.has_kerning {
            return 0;
        }
        let ids = self.id(first).zip(self.id(second));
        let kerning = ids.map_or(0.0, |(first, second)| {
            self.font.kern_unscaled(first, second)
        });
        (kerning * self.scale(size)).ceil() as i32
    }

    /// 文字の形を作る。`base` は基準線を合わせるフォント。形がなく、空白でもなければ `None`
    pub fn glyph(&self, character: char, size: i32, base: &Self, style: &Style) -> Option<Glyph> {
        let id = self.id(character)?;
        let advance = (self.font.h_advance_unscaled(id) * self.scale(size)).ceil() as i32;
        let mut glyph = Glyph {
            character,
            image: None,
            width: 0,
            height: 0,
            xoffset: 0,
            yoffset: -base.baseline(size),
            xadvance: advance + style.border_width as i32,
            is_distance_field: false,
            is_fallback: !std::ptr::eq(self, base),
        };
        let Some(outline) = self.outline(character, size) else {
            return allows_empty(character).then_some(glyph);
        };
        let bounds = outline.px_bounds();
        let (width, height) = (bounds.width() as u32, bounds.height() as u32);
        let mut coverage = Coverage::new(width, height);
        outline.draw(|x, y, value| {
            coverage.values[(y * width + x) as usize] = value;
        });
        let margin = style.border_width.ceil() as i32;
        let (pixmap, left, top) = render(&coverage, margin, style);
        glyph.width = pixmap.width() as i32;
        glyph.height = pixmap.height() as i32;
        glyph.xoffset = bounds.min.x as i32 - margin - left;
        glyph.yoffset -= bounds.min.y as i32 - margin - top + glyph.height;
        glyph.image = Some(TextureRegion::from_pixmap(pixmap));
        Some(glyph)
    }
}

/// 名前付きの太さのうち、最も近いもの
fn named_weight(face: &Face, weight: f32) -> Option<f32> {
    let axes = face.variation_axes();
    let index = axes
        .into_iter()
        .position(|axis| axis.tag == Tag::from_bytes(WEIGHT))?;
    let table = face.raw_face().table(Tag::from_bytes(b"fvar"))?;
    let word = |at: usize| {
        Some(usize::from(u16::from_be_bytes(
            table.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    let start = word(4)? + word(8)? * word(10)?;
    let (count, size) = (word(12)?, word(14)?);
    let weights = (0..count).filter_map(|instance| {
        let at = start + instance * size + 4 + index * 4;
        let fixed = i32::from_be_bytes(table.get(at..at + 4)?.try_into().ok()?);
        Some(fixed as f32 / 65536.0)
    });
    weights.min_by(|left, right| (left - weight).abs().total_cmp(&(right - weight).abs()))
}

/// 形がなくても、送り幅だけで使ってよい文字
fn allows_empty(character: char) -> bool {
    character.is_whitespace()
        || character.is_control()
        || matches!(character, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
}

/// 画素ごとの、形が占める割合
struct Coverage {
    width: i32,
    height: i32,
    values: Vec<f32>,
}

impl Coverage {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width: width as i32,
            height: height as i32,
            values: vec![0.0; (width * height) as usize],
        }
    }

    fn get(&self, x: i32, y: i32) -> f32 {
        if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
            self.values[(y * self.width + x) as usize]
        } else {
            0.0
        }
    }

    /// 全体を `radius` だけ太らせた形の割合
    fn widened(&self, x: i32, y: i32, radius: f32) -> f32 {
        let reach = radius.ceil() as i32;
        let mut widest = 0.0_f32;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let distance = ((dx * dx + dy * dy) as f32).sqrt();
                let weight = (radius + 0.5 - distance).clamp(0.0, 1.0);
                widest = widest.max(weight * self.get(x + dx, y + dy));
            }
        }
        widest
    }

    fn pixmap(&self, margin: i32, color: Color, value: impl Fn(i32, i32) -> f32) -> Pixmap {
        let size = |size: i32| (size + margin * 2) as u32;
        let mut pixmap = Pixmap::new(size(self.width), size(self.height));
        for y in 0..self.height + margin * 2 {
            for x in 0..self.width + margin * 2 {
                let mut color = color;
                color.a *= value(x - margin, y - margin).clamp(0.0, 1.0).powf(GAMMA);
                pixmap.set_pixel(x, y, color.to_rgba8());
            }
        }
        pixmap
    }
}

/// 画像と、影のために左と上に広げた大きさ
fn render(coverage: &Coverage, margin: i32, style: &Style) -> (Pixmap, i32, i32) {
    let main = coverage.pixmap(0, Color::WHITE, |x, y| coverage.get(x, y));
    let mut glyph = if margin > 0 {
        let radius = style.border_width;
        coverage.pixmap(margin, style.border_color, |x, y| {
            coverage.widened(x, y, radius)
        })
    } else {
        main.clone()
    };
    let draws = if margin > 0 { 2 } else { 1 };
    let (dx, dy) = style.shadow_offset;
    if (dx, dy) != (0, 0) {
        if margin > 0 {
            for _ in 0..draws {
                glyph.draw(&main, margin, margin);
            }
        }
        let (left, top) = ((-dx).max(0), (-dy).max(0));
        let width = glyph.width() + dx.unsigned_abs();
        let height = glyph.height() + dy.unsigned_abs();
        let mut shadowed = Pixmap::new(width, height);
        for y in 0..glyph.height() as i32 {
            for x in 0..glyph.width() as i32 {
                let mut shadow = style.shadow_color.to_rgba8();
                let alpha = f32::from(glyph.pixel(x, y)[3]) / 255.0;
                shadow[3] = (f32::from(shadow[3]) * alpha) as u8;
                if shadow[3] != 0 {
                    shadowed.set_pixel(x + dx.max(0), y + dy.max(0), shadow);
                }
            }
        }
        for _ in 0..2 {
            shadowed.draw(&glyph, left, top);
        }
        return (shadowed, left, top);
    }
    for _ in 0..draws {
        glyph.draw(&main, margin, margin);
    }
    (glyph, 0, 0)
}

/// ファイルと、太さを選んだか
type FontKey = (PathBuf, bool);

/// 同じファイルを一度だけ開く
#[derive(Default)]
pub(super) struct FontFiles(RefCell<HashMap<FontKey, Option<Rc<FontFile>>>>);

impl FontFiles {
    /// 開けなければ、一度だけ記録して `None`
    pub fn open(&self, path: &Path, weight: Option<f32>) -> Option<Rc<FontFile>> {
        let mut files = self.0.borrow_mut();
        let file = files.entry((path.to_owned(), weight.is_some()));
        let file = file.or_insert_with(|| {
            FontFile::open(path, weight)
                .inspect_err(|error| {
                    log::warn!("Skin Font load failed: {} - {error}", path.display());
                })
                .ok()
                .map(Rc::new)
        });
        file.clone()
    }
}

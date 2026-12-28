use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{fs, thread};

use super::font_file::{FontFile, Style};
use super::typeface::{Glyph, Metrics, Typeface};
use super::vector_typeface::{FontChain, MISSING_MARKERS};
use crate::graphics::{Picture, Texture, TextureRegion};

/// 縦位置の代表値を決める基準文字。先頭ほど優先
const VERTICAL_ANCHORS: &str = "SPANOTHER[]M0";
/// 代替フォントの基準線を合わせる文字
const BASELINE_REFERENCES: &str = "HETMNPRA";

/// 画像に収めたもの
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BitmapFontType {
    #[default]
    Standard,
    DistanceField,
    ColoredDistanceField,
}

impl BitmapFontType {
    pub fn from_id(id: i32) -> Self {
        match id {
            1 => Self::DistanceField,
            2 => Self::ColoredDistanceField,
            _ => Self::Standard,
        }
    }

    pub fn is_distance_field(self) -> bool {
        self != Self::Standard
    }
}

/// AngelCode 形式(.fnt)のフォント
#[derive(Debug, Clone)]
pub struct BitmapFont {
    glyphs: HashMap<char, Glyph>,
    kernings: HashMap<(char, char), i32>,
    metrics: Metrics,
    pub original_size: f32,
    pub page_size: (f32, f32),
    pub font_type: BitmapFontType,
    /// 縦位置の代表値。.fnt の yoffset と同じ向き
    glyph_y_offset: i32,
}

/// `name=` の後の整数
fn attribute(line: &str, name: &str) -> Option<i32> {
    let start = line.find(name)? + name.len();
    let value = line[start..].split(' ').next()?;
    value.trim_end().parse().ok()
}

/// 空白と `=` で区切った値。番号は値だけを数える
fn values(line: &str) -> impl Iterator<Item = Option<i32>> {
    let tokens = line
        .split([' ', '='])
        .map(str::trim)
        .filter(|token| !token.is_empty());
    tokens
        .skip(1)
        .skip(1)
        .step_by(2)
        .map(|token| token.parse().ok())
}

fn character(code: i32) -> Option<char> {
    char::from_u32(u32::try_from(code).ok()?)
}

struct Parser {
    font: BitmapFont,
    pages: Vec<PathBuf>,
    /// 文字と、その画像のページと左上
    sources: Vec<(char, usize, (i32, i32))>,
}

impl Parser {
    fn parse(path: &Path, text: &str, font_type: BitmapFontType) -> Result<Self, String> {
        let mut lines = text.lines();
        let info = lines.next().ok_or("File is empty.")?;
        let padding = info.split_once("padding=").ok_or("Invalid padding.")?.1;
        let padding: Vec<i32> = padding
            .split(' ')
            .next()
            .unwrap_or_default()
            .split(',')
            .filter_map(|value| value.trim().parse().ok())
            .collect();
        let [top, right, bottom, left] = padding[..] else {
            return Err("Invalid padding.".into());
        };
        let common = lines.next().ok_or("Missing common header.")?;
        let line_height = attribute(common, "lineHeight=").ok_or("Missing: lineHeight")?;
        let base = attribute(common, "base=").ok_or("Missing: base")?;
        let page_count = attribute(common, "pages=").unwrap_or(1).max(1);
        let mut metrics = Metrics {
            pad_top: top as f32,
            pad_right: right as f32,
            pad_bottom: bottom as f32,
            pad_left: left as f32,
            line_height: line_height as f32,
            down: -line_height as f32,
            ..Metrics::default()
        };
        let mut pages = Vec::new();
        for page in 0..page_count {
            let line = lines.next().ok_or("Missing additional page definitions.")?;
            if attribute(line, "id=").is_some_and(|id| id != page) {
                return Err("Page IDs must be indices starting at 0".into());
            }
            let name = line.split_once("file=").ok_or("Missing: file")?.1;
            let name = name.strip_prefix('"').unwrap_or(name);
            let name = name.split('"').next().unwrap_or_default();
            pages.push(path.with_file_name(name.replace('\\', "/")));
        }
        let size = attribute(info, "size=");
        let page_size = attribute(common, "scaleW=").zip(attribute(common, "scaleH="));
        let (original_size, page_size) = match (size, page_size) {
            (Some(size), Some((width, height))) => (size as f32, (width as f32, height as f32)),
            _ => (metrics.line_height, (0.0, 0.0)),
        };
        let (mut glyphs, mut kernings, mut sources) = (HashMap::new(), HashMap::new(), Vec::new());
        let mut first_offset = None;
        let mut anchors = [None; VERTICAL_ANCHORS.len()];
        for line in lines {
            if line.starts_with("char ") {
                let read: Vec<_> = values(line).collect();
                let &[
                    Some(id),
                    Some(x),
                    Some(y),
                    Some(width),
                    Some(height),
                    Some(xoffset),
                    Some(yoffset),
                    Some(xadvance),
                    ref page @ ..,
                ] = &read[..]
                else {
                    return Err(format!("Invalid char: {line}"));
                };
                let Some(character) = character(id).filter(|_| id > 0) else {
                    continue;
                };
                let glyph = Glyph {
                    character,
                    image: None,
                    width,
                    height,
                    xoffset,
                    yoffset: -(height + yoffset),
                    xadvance,
                    is_distance_field: font_type.is_distance_field(),
                    is_fallback: false,
                };
                if width > 0 && height > 0 && id <= 0xffff {
                    let bottom = (base + glyph.yoffset) as f32;
                    metrics.descent = metrics.descent.min(bottom);
                }
                if height > 0 {
                    first_offset.get_or_insert(yoffset);
                    if let Some(anchor) = VERTICAL_ANCHORS.find(character) {
                        anchors[anchor] = Some(yoffset);
                    }
                }
                let page = page.first().copied().flatten().unwrap_or(0);
                sources.push((character, usize::try_from(page).unwrap_or(0), (x, y)));
                glyphs.insert(character, glyph);
            } else if line.starts_with("kerning ") {
                let mut read = values(line).map(|value| value.unwrap_or(0));
                let mut next = || read.next().unwrap_or(0);
                let (first, second, amount) = (next(), next(), next());
                if let Some(pair) = character(first).zip(character(second)) {
                    kernings.insert(pair, amount);
                }
            } else if line.starts_with("metrics ") {
                metrics = override_metrics(metrics, line).unwrap_or(metrics);
            }
        }
        let offset = anchors.into_iter().flatten().next().or(first_offset);
        let mut font = BitmapFont {
            glyphs,
            kernings,
            metrics,
            original_size,
            page_size,
            font_type,
            glyph_y_offset: offset.unwrap_or(0),
        };
        if !text.contains("\nmetrics ") {
            font.finish_metrics(base as f32)?;
        }
        Ok(Self {
            font,
            pages,
            sources,
        })
    }
}

fn override_metrics(metrics: Metrics, line: &str) -> Option<Metrics> {
    let tokens = line.split([' ', '=']).filter(|token| !token.is_empty());
    let values: Vec<f32> = tokens
        .skip(2)
        .step_by(2)
        .map_while(|token| token.trim().parse().ok())
        .collect();
    let &[
        ascent,
        descent,
        down,
        cap_height,
        line_height,
        space_xadvance,
        x_height,
        ..,
    ] = &values[..]
    else {
        return None;
    };
    Some(Metrics {
        ascent,
        descent,
        down,
        cap_height,
        line_height,
        space_xadvance,
        x_height,
        ..metrics
    })
}

impl BitmapFont {
    /// Builds an LR2 image font from its decoded glyph rectangles.
    pub(crate) fn from_image_glyphs(
        size: i32,
        margin: i32,
        images: HashMap<char, TextureRegion>,
    ) -> Self {
        let size = size.max(1);
        let mut glyphs: HashMap<_, _> = images
            .into_iter()
            .map(|(character, image)| {
                let width = image.width;
                (
                    character,
                    Glyph {
                        character,
                        image: Some(image),
                        width,
                        height: size,
                        xoffset: 0,
                        yoffset: -size,
                        xadvance: width.saturating_add(margin),
                        is_distance_field: false,
                        is_fallback: false,
                    },
                )
            })
            .collect();
        let space = (size as f32 * 0.35) as i32;
        glyphs.entry(' ').or_insert(Glyph {
            character: ' ',
            image: None,
            width: space,
            height: 0,
            xoffset: 0,
            yoffset: 0,
            xadvance: space.saturating_add(margin),
            is_distance_field: false,
            is_fallback: false,
        });
        Self {
            glyphs,
            kernings: HashMap::new(),
            original_size: size as f32,
            metrics: Metrics {
                line_height: size as f32,
                cap_height: size as f32,
                x_height: size as f32,
                down: -(size as f32),
                space_xadvance: space as f32,
                ..Metrics::default()
            },
            page_size: (0.0, 0.0),
            font_type: BitmapFontType::Standard,
            glyph_y_offset: 0,
        }
    }

    /// フォントと画像を読み込む
    pub fn load(path: &Path, font_type: BitmapFontType) -> Result<Self, String> {
        let text = fs::read(path).map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&text);
        let Parser {
            mut font,
            pages,
            sources,
        } = Parser::parse(path, &text, font_type)?;
        let pages: Vec<_> = thread::scope(|scope| {
            let load = |page: &PathBuf| {
                let page = page.clone();
                scope.spawn(move || {
                    let picture = Picture::load_file(&page);
                    let missing = || format!("Could not load bitmap font page: {}", page.display());
                    picture.map(|picture| picture.pixmap).ok_or_else(missing)
                })
            };
            let loading: Vec<_> = pages.iter().map(load).collect();
            let pixmaps = loading.into_iter().map(|page| page.join());
            pixmaps
                .map(|page| page.map_err(|_| "page loading stopped".to_owned())?)
                .collect::<Result<_, String>>()
        })?;
        let pages: Vec<Texture> = pages.into_iter().map(Texture::new).collect();
        if let (true, Some(page)) = (font.page_size.0 == 0.0, pages.first()) {
            font.page_size = (page.width() as f32, page.height() as f32);
        }
        for (character, page, (x, y)) in sources {
            if let (Some(glyph), Some(page)) = (font.glyphs.get_mut(&character), pages.get(page)) {
                let is_visible = glyph.width > 0 && glyph.height > 0;
                glyph.image = is_visible
                    .then(|| TextureRegion::new(page.clone(), x, y, glyph.width, glyph.height));
            }
        }
        Ok(font)
    }

    fn first_of(&self, characters: &str) -> Option<&Glyph> {
        characters.chars().find_map(|c| self.glyphs.get(&c))
    }

    fn any_glyph(&self) -> Option<&Glyph> {
        let visible = self.glyphs.values().filter(|g| g.width > 0 && g.height > 0);
        visible.min_by_key(|glyph| glyph.character)
    }

    fn finish_metrics(&mut self, base: f32) -> Result<(), String> {
        let any = self.any_glyph().ok_or("No glyphs found.")?.clone();
        let pad = self.metrics.pad_top + self.metrics.pad_bottom;
        let x_height = self.first_of("xeaonsrcumvwz").unwrap_or(&any).height as f32 - pad;
        let capital = self.first_of("MNBDCEFKAGHIJLOPQRSTUVWXYZ");
        let cap_height = capital.map(|glyph| glyph.height).unwrap_or_else(|| {
            let visible = self.glyphs.values().filter(|glyph| glyph.width != 0);
            visible.map(|glyph| glyph.height).max().unwrap_or(0).max(1)
        });
        let l_advance = self.glyphs.get(&'l').unwrap_or(&any).xadvance;
        let space = self.glyphs.entry(' ').or_insert(Glyph {
            character: ' ',
            image: None,
            width: 0,
            height: 0,
            xoffset: 0,
            yoffset: 0,
            xadvance: l_advance,
            is_distance_field: self.font_type.is_distance_field(),
            is_fallback: false,
        });
        let metrics = &mut self.metrics;
        if space.width == 0 {
            space.width = (metrics.pad_left + space.xadvance as f32 + metrics.pad_right) as i32;
            space.xoffset = -metrics.pad_left as i32;
        }
        metrics.space_xadvance = space.xadvance as f32;
        metrics.x_height = x_height;
        metrics.cap_height = cap_height as f32 - pad;
        metrics.ascent = base - metrics.cap_height;
        metrics.descent += metrics.pad_bottom;
        Ok(())
    }
}

/// .fnt の文字と代替フォント。文字は、元のフォント、.fnt の代替、同等の文字、
/// 拡大縮小できる代替フォントの順に探す
pub struct BitmapTypeface {
    font: Rc<BitmapFont>,
    fallbacks: Vec<Rc<BitmapFont>>,
    chain: FontChain,
    style: Style,
    glyphs: RefCell<HashMap<char, Option<Rc<Glyph>>>>,
}

fn equivalent(character: char) -> Option<char> {
    // 波ダッシュと全角チルダ
    match character {
        '〜' => Some('～'),
        '～' => Some('〜'),
        _ => None,
    }
}

impl BitmapTypeface {
    pub fn new(font: Rc<BitmapFont>, fallbacks: Vec<Rc<BitmapFont>>, chain: FontChain) -> Self {
        Self {
            font,
            fallbacks,
            chain,
            style: Style::PLAIN,
            glyphs: RefCell::default(),
        }
    }

    pub fn font(&self) -> &BitmapFont {
        &self.font
    }

    /// 拡大縮小できる代替フォントの縁取りと影
    pub fn set_style(&mut self, style: Style) {
        if self.style != style {
            self.style = style;
            self.glyphs.borrow_mut().clear();
        }
    }

    fn find_in_fallbacks(&self, character: char) -> Option<Glyph> {
        self.fallbacks.iter().find_map(|font| {
            let glyph = font.glyphs.get(&character)?;
            glyph.image.as_ref()?;
            Some(Glyph {
                yoffset: glyph.yoffset + font.glyph_y_offset - self.font.glyph_y_offset,
                is_fallback: true,
                ..glyph.clone()
            })
        })
    }

    fn find_in_bitmaps(&self, character: char) -> Option<Glyph> {
        let own = self.font.glyphs.get(&character);
        let own = own.filter(|glyph| glyph.image.is_some()).cloned();
        own.or_else(|| self.find_in_fallbacks(character))
    }

    fn render(&self, font: &FontFile, character: char) -> Option<Glyph> {
        let size = (self.font.original_size as i32).max(1);
        let mut glyph = font.glyph(character, size, font, &self.style)?;
        glyph.yoffset += self.baseline_offset(font, size);
        glyph.is_fallback = true;
        Some(glyph)
    }

    /// 元のフォントと代替フォントの、同じ文字の縦の位置の差
    fn baseline_offset(&self, font: &FontFile, size: i32) -> i32 {
        let pad_bottom = self.font.metrics.pad_bottom.round() as i32;
        let mut references = BASELINE_REFERENCES.chars().filter_map(|character| {
            let own = self.font.glyphs.get(&character)?;
            let other = font.glyph(character, size, font, &Style::PLAIN)?;
            (own.height > 0 && other.height > 0).then(|| own.yoffset + pad_bottom - other.yoffset)
        });
        references.next().unwrap_or(0)
    }

    fn find(&self, character: char) -> Option<Glyph> {
        let own = self.font.glyphs.get(&character).cloned();
        own.or_else(|| self.find_in_fallbacks(character))
            .or_else(|| self.find_in_bitmaps(equivalent(character)?))
            .or_else(|| {
                let make = |font: &FontFile| self.render(font, character);
                self.chain.find(character, make)
            })
    }
}

impl Typeface for BitmapTypeface {
    fn metrics(&self) -> Metrics {
        self.font.metrics
    }

    fn glyph(&self, character: char) -> Option<Rc<Glyph>> {
        if let Some(glyph) = self.glyphs.borrow().get(&character) {
            return glyph.clone();
        }
        let glyph = self.find(character).or_else(|| {
            let marker = MISSING_MARKERS.into_iter();
            marker.into_iter().find_map(|marker| self.find(marker))
        });
        let glyph = glyph.map(|glyph| Rc::new(Glyph { character, ..glyph }));
        self.glyphs.borrow_mut().insert(character, glyph.clone());
        glyph
    }

    fn kerning(&self, first: &Glyph, second: &Glyph) -> i32 {
        if first.is_fallback || second.is_fallback {
            return 0;
        }
        let pair = (first.character, second.character);
        self.font.kernings.get(&pair).copied().unwrap_or(0)
    }

    fn uses_integer_positions(&self) -> bool {
        false
    }
}

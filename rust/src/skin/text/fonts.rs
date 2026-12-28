use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::bitmap_font::{BitmapFont, BitmapFontType};
use super::fallback_font_policy::{self as policy, LanguageTag, Script, is_scalable};
use super::font_file::{FontFile, FontFiles};
use super::layout::{Fit, Layout, TextAlign};
use super::vector_typeface::{FontChain, VectorTypeface};
use crate::graphics::Color;
use crate::skin::object::{Canvas, Paint};

type NamedFont = (PathBuf, Rc<FontFile>);
type BitmapKey = (PathBuf, BitmapFontType);

/// 読み込んだフォント。プログラム全体で共有する
#[derive(Default)]
pub struct Fonts {
    files: FontFiles,
    /// フォルダーにハングルのフォントがないときに使う、OS のフォントの候補
    hangul: Vec<PathBuf>,
    /// スキンに関係なく使う代替フォント
    globals: OnceCell<Rc<[NamedFont]>>,
    bitmaps: RefCell<HashMap<BitmapKey, Option<Rc<BitmapFont>>>>,
    system: RefCell<HashMap<(PathBuf, i32), Option<SystemFont>>>,
}

/// なければ、拡張子だけが違うファイルを探す
fn existing(path: &Path) -> PathBuf {
    if !path.exists() {
        for (from, to) in [("otf", "ttf"), ("ttf", "otf")] {
            let extension = path.extension().and_then(|extension| extension.to_str());
            if extension.is_some_and(|extension| extension.eq_ignore_ascii_case(from)) {
                let other = path.with_extension(to);
                if other.exists() {
                    return other;
                }
            }
        }
    }
    path.to_owned()
}

impl Fonts {
    /// フォルダーにハングルのフォントがなければ、Windows のフォントで補う
    pub fn with_system_hangul() -> Self {
        let directory = std::env::var_os("SystemRoot").filter(|_| cfg!(windows));
        let fonts = directory.map(|directory| Path::new(&directory).join("Fonts"));
        let candidates = ["malgun.ttf", "gulim.ttc", "batang.ttc"];
        Self {
            hangul: fonts.map_or_else(Vec::new, |fonts| {
                candidates.map(|name| fonts.join(name)).into()
            }),
            ..Self::default()
        }
    }

    /// 同じ設定で、まだ何も読み込んでいないもの
    pub fn fresh(&self) -> Self {
        Self {
            hangul: self.hangul.clone(),
            ..Self::default()
        }
    }

    /// ほかのどのフォントにもない文字だけに使うように、最後に加える
    fn add_hangul(&self, fonts: &mut Vec<NamedFont>) {
        let has_hangul = |(_, font): &NamedFont| font.languages().scripts.contains(&Script::Hangul);
        if fonts.iter().any(has_hangul) {
            return;
        }
        let candidates = self.hangul.iter().filter(|path| path.is_file());
        let mut candidates = candidates
            .filter_map(|path| Some((path.clone(), self.files.open(path, Some(policy::WEIGHT))?)));
        fonts.extend(candidates.find(has_hangul));
    }

    fn globals(&self) -> &[NamedFont] {
        self.globals.get_or_init(|| {
            let paths = policy::collect(Path::new(policy::DIRECTORY)).into_iter();
            let mut fonts: Vec<_> = paths
                .filter_map(|path| {
                    Some((path.clone(), self.files.open(&path, Some(policy::WEIGHT))?))
                })
                .collect();
            let user = LanguageTag::of_user();
            policy::prefer_language(&mut fonts, |(_, font)| font.languages(), user.as_ref());
            self.add_hangul(&mut fonts);
            fonts.into()
        })
    }

    /// 主フォントと、スキンの指定した代替フォント。拡大縮小できないフォントは使わない
    pub fn chain(&self, primary: Option<&Path>, fallbacks: &[PathBuf]) -> FontChain {
        let open = |path: &Path| {
            let path = existing(path);
            is_scalable(&path).then(|| self.files.open(&path, None))?
        };
        let is_named = |path: &Path| {
            let named = primary
                .into_iter()
                .chain(fallbacks.iter().map(PathBuf::as_path));
            named.into_iter().any(|name| name == path)
        };
        let globals = self.globals().iter().filter(|(path, _)| !is_named(path));
        let globals = globals.map(|(_, font)| font.clone());
        FontChain {
            primary: primary.and_then(open),
            fallbacks: fallbacks
                .iter()
                .filter_map(|path| open(path))
                .chain(globals)
                .collect(),
        }
    }

    /// .fnt のフォント。読み込めなければ、一度だけ記録して `None`
    pub fn bitmap(&self, path: &Path, font_type: BitmapFontType) -> Option<Rc<BitmapFont>> {
        let mut fonts = self.bitmaps.borrow_mut();
        let font = fonts
            .entry((path.to_owned(), font_type))
            .or_insert_with(|| {
                BitmapFont::load(path, font_type)
                    .inspect_err(|error| {
                        log::warn!("Bitmap font load failed: {} - {error}", path.display());
                    })
                    .ok()
                    .map(Rc::new)
            });
        font.clone()
    }

    /// 使っていない画像フォントを手放す
    pub fn dispose_unused(&self) {
        let is_used = |font: &Option<Rc<BitmapFont>>| {
            font.as_ref().is_some_and(|font| Rc::strong_count(font) > 1)
        };
        self.bitmaps.borrow_mut().retain(|_, font| is_used(font));
    }

    /// スキンに関係ない文字のフォント
    pub fn system(&self, path: &str, size: i32) -> Option<SystemFont> {
        let path = Path::new(path);
        let mut fonts = self.system.borrow_mut();
        let font = fonts.entry((path.to_owned(), size)).or_insert_with(|| {
            let chain = self.chain(Some(path), &[]);
            VectorTypeface::new(chain, size).map(|typeface| SystemFont(Rc::new(typeface)))
        });
        font.clone()
    }
}

/// スキンに関係ない文字
#[derive(Clone)]
pub struct SystemFont(Rc<VectorTypeface>);

impl SystemFont {
    pub fn layout(&self, text: &str) -> Layout {
        let (align, fit) = (TextAlign::Left, Fit::Overflow);
        Layout::new(&*self.0, text, (1.0, 1.0), 0.0, align, fit)
    }

    /// `(x, y)` は文字の上端の左
    pub fn draw(&self, canvas: &mut dyn Canvas, text: &str, position: (f32, f32), color: Color) {
        let paint = Paint::new(color);
        self.layout(text).draw(canvas, position, |_| Some(paint));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::text::layout::{Fit, TextAlign};
    use crate::skin::text::typeface::Typeface;

    fn typeface(size: i32) -> VectorTypeface {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../font/VL-Gothic-Regular.ttf");
        VectorTypeface::new(Fonts::default().chain(Some(&path), &[]), size).unwrap()
    }

    fn layout(text: &str, width: f32, align: TextAlign, fit: Fit) -> Layout {
        Layout::new(&typeface(24), text, (1.0, 1.0), width, align, fit)
    }

    #[test]
    fn measures_and_aligns_text() {
        let left = layout("BMS 曲名", 0.0, TextAlign::Left, Fit::Overflow);
        assert!((60.0..120.0).contains(&left.width), "{}", left.width);
        let start = |layout: &Layout| layout.glyphs(0.0, 0.0).next().unwrap().1;
        let right = layout("BMS 曲名", 0.0, TextAlign::Right, Fit::Overflow);
        assert!((start(&left).x - start(&right).x - left.width).abs() < 1.5);
        assert!(layout("", 0.0, TextAlign::Left, Fit::Overflow).is_empty());
    }

    #[test]
    fn fits_text_to_the_width() {
        let text = "aaaa bbbb cccc dddd";
        let whole = layout(text, 0.0, TextAlign::Left, Fit::Overflow);
        let limit = whole.width * 0.6;
        let truncated = layout(text, limit, TextAlign::Left, Fit::Truncate);
        assert!(truncated.width <= limit + 1.0);
        assert!(truncated.glyphs(0.0, 0.0).count() < whole.glyphs(0.0, 0.0).count());
        let wrapped = layout(text, limit, TextAlign::Left, Fit::Wrap);
        assert!(wrapped.width <= limit + 1.0 && wrapped.height > whole.height * 1.5);
    }

    #[test]
    #[cfg(windows)]
    fn hangul_comes_from_windows_only_when_no_other_font_has_it() {
        let fonts = Fonts::with_system_hangul();
        let Some(malgun) = fonts.hangul.first().filter(|path| path.is_file()) else {
            return;
        };
        let mut list = Vec::new();
        fonts.add_hangul(&mut list);
        assert_eq!((list.len(), &list[0].0), (1, malgun));
        fonts.add_hangul(&mut list);
        assert_eq!(list.len(), 1);
        let mut list = Vec::new();
        Fonts::default().add_hangul(&mut list);
        assert!(list.is_empty());
    }

    #[test]
    fn draws_characters_with_ink_and_a_box_for_missing_ones() {
        let typeface = typeface(32);
        let ink = |character| {
            let glyph = typeface.glyph(character).unwrap();
            let image = glyph.image.clone().unwrap();
            let pixels = image.texture.pixmap().pixels().chunks(4);
            (
                pixels.filter(|pixel| pixel[3] > 128).count(),
                glyph.is_fallback,
            )
        };
        assert!(ink('曲').0 > 100);
        assert!(!ink('A').1);
        assert!(ink('\u{10ffff}').0 > 20);
    }
}

use std::rc::Rc;

use super::typeface::{Glyph, Metrics, Typeface};
use crate::graphics::Rectangle;
use crate::skin::object::{Canvas, Paint};

/// 折り返しの幅の比較に許す誤差
const EPSILON: f32 = 0.0001;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Center,
            2 => Self::Right,
            _ => Self::Left,
        }
    }
}

/// 幅に収まらない行の扱い
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// そのまま描く
    Overflow,
    /// 収まらない文字を捨てる
    Truncate,
    Wrap,
}

/// 1行分の文字
#[derive(Debug, Clone, Default)]
struct Line {
    glyphs: Vec<Rc<Glyph>>,
    /// 前の文字からの距離。最後は最後の文字の幅
    advances: Vec<f32>,
    x: f32,
    y: f32,
}

/// 並べ終えた文字列
#[derive(Debug, Clone, Default)]
pub struct Layout {
    lines: Vec<Line>,
    scale: (f32, f32),
    ascent: f32,
    snaps: bool,
    pub width: f32,
    pub height: f32,
}

struct Shaper<'a> {
    typeface: &'a dyn Typeface,
    metrics: Metrics,
    scale: f32,
}

impl Shaper<'_> {
    fn glyph_width(&self, glyph: &Glyph) -> f32 {
        (glyph.width + glyph.xoffset) as f32 * self.scale - self.metrics.pad_right
    }

    /// 行の最初の文字が、左端からはみ出さないようにする
    fn line_offset(&self, glyph: &Glyph) -> f32 {
        -glyph.xoffset as f32 * self.scale - self.metrics.pad_left
    }

    fn shape(&self, text: &str, y: f32) -> Line {
        let characters = text.chars().filter(|character| *character != '\r');
        let glyphs: Vec<_> = characters
            .filter_map(|character| self.typeface.glyph(character))
            .collect();
        let mut advances = Vec::with_capacity(glyphs.len() + 1);
        if let [first, ..] = &glyphs[..] {
            advances.push(self.line_offset(first));
            advances.extend(glyphs.windows(2).map(|pair| {
                let kerning = self.typeface.kerning(&pair[0], &pair[1]);
                (pair[0].xadvance + kerning) as f32 * self.scale
            }));
        }
        advances.extend(glyphs.last().map(|last| self.glyph_width(last)));
        Line {
            glyphs,
            advances,
            x: 0.0,
            y,
        }
    }

    fn fix_last_advance(&self, line: &mut Line) {
        if let (Some(glyph), Some(advance)) = (line.glyphs.last(), line.advances.last_mut()) {
            *advance = self.glyph_width(glyph);
        }
    }

    /// 幅に収まらない最初の文字
    fn first_overflowing(&self, line: &Line, width: f32) -> Option<usize> {
        // 最初の文字は必ず入れる
        let mut used = line.advances[0] + line.advances[1];
        (2..line.advances.len()).find(|&index| {
            let overflows = used + self.glyph_width(&line.glyphs[index - 1]) - EPSILON > width;
            used += line.advances[index];
            overflows
        })
    }

    fn truncate(&self, line: &mut Line, width: f32) {
        let mut used = line.x;
        let fitting = line.advances[..line.glyphs.len()].iter();
        let count = fitting
            .take_while(|advance| {
                used += **advance;
                used <= width
            })
            .count();
        if count > 1 {
            line.glyphs.truncate(count - 1);
            line.advances.truncate(count);
            self.fix_last_advance(line);
        } else {
            line.glyphs.clear();
            line.advances.clear();
        }
    }

    /// `index` の文字から次の行に移す。残りが空白だけなら `None`
    fn wrap(&self, line: &mut Line, index: usize) -> Option<Line> {
        let is_blank = |glyph: &Rc<Glyph>| is_whitespace(glyph.character);
        let kept = line.glyphs[..index].iter().rposition(|g| !is_blank(g));
        let kept = kept.map_or(0, |last| last + 1);
        let next = line.glyphs[index..].iter().position(|g| !is_blank(g));
        let next = next.map(|start| {
            let start = index + start;
            let mut advances = line.advances[start..].to_vec();
            advances[0] = self.line_offset(&line.glyphs[start]);
            Line {
                glyphs: line.glyphs[start..].to_vec(),
                advances,
                x: 0.0,
                y: line.y,
            }
        });
        line.glyphs.truncate(kept);
        line.advances.truncate(kept + 1);
        self.fix_last_advance(line);
        next
    }
}

fn is_whitespace(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\t' | ' ')
}

/// 折り返す位置。空白がなければ 0
fn wrap_index(glyphs: &[Rc<Glyph>], start: usize) -> usize {
    let is_blank = |index: usize| is_whitespace(glyphs[index].character);
    if is_blank(start - 1) {
        return start - 1;
    }
    let blank = (1..start - 1).rev().find(|&index| is_blank(index));
    blank.map_or(0, |index| index + 1)
}

impl Layout {
    /// `width`: 折り返しと文字揃えに使う幅
    pub fn new(
        typeface: &dyn Typeface,
        text: &str,
        scale: (f32, f32),
        mut width: f32,
        align: TextAlign,
        fit: Fit,
    ) -> Self {
        let metrics = typeface.metrics().scaled(scale);
        let shaper = Shaper {
            typeface,
            metrics,
            scale: scale.0,
        };
        let mut layout = Self {
            scale,
            ascent: metrics.ascent,
            snaps: typeface.uses_integer_positions(),
            height: metrics.cap_height,
            ..Self::default()
        };
        if fit == Fit::Wrap {
            width = width.max(metrics.space_xadvance * 3.0);
        }
        let mut y = 0.0;
        let mut paragraphs = text.split('\n').peekable();
        while let Some(paragraph) = paragraphs.next() {
            let line = shaper.shape(paragraph, y);
            if !line.glyphs.is_empty() {
                y = layout.add_lines(&shaper, line, width, fit);
            }
            if paragraphs.peek().is_some() {
                y += metrics.down;
            }
        }
        layout.height += y.abs();
        layout.align(&shaper, width, align);
        layout
    }

    fn add_lines(&mut self, shaper: &Shaper, mut line: Line, width: f32, fit: Fit) -> f32 {
        loop {
            let overflowing = shaper.first_overflowing(&line, width);
            let Some(overflowing) = overflowing.filter(|_| fit != Fit::Overflow) else {
                break;
            };
            if fit == Fit::Truncate {
                shaper.truncate(&mut line, width);
                break;
            }
            let mut index = wrap_index(&line.glyphs, overflowing);
            if index == 0 || index >= line.glyphs.len() {
                index = overflowing - 1;
            }
            let next = shaper.wrap(&mut line, index);
            let y = line.y;
            if !line.glyphs.is_empty() {
                self.lines.push(line);
            }
            let Some(next) = next else {
                return y;
            };
            line = Line {
                y: y + shaper.metrics.down,
                ..next
            };
        }
        let y = line.y;
        self.lines.push(line);
        y
    }

    fn align(&mut self, shaper: &Shaper, target: f32, align: TextAlign) {
        for line in &mut self.lines {
            let (mut end, mut right) = (0.0, 0.0_f32);
            for (glyph, advance) in line.glyphs.iter().zip(&line.advances) {
                end += advance;
                right = right.max(end + shaper.glyph_width(glyph));
            }
            end += line.advances.last().unwrap_or(&0.0);
            let width = end.max(right);
            self.width = self.width.max(width);
            line.x = match align {
                TextAlign::Left => 0.0,
                TextAlign::Center => 0.5 * (target - width),
                TextAlign::Right => target - width,
            };
        }
    }

    pub fn scale(&self) -> (f32, f32) {
        self.scale
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|line| line.glyphs.is_empty())
    }

    /// 1行目の各文字の左端と、最後の文字の後の位置
    pub fn pens(&self) -> Vec<f32> {
        let Some(line) = self.lines.first() else {
            return vec![0.0];
        };
        let mut pen = line.x;
        let pens = line.glyphs.iter().zip(&line.advances);
        let mut pens: Vec<_> = pens
            .map(|(_, advance)| {
                pen += advance;
                pen
            })
            .collect();
        let last = line.glyphs.last().map_or(0, |glyph| glyph.xadvance);
        pens.push(pen + last as f32 * self.scale.0);
        pens
    }

    /// 描く画像と範囲。`(x, y)` は1行目の上端の左
    pub fn glyphs(&self, x: f32, y: f32) -> impl Iterator<Item = (&Glyph, Rectangle)> {
        let y = y + self.ascent;
        self.lines.iter().flat_map(move |line| {
            let (mut pen, bottom) = (x + line.x, y + line.y);
            line.glyphs
                .iter()
                .zip(&line.advances)
                .map(move |(glyph, advance)| {
                    pen += advance;
                    let area = Rectangle::new(
                        pen + glyph.xoffset as f32 * self.scale.0,
                        bottom + glyph.yoffset as f32 * self.scale.1,
                        glyph.width as f32 * self.scale.0,
                        glyph.height as f32 * self.scale.1,
                    );
                    (&**glyph, if self.snaps { snapped(area) } else { area })
                })
        })
    }

    /// `paint` は画像ごとに選ぶ。`None` なら描かない
    pub fn draw(
        &self,
        canvas: &mut dyn Canvas,
        (x, y): (f32, f32),
        mut paint: impl FnMut(&Glyph) -> Option<Paint>,
    ) {
        for (glyph, area) in self.glyphs(x, y) {
            if let (Some(image), Some(paint)) = (&glyph.image, paint(glyph)) {
                canvas.draw(image, area, None, &paint);
            }
        }
    }
}

fn snapped(area: Rectangle) -> Rectangle {
    let round = |value: f32| (value + 0.5).floor();
    Rectangle::new(
        round(area.x),
        round(area.y),
        round(area.width),
        round(area.height),
    )
}

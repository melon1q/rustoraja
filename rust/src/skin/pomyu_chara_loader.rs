//! ぽみゅキャラ(.chp)の読み込み

use std::fs;
use std::path::{Path, PathBuf};

use encoding_rs::SHIFT_JIS;

use super::Skin;
use super::lua::split_lines;
use super::object::{Conditions, DestinationEntry, SkinImage, SkinObject, SkinSource};
use super::property::TimerProperty;
use super::skin_property::*;
use crate::graphics::{Picture, Pixmap, Rectangle, Texture, TextureRegion};
use crate::java_math::round_half_up;

/// 座標の定義の数。名前は36進数の2桁
const RECTANGLES: usize = 36 * 36;
const MOTIONS: usize = 20;
/// 動きを補間する間隔(ms)。60FPS の 17ms が基準
const INTERPOLATION_INTERVAL: i32 = 17;

/// キャラクターの使い方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// プレイ中の全ての動き
    Play,
    Background,
    Name,
    /// ハリアイ画像(上半身のみ)
    FaceUpper,
    /// ハリアイ画像(全体)
    FaceAll,
    /// キャラアイコン
    SelectCg,
    Neutral,
    Fever,
    Great,
    Good,
    Bad,
    FeverWin,
    Win,
    Lose,
    Ojama,
    Dance,
}

impl Part {
    pub const ALL: [Self; 16] = [
        Self::Play,
        Self::Background,
        Self::Name,
        Self::FaceUpper,
        Self::FaceAll,
        Self::SelectCg,
        Self::Neutral,
        Self::Fever,
        Self::Great,
        Self::Good,
        Self::Bad,
        Self::FeverWin,
        Self::Win,
        Self::Lose,
        Self::Ojama,
        Self::Dance,
    ];

    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(id).ok()?).copied()
    }

    /// 一つの動きだけを使うものなら、その番号
    fn motion(self) -> Option<i32> {
        Some(match self {
            Self::Neutral => 1,
            Self::Fever => 6,
            Self::Great => 7,
            Self::Good => 8,
            Self::Bad => 10,
            Self::FeverWin => 17,
            Self::Win => 15,
            Self::Lose => 16,
            Self::Ojama => 3,
            Self::Dance => 14,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 読み込むキャラクターと、その表示の仕方
#[derive(Debug, Clone, Copy)]
pub struct Chara<'a> {
    /// .chp ファイルか、それのあるディレクトリ
    pub path: &'a Path,
    pub part: Part,
    /// 2P の色を使うか。その色の画像がなければ 1P の色になる
    pub is_second_color: bool,
    /// 2P 側の動きをするか
    pub is_second_side: bool,
    /// 動きのあるものを描く範囲
    pub area: Area,
    /// 一つの動きだけを使うときの、タイマーと条件
    pub timer: Option<i32>,
    pub options: [i32; 3],
    pub offset: i32,
}

/// `#Pattern` などの一行
#[derive(Debug, Default)]
struct Pattern {
    motion: Option<i32>,
    /// 画像、位置、不透明度、角度。2文字で1フレーム
    frames: [String; 4],
}

/// 画像の、1P用と2P用
#[derive(Debug, Default)]
struct Images([Option<Texture>; 2]);

#[derive(Debug)]
struct ChpFile {
    /// #Pattern, #Layer用
    bmp: Images,
    /// #Texture用
    texture: Images,
    face: Images,
    select_cg: Images,
    rectangles: Vec<[i32; 4]>,
    face_upper: [i32; 4],
    face_all: [i32; 4],
    /// #Frame定義の指定がない時の1枚あたりの時間(ms)
    anime: i32,
    size: [i32; 2],
    frame: [Option<i32>; MOTIONS],
    loops: [i32; MOTIONS],
    /// 表示優先度の低い順に #Pattern、#Texture、#Layer
    patterns: [Vec<Pattern>; 3],
}

fn parse_int(text: &str) -> Option<i32> {
    let text: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    text.parse().ok()
}

fn parse_hex(text: &str) -> Option<i32> {
    let is_digit = |c: &char| c.is_ascii_hexdigit() || *c == '-';
    let text: String = text.chars().filter(is_digit).collect();
    i32::from_str_radix(&text, 16).ok()
}

/// 知らない文字は 0 とする
fn parse_base36(text: &str) -> usize {
    let digits = text.chars().take(2);
    digits.fold(0, |value, c| {
        value * 36 + c.to_digit(36).unwrap_or(0) as usize
    })
}

fn is_chp(path: &Path) -> bool {
    path.to_string_lossy().to_lowercase().ends_with(".chp")
}

fn find_file(path: &Path) -> Option<PathBuf> {
    if is_chp(path) && path.exists() {
        return Some(path.to_path_buf());
    }
    let directory = if is_chp(path) { path.parent()? } else { path };
    let files = fs::read_dir(directory).ok()?.flatten();
    files
        .map(|file| file.path())
        .filter(|path| is_chp(path))
        .min()
}

/// 空の欄とコメントを除いた、一行の欄
fn columns(line: &str) -> Vec<&str> {
    let mut columns = Vec::new();
    for column in line.split('\t').filter(|column| !column.is_empty()) {
        if column.starts_with('/') {
            break;
        }
        let Some((column, _)) = column.split_once("//") else {
            columns.push(column);
            continue;
        };
        columns.push(column);
        break;
    }
    columns
}

fn numbers(columns: &[&str]) -> Option<[i32; 4]> {
    let mut numbers = [0; 4];
    for (number, column) in numbers.iter_mut().zip(&columns[1..]) {
        *number = parse_int(column)?;
    }
    Some(numbers)
}

impl ChpFile {
    /// 数の読めないところがあれば `None`
    fn parse(text: &str, load: impl Fn(&str) -> Option<Texture>) -> Option<Self> {
        let mut file = Self {
            bmp: Images::default(),
            texture: Images::default(),
            face: Images::default(),
            select_cg: Images::default(),
            rectangles: vec![[0; 4]; RECTANGLES],
            face_upper: [0, 0, 256, 256],
            face_all: [320, 0, 320, 480],
            anime: 100,
            size: [0; 2],
            frame: [None; MOTIONS],
            loops: [-1; MOTIONS],
            patterns: Default::default(),
        };
        for line in split_lines(text) {
            let Some((name, _)) = line.split_once('\t').filter(|_| line.starts_with('#')) else {
                continue;
            };
            let columns = columns(line);
            let (name, count) = (name.to_lowercase(), columns.len());
            let image = || (count > 1).then(|| load(columns[1]));
            let indexed = || {
                let index = usize::try_from(parse_int(columns[1])?).ok();
                Some(index.filter(|&index| index < MOTIONS))
            };
            match name.as_str() {
                "#charbmp" => replace(&mut file.bmp.0[0], image()),
                "#charbmp2p" => replace(&mut file.bmp.0[1], image()),
                "#chartex" => replace(&mut file.texture.0[0], image()),
                "#chartex2p" => replace(&mut file.texture.0[1], image()),
                "#charface" => replace(&mut file.face.0[0], image()),
                "#charface2p" => replace(&mut file.face.0[1], image()),
                "#selectcg" => replace(&mut file.select_cg.0[0], image()),
                "#selectcg2p" => replace(&mut file.select_cg.0[1], image()),
                // 「ふぃーりんぐぽみゅ せかんど」ではスペルミスのtが一つ足りない#Paternが正式?
                "#patern" | "#pattern" => file.patterns[0].push(Pattern::parse(&columns)?),
                "#texture" => file.patterns[1].push(Pattern::parse(&columns)?),
                "#layer" => file.patterns[2].push(Pattern::parse(&columns)?),
                // 「ふぃーりんぐぽみゅ せかんど」ではスペルミスの#Flameが正式?
                "#flame" | "#frame" if count > 2 => {
                    if let Some(index) = indexed()? {
                        file.frame[index] = Some(parse_int(columns[2])?);
                    }
                }
                "#anime" if count > 1 => file.anime = parse_int(columns[1])?,
                "#size" if count > 2 => {
                    file.size = [parse_int(columns[1])?, parse_int(columns[2])?];
                }
                "#charfaceuppersize" if count > 4 => file.face_upper = numbers(&columns)?,
                "#charfaceallsize" if count > 4 => file.face_all = numbers(&columns)?,
                "#loop" if count > 2 => {
                    if let Some(index) = indexed()? {
                        file.loops[index] = parse_int(columns[2])?;
                    }
                }
                name if name.chars().count() == 3 && count > 4 => {
                    file.rectangles[parse_base36(&name[1..])] = numbers(&columns)?;
                }
                _ => {}
            }
        }
        for frame in &mut file.frame {
            let time = frame.unwrap_or(file.anime);
            *frame = Some(if time < 1 { 100 } else { time });
        }
        Some(file)
    }
}

fn replace(place: &mut Option<Texture>, texture: Option<Option<Texture>>) {
    if let Some(texture) = texture {
        *place = texture;
    }
}

impl Pattern {
    fn parse(columns: &[&str]) -> Option<Self> {
        let motion = match columns.get(1) {
            Some(motion) => Some(parse_int(motion)?),
            None => None,
        };
        let is_data = |c: &char| c.is_ascii_alphanumeric() || *c == '-';
        let frames = std::array::from_fn(|index| {
            let column = columns.get(index + 2).copied().unwrap_or_default();
            column.chars().filter(is_data).collect()
        });
        Some(Self { motion, frames })
    }
}

/// 右下の画素の色を透明にする
fn make_transparent(texture: &Texture) -> Texture {
    let source = texture.pixmap();
    let (width, height) = (texture.width(), texture.height());
    let transparent = source.pixel(width - 1, height - 1);
    let mut pixmap = Pixmap::new(source.width(), source.height());
    for y in 0..height {
        for x in 0..width {
            let color = source.pixel(x, y);
            if color != transparent && color[3] != 0 {
                pixmap.set_pixel(x, y, color);
            }
        }
    }
    Texture::new(pixmap)
}

fn region(texture: &Texture, [x, y, width, height]: [i32; 4]) -> TextureRegion {
    TextureRegion::new(texture.clone(), x, y, width, height)
}

/// `--` のところを前後の値の間で補う。値の読めないところがあれば `None`
fn interpolate<const N: usize>(
    frames: &[&str],
    first: [i32; N],
    value: impl Fn(&str) -> Option<Option<[i32; N]>>,
    mut set: impl FnMut(usize, [i32; N]) -> Option<()>,
) -> Option<()> {
    let (mut start, mut end) = (first, first);
    let mut index = 0;
    while index < frames.len() {
        if frames[index] != "--" {
            if let Some(value) = value(frames[index])? {
                start = value;
                set(index, value)?;
            }
            index += 1;
            continue;
        }
        let rest = &frames[index..];
        let count = rest.iter().take_while(|frame| **frame == "--").count();
        end = value(rest.get(count)?)?.unwrap_or(end);
        for step in 0..count {
            let (position, length) = (step as i32 + 1, count as i32 + 1);
            let value = |i: usize| start[i] + (end[i] - start[i]) * position / length;
            set(index + step, std::array::from_fn(value))?;
        }
        index += count;
    }
    Some(())
}

/// 一枚の画像の位置、不透明度、角度
#[derive(Clone, Copy)]
struct Frame {
    area: [i32; 4],
    alpha: i32,
    angle: i32,
}

/// 動きのタイマーと条件
struct Trigger {
    timer: i32,
    options: [i32; 3],
}

impl Chara<'_> {
    /// 動きのあるものはスキンに加え、動かない画像は返す
    pub fn load(&self, skin: &mut Skin) -> Option<SkinImage> {
        let path = find_file(self.path)?;
        let directory = path.parent().unwrap_or(Path::new(""));
        let data = fs::read(&path);
        let data = data.inspect_err(|error| {
            log::warn!("PMchara読み込み失敗 : {} : {error}", path.display());
        });
        let (text, _) = SHIFT_JIS.decode_without_bom_handling(data.as_ref().ok()?);
        let mut file = ChpFile::parse(&text, |name| {
            let picture = Picture::load_file(&directory.join(name.replace('\\', "/")))?;
            Some(Texture::new(picture.pixmap))
        })?;
        file.bmp.0[0].as_ref()?;
        let uses_texture = !file.patterns[1].is_empty();
        // #CharBMP2Pが存在し、かつ#Texture定義があるときは#CharTex2Pが存在するなら2Pカラーとする
        let color = usize::from(
            self.is_second_color
                && file.bmp.0[1].is_some()
                && (!uses_texture || file.texture.0[1].is_some()),
        );
        if color == 0 && uses_texture && file.texture.0[0].is_none() {
            return None;
        }
        let picture = |images: &Images| images.0[color].clone().or(images.0[0].clone());
        let still = |texture: Texture, area| {
            Some(SkinImage::from(SkinSource::from(region(&texture, area))))
        };
        match self.part {
            Part::Background => {
                let texture = make_transparent(file.bmp.0[color].as_ref()?);
                still(texture, file.rectangles[1])
            }
            Part::Name => {
                let texture = make_transparent(file.bmp.0[color].as_ref()?);
                still(texture, file.rectangles[0])
            }
            Part::FaceUpper => still(make_transparent(&picture(&file.face)?), file.face_upper),
            Part::FaceAll => still(make_transparent(&picture(&file.face)?), file.face_all),
            Part::SelectCg => {
                let texture = picture(&file.select_cg)?;
                let area = [0, 0, texture.width(), texture.height()];
                still(texture, area)
            }
            _ => {
                let bmp = file.bmp.0[color].as_ref().map(make_transparent);
                let texture = file.texture.0[color].as_ref().map(make_transparent);
                let patterns = std::mem::take(&mut file.patterns);
                for (patterns, texture) in patterns.iter().zip([&bmp, &texture, &bmp]) {
                    for pattern in patterns {
                        self.add_motion(skin, &file, pattern, texture.as_ref()?)?;
                    }
                }
                None
            }
        }
    }

    fn trigger(&self, motion: i32) -> Option<Trigger> {
        let trigger = |timer, options| Some(Trigger { timer, options });
        if let Some(wanted) = self.part.motion() {
            return (wanted == motion)
                .then(|| trigger(self.timer?, self.options))
                .flatten();
        }
        let border = OPTION_1P_BORDER_OR_MORE;
        if self.is_second_side {
            return match motion {
                1 => trigger(TIMER_PM_CHARA_2P_NEUTRAL, [0; 3]),
                7 => trigger(TIMER_PM_CHARA_2P_GREAT, [0; 3]),
                10 => trigger(TIMER_PM_CHARA_2P_BAD, [0; 3]),
                15 => trigger(TIMER_MUSIC_END, [-border, 0, 0]),
                16 => trigger(TIMER_MUSIC_END, [border, 0, 0]),
                _ => None,
            };
        }
        match motion {
            1 => trigger(TIMER_PM_CHARA_1P_NEUTRAL, [0; 3]),
            6 => trigger(TIMER_PM_CHARA_1P_FEVER, [0; 3]),
            7 => trigger(TIMER_PM_CHARA_1P_GREAT, [0; 3]),
            8 => trigger(TIMER_PM_CHARA_1P_GOOD, [0; 3]),
            10 => trigger(TIMER_PM_CHARA_1P_BAD, [0; 3]),
            // WIN、LOSE、FEVERWIN
            15 => trigger(TIMER_MUSIC_END, [border, -OPTION_1P_100, 0]),
            16 => trigger(TIMER_MUSIC_END, [-border, 0, 0]),
            17 => trigger(TIMER_MUSIC_END, [OPTION_1P_100, 0, 0]),
            _ => None,
        }
    }

    /// 書き方の合わない行は飛ばす。続けられない間違いなら `None`
    fn add_motion(
        &self,
        skin: &mut Skin,
        file: &ChpFile,
        pattern: &Pattern,
        texture: &Texture,
    ) -> Option<()> {
        let Some(motion) = pattern.motion else {
            return Some(());
        };
        let Some(trigger) = self.trigger(motion) else {
            return Some(());
        };
        let mut frames = pattern.frames.clone();
        let length = frames[0].len();
        let is_valid = length > 0
            && length.is_multiple_of(2)
            && frames
                .iter()
                .all(|frames| matches!(frames.len(), 0) || frames.len() == length);
        if !is_valid {
            return Some(());
        }
        let motion = usize::try_from(motion).ok()?;
        let count = (length / 2) as i32;
        let time = file.frame.get(motion).copied().flatten()?;
        // この枚数までが最初の一回だけのもの
        let loop_index = match *file.loops.get(motion)? {
            index if index >= count - 1 => count - 2,
            index => index.max(-1),
        };
        let first_count = usize::try_from(loop_index + 1).ok()?;
        let cycle = time * count;
        let loop_time = time * (loop_index + 1);
        let is_pomyu_timer = (TIMER_PM_CHARA_1P_NEUTRAL..TIMER_MUSIC_END).contains(&trigger.timer);
        if self.part.motion().is_none()
            && is_pomyu_timer
            && let Some(play) = &mut skin.state.play
        {
            let index = (trigger.timer - TIMER_PM_CHARA_1P_NEUTRAL) as usize;
            play.pomyu.set_time(index, cycle);
        }
        // ハイフンがある時はフレーム補間を行う
        let has_hyphen = frames[1..].iter().any(|frames| frames.contains('-'));
        let mut rate = 1;
        if has_hyphen && time >= INTERPOLATION_INTERVAL {
            let mut rates = 1..=time;
            let found = rates.find(|rate| time / rate < INTERPOLATION_INTERVAL && time % rate == 0);
            rate = found.unwrap_or(1);
            for frames in &mut frames[1..] {
                let pairs = pairs(frames).into_iter();
                *frames = pairs.map(|pair| pair.repeat(rate as usize)).collect();
            }
        }
        let positions = self.positions(file, &frames)?;
        let frame_time = f64::from(time / rate);
        let images = pairs(&frames[0]).into_iter().map(|name| {
            let area = file.rectangles[parse_base36(name)];
            let has_size = area[2] > 0 && area[3] > 0;
            Some(if has_size {
                region(texture, area)
            } else {
                TextureRegion::from_pixmap(Pixmap::new(1, 1))
            })
        });
        let mut first_images = images.collect::<Vec<_>>();
        let loop_images = first_images.split_off(first_count);
        // ループ開始フレームまで
        let split = first_count * rate as usize;
        // 0 はタイマーなし
        let timer = TimerProperty::from_id(trigger.timer).filter(|_| trigger.timer != 0);
        let mut add = |images, cycle, range: std::ops::Range<usize>, end, loop_from| {
            let source = SkinSource::images(images, timer.clone(), cycle);
            let mut part = SkinImage::from(source);
            let place = |part: &mut SkinImage, time: i64, frame: &Frame| {
                let entry = DestinationEntry {
                    time,
                    area: self.area_of(file, frame.area),
                    acceleration: 3,
                    color: [255, 255, 255, frame.alpha],
                    blend: 1,
                    angle: frame.angle,
                    loop_time: loop_from,
                    timer: timer.clone(),
                    ..DestinationEntry::default()
                };
                part.placement_mut().add_destination(entry);
            };
            let last = range.end.checked_sub(1)?;
            for index in range {
                let time = (frame_time * index as f64) as i64;
                place(&mut part, time, positions.get(index)?);
            }
            place(&mut part, end, positions.get(last)?);
            let placement = part.placement_mut();
            placement.set_conditions(Conditions::from_ids(&trigger.options));
            placement.set_offset_ids(&[self.offset]);
            skin.add(part);
            Some(())
        };
        if split != 0 {
            let end = i64::from(loop_time - 1);
            add(first_images, loop_time, 0..split, end, -1)?;
        }
        let range = split..positions.len();
        add(
            loop_images,
            cycle - loop_time,
            range,
            cycle.into(),
            loop_time,
        )
    }

    /// キャラクターの座標を、描く範囲の座標にする
    fn area_of(&self, file: &ChpFile, [x, y, width, height]: [i32; 4]) -> Rectangle {
        let area = self.area;
        let [file_width, file_height] = file.size.map(|size| size as f32);
        Rectangle::new(
            area.x + x as f32 * area.width / file_width,
            area.y + area.height - (y + height) as f32 * area.height / file_height,
            width as f32 * area.width / file_width,
            height as f32 * area.height / file_height,
        )
    }

    fn positions(&self, file: &ChpFile, frames: &[String; 4]) -> Option<Vec<Frame>> {
        let whole = [0, 0, file.size[0], file.size[1]];
        let count = if frames[1].is_empty() {
            &frames[0]
        } else {
            &frames[1]
        };
        let frame = Frame {
            area: whole,
            alpha: 255,
            angle: 0,
        };
        let mut positions = vec![frame; count.len() / 2];
        let rectangle = |name: &str| Some(Some(file.rectangles[parse_base36(name)]));
        interpolate(&pairs(&frames[1]), whole, rectangle, |index, area| {
            positions.get_mut(index)?.area = area;
            Some(())
        })?;
        let byte =
            |text: &str| Some(Some(parse_hex(text)?).filter(|value| (0..256).contains(value)));
        let alpha = |text: &str| Some(byte(text)?.map(|value| [value]));
        interpolate(&pairs(&frames[2]), [0], alpha, |index, [alpha]| {
            positions.get_mut(index)?.alpha = alpha;
            Some(())
        })?;
        let angle = |text: &str| {
            let degrees = |value: i32| [round_half_up(f64::from(value) * 360.0 / 256.0) as i32];
            Some(byte(text)?.map(degrees))
        };
        interpolate(&pairs(&frames[3]), [0], angle, |index, [angle]| {
            positions.get_mut(index)?.angle = angle;
            Some(())
        })?;
        Some(positions)
    }
}

/// 2文字ずつに分ける。中身は ASCII だけ
fn pairs(text: &str) -> Vec<&str> {
    (0..text.len() / 2)
        .map(|index| &text[index * 2..index * 2 + 2])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_between_hyphens() {
        let mut values = [0; 5];
        let value = |text: &str| Some(parse_hex(text).map(|value| [value]));
        interpolate(
            &["00", "--", "--", "09", "zz"],
            [0],
            value,
            |index, [value]| {
                values[index] = value;
                Some(())
            },
        );
        assert_eq!(values, [0, 3, 6, 9, 0]);
        // 終わりの値がない
        assert_eq!(interpolate(&["--"], [0], value, |_, _| Some(())), None);
        assert_eq!(parse_base36("1Z"), 71);
        assert_eq!(columns("#A\t\t1\t2//x\t3"), ["#A", "1", "2"]);
    }
}

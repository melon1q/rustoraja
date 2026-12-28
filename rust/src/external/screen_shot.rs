//! スクリーンショットの保存

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use image::ImageEncoder;
use image::codecs::png::PngEncoder;

use crate::graphics::Pixmap;
use crate::main_state::StateRef;
use crate::skin::property::{BooleanProperty, integer, string};
use crate::skin::skin_property::*;
use crate::{ClearType, MainStateType, ScoreDataProperty};

pub const DIRECTORY: &str = "screenshot";

const CLEAR_NAMES: [&str; ClearType::ALL.len()] = [
    "NO PLAY",
    "FAILED",
    "ASSIST EASY CLEAR",
    "LIGHT ASSIST EASY CLEAR",
    "EASY CLEAR",
    "CLEAR",
    "HARD CLEAR",
    "EXHARD CLEAR",
    "FULL COMBO",
    "PERFECT",
    "MAX",
];
/// ランクの名前と、必要なスコア(27 分のいくつか)
const RANKS: [(&str, usize); 8] = [
    ("AAA", 24),
    ("AA", 21),
    ("A", 18),
    ("B", 15),
    ("C", 12),
    ("D", 9),
    ("E", 6),
    ("F", 0),
];
const RANK_OPTIONS: [i32; 8] = [
    OPTION_RESULT_AAA_1P,
    OPTION_RESULT_AA_1P,
    OPTION_RESULT_A_1P,
    OPTION_RESULT_B_1P,
    OPTION_RESULT_C_1P,
    OPTION_RESULT_D_1P,
    OPTION_RESULT_E_1P,
    OPTION_RESULT_F_1P,
];

pub fn clear_type_name(clear: i32) -> &'static str {
    let name = usize::try_from(clear)
        .ok()
        .and_then(|clear| CLEAR_NAMES.get(clear));
    name.copied().unwrap_or_default()
}

pub fn rank_type_name(score: &ScoreDataProperty) -> &'static str {
    let rank = RANKS
        .iter()
        .find(|(_, rate)| score.qualifies_now_rank(*rate));
    rank.map_or("", |(name, _)| name)
}

/// ファイル名に使えない文字を全角にする
fn file_name(text: &str) -> String {
    let replace = |c| match c {
        '\\' => '￥',
        '/' => '／',
        ':' => '：',
        '*' => '＊',
        '?' => '？',
        '"' => '”',
        '<' => '＜',
        '>' => '＞',
        '|' => '｜',
        '\t' => ' ',
        c => c,
    };
    text.chars().map(replace).collect()
}

/// 画面の内容を表すファイル名(拡張子を除く)
pub fn name(state: StateRef, time: DateTime<Local>) -> String {
    let text = |id| string::by_id(id).map_or_else(String::new, |text| text(state));
    let level = || {
        let table = text(STRING_TABLE_LEVEL);
        if !table.is_empty() {
            return table;
        }
        let level = integer::by_id(NUMBER_PLAYLEVEL).and_then(|level| level(state));
        format!("LEVEL{}", level.unwrap_or(i32::MIN))
    };
    let title = text(STRING_FULLTITLE);
    let scene = match state.kind() {
        MainStateType::MusicSelect => "_Music_Select".to_owned(),
        MainStateType::Decide => "_Decide".to_owned(),
        MainStateType::Play if title.is_empty() => format!("_Play_{}", level()),
        MainStateType::Play => format!("_Play_{} {title}", level()),
        kind @ (MainStateType::Result | MainStateType::CourseResult) => {
            let clear = integer::by_id(NUMBER_CLEAR).and_then(|clear| clear(state));
            let rank = RANK_OPTIONS.into_iter().zip(RANKS).find(|(option, _)| {
                BooleanProperty::from_id(*option).is_some_and(|property| property.get(state))
            });
            let level = match kind {
                MainStateType::Result => format!("{} ", level()),
                _ => String::new(),
            };
            let clear = clear_type_name(clear.unwrap_or(i32::MIN));
            let rank = rank.map_or("", |(_, (name, _))| name);
            format!("_{level}{title} {clear} {rank}")
        }
        MainStateType::Config => "_Config".to_owned(),
        MainStateType::SkinConfig => String::new(),
    };
    format!("{}{}", time.format("%Y%m%d_%H%M%S"), file_name(&scene))
}

/// 不透明な PNG にして保存する。同じ名前があれば番号を付ける。
/// A queued upload must keep its own file when two screenshots have the same time stamp.
pub fn save(directory: &Path, name: &str, screen: &Pixmap) -> io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let mut pixels = screen.pixels().to_vec();
    pixels
        .iter_mut()
        .skip(3)
        .step_by(4)
        .for_each(|alpha| *alpha = 0xff);
    for suffix in 0.. {
        let name = match suffix {
            0 => format!("{name}.png"),
            _ => format!("{name}_{suffix}.png"),
        };
        let path = directory.join(name);
        let file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            file => file?,
        };
        let mut file = BufWriter::new(file);
        let (width, height) = (screen.width(), screen.height());
        PngEncoder::new(&mut file)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .map_err(io::Error::other)?;
        file.flush()?;
        return Ok(path);
    }
    unreachable!("every number is tried")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_opaque_pictures_without_overwriting() {
        let directory = tempfile::tempdir().unwrap();
        let screen = Pixmap::from_rgba(1, 2, vec![1, 2, 3, 0, 4, 5, 6, 128]).unwrap();
        let first = save(directory.path(), "shot", &screen).unwrap();
        let second = save(directory.path(), "shot", &screen).unwrap();
        assert_eq!(first, directory.path().join("shot.png"));
        assert_eq!(second, directory.path().join("shot_1.png"));
        let saved = image::open(second).unwrap().into_rgba8();
        assert_eq!(saved.into_raw(), [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn names() {
        assert_eq!(file_name("a/b:c\t<d>"), "a／b：c ＜d＞");
        assert_eq!(
            (clear_type_name(6), clear_type_name(11)),
            ("HARD CLEAR", "")
        );
        let mut score = ScoreDataProperty::new();
        assert_eq!(rank_type_name(&score), "");
        let mut played = crate::ScoreData::default();
        played.notes = 9;
        played.early[0] = 7;
        score.update(Some(&played), 9);
        assert_eq!(rank_type_name(&score), "AA");
    }
}

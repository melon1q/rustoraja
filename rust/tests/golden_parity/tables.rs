use std::fmt::Display;

use beatoraja::bms::model::Mode;
use beatoraja::external::{ObsControlCommand, discord_webhook};
use beatoraja::input::keyboard::keyboard_shortcut::{
    is_digit, is_modifier, is_recovery_chord, legacy_chord,
};
use beatoraja::input::keyboard::{KeyboardShortcut, keys, windows_keyboard_mapping as windows};
use beatoraja::play::JudgeAlgorithm;
use beatoraja::select::{BarSorter, DifficultyFilter, ModeFilter};
use beatoraja::skin::SkinType;
use beatoraja::song::{SongData, SongInformation};
use beatoraja::tool::tool_registry;
use beatoraja::{IrConfig, MainStateType, PlaySide, gdx_json};

use crate::data::{decode, encode};
use crate::rules::mode;
use crate::{Line, b, bits64, join, replay};

fn text(text: impl Display) -> String {
    format!("[{}", encode(&text.to_string()))
}

fn optional_text(value: Option<impl Display>) -> String {
    value.map_or("null".into(), text)
}

fn argument(line: &Line, index: usize) -> String {
    decode(line.args[index].strip_prefix('[').unwrap())
}

fn names<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    format!("[{}", Vec::from_iter(names).join(","))
}

fn flags(flags: impl IntoIterator<Item = bool>) -> String {
    flags
        .into_iter()
        .map(|flag| if flag { '1' } else { '0' })
        .collect()
}

macro_rules! by_name {
    ($type:ty, $name:expr) => {{
        let name = $name;
        <$type>::ALL
            .into_iter()
            .find(|value| value.name() == name)
            .unwrap()
    }};
}

macro_rules! name {
    ($value:expr) => {
        $value.map_or("null", |value| value.name())
    };
}

fn skin_name(skin: Option<SkinType>) -> String {
    skin.map_or("null".into(), |skin| skin.name().replace(' ', "_"))
}

#[test]
fn tables() {
    replay("tables", include_str!("../golden/tables.txt"), |line| {
        Some(match line.name {
            "skin_by_id" => skin_name(SkinType::from_id(line.arg(0))),
            "skin" => {
                let skin = by_name!(SkinType, line.args[0].replace('_', " "));
                format!(
                    "{} {} {} {} {} {} {}",
                    skin.id(),
                    b(skin.is_play()),
                    name!(skin.mode()),
                    name!(skin.lane_mode()),
                    b(skin.is_battle()),
                    skin_name(skin.battle_fallback()),
                    b(PlaySide::supports_skin(skin))
                )
            }
            "mode" => {
                let mode = mode(line.args[0]);
                format!(
                    "{} {} {} {}",
                    skin_name(SkinType::play_skin_type(mode, false)),
                    skin_name(SkinType::play_skin_type(mode, true)),
                    b(PlaySide::supports(mode)),
                    ModeFilter::from_mode(Some(mode)).name()
                )
            }
            "side" => {
                let side = if line.args[0] == "P1" {
                    PlaySide::P1
                } else {
                    PlaySide::P2
                };
                format!("{} {:?}", text(side.label()), side.other())
            }
            "algorithm" => {
                let algorithm = JudgeAlgorithm::from_name(line.args[0]).unwrap();
                algorithm
                    .index()
                    .map_or("-1".into(), |index| index.to_string())
            }
            "sorters" => [&BarSorter::ALL[..], &BarSorter::DEFAULT]
                .map(|sorters| names(sorters.iter().map(|sorter| sorter.name())))
                .join(" "),
            "key" => {
                let key = line.arg(0);
                format!(
                    "{} {} {} {} {} {} {} {}",
                    optional_text(keys::name(key)),
                    optional_text(windows::key_name(false, key)),
                    optional_text(windows::key_name(true, key)),
                    windows::alias_bit(false, key),
                    windows::alias_bit(true, key),
                    b(windows::is_conversion_key(key)),
                    b(is_digit(key)),
                    b(is_modifier(key))
                )
            }
            "alias" => windows::alias_scancode(1 << line.arg::<i32>(0))
                .unwrap()
                .to_string(),
            "conversion" => windows::conversion_key(line.arg(0)).to_string(),
            "resolve" => {
                let resolve = |is_windows| windows::resolve(is_windows, line.arg(0), line.arg(1));
                format!("{} {}", resolve(true), resolve(false))
            }
            "shortcut" => {
                let shortcut = by_name!(KeyboardShortcut, line.args[0]);
                let screens = MainStateType::ALL
                    .into_iter()
                    .filter(|&screen| shortcut.active_in(screen));
                let others = KeyboardShortcut::ALL
                    .into_iter()
                    .filter(|&other| shortcut.overlaps(other));
                format!(
                    "{} {} {} {} {} {}",
                    shortcut.default_binding(),
                    text(shortcut.label()),
                    names(screens.map(|screen| screen.name())),
                    names(others.map(|other| other.name())),
                    text(shortcut.scope_label()),
                    flags((-1..256 * 8).map(|binding| shortcut.is_assignable(binding)))
                )
            }
            "chord" => {
                let key = line.arg(0);
                let recovery = flags((0..8).map(|modifiers| is_recovery_chord(key, modifiers)));
                format!(
                    "{recovery} {}",
                    join(0..8, |modifiers| legacy_chord(key, modifiers).to_string())
                )
            }
            "mode_filter" => {
                let filter = by_name!(ModeFilter, line.args[0]);
                format!(
                    "{} {} {} {}",
                    text(filter.display_name()),
                    filter.skin_number(),
                    name!(filter.primary_mode()),
                    flags((-2..60).map(|mode| filter.matches(mode)))
                )
            }
            "mode_filters" => names(ModeFilter::DEFAULT.iter().map(|filter| filter.name())),
            "next_mode" => {
                let enabled = argument(line, 0);
                let enabled = enabled.split(',').filter(|name| !name.is_empty());
                let enabled: Vec<_> = enabled.map(|name| by_name!(ModeFilter, name)).collect();
                let current = by_name!(ModeFilter, line.args[1]);
                current.next_enabled(&enabled, line.arg(2)).name().into()
            }
            "difficulty" => difficulty(line),
            "difficulty_filter" => {
                let filter = by_name!(DifficultyFilter, line.args[0]);
                let needs_information = b(filter.requires_song_information());
                format!(
                    "{} {} {needs_information}",
                    text(filter.display_name()),
                    filter.skin_number()
                )
            }
            "url" => {
                let url = argument(line, 0);
                let avatar = Some(discord_webhook::normalize_avatar(&url));
                format!(
                    "{} {}",
                    optional_text(discord_webhook::normalize_url(&url)),
                    optional_text(avatar)
                )
            }
            "obs" => {
                let blank = if line.flag(3) { " " } else { "a" };
                let scene = blank.repeat(line.arg(2));
                let command = ObsControlCommand::new(
                    &argument(line, 0),
                    &argument(line, 1),
                    &scene,
                    &argument(line, 4),
                );
                format!(
                    "{} {}",
                    b(command.is_valid()),
                    text(command.target_display()).len()
                )
            }
            "tool" => b(tool_registry::is_valid_id(&argument(line, 0))).to_string(),
            "ir" => {
                let json = format!(r#"{{"irname":"x","cuserid":"{}"}}"#, decode(line.args[0]));
                text(gdx_json::from_str::<IrConfig>(&json).unwrap().userid())
            }
            name => panic!("unknown line {name}"),
        })
    });
    assert_eq!(windows::alias_scancode(1 << 4), None);
    assert_eq!(ModeFilter::from_mode(None::<Mode>), ModeFilter::All);
}

fn difficulty(line: &Line) -> String {
    let counts: [i32; 4] = line.array(4);
    let mut song = SongData::default();
    song.notes = line.arg(0);
    song.minbpm = 100;
    song.maxbpm = line.arg(1);
    song.feature = line.arg(2);
    if line.flag(3) {
        let mut information = SongInformation::default();
        information.n = counts[0];
        information.ln = counts[1];
        information.s = counts[2];
        information.ls = counts[3];
        song.information = Some(information);
    }
    let matches = DifficultyFilter::ALL
        .into_iter()
        .filter(|filter| filter.matches(&song));
    let distance = DifficultyFilter::Normal.similarity_distance(&song);
    format!(
        "{} {}",
        names(matches.map(|filter| filter.name())),
        bits64(distance)
    )
}

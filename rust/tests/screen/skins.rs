//! Loads the skins that come with the game, and compares them with what the original loads
//! (`parity/java/bms/player/beatoraja/skin/SkinLoadGolden.java`).

use std::any::Any;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use beatoraja::Resolution;
use beatoraja::configuration::SkinPreview;
use beatoraja::graphics::{Rectangle, Shader, TextureRegion};
use beatoraja::main_state::{StateMut, StateRef};
use beatoraja::play::{SkinBga, SkinGauge, SkinHidden, SkinJudge, SkinNote, SkinPractice};
use beatoraja::result::MusicResult;
use beatoraja::select::{SkinBar, SkinDistributionGraph};
use beatoraja::skin::graph::*;
use beatoraja::skin::json::{SkinSyntax, load, load_header};
use beatoraja::skin::object::*;
use beatoraja::skin::property::TimerProperty;
use beatoraja::skin::skin_config::{Property, SkinFilePath};
use beatoraja::skin::text::SkinText;
use beatoraja::skin::{Skin, SkinHeader};

use crate::world::World;

pub fn directory() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    root.join("skin/default")
}

pub fn syntax(name: &str) -> SkinSyntax {
    if name.ends_with(".luaskin") {
        SkinSyntax::Lua
    } else {
        SkinSyntax::Json
    }
}

/// FNV-1a. With the environment variable `DUMP=directory` the text is also written to a file.
fn hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let name = format!("{hash:016x}");
    if let Some(directory) = std::env::var_os("DUMP") {
        std::fs::write(Path::new(&directory).join(&name), text).unwrap();
    }
    name
}

fn bits<const N: usize>(values: [f32; N]) -> String {
    values
        .map(|value| format!("{:08x}", value.to_bits()))
        .join(",")
}

fn area(area: Rectangle) -> String {
    bits([area.x, area.y, area.width, area.height])
}

/// The name of an enum constant in Java
fn screaming(name: &str) -> String {
    let mut result = String::new();
    for (index, c) in name.char_indices() {
        if index > 0 && c.is_ascii_uppercase() {
            result.push('_');
        }
        result.push(c.to_ascii_uppercase());
    }
    result
}

fn list(values: &[i32]) -> String {
    if values.is_empty() {
        return "-".to_owned();
    }
    let values: Vec<_> = values.iter().map(ToString::to_string).collect();
    values.join(",")
}

/// Writes the draw calls the way the original gives them to the sprite batch.
#[derive(Default)]
struct Calls(String);

impl Canvas for Calls {
    fn draw(
        &mut self,
        image: &TextureRegion,
        area: Rectangle,
        rotation: Option<Rotation>,
        paint: &Paint,
    ) {
        let rotation = rotation.map_or([0.0; 3], |rotation| {
            let (x, y) = rotation.center;
            [x * area.width, y * area.height, rotation.angle]
        });
        let blend = match paint.blend {
            Blend::Normal => 0,
            Blend::Additive => 2,
            Blend::Subtractive => 3,
            Blend::Multiply => 4,
            Blend::Invert => 9,
        };
        let shader = match paint.shader {
            Shader::Normal => 0,
            Shader::Linear => 1,
            Shader::Bilinear => 2,
            Shader::Ffmpeg => 3,
            Shader::Layer => 4,
            Shader::DistanceField => 5,
        };
        let (width, height) = if image.width <= 1 && image.height <= 1 {
            (1, 1)
        } else {
            (image.width, image.height)
        };
        writeln!(
            self.0,
            "{},{},{width},{height} {} {} {} {} {} {blend} {shader}",
            image.x,
            image.y,
            image.texture.width(),
            image.texture.height(),
            self::area(area),
            bits(rotation),
            bits([paint.color.r, paint.color.g, paint.color.b, paint.color.a]),
        )
        .unwrap();
    }

    fn push_clip(&mut self, _: Rectangle) -> bool {
        true
    }

    fn pop_clip(&mut self) {}
}

fn type_name(object: &dyn Any) -> &'static str {
    macro_rules! names {
        ($($type:ident $name:literal)*) => {
            $(if object.is::<$type>() { return $name; })*
        };
    }
    names! {
        SkinImage "SkinImage" SkinNumber "SkinNumber" SkinFloat "SkinFloat"
        SkinSlider "SkinSlider" SkinGraph "SkinGraph" SkinText "SkinTextFont"
        SkinBar "SkinBar" SkinDistributionGraph "SkinDistributionGraph"
        SkinBga "SkinBGA" SkinGauge "SkinGauge" SkinHidden "SkinHidden" SkinJudge "SkinJudge"
        SkinNote "SkinNote" SkinPractice "SkinPractice" SkinPreview "SkinPreview"
        SkinBpmGraph "SkinBPMGraph" SkinGaugeGraph "SkinGaugeGraphObject"
        SkinNoteDistributionGraph "SkinNoteDistributionGraph"
        SkinHitErrorVisualizer "SkinHitErrorVisualizer"
        SkinTimingVisualizer "SkinTimingVisualizer"
        SkinTimingDistributionGraph "SkinTimingDistributionGraph"
    }
    "unknown"
}

/// Produces the lines of the golden file for a skin.
struct Recorder<'a> {
    world: &'a mut World,
    screen: MusicResult,
    lines: Vec<String>,
    /// The times that the original could draw without a screen, for each object
    drawn: Box<dyn Iterator<Item = usize> + 'a>,
}

impl Recorder<'_> {
    fn object(&mut self, path: &str, object: &mut dyn SkinObject) {
        self.placement(path, object);
        let any: &mut dyn Any = object;
        if let Some(judge) = any.downcast_mut::<SkinJudge>() {
            self.parts(&format!("{path}.judge"), &mut judge.images);
            self.parts(&format!("{path}.count"), &mut judge.counts);
        } else if let Some(bar) = any.downcast_mut::<SkinBar>() {
            self.parts(&format!("{path}.barimageon"), &mut bar.selected);
            self.parts(&format!("{path}.barimageoff"), &mut bar.unselected);
            self.parts(&format!("{path}.trophy"), &mut bar.trophies);
            self.parts(&format!("{path}.text"), &mut bar.texts);
            self.parts(&format!("{path}.barlevel"), &mut bar.levels);
            self.parts(&format!("{path}.label"), &mut bar.labels);
            if let Some(graph) = &mut bar.graph {
                self.object(&format!("{path}.graph"), graph);
            }
            self.parts(&format!("{path}.lamp"), &mut bar.lamps);
            self.parts(&format!("{path}.mylamp"), &mut bar.player_lamps);
            self.parts(&format!("{path}.rivallamp"), &mut bar.rival_lamps);
        } else if let Some(note) = any.downcast_mut::<SkinNote>() {
            self.note(path, note);
        }
        self.draws(object);
    }

    fn parts<T: SkinObject>(&mut self, path: &str, parts: &mut [Option<T>]) {
        for (index, part) in parts.iter_mut().enumerate() {
            if let Some(part) = part {
                self.object(&format!("{path}.{index}"), part);
            }
        }
    }

    fn note(&mut self, path: &str, note: &mut SkinNote) {
        let state = StateRef {
            main: &self.world.main,
            screen: &self.screen,
        };
        let lanes = note.lanes().to_vec();
        for (index, sources) in note.sources.iter_mut().enumerate() {
            let mut images = String::new();
            let sources = [&mut sources.note]
                .into_iter()
                .chain(&mut sources.long)
                .chain([&mut sources.mine]);
            for source in sources {
                let image = source.image(0, state).unwrap();
                write!(
                    images,
                    "{},{},{},{};",
                    image.x, image.y, image.width, image.height
                )
                .unwrap();
            }
            let lane = &lanes[index];
            self.lines.push(format!(
                "lane {index} = {} {} {} {images}",
                area(lane.region),
                bits([lane.scale]),
                lane.missed_note_y.unwrap_or(i32::MIN),
            ));
        }
        for group in &note.groups {
            self.lines.push(format!("group = {}", area(*group)));
        }
        self.parts(&format!("{path}.line"), &mut note.lines.section);
        self.parts(&format!("{path}.time"), &mut note.lines.time);
        self.parts(&format!("{path}.bpm"), &mut note.lines.bpm);
        self.parts(&format!("{path}.stop"), &mut note.lines.stop);
    }

    fn placement(&mut self, path: &str, object: &dyn SkinObject) {
        let placement = object.placement();
        let timer = match &placement.timer {
            None => "null".to_owned(),
            Some(TimerProperty::Id(id)) => id.to_string(),
            Some(TimerProperty::Function(_)) => i32::MIN.to_string(),
        };
        let click = placement.click.as_ref().map(|click| match click.kind {
            Some(ClickType::Plus) => 0,
            Some(ClickType::Minus) => 1,
            Some(ClickType::Horizontal) => 2,
            Some(ClickType::Vertical) => 3,
            None => -1,
        });
        // The original adds them in the order of a hash set
        let mut offsets = placement.offset_ids().to_vec();
        offsets.sort_unstable();
        let mut body = String::new();
        writeln!(
            body,
            "object {} {} {} {} {} {} {} {} {} {timer} {} {} {} {}",
            placement.loop_time(),
            placement.blend,
            placement.filter,
            placement.center(),
            placement.offset_center(),
            placement.acceleration(),
            list(&offsets),
            list(&placement.conditions.options),
            placement.conditions.properties.len(),
            i32::from(click.is_some()),
            click.map_or("-".to_owned(), |kind| kind.to_string()),
            placement.mouse_area.map_or("null".to_owned(), area),
            screaming(&format!("{:?}", placement.stretch)),
        )
        .unwrap();
        for destination in placement.destinations() {
            let color = destination.color;
            writeln!(
                body,
                "dst {} {} {} {} {}",
                destination.time,
                area(destination.region),
                destination.clip.map_or("null".to_owned(), area),
                bits([color.r, color.g, color.b, color.a]),
                destination.angle,
            )
            .unwrap();
        }
        let any: &dyn Any = object;
        let name = type_name(any);
        self.lines
            .push(format!("object {path} {name} = {}", hash(&body)));
    }

    fn draws(&mut self, object: &mut dyn SkinObject) {
        const TIMES: [(i64, i32, f32); 4] = [
            (0, 7, 0.25),
            (333, -123, 1.0),
            (1000, 0, 0.0),
            (7777, 98765, 0.7),
        ];
        let any: &dyn Any = object;
        let kind = type_name(any);
        let kinds = [
            "SkinImage",
            "SkinNumber",
            "SkinFloat",
            "SkinSlider",
            "SkinGraph",
        ];
        if !kinds.contains(&kind) {
            return;
        }
        let placement = object.placement_mut();
        placement.conditions = Conditions::default();
        placement.timer = None;
        placement.mouse_area = None;
        let drawn = self.drawn.next().unwrap_or(0);
        let mut calls = Calls::default();
        for (index, (time, number, rate)) in TIMES.into_iter().enumerate() {
            if drawn & 1 << index == 0 {
                continue;
            }
            let any: &mut dyn Any = object;
            if let Some(image) = any.downcast_mut::<SkinImage>() {
                let index = image.index.as_mut();
                if let Some(index) = index {
                    *index = Rc::new(move |_| Some(number & 1));
                }
            } else if let Some(object) = any.downcast_mut::<SkinNumber>() {
                let value = object.value.as_mut();
                if let Some(value) = value {
                    *value = Rc::new(move |_| Some(number));
                }
            } else {
                let value = if let Some(object) = any.downcast_mut::<SkinFloat>() {
                    object.value.as_mut()
                } else if let Some(object) = any.downcast_mut::<SkinSlider>() {
                    object.value.as_mut()
                } else {
                    any.downcast_mut::<SkinGraph>().unwrap().value.as_mut()
                };
                if let Some(value) = value {
                    *value = Rc::new(move |_| Some(rate));
                }
            }
            writeln!(calls.0, "draw {time}").unwrap();
            let mut state = StateMut {
                main: &mut self.world.main,
                screen: &mut self.screen,
            };
            object.prepare(time, state.as_ref());
            if object.placement().is_visible {
                object.draw(&mut calls, &mut state);
            }
        }
        self.lines
            .push(format!("draws {drawn} = {}", hash(&calls.0)));
    }
}

fn header_line(name: &str, header: &SkinHeader) -> String {
    let root = directory();
    let root = root.ancestors().nth(2).unwrap();
    let mut options = "-".to_owned();
    let default = |default: &Option<String>| default.clone().unwrap_or("null".to_owned());
    for option in &header.options {
        let ids: Vec<_> = option.items.iter().map(|(id, _)| id.to_string()).collect();
        let default = default(&option.default);
        write!(options, "{}:[{}]:{default};", option.name, ids.join(", ")).unwrap();
    }
    for file in &header.files {
        let path = Path::new(&file.path).strip_prefix(root).unwrap().display();
        write!(options, "{}:{path}:{};", file.name, default(&file.default)).unwrap();
    }
    for offset in &header.offsets {
        let editable: String = offset.editable.iter().map(ToString::to_string).collect();
        write!(options, "{}:{}:{editable};", offset.name, offset.id).unwrap();
    }
    for number in &header.numbers {
        write!(
            options,
            "{}:{}:{}:{};",
            number.name, number.min, number.max, number.default
        )
        .unwrap();
    }
    for category in &header.categories {
        write!(options, "{}:{};", category.name, category.items.len()).unwrap();
    }
    let text = |text: &str| {
        if text.is_empty() {
            "\"\"".to_owned()
        } else {
            text.replace(' ', "_")
        }
    };
    format!(
        "header {name} = {} {} {} {}",
        text(header.skin_type.unwrap().name()),
        text(&header.name),
        text(&header.author),
        text(&options)
    )
}

fn skin_line(name: &str, resolution: &str, skin: &Skin) -> String {
    let play = skin.state.play.as_ref().map(|play| {
        format!(
            "{},{},{},{},{},{},{},{},{}",
            play.load_start,
            play.load_end,
            play.play_start,
            play.close,
            play.finish_margin,
            play.judge_regions,
            play.bomb_judge,
            play.note_expansion_rate[0],
            play.note_expansion_rate[1],
        )
    });
    format!(
        "skin {name} {resolution} = {} {} {} {} {} {} {}",
        skin.objects().len(),
        bits([skin.width]),
        bits([skin.height]),
        skin.state.input,
        skin.state.scene,
        skin.state.fadeout,
        play.as_deref().unwrap_or("-"),
    )
}

fn check(is_expected: fn(Resolution, &str) -> bool) {
    let golden = include_str!("../golden/skin_load.txt");
    let mut world = World::new();
    // The skins, each from its header to the next one
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for line in golden.lines() {
        if line.starts_with("header ") {
            groups.push(Vec::new());
        }
        groups.last_mut().unwrap().push(line);
    }
    let mut failures = Vec::new();
    for expected in groups {
        let [_, name, resolution, ..] = expected[1].split(' ').collect::<Vec<_>>()[..] else {
            panic!("{}", expected[1]);
        };
        let mut resolutions = Resolution::ALL.into_iter();
        let size = resolutions.find(|size| size.name() == resolution).unwrap();
        if !is_expected(size, name) {
            continue;
        }
        world.main.config.resolution = size;
        let path = match name.strip_prefix("../../") {
            Some(name) => directory().ancestors().nth(2).unwrap().join(name),
            None => directory().join(name),
        };
        let header = load_header(&path, syntax(name)).unwrap();
        let screen = MusicResult::new();
        let state = StateRef {
            main: &world.main,
            screen: &screen,
        };
        let skin_type = header.skin_type.unwrap();
        let mut property = Property::default();
        property.file = vec![SkinFilePath {
            name: Some("File".into()),
            path: Some("parts.png".into()),
        }];
        let mut skin = load(&path, syntax(name), skin_type, &property, state).unwrap();
        let drawn = expected.iter().filter_map(|line| {
            let drawn = line.strip_prefix("draws ")?;
            drawn.split(' ').next()?.parse().ok()
        });
        let mut recorder = Recorder {
            world: &mut world,
            screen,
            lines: vec![
                header_line(name, &header),
                skin_line(name, resolution, &skin),
            ],
            drawn: Box::new(drawn),
        };
        for (index, object) in skin.objects_mut().iter_mut().enumerate() {
            recorder.object(&index.to_string(), &mut **object);
        }
        let actual = std::mem::take(&mut recorder.lines);
        drop(recorder);
        let count = expected.len().max(actual.len());
        let different = (0..count)
            .filter(|&index| expected.get(index).copied() != actual.get(index).map(String::as_str));
        let different: Vec<_> = different.collect();
        if let Some(&first) = different.first() {
            let shown = std::env::var("SHOWN").map_or(3, |count| count.parse().unwrap());
            failures.push(format!(
                "{name} {resolution}: {} of {count}",
                different.len()
            ));
            failures.push(format!("  after {}", expected[first.saturating_sub(1)]));
            for index in different.into_iter().take(shown) {
                failures.push(format!("  java {:?}", expected.get(index)));
                failures.push(format!("  rust {:?}", actual.get(index)));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn json_skins() {
    check(|resolution, name| resolution == Resolution::Hd && name.ends_with(".json"));
}

#[test]
fn json_skins_scaled() {
    check(|resolution, name| resolution != Resolution::Hd && name.ends_with(".json"));
}

#[test]
fn lua_skins() {
    check(|resolution, name| resolution == Resolution::Hd && name.ends_with(".luaskin"));
}

#[test]
fn lua_skins_scaled() {
    check(|resolution, name| resolution != Resolution::Hd && name.ends_with(".luaskin"));
}

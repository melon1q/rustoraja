//! LR2 CSV skin objects. The SRC commands create objects in draw order and the
//! corresponding DST commands append keyframes to the most recent object.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use encoding_rs::SHIFT_JIS;

use super::play_objects::PlayObjects;
use super::{Commands, font, gauges, load_header, resolve_path};
use crate::configuration::SkinPreview;
use crate::graphics::{Picture, Rectangle, Texture, TextureRegion};
use crate::main_context::{ConfigurationSkinState, PlaySkinState};
use crate::main_state::StateRef;
use crate::play::{SkinBga, SkinHidden, SkinJudge, SkinNote};
use crate::select::{DistributionKind, SkinBar, SkinDistributionGraph};
use crate::skin::graph::{
    BpmGraphColors, GaugeGraphColors, JudgeColors, NoteDistributionKind, NoteDistributionStyle,
    SkinBpmGraph, SkinGaugeGraph, SkinNoteDistributionGraph, SkinTimingDistributionGraph,
    TimingDistributionSettings,
};
use crate::skin::graph::{SkinTimingVisualizer, TimingVisualizerSettings};
use crate::skin::json::{rate_property, string_writer_by_id};
use crate::skin::object::{
    Align, Animation, Click, ClickType, Conditions, DestinationEntry, Digits, Frame, Reference,
    SkinGraph, SkinImage, SkinNumber, SkinObject, SkinSlider, SkinSource, SourceMovie,
};
use crate::skin::pomyu_chara_loader::{Area as CharaArea, Chara, Part};
use crate::skin::property::{self, Event, TimerProperty};
use crate::skin::skin_config::Property;
use crate::skin::skin_files::FileMap;
use crate::skin::skin_property::{
    OFFSET_HIDDEN_COVER, OFFSET_LIFT, OFFSET_NOTES_1P, SLIDER_LANECOVER,
};
use crate::skin::skin_property::{OFFSET_JUDGE_1P, OFFSET_JUDGE_2P, OFFSET_JUDGE_3P};
use crate::skin::skin_property::{
    OFFSET_JUDGEDETAIL_1P, OFFSET_JUDGEDETAIL_2P, OFFSET_JUDGEDETAIL_3P, OPTION_1P_EARLY,
    OPTION_1P_LATE, OPTION_1P_PERFECT, OPTION_2P_EARLY, OPTION_2P_LATE, OPTION_2P_PERFECT,
    OPTION_3P_EARLY, OPTION_3P_LATE, OPTION_3P_PERFECT, TIMER_JUDGE_1P, TIMER_JUDGE_2P,
    TIMER_JUDGE_3P, VALUE_JUDGE_1P_DURATION, VALUE_JUDGE_2P_DURATION, VALUE_JUDGE_3P_DURATION,
};
use crate::skin::skin_property_mapper::skin_customize_index;
use crate::skin::text::{
    BitmapFont, BitmapTypeface, Overflow, SkinText, TextAlign, TextFont, VectorTypeface,
};
use crate::skin::{Skin, SkinType};
use crate::song::SongResource;
use crate::video::video_format;

pub(super) type Values = [i32; 22];

pub(super) fn numbers(fields: &[&str]) -> Values {
    let mut result = [0; 22];
    for (index, field) in fields.iter().enumerate().skip(1).take(21) {
        let field = field.replace('!', "-").replace(' ', "");
        result[index] = crate::java_text::parse_int(&field).unwrap_or(0);
    }
    result
}

fn read_offsets(fields: &[&str]) -> Vec<i32> {
    fields
        .iter()
        .skip(21)
        .filter_map(|field| {
            let number: String = field
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '-')
                .collect();
            crate::java_text::parse_int(&number)
        })
        .collect()
}

fn boxed<T: SkinObject>(object: Option<T>) -> Option<Box<dyn SkinObject>> {
    object.map(|object| Box::new(object) as _)
}

fn destination(v: &Values, area: Rectangle) -> DestinationEntry {
    DestinationEntry {
        time: v[2].into(),
        area,
        acceleration: v[7],
        color: [v[9], v[10], v[11], v[8]],
        blend: v[12],
        filter: v[13],
        angle: v[14],
        center: v[15],
        loop_time: v[16],
        timer: TimerProperty::from_id(v[17]),
    }
}

fn conditions(v: &Values) -> Conditions {
    let ids = [v[18], v[19], v[20]].map(|id| if id == i32::MIN { 0 } else { id });
    Conditions::from_ids(&ids)
}

/// Loads an LR2 skin using the same state and configuration as the JSON loader.
pub fn load(path: &Path, kind: SkinType, property: &Property, state: StateRef<'_>) -> Option<Skin> {
    match try_load(path, kind, property, state) {
        Ok(skin) => Some(skin),
        Err(error) => {
            log::warn!("LR2 skin {}: {error}", path.display());
            None
        }
    }
}

/// Returns an error when the root CSV cannot be read or its customization fails.
pub fn try_load(
    path: &Path,
    kind: SkinType,
    property: &Property,
    state: StateRef<'_>,
) -> Result<Skin, String> {
    let root = &state.main.config.skinpath;
    let (mut header, options) = load_header(path, root, property, Some(state))?;
    header.set_resolutions(header.resolution, state.main.config.resolution);
    let files = header
        .files
        .iter()
        .filter_map(|file| Some((file.path.clone(), file.selected.clone()?)))
        .collect();
    let mut skin = Skin::new(header);
    skin.offsets = skin
        .header
        .offsets
        .iter()
        .map(|offset| (offset.id, offset.offset.clone().unwrap_or_default()))
        .collect();
    if kind.is_play() {
        skin.state.play = Some(PlaySkinState::default());
    }
    if kind == SkinType::SkinSelect {
        skin.state.configuration = Some(ConfigurationSkinState::default());
    }
    let mut commands = Commands::default();
    commands.options = options.options;
    let mut loader = Loader {
        skin,
        state,
        kind,
        root,
        commands,
        files,
        images: Vec::new(),
        fonts: Vec::new(),
        image_sets: Vec::new(),
        latest: HashMap::new(),
        graph_size: (0, 0),
        groove_step: (0, 0),
        stretch: -1,
        includes: HashSet::new(),
        unsupported: HashSet::new(),
        play: kind.lane_mode().map(PlayObjects::new),
        select: (kind == SkinType::MusicSelect).then(SelectObjects::new),
        judges: [None; 3],
        judge_details: [false; 3],
    };
    loader.read(path)?;
    if let Some(mut play) = loader.play.take() {
        if let Some(y) = play
            .lane_cover
            .and_then(|index| {
                loader.skin.objects()[index]
                    .placement()
                    .destinations()
                    .last()
            })
            .map(|dst| dst.region.y)
        {
            play.cover_position(y, loader.skin.height);
        }
        if let Some(index) = play.note_index {
            let width = loader.skin.width;
            let mut note = play.finish(width);
            if property.notes_offset_center() != 0 {
                note.placement_mut()
                    .set_offset_center(property.notes_offset_center());
            }
            for image in note
                .lines
                .section
                .iter_mut()
                .chain(&mut note.lines.bpm)
                .chain(&mut note.lines.stop)
                .chain(&mut note.lines.time)
                .flatten()
            {
                resolve_child_options(image, &loader.commands.options);
            }
            loader.skin.objects_mut()[index] = Box::new(note);
        }
    }
    if let Some(select) = loader.select.take() {
        if let Some(index) = select.index {
            let mut bar = select.bar;
            for image in bar.selected.iter_mut().chain(&mut bar.unselected).flatten() {
                let sources = select
                    .bodies
                    .iter()
                    .map(|frames| {
                        frames.as_ref().map(|frames| {
                            SkinSource::images(
                                frames.clone(),
                                TimerProperty::from_id(0),
                                select.cycle,
                            )
                        })
                    })
                    .collect();
                let placement = std::mem::take(image.placement_mut());
                *image = SkinImage::new(sources, None);
                *image.placement_mut() = placement;
            }
            bar.set_scale(loader.skin.scale.0, loader.skin.scale.1);
            for image in bar
                .selected
                .iter_mut()
                .chain(&mut bar.unselected)
                .chain(&mut bar.lamps)
                .chain(&mut bar.player_lamps)
                .chain(&mut bar.rival_lamps)
                .chain(&mut bar.labels)
                .chain(&mut bar.trophies)
                .flatten()
            {
                resolve_child_options(image, &loader.commands.options);
            }
            for text in bar.texts.iter_mut().flatten() {
                resolve_child_options(text, &loader.commands.options);
            }
            for level in bar.levels.iter_mut().flatten() {
                resolve_child_options(level, &loader.commands.options);
            }
            if let Some(graph) = &mut bar.graph {
                resolve_child_options(graph, &loader.commands.options);
            }
            loader.skin.objects_mut()[index] = Box::new(bar);
        }
    }
    for judge in loader.skin.objects_of::<SkinJudge>() {
        for image in judge.images.iter_mut().flatten() {
            resolve_child_options(image, &loader.commands.options);
        }
        for count in judge.counts.iter_mut().flatten() {
            resolve_child_options(count, &loader.commands.options);
        }
    }
    if let Some(play) = &mut loader.skin.state.play {
        play.judge_regions = 1 + loader.judges[1..]
            .iter()
            .take_while(|judge| judge.is_some())
            .count();
    }
    loader.skin.options = loader.commands.options;
    let count = loader
        .skin
        .objects()
        .iter()
        .filter_map(|object| {
            let event = &object.placement().click.as_ref()?.event;
            skin_customize_index(event.id()?).map(|index| index + 1)
        })
        .max()
        .unwrap_or(0);
    if let Some(configuration) = &mut loader.skin.state.configuration {
        configuration.property_count = count;
    }
    Ok(loader.skin)
}

enum ImageFile {
    Texture(Texture),
    Movie(PathBuf),
}

struct Loader<'a> {
    skin: Skin,
    state: StateRef<'a>,
    kind: SkinType,
    root: &'a str,
    commands: Commands,
    files: FileMap,
    images: Vec<Option<ImageFile>>,
    fonts: Vec<Option<Rc<BitmapFont>>>,
    image_sets: Vec<Vec<Frame>>,
    latest: HashMap<&'static str, usize>,
    graph_size: (i32, i32),
    groove_step: (i32, i32),
    stretch: i32,
    includes: HashSet<PathBuf>,
    unsupported: HashSet<String>,
    play: Option<PlayObjects>,
    select: Option<SelectObjects>,
    judges: [Option<usize>; 3],
    judge_details: [bool; 3],
}

struct SelectObjects {
    bar: SkinBar,
    index: Option<usize>,
    bodies: [Option<Vec<Frame>>; 10],
    cycle: i32,
}

impl SelectObjects {
    fn new() -> Self {
        let mut bar = SkinBar::new();
        bar.is_top_based = true;
        bar.selected.resize_with(SkinBar::BARS, || None);
        bar.unselected.resize_with(SkinBar::BARS, || None);
        Self {
            bar,
            index: None,
            bodies: std::array::from_fn(|_| None),
            cycle: 0,
        }
    }

    fn image_slots(&mut self, command: &str) -> &mut [Option<SkinImage>] {
        match command {
            "LAMP" => &mut self.bar.lamps,
            "MY_LAMP" => &mut self.bar.player_lamps,
            "RIVAL_LAMP" => &mut self.bar.rival_lamps,
            "TROPHY" => &mut self.bar.trophies,
            "LABEL" => &mut self.bar.labels,
            _ => &mut [],
        }
    }
}

fn bar_indices(command: &str, index: usize) -> Vec<usize> {
    const LAMPS: [&[usize]; 11] = [
        &[0],
        &[1],
        &[4, 2, 3],
        &[5],
        &[6, 7],
        &[7],
        &[8, 9, 10],
        &[9],
        &[10],
        &[2],
        &[3],
    ];
    if command.ends_with("LAMP") {
        LAMPS
            .get(index)
            .map_or_else(Vec::new, |indices| indices.to_vec())
    } else {
        vec![index]
    }
}

fn place_child(
    object: &mut dyn SkinObject,
    entry: DestinationEntry,
    conditions: Conditions,
    offsets: &[i32],
) {
    let placement = object.placement_mut();
    placement.add_destination(entry);
    placement.set_conditions(conditions);
    placement.set_offset_ids(offsets);
}

// Skin::prepare filters the top-level objects; nested objects need their own
// option checks because they are prepared by their parent.
fn resolve_child_options(object: &mut dyn SkinObject, options: &BTreeMap<i32, bool>) {
    let conditions = &mut object.placement_mut().conditions;
    let visible = conditions
        .options
        .drain(..)
        .all(|id| options.get(&id.abs()) == Some(&(id > 0)));
    if !visible {
        conditions
            .properties
            .push(property::BooleanProperty::from_function(|_| false));
    }
}

impl Loader<'_> {
    fn read(&mut self, path: &Path) -> Result<(), String> {
        let canonical =
            fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))?;
        if self.includes.len() >= 64 || !self.includes.insert(canonical.clone()) {
            return Err(format!("recursive LR2 include: {}", path.display()));
        }
        let result = fs::read(path).map_err(|error| error.to_string());
        if let Ok(bytes) = &result {
            let (text, _) = SHIFT_JIS.decode_without_bom_handling(bytes);
            for line in text.split(['\r', '\n']) {
                if let Some(fields) = self.commands.process_line(line, Some(self.state)) {
                    self.command(&fields);
                }
            }
        }
        self.includes.remove(&canonical);
        result.map(|_| ())
    }

    fn file(&self, field: &str) -> PathBuf {
        resolve_path(self.root, field, &self.files)
    }

    fn image_file(&self, path: PathBuf) -> Option<ImageFile> {
        let name = path.to_string_lossy().to_lowercase();
        if video_format::EXTENSIONS
            .iter()
            .any(|extension| name.ends_with(extension))
            && path.is_file()
        {
            return Some(ImageFile::Movie(path));
        }
        Picture::load_file(&path).map(|picture| ImageFile::Texture(Texture::new(picture.pixmap)))
    }

    fn regions(&self, v: &Values) -> Option<Vec<Frame>> {
        let ImageFile::Texture(texture) = self.images.get(usize::try_from(v[2]).ok()?)?.as_ref()?
        else {
            return None;
        };
        let (columns, rows) = (v[7].max(1), v[8].max(1));
        // Avoid allocating unbounded frame arrays for corrupt CSV values.
        if columns.checked_mul(rows)? > 65536 {
            return None;
        }
        let width = if v[5] == -1 { texture.width() } else { v[5] } / columns;
        let height = if v[6] == -1 { texture.height() } else { v[6] } / rows;
        if width <= 0 || height <= 0 {
            return None;
        }
        let mut frames = Vec::with_capacity((columns * rows) as usize);
        for row in 0..rows {
            for column in 0..columns {
                let x = v[3].checked_add(width.checked_mul(column)?)?;
                let y = v[4].checked_add(height.checked_mul(row)?)?;
                frames.push(Some(TextureRegion::new(
                    texture.clone(),
                    x,
                    y,
                    width,
                    height,
                )));
            }
        }
        Some(frames)
    }

    fn source(&self, v: &Values) -> Option<SkinSource> {
        Some(SkinSource::images(
            self.regions(v)?,
            TimerProperty::from_id(v[10]),
            v[9],
        ))
    }

    fn image(&self, v: &Values) -> Option<Box<dyn SkinObject>> {
        if v[2] == 105 {
            return Some(Box::new(SkinPreview::default()));
        }
        let source = if v[2] >= 100 {
            SkinSource::Reference(Reference::from_id(v[2]))
        } else if let Some(Some(ImageFile::Movie(path))) = usize::try_from(v[2])
            .ok()
            .and_then(|index| self.images.get(index))
        {
            let load = self.state.main.resource.bms.movie_loader();
            let path = std::path::absolute(path).ok()?;
            SkinSource::Movie(SourceMovie::new(
                load(&SongResource::from(path.as_path())).ok()?,
            ))
        } else {
            self.source(v)?
        };
        Some(Box::new(SkinImage::from(source)))
    }

    fn replace(&mut self, key: &'static str, object: Option<Box<dyn SkinObject>>) {
        self.latest.remove(key);
        if let Some(object) = object {
            self.latest.insert(key, self.skin.objects().len());
            self.skin.add_boxed(object);
        }
    }

    fn place(&mut self, key: &str, fields: &[&str], v: &Values, area: Rectangle) {
        let Some(&index) = self.latest.get(key) else {
            return;
        };
        let area = self.skin.scaled(area);
        let conditions = conditions(v);
        let placement = self.skin.objects_mut()[index].placement_mut();
        placement.add_destination(destination(v, area));
        placement.set_conditions(conditions);
        placement.set_offset_ids(&read_offsets(fields));
        if key == "IMAGE" {
            placement.set_stretch(self.stretch);
        }
        if key == "SLIDER" {
            placement.panel = match placement.timer.as_ref() {
                Some(TimerProperty::Id(timer)) if (21..=27).contains(timer) => Some(timer - 20),
                _ => None,
            };
        }
    }

    fn area(&self, v: &Values, normalize: bool) -> Rectangle {
        let (mut x, mut y, mut w, mut h) = (v[3] as f32, v[4] as f32, v[5] as f32, v[6] as f32);
        if normalize {
            if w < 0.0 {
                x += w;
                w = -w;
            }
            if h < 0.0 {
                y += h;
                h = -h;
            }
        }
        Rectangle::new(x, self.skin.state.source_size.1 - y - h, w, h)
    }

    fn panel(&self, value: i32) -> Option<i32> {
        if self.kind == SkinType::KeyConfig {
            (value != 0).then_some(value.max(0))
        } else {
            (value >= 0).then_some(value)
        }
    }

    fn number(&self, v: &Values, fields: &[&str]) -> Option<SkinNumber> {
        let regions = self.regions(v)?;
        if regions.len() < 10 {
            return None;
        }
        let signed = regions.len() % 24 == 0;
        let width = if signed {
            12
        } else if regions.len() % 10 == 0 {
            10
        } else {
            11
        };
        let (plus, minus) = if signed {
            let (plus, minus): (Vec<_>, Vec<_>) = regions
                .chunks_exact(24)
                .map(|chunk| (Digits::from(&chunk[..12]), Digits::from(&chunk[12..])))
                .unzip();
            (
                plus,
                Some(Animation::new(minus, TimerProperty::from_id(v[10]), v[9])),
            )
        } else {
            (
                regions.chunks_exact(width).map(Digits::from).collect(),
                None,
            )
        };
        if plus.is_empty() {
            return None;
        }
        let digits = usize::try_from(v[13].checked_add(i32::from(signed))?).ok()?;
        if digits == 0 || digits > 1024 {
            return None;
        }
        let padding = if signed && fields.get(14).is_some_and(|field| !field.is_empty()) {
            v[14]
        } else if width > 10 {
            2
        } else {
            0
        };
        Some(SkinNumber::new(
            Animation::new(plus, TimerProperty::from_id(v[10]), v[9]),
            minus,
            property::integer::by_id(v[11]),
            digits,
            padding,
            v[15],
            Align::from_id(v[12]),
        ))
    }

    fn image_set(&self, v: &Values) -> Option<SkinImage> {
        let count = usize::try_from(v[4]).ok()?.min(v.len() - 5);
        if count == 0 || count != v[4] as usize {
            return None;
        }
        let sources: Option<Vec<_>> = v[5..5 + count]
            .iter()
            .map(|&index| {
                let regions = self.image_sets.get(usize::try_from(index).ok()?)?;
                Some(Some(SkinSource::images(
                    regions.clone(),
                    TimerProperty::from_id(v[2]),
                    v[1],
                )))
            })
            .collect();
        Some(SkinImage::new(
            sources?,
            property::integer::image_index_by_id(v[3]),
        ))
    }

    fn button(&self, v: &Values) -> Option<SkinImage> {
        let regions = self.regions(v)?;
        let count = if v[15] <= 0 {
            regions.len()
        } else {
            usize::try_from(v[15]).ok()?
        };
        let size = regions.len().checked_div(count)?;
        if size == 0 {
            return None;
        }
        let sources = regions
            .chunks_exact(size)
            .take(count)
            .map(|frames| {
                Some(SkinSource::images(
                    frames.to_vec(),
                    TimerProperty::from_id(v[10]),
                    v[9],
                ))
            })
            .collect();
        let mut image = SkinImage::new(sources, property::integer::image_index_by_id(v[11]));
        if v[12] == 1 {
            let placement = image.placement_mut();
            placement.click = Some(Click {
                event: Event::from_id(v[11]),
                kind: Some(if v[14] == 2 || v[14] < 0 {
                    ClickType::Minus
                } else if v[14] > 0 {
                    ClickType::Plus
                } else {
                    ClickType::Horizontal
                }),
            });
            placement.panel = self.panel(v[13]);
        }
        Some(image)
    }

    fn mouse_image(&self, v: &Values) -> Option<SkinImage> {
        let mut image = SkinImage::from(self.source(v)?);
        let placement = image.placement_mut();
        placement.panel = self.panel(v[11]);
        placement.mouse_area = Some(self.skin.scaled(Rectangle::new(
            v[12] as f32,
            v[6] as f32 - v[13] as f32 - v[15] as f32,
            v[14] as f32,
            v[15] as f32,
        )));
        Some(image)
    }

    fn text(&self, v: &Values) -> Option<SkinText> {
        let fonts = &self.state.main.fonts;
        let font = usize::try_from(v[2])
            .ok()
            .and_then(|index| self.fonts.get(index))
            .and_then(Clone::clone);
        let font = if let Some(font) = font {
            TextFont::Image(BitmapTypeface::new(
                font,
                Vec::new(),
                fonts.chain(None, &[]),
            ))
        } else {
            TextFont::Vector(VectorTypeface::new(
                fonts.chain(Some(Path::new("font/VL-Gothic-Regular.ttf")), &[]),
                48,
            )?)
        };
        let mut text = SkinText::new(font, property::string::by_id(v[3]));
        text.align = TextAlign::from_id(v[4]);
        text.is_editable = v[5] != 0;
        text.writer = text
            .is_editable
            .then(|| string_writer_by_id(v[3]))
            .flatten();
        text.overflow = Overflow::Shrink;
        Some(text)
    }

    fn slider(&self, v: &Values, is_number: bool) -> Option<SkinSlider> {
        let ratio = if matches!(v[11], 1 | 3) {
            self.skin.scale.0
        } else {
            self.skin.scale.1
        };
        let (value, writer) = if is_number {
            (Some(rate_property(v[13], v[15], v[16])), None)
        } else {
            (
                property::float::rate_by_id(v[13]),
                (v[14] == 0)
                    .then(|| property::float::rate_writer_by_id(v[13]))
                    .flatten(),
            )
        };
        Some(SkinSlider::new(
            self.source(v)?,
            v[11],
            (v[12] as f32 * ratio) as i32,
            value,
            writer,
        ))
    }

    fn graph(&self, v: &Values, is_number: bool) -> Option<SkinGraph> {
        let source = if v[2] >= 100 {
            SkinSource::Reference(Reference::from_id(v[2]))
        } else {
            self.source(v)?
        };
        let value = if is_number {
            Some(rate_property(v[11], v[13], v[14]))
        } else {
            property::float::rate_by_id(v[11].wrapping_add(100))
        };
        Some(SkinGraph::new(source, value, v[12]))
    }

    fn select_command(&mut self, command: &str, fields: &[&str], v: &Values) {
        let Ok(index) = usize::try_from(v[1]) else {
            return;
        };
        if self.select.is_none() {
            return;
        }
        match command {
            "#BAR_CENTER" => {
                self.select.as_mut().unwrap().bar.center = index.min(SkinBar::BARS - 1)
            }
            "#BAR_AVAILABLE" => {
                self.select.as_mut().unwrap().bar.clickable =
                    (index..=usize::try_from(v[2]).unwrap_or(0).min(SkinBar::BARS - 1)).collect();
            }
            "#SRC_BAR_BODY" => {
                let regions = self.regions(v);
                let select = self.select.as_mut().unwrap();
                if let Some(slot) = select.bodies.get_mut(index) {
                    *slot = regions;
                    select.cycle = v[9];
                }
            }
            "#DST_BAR_BODY_OFF" | "#DST_BAR_BODY_ON" => {
                let entry = destination(v, self.skin.scaled(self.area(v, true)));
                let conditions = conditions(v);
                let select = self.select.as_mut().unwrap();
                if command == "#DST_BAR_BODY_OFF" && select.index.is_none() {
                    select.index = Some(self.skin.objects().len());
                    self.skin.add(SkinBar::new());
                }
                let slots = if command == "#DST_BAR_BODY_ON" {
                    &mut select.bar.selected
                } else {
                    &mut select.bar.unselected
                };
                if let Some(slot) = slots.get_mut(index) {
                    let image = slot.get_or_insert_with(|| SkinImage::new(Vec::new(), None));
                    place_child(image, entry, conditions, &read_offsets(fields));
                }
            }
            "#SRC_BAR_LEVEL" => {
                let mut number = self.number(v, fields);
                if let Some(number) = &mut number {
                    if number.digits == v[13].max(0) as usize + 1 {
                        number.zero_padding = 0;
                    }
                }
                if let Some(slot) = self.select.as_mut().unwrap().bar.levels.get_mut(index) {
                    *slot = number;
                }
            }
            "#SRC_BAR_TITLE" => {
                // The title comes from the bar, so the string and edit fields are unused.
                let mut title = *v;
                title[3] = -1;
                title[5] = 0;
                let text = self.text(&title);
                if let Some(slot) = self.select.as_mut().unwrap().bar.texts.get_mut(index) {
                    *slot = text;
                }
            }
            "#SRC_BAR_GRAPH" => {
                let kind = if index == 0 {
                    DistributionKind::Lamp
                } else {
                    DistributionKind::Rank
                };
                let count = kind.image_count();
                let graph = self
                    .regions(v)
                    .filter(|frames| frames.len() >= count)
                    .map(|frames| {
                        let images = (0..count)
                            .map(|index| {
                                SkinSource::images(
                                    frames.iter().skip(index).step_by(count).cloned().collect(),
                                    TimerProperty::from_id(v[10]),
                                    v[9],
                                )
                            })
                            .collect();
                        SkinDistributionGraph::new(kind, Some(images))
                    });
                self.select.as_mut().unwrap().bar.graph = graph;
            }
            "#SRC_BAR_LAMP"
            | "#SRC_BAR_MY_LAMP"
            | "#SRC_BAR_RIVAL_LAMP"
            | "#SRC_BAR_TROPHY"
            | "#SRC_BAR_LABEL" => {
                let Some(frames) = self.regions(v) else {
                    return;
                };
                let key = &command[9..];
                let slots = self.select.as_mut().unwrap().image_slots(key);
                for (position, index) in bar_indices(key, index).into_iter().enumerate() {
                    // The first lamp is the one being defined. The others only borrow it
                    // until the skin defines them, whichever comes first.
                    if let Some(slot) = slots.get_mut(index) {
                        if position == 0 || slot.is_none() {
                            *slot = Some(SkinImage::from(SkinSource::images(
                                frames.clone(),
                                TimerProperty::from_id(v[10]),
                                v[9],
                            )));
                        }
                    }
                }
            }
            "#DST_BAR_LEVEL"
            | "#DST_BAR_TITLE"
            | "#DST_BAR_GRAPH"
            | "#DST_BAR_LAMP"
            | "#DST_BAR_MY_LAMP"
            | "#DST_BAR_RIVAL_LAMP"
            | "#DST_BAR_TROPHY"
            | "#DST_BAR_LABEL" => {
                let key = &command[9..];
                let mut area = self.area(v, !matches!(key, "LEVEL" | "TITLE"));
                area.y -= self.skin.state.source_size.1;
                let entry = destination(v, self.skin.scaled(area));
                let conditions = conditions(v);
                let offsets = read_offsets(fields);
                let select = self.select.as_mut().unwrap();
                let bar = &mut select.bar;
                let object: Option<&mut dyn SkinObject> = match key {
                    "LEVEL" => bar
                        .levels
                        .get_mut(index)
                        .and_then(Option::as_mut)
                        .map(|object| object as _),
                    "TITLE" => bar
                        .texts
                        .get_mut(index)
                        .and_then(Option::as_mut)
                        .map(|object| object as _),
                    "GRAPH" => bar.graph.as_mut().map(|object| object as _),
                    _ => {
                        for index in bar_indices(key, index) {
                            if let Some(Some(image)) = select.image_slots(key).get_mut(index) {
                                place_child(image, entry.clone(), conditions.clone(), &offsets);
                            }
                        }
                        None
                    }
                };
                if let Some(object) = object {
                    place_child(object, entry, conditions, &offsets);
                }
            }
            _ => {} // FLASH, RANK and README are no-ops in the Java loader.
        }
    }

    fn judge_command(&mut self, command: &str, fields: &[&str], v: &Values) {
        let side = if command.ends_with("1P") {
            0
        } else if command.ends_with("2P") {
            1
        } else {
            2
        };
        let Ok(kind) = usize::try_from(if v[1] <= 5 {
            5_i32.saturating_sub(v[1])
        } else {
            v[1]
        }) else {
            return;
        };
        if kind >= 7 {
            return;
        }
        if command.starts_with("#SRC_NOWJUDGE") {
            if let Some(image) = self.source(v).map(SkinImage::from) {
                let index = *self.judges[side].get_or_insert_with(|| {
                    let index = self.skin.objects().len();
                    self.skin.add(SkinJudge::new(side, v[11] != 1));
                    index
                });
                let judge = (&mut *self.skin.objects_mut()[index] as &mut dyn std::any::Any)
                    .downcast_mut::<SkinJudge>()
                    .unwrap();
                judge.set_image(kind, image);
            }
            return;
        }
        let Some(index) = self.judges[side] else {
            return;
        };
        let area = self.skin.scaled(self.area(v, true));
        let conditions = conditions(v);
        let combo = if command.starts_with("#SRC_NOWCOMBO") {
            self.regions(v).and_then(|regions| {
                let columns = v[7].max(1) as usize;
                let frames: Vec<_> = regions.chunks_exact(columns).map(Digits::from).collect();
                let digits = usize::try_from(v[13]).ok()?.min(1024);
                let padding = if frames.len() > 10 { 2 } else { 0 };
                Some(SkinNumber::new(
                    Animation::new(frames, TimerProperty::from_id(v[10]), v[9]),
                    None,
                    property::integer::by_id(v[11]),
                    digits,
                    padding,
                    v[15],
                    Align::from_id(if v[12] == 1 { 2 } else { v[12] }),
                ))
            })
        } else {
            None
        };
        let scale = self.skin.scale;
        let judge = (&mut *self.skin.objects_mut()[index] as &mut dyn std::any::Any)
            .downcast_mut::<SkinJudge>()
            .unwrap();
        if command.starts_with("#SRC_NOWCOMBO") {
            if let Some(combo) = combo {
                judge.set_count(kind, combo);
            }
        } else if command.starts_with("#DST_NOWCOMBO") {
            if let Some(number) = judge.count_mut(kind) {
                let mut area =
                    Rectangle::new(v[3] as f32, -(v[4] as f32), v[5] as f32, v[6] as f32);
                if number.align() == Align::Half {
                    area.x -= number.digits as f32 * area.width / 2.0;
                }
                area = Rectangle::new(
                    area.x * scale.0,
                    area.y * scale.1,
                    area.width * scale.0,
                    area.height * scale.1,
                );
                number.placement_mut().is_relative = true;
                let mut offsets = vec![
                    [OFFSET_JUDGE_1P, OFFSET_JUDGE_2P, OFFSET_JUDGE_3P][side],
                    OFFSET_LIFT,
                ];
                offsets.extend(read_offsets(fields));
                place_child(number, destination(v, area), conditions, &offsets);
            }
        } else if let Some(image) = judge.image_mut(kind) {
            let mut offsets = vec![
                [OFFSET_JUDGE_1P, OFFSET_JUDGE_2P, OFFSET_JUDGE_3P][side],
                OFFSET_LIFT,
            ];
            offsets.extend(read_offsets(fields));
            place_child(image, destination(v, area), conditions, &offsets);
            if !self.judge_details[side] {
                self.judge_details[side] = true;
                self.add_judge_detail(side, v);
            }
        }
    }

    fn add_judge_detail(&mut self, side: usize, v: &Values) {
        // Built-in judge detail sprites are shared with the Java player.
        let Some(picture) = Picture::load_file(Path::new("skin/default/judgedetail.png")) else {
            return;
        };
        let texture = Texture::new(picture.pixmap);
        let timer = [TIMER_JUDGE_1P, TIMER_JUDGE_2P, TIMER_JUDGE_3P][side];
        let early = [OPTION_1P_EARLY, OPTION_2P_EARLY, OPTION_3P_EARLY][side];
        let late = [OPTION_1P_LATE, OPTION_2P_LATE, OPTION_3P_LATE][side];
        let perfect = [OPTION_1P_PERFECT, OPTION_2P_PERFECT, OPTION_3P_PERFECT][side];
        let value = [
            VALUE_JUDGE_1P_DURATION,
            VALUE_JUDGE_2P_DURATION,
            VALUE_JUDGE_3P_DURATION,
        ][side];
        let offsets = [
            [
                OFFSET_JUDGEDETAIL_1P,
                OFFSET_JUDGEDETAIL_2P,
                OFFSET_JUDGEDETAIL_3P,
            ][side],
            OFFSET_LIFT,
        ];
        let (x, y) = (
            (v[3] as f32 + (v[5] / 2) as f32) * self.skin.scale.0,
            self.skin.height - (v[4] as f32 - 5.0) * self.skin.scale.1,
        );
        let (dx, dy) = (self.skin.width / 1280.0, self.skin.height / 720.0);
        let place = |object: &mut dyn SkinObject, width: f32, options: [i32; 2]| {
            let placement = object.placement_mut();
            for time in [0, 500] {
                placement.add_destination(DestinationEntry {
                    time,
                    area: Rectangle::new(x, y, width * dx, 16.0 * dy),
                    loop_time: -1,
                    timer: TimerProperty::from_id(timer),
                    ..DestinationEntry::default()
                });
            }
            let mut conditions = Conditions::from_ids(&options[1..]);
            conditions.options.push(options[0]);
            placement.set_conditions(conditions);
            placement.set_offset_ids(&offsets);
        };
        for (index, condition) in [early, late].into_iter().enumerate() {
            let mut image = SkinImage::from(SkinSource::from(TextureRegion::new(
                texture.clone(),
                index as i32 * 50,
                0,
                50,
                20,
            )));
            place(&mut image, 40.0, [1998, condition]);
            self.skin.add(image);
        }
        let digits = |row: i32| {
            let frames: Vec<_> = (0..texture.width() / 10)
                .map(|column| {
                    Some(TextureRegion::new(
                        texture.clone(),
                        column * 10,
                        row * 20,
                        10,
                        20,
                    ))
                })
                .collect();
            Animation::new(vec![Digits::from(frames)], None, 0)
        };
        for (row, condition) in [(1, perfect), (3, -perfect)] {
            let mut number = SkinNumber::new(
                digits(row),
                Some(digits(row + 1)),
                property::integer::by_id(value),
                4,
                0,
                v[15],
                Align::from_id(v[12]),
            );
            place(&mut number, 8.0, [1999, condition]);
            self.skin.add(number);
        }
    }

    fn chara_command(&mut self, command: &str, fields: &[&str], v: &Values) {
        let still = command == "#SRC_PM_CHARA_IMAGE";
        let animation = command == "#DST_PM_CHARA_ANIMATION";
        let part = if still {
            Part::from_id(v[2].saturating_add(1)).filter(|_| (0..=4).contains(&v[2]))
        } else if animation {
            Part::from_id(v[6].saturating_add(6)).filter(|_| (0..=9).contains(&v[6]))
        } else {
            Some(Part::Play)
        };
        let Some(part) = part else { return };
        let path = self.file(
            fields
                .get(if still {
                    3
                } else if animation {
                    12
                } else {
                    7
                })
                .copied()
                .unwrap_or(""),
        );
        let (mut x, mut y, mut width, mut height) =
            (v[1] as f32, v[2] as f32, v[3] as f32, v[4] as f32);
        if width < 0.0 {
            x += width;
            width = -width;
        }
        if height < 0.0 {
            y += height;
            height = -height;
        }
        let chara = Chara {
            path: &path,
            part,
            is_second_color: v[if still { 1 } else { 5 }] == 2,
            is_second_side: command == "#DST_PM_CHARA_2P",
            area: CharaArea {
                x,
                y: self.skin.state.source_size.1 - y - height,
                width,
                height,
            },
            timer: animation.then_some(v[7]),
            options: if animation {
                [v[8], v[9], v[10]]
            } else {
                [0; 3]
            },
            offset: if still {
                0
            } else if animation {
                v[11]
            } else {
                v[6]
            },
        };
        let image = chara.load(&mut self.skin);
        if still {
            self.replace("PM_CHARA_IMAGE", boxed(image));
        }
    }

    fn command(&mut self, fields: &[&str]) {
        let command = fields[0].to_ascii_uppercase();
        let v = numbers(fields);
        let field = |index| fields.get(index).copied().unwrap_or("");
        match command.as_str() {
            "#INCLUDE" => {
                let path = self.file(field(1));
                if let Err(error) = self.read(&path) {
                    log::warn!("{error}");
                }
            }
            "#IMAGE" => {
                let path = self.file(field(1));
                let image = self.image_file(path.clone());
                if image.is_none() {
                    log::warn!("LR2 IMAGE {}: {}", self.images.len(), path.display());
                }
                self.images.push(image);
            }
            "#LR2FONT" => self.fonts.push(font::load(&self.file(field(1)))),
            "#IMAGESET" => {
                if let Some(regions) = self.regions(&v) {
                    self.image_sets.push(regions);
                }
            }
            "#STARTINPUT" => {
                self.skin.state.input = v[1].into();
                if matches!(self.kind, SkinType::Result | SkinType::CourseResult) {
                    self.skin.state.rank_time = v[2].into();
                }
            }
            "#SCENETIME" => self.skin.state.scene = v[1].into(),
            "#FADEOUT" => self.skin.state.fadeout = v[1].into(),
            "#STRETCH" => self.stretch = v[1],
            "#SAMPLEBMS" => {
                if let Some(config) = &mut self.skin.state.configuration {
                    config.sample_bms = vec![field(1).to_owned()];
                }
            }
            "#SRC_IMAGE" => self.replace("IMAGE", self.image(&v)),
            "#SRC_IMAGESET" => self.replace("IMAGE", boxed(self.image_set(&v))),
            "#SRC_NUMBER" => self.replace("NUMBER", boxed(self.number(&v, fields))),
            "#SRC_BUTTON" => self.replace("BUTTON", boxed(self.button(&v))),
            "#SRC_ONMOUSE" => self.replace("ONMOUSE", boxed(self.mouse_image(&v))),
            "#SRC_TEXT" => self.replace("TEXT", boxed(self.text(&v))),
            "#SRC_SLIDER" | "#SRC_SLIDER_REFNUMBER" => {
                self.replace(
                    "SLIDER",
                    boxed(self.slider(&v, command.ends_with("REFNUMBER"))),
                );
                if command == "#SRC_SLIDER" && v[13] == SLIDER_LANECOVER {
                    if let Some(play) = &mut self.play {
                        play.lane_cover = self.latest.get("SLIDER").copied();
                    }
                }
            }
            "#SRC_BARGRAPH" | "#SRC_BARGRAPH_REFNUMBER" => self.replace(
                "BARGRAPH",
                boxed(self.graph(&v, command.ends_with("REFNUMBER"))),
            ),
            "#SRC_GROOVEGAUGE" | "#SRC_GROOVEGAUGE_EX" => {
                self.groove_step = (v[11], v[12]);
                let popn = self.kind.lane_mode() == Some(crate::bms::model::Mode::Popn9K);
                let gauge = self
                    .regions(&v)
                    .and_then(|regions| gauges::gauge(&v, regions, command.ends_with("_EX"), popn));
                self.replace("GROOVEGAUGE", boxed(gauge));
            }
            "#SRC_GAUGECHART_1P" | "#SRC_GAUGECHART_2P" => {
                self.graph_size = (v[11], v[12]);
                let mut graph = SkinGaugeGraph::new(
                    GaugeGraphColors::DEFAULT,
                    usize::from(command.ends_with("2P")),
                );
                graph.set_timing(v[6], v[14].saturating_sub(v[13]));
                self.replace("GAUGECHART", boxed(Some(graph)));
            }
            "#SRC_NOTECHART_1P" | "#SRC_NOTECHART" => {
                self.graph_size = (v[11], v[12]);
                let style = NoteDistributionStyle {
                    delay: v[15],
                    has_background: v[16] == 0,
                    is_order_reversed: v[17] != 0,
                    has_gap: v[18] == 0,
                    has_horizontal_gap: v[19] == 0,
                };
                let graph = NoteDistributionKind::from_id(v[1])
                    .map(|kind| SkinNoteDistributionGraph::with_style(kind, style));
                self.replace("NOTECHART", boxed(graph));
            }
            "#SRC_BPMCHART" => {
                self.graph_size = (v[1], v[2]);
                let colors = BpmGraphColors::parse(std::array::from_fn(|i| field(i + 5)));
                self.replace(
                    "BPMCHART",
                    boxed(Some(SkinBpmGraph::new(v[3], v[4], colors))),
                );
            }
            "#SRC_TIMINGCHART_1P" => {
                self.graph_size = (v[4], v[5]);
                let settings = TimingDistributionSettings {
                    width: v[4],
                    line_width: v[6],
                    graph_color: field(7).into(),
                    average_color: field(8).into(),
                    deviation_color: field(9).into(),
                    judge_colors: JudgeColors::parse(std::array::from_fn(|i| field(i + 10)), false),
                    shows_average: v[15] != 0,
                    shows_deviation: v[16] != 0,
                };
                self.replace(
                    "TIMINGCHART",
                    boxed(Some(SkinTimingDistributionGraph::new(settings))),
                );
            }
            "#SRC_TIMING_1P" => {
                self.graph_size = (v[4], v[5]);
                let settings = TimingVisualizerSettings {
                    width: v[4],
                    judge_width_millis: v[6],
                    line_width: v[7],
                    line_color: field(8).into(),
                    center_color: field(9).into(),
                    judge_colors: JudgeColors::parse(
                        std::array::from_fn(|i| field(i + 10)),
                        v[15] != 0,
                    ),
                    decays: v[16] != 0,
                };
                self.replace("TIMING", boxed(Some(SkinTimingVisualizer::new(settings))));
            }
            "#SRC_BGA" => self.replace(
                "BGA",
                boxed(Some(SkinBga::new(self.state.main.config.bga_expand))),
            ),
            "#SRC_PM_CHARA_IMAGE"
            | "#DST_PM_CHARA_ANIMATION"
            | "#DST_PM_CHARA_1P"
            | "#DST_PM_CHARA_2P" => self.chara_command(&command, fields, &v),
            "#DST_PM_CHARA_IMAGE" => self.place("PM_CHARA_IMAGE", fields, &v, self.area(&v, true)),
            "#SRC_NOTE"
            | "#SRC_MINE"
            | "#SRC_LN_END"
            | "#SRC_LN_START"
            | "#SRC_LN_BODY"
            | "#SRC_LN_BODY_INACTIVE"
            | "#SRC_LN_BODY_ACTIVE"
            | "#SRC_HCN_END"
            | "#SRC_HCN_START"
            | "#SRC_HCN_BODY"
            | "#SRC_HCN_BODY_INACTIVE"
            | "#SRC_HCN_BODY_ACTIVE"
            | "#SRC_HCN_DAMAGE"
            | "#SRC_HCN_REACTIVE" => {
                let regions = self.regions(&v);
                if let (Some(play), Some(regions)) = (&mut self.play, regions) {
                    play.source(
                        &command,
                        v[1],
                        Animation::new(regions, TimerProperty::from_id(v[10]), v[9]),
                    );
                }
            }
            "#DST_NOTE" => {
                let mut area = self.area(&v, false);
                area.height = self.skin.state.source_size.1 - area.y;
                let area = self.skin.scaled(area);
                if let Some(play) = &mut self.play {
                    if play.place_lane(v[1], area, v[6] as f32 * self.skin.scale.1)
                        && play.note_index.is_none()
                    {
                        play.note_index = Some(self.skin.objects().len());
                        play.offsets = vec![OFFSET_NOTES_1P];
                        play.offsets.extend(read_offsets(fields));
                        self.skin.add(SkinNote::new(Vec::new(), self.skin.width));
                    }
                }
            }
            "#DST_NOTE2" => {
                if let Some(play) = &mut self.play {
                    play.missed_note(self.skin.height - v[1] as f32 * self.skin.scale.1);
                }
            }
            "#SRC_LINE" => {
                let image = self.source(&v).map(SkinImage::from);
                if let Some(play) = &mut self.play {
                    if let Some(line) = usize::try_from(v[1])
                        .ok()
                        .and_then(|index| play.lines.get_mut(index))
                    {
                        *line = image;
                    }
                }
            }
            "#DST_LINE" => {
                let area = self.skin.scaled(self.area(&v, true));
                let conditions = conditions(&v);
                if let (Some(play), Ok(index)) = (&mut self.play, usize::try_from(v[1])) {
                    if let Some(Some(image)) = play.lines.get_mut(index) {
                        let placement = image.placement_mut();
                        placement.add_destination(destination(&v, area));
                        placement.set_conditions(conditions);
                        let mut offsets = vec![OFFSET_LIFT];
                        offsets.extend(read_offsets(fields));
                        placement.set_offset_ids(&offsets);
                        if let Some(default) = play.line_defaults.get_mut(index) {
                            *default = Some((
                                destination(&v, area),
                                placement.conditions.clone(),
                                offsets,
                            ));
                        }
                        if let Some(group) = play.groups.get_mut(index % 2) {
                            *group = Rectangle::new(
                                area.x,
                                area.y,
                                area.width,
                                self.skin.height - area.y,
                            );
                        }
                    }
                }
            }
            "#SRC_JUDGELINE" => {
                self.replace("JUDGELINE", boxed(self.source(&v).map(SkinImage::from)))
            }
            "#SRC_HIDDEN" | "#SRC_LIFT" => {
                let hidden = self.regions(&v).map(|regions| {
                    let mut hidden = SkinHidden::new(Animation::new(
                        regions,
                        TimerProperty::from_id(v[10]),
                        v[9],
                    ));
                    if v[11] > 0 {
                        hidden.set_disappear_line(
                            self.skin.height - v[11] as f32 * self.skin.scale.1,
                        );
                    }
                    hidden.is_linked_to_lift = field(12).is_empty() || v[12] != 0;
                    hidden
                });
                self.replace("HIDDEN", boxed(hidden));
            }
            "#DST_IMAGE" | "#DST_NUMBER" | "#DST_BUTTON" | "#DST_ONMOUSE" | "#DST_TEXT"
            | "#DST_SLIDER" => {
                let key = &command[5..];
                self.place(key, fields, &v, self.area(&v, key == "IMAGE"));
            }
            "#DST_BARGRAPH" => {
                let mut area = self.area(&v, false);
                if let Some(index) = self.latest.get("BARGRAPH") {
                    let object = &*self.skin.objects()[*index] as &dyn std::any::Any;
                    if object
                        .downcast_ref::<SkinGraph>()
                        .is_some_and(|graph| graph.is_vertical)
                    {
                        area.y += area.height;
                        area.height = -area.height;
                    }
                }
                self.place("BARGRAPH", fields, &v, area);
            }
            "#DST_GROOVEGAUGE" => {
                let (x, y) = self.groove_step;
                let width = if x != 0 { x as f32 * 50.0 } else { v[5] as f32 };
                let height = if y != 0 { y as f32 * 50.0 } else { v[6] as f32 };
                let area = Rectangle::new(
                    v[3] as f32 - x.min(0) as f32,
                    self.skin.state.source_size.1 - v[4] as f32 - height,
                    width,
                    height,
                );
                self.place("GROOVEGAUGE", fields, &v, area);
            }
            "#DST_GAUGECHART_1P"
            | "#DST_GAUGECHART_2P"
            | "#DST_NOTECHART_1P"
            | "#DST_NOTECHART"
            | "#DST_BPMCHART"
            | "#DST_TIMINGCHART_1P"
            | "#DST_TIMING_1P" => {
                let key = command[5..].split('_').next().unwrap_or("");
                let (width, height) = self.graph_size;
                let area = Rectangle::new(
                    v[3] as f32,
                    self.skin.state.source_size.1 - v[4] as f32,
                    width as f32,
                    height as f32,
                );
                self.place(key, fields, &v, area);
            }
            "#DST_BGA" => {
                let mut v = v;
                v[2] = 0;
                self.place("BGA", fields, &v, self.area(&v, false));
                if let Some(index) = self.latest.get("BGA") {
                    self.skin.objects_mut()[*index]
                        .placement_mut()
                        .set_stretch(self.stretch);
                }
            }
            "#DST_JUDGELINE" | "#DST_HIDDEN" | "#DST_LIFT" => {
                let key = if command == "#DST_JUDGELINE" {
                    "JUDGELINE"
                } else {
                    "HIDDEN"
                };
                let area = self.area(&v, true);
                if let Some(index) = self.latest.get(key) {
                    let mut offsets = vec![OFFSET_LIFT];
                    if command == "#DST_HIDDEN" {
                        offsets.push(OFFSET_HIDDEN_COVER);
                    }
                    offsets.extend(read_offsets(fields));
                    self.skin.objects_mut()[*index]
                        .placement_mut()
                        .set_offset_ids(&offsets);
                }
                self.place(key, fields, &v, area);
            }
            "#CLOSE"
            | "#PLAYSTART"
            | "#LOADSTART"
            | "#LOADEND"
            | "#FINISHMARGIN"
            | "#JUDGETIMER"
            | "#FLIPSIDE"
            | "#DST_NOTE_EXPANSION_RATE" => {
                if let Some(play) = &mut self.skin.state.play {
                    match command.as_str() {
                        "#CLOSE" => play.close = v[1].into(),
                        "#PLAYSTART" => play.play_start = v[1].into(),
                        "#LOADSTART" => play.load_start = v[1].into(),
                        "#LOADEND" => play.load_end = v[1].into(),
                        "#FINISHMARGIN" => play.finish_margin = v[1].into(),
                        "#JUDGETIMER" => play.bomb_judge = usize::try_from(v[1]).unwrap_or(0),
                        "#FLIPSIDE" => play.is_flip_side = true,
                        "#DST_NOTE_EXPANSION_RATE" => play.note_expansion_rate = [v[1], v[2]],
                        _ => {}
                    }
                }
            }
            _ if command.starts_with("#SRC_NOWJUDGE_")
                || command.starts_with("#DST_NOWJUDGE_")
                || command.starts_with("#SRC_NOWCOMBO_")
                || command.starts_with("#DST_NOWCOMBO_") =>
            {
                self.judge_command(&command, fields, &v)
            }
            _ if command.starts_with("#SRC_BAR_")
                || command.starts_with("#DST_BAR_")
                || matches!(
                    command.as_str(),
                    "#BAR_CENTER" | "#BAR_AVAILABLE" | "#SRC_README" | "#DST_README"
                ) =>
            {
                self.select_command(&command, fields, &v)
            }
            _ => {
                if (command.starts_with("#SRC_") || command.starts_with("#DST_"))
                    && self.unsupported.insert(command.clone())
                {
                    log::warn!("Unsupported LR2 command: {command}");
                }
            }
        }
    }
}

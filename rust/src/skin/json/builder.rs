//! スキンのデータから、画面に描くものを作る

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::model::{
    Animation as Frame, Destination, FloatNumber, GaugeGraph, Graph, Image, ImageSet, Number,
    SkinModel, Slider, Text,
};
use super::reader::{DestinationOption, string_writer_by_id};
use crate::Resolution;
use crate::graphics::{Color, Picture, Rectangle, Texture, TextureRegion};
use crate::main_state::StateRef;
use crate::play::SkinGauge;
use crate::select::{DistributionKind, SkinDistributionGraph};
use crate::skin::Skin;
use crate::skin::graph::{
    BpmGraphColors, EmaMode, GaugeGraphColors, HitErrorSettings, JudgeColors, NoteDistributionKind,
    NoteDistributionStyle, SkinBpmGraph, SkinGaugeGraph, SkinHitErrorVisualizer,
    SkinNoteDistributionGraph, SkinTimingDistributionGraph, SkinTimingVisualizer,
    TimingDistributionSettings, TimingVisualizerSettings,
};
use crate::skin::object::{
    Align, Animation, Click, ClickType, Conditions, DestinationEntry, Digits, FloatFormatter,
    SkinFloat, SkinGraph, SkinImage, SkinNumber, SkinObject, SkinOffset, SkinSlider, SkinSource,
    SourceMovie,
};
use crate::skin::property::{self, FloatProperty, TimerProperty};
use crate::skin::skin_files::{self, FileMap};
use crate::skin::text::{
    BitmapFont, BitmapFontType, BitmapTypeface, Overflow, SkinText, TextAlign, TextEffects,
    TextFont, VectorTypeface,
};
use crate::song::SongResource;
use crate::video::video_format;

type Region = Option<TextureRegion>;

/// 画像の中の場所と、分け方
pub struct Cut {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub divx: i32,
    pub divy: i32,
}

macro_rules! cut {
    ($image:expr) => {
        $crate::skin::json::builder::Cut {
            x: $image.x,
            y: $image.y,
            w: $image.w,
            h: $image.h,
            divx: $image.divx,
            divy: $image.divy,
        }
    };
}
pub(super) use cut;

impl Cut {
    /// 左上から右へ順に分ける。幅や高さが -1 なら画像全体
    pub fn regions(&self, texture: &Texture) -> Vec<Region> {
        let width = if self.w == -1 {
            texture.width()
        } else {
            self.w
        };
        let height = if self.h == -1 {
            texture.height()
        } else {
            self.h
        };
        let (columns, rows) = (self.divx.max(1), self.divy.max(1));
        let (width, height) = (width / columns, height / rows);
        let positions = (0..rows).flat_map(|row| (0..columns).map(move |column| (column, row)));
        let regions = positions.map(|(column, row)| {
            let (x, y) = (self.x + width * column, self.y + height * row);
            Some(TextureRegion::new(texture.clone(), x, y, width, height))
        });
        regions.collect()
    }

    fn count(&self) -> usize {
        usize::try_from(self.divx.wrapping_mul(self.divy)).unwrap_or(0)
    }
}

/// 画像ファイル。パスの `*` で選んだファイルを、最後まで使う
struct SourceFile {
    path: PathBuf,
    /// 読んでいなければ `None`、読めなければ `Some(None)`
    texture: RefCell<Option<Option<Texture>>>,
}

impl SourceFile {
    fn is_movie(&self) -> bool {
        let name = self.path.to_string_lossy().to_lowercase();
        let mut extensions = video_format::EXTENSIONS.iter();
        extensions.any(|extension| name.ends_with(extension))
    }

    fn texture(&self) -> Option<Texture> {
        let mut texture = self.texture.borrow_mut();
        let load = || {
            let picture = Picture::load_file(&self.path)?;
            Some(Texture::new(picture.pixmap))
        };
        texture.get_or_insert_with(load).clone()
    }
}

pub struct Builder<'a> {
    pub model: &'a SkinModel,
    pub skin: Skin,
    pub state: StateRef<'a>,
    /// スキンのファイルのあるディレクトリ
    pub directory: &'a Path,
    /// 表示する大きさ
    pub resolution: Resolution,
    /// ノートのオフセットの大きさの基準。0 ならスキンのまま
    pub notes_offset_center: i32,
    sources: HashMap<&'a str, SourceFile>,
    bitmap_fonts: HashMap<&'a str, BitmapFonts>,
}

type BitmapFonts = Option<(Rc<BitmapFont>, Vec<Rc<BitmapFont>>)>;

fn is_bitmap_font(path: &str) -> bool {
    path.to_lowercase().ends_with(".fnt")
}

/// `size` 枚ずつの組にする。余りは捨てる
fn sets(regions: &[Region], size: usize) -> Vec<Digits> {
    regions.chunks_exact(size).map(Digits::from).collect()
}

/// `size * 2` 枚ごとに、前半を正の数、後半を負の数に使う
fn signed_sets(regions: &[Region], size: usize) -> (Vec<Digits>, Vec<Digits>) {
    let pairs = regions.chunks_exact(size * 2);
    pairs
        .map(|pair| {
            let (plus, minus) = pair.split_at(size);
            (Digits::from(plus), Digits::from(minus))
        })
        .unzip()
}

/// 11枚(0-9 と小数点)に、裏ゼロとして 0 を加える
fn with_blank_zero(regions: &[Region]) -> Vec<Region> {
    let sets = regions.as_chunks::<11>().0.iter().flat_map(|set| {
        let digits = set[..10].iter();
        digits.chain([&set[0], &set[10]]).cloned()
    });
    sets.collect()
}

fn digit_offsets(offsets: &[Number]) -> Vec<SkinOffset> {
    let offsets = offsets.iter().map(|offset| SkinOffset {
        x: offset.x as f32,
        y: offset.y as f32,
        w: offset.w as f32,
        h: offset.h as f32,
        ..SkinOffset::default()
    });
    offsets.collect()
}

/// 整数の、範囲の中での割合
pub fn rate_property(id: i32, min: i32, max: i32) -> FloatProperty {
    let property = property::integer::by_id(id);
    Rc::new(move |state| {
        let value = property
            .as_ref()
            .map_or(Some(0), |property| property(state));
        let value = value.unwrap_or(i32::MIN);
        let rate = || (value.wrapping_sub(min) as f32 / max.wrapping_sub(min) as f32).abs();
        Some(if min < max {
            match value {
                _ if value > max => 1.0,
                _ if value < min => 0.0,
                _ => rate(),
            }
        } else {
            match value {
                _ if value < max => 1.0,
                _ if value > min => 0.0,
                _ => rate(),
            }
        })
    })
}

impl<'a> Builder<'a> {
    pub fn new(
        model: &'a SkinModel,
        skin: Skin,
        state: StateRef<'a>,
        directory: &'a Path,
        files: &'a FileMap,
    ) -> Self {
        let source = |path: &String| SourceFile {
            path: skin_files::resolve_in(directory, path, files),
            texture: RefCell::default(),
        };
        let sources = model.source.iter().filter_map(|data| {
            let path = data.path.as_ref()?;
            Some((data.id.as_str(), source(path)))
        });
        Self {
            model,
            skin,
            state,
            directory,
            resolution: state.main.config.resolution,
            notes_offset_center: 0,
            sources: sources.collect(),
            bitmap_fonts: HashMap::new(),
        }
    }

    pub fn source_path(&self, id: &str) -> Option<&Path> {
        Some(&self.sources.get(id)?.path)
    }

    pub fn texture(&self, id: &str) -> Option<Texture> {
        self.sources.get(id)?.texture()
    }

    pub fn regions(&self, source: &str, cut: &Cut) -> Option<Vec<Region>> {
        Some(cut.regions(&self.texture(source)?))
    }

    pub fn image(&self, id: &str) -> Option<&'a Image> {
        self.model.image.iter().find(|image| image.id == id)
    }

    /// 動かない画像か、アニメーション
    pub fn image_source(&self, image: &Image) -> Option<SkinSource> {
        let regions = self.regions(&image.src, &cut!(image))?;
        Some(SkinSource::images(
            regions,
            image.timer.clone(),
            image.cycle,
        ))
    }

    /// 名前の画像を、書かれた場所に置いたもの
    pub fn placed_image(&self, destination: &Destination) -> Option<SkinImage> {
        let source = self.image_source(self.image(&destination.id)?)?;
        let mut image = SkinImage::from(source);
        self.place(&mut image, destination);
        Some(image)
    }

    pub fn placed_images(&self, destinations: &[Destination]) -> Vec<Option<SkinImage>> {
        let images = destinations.iter();
        images.map(|image| self.placed_image(image)).collect()
    }

    fn movie(&self, source: &SourceFile) -> Option<SkinSource> {
        let load = self.state.main.resource.bms.movie_loader();
        let path = std::path::absolute(&source.path).ok()?;
        match load(&SongResource::from(path.as_path())) {
            Ok(movie) => Some(SkinSource::Movie(SourceMovie::new(movie))),
            Err(error) => {
                log::warn!("BGAファイル読み込み失敗。{error}");
                None
            }
        }
    }

    /// どの種類のスキンにもあるオブジェクト
    pub fn object(&mut self, id: &str) -> Option<Box<dyn SkinObject>> {
        fn boxed(object: impl SkinObject) -> Box<dyn SkinObject> {
            Box::new(object)
        }
        let model = self.model;
        macro_rules! find {
            ($list:ident) => {
                model.$list.iter().find(|object| object.id == id)
            };
        }
        if let Some(image) = find!(image) {
            return self.skin_image(image).map(boxed);
        }
        if let Some(images) = find!(imageset) {
            return Some(boxed(self.image_set(images)));
        }
        if let Some(value) = find!(value) {
            return self.number(value).map(boxed);
        }
        if let Some(value) = find!(floatvalue) {
            return self.float(value).map(boxed);
        }
        if let Some(text) = find!(text) {
            return self.text(text).map(boxed);
        }
        if let Some(slider) = find!(slider) {
            return self.slider(slider).map(boxed);
        }
        if let Some(graph) = find!(graph) {
            if graph.graph_type < 0 {
                return self.distribution_graph(graph).map(boxed);
            }
            return self.graph(graph).map(boxed);
        }
        if let Some(graph) = find!(gaugegraph) {
            return Some(boxed(SkinGaugeGraph::new(gauge_graph_colors(graph), 0)));
        }
        if let Some(graph) = find!(judgegraph) {
            let style = NoteDistributionStyle {
                delay: graph.delay,
                has_background: graph.background_off != 1,
                is_order_reversed: graph.order_reverse == 1,
                has_gap: graph.no_gap != 1,
                has_horizontal_gap: graph.no_gap_x != 1,
            };
            let kind = NoteDistributionKind::from_id(graph.graph_type)?;
            return Some(boxed(SkinNoteDistributionGraph::with_style(kind, style)));
        }
        if let Some(graph) = find!(bpmgraph) {
            let colors = BpmGraphColors::parse([
                &graph.main,
                &graph.min,
                &graph.max,
                &graph.other,
                &graph.stop,
                &graph.transition,
            ]);
            return Some(boxed(SkinBpmGraph::new(
                graph.delay,
                graph.line_width,
                colors,
            )));
        }
        if let Some(visualizer) = find!(hiterrorvisualizer) {
            let colors = [
                &*visualizer.pg,
                &*visualizer.gr,
                &*visualizer.gd,
                &*visualizer.bd,
                &*visualizer.pr,
            ];
            return Some(boxed(SkinHitErrorVisualizer::new(HitErrorSettings {
                width: visualizer.width,
                judge_width_millis: visualizer.judge_width_millis,
                line_width: visualizer.line_width,
                uses_judge_colors: visualizer.color_mode == 1,
                shows_errors: visualizer.hiterror_mode == 1,
                ema_mode: EmaMode::from_id(visualizer.ema_mode),
                line_color: visualizer.line_color.clone(),
                center_color: visualizer.center_color.clone(),
                judge_colors: JudgeColors::parse(colors, visualizer.transparent == 1),
                ema_color: visualizer.ema_color.clone(),
                alpha: visualizer.alpha,
                window_length: visualizer.window_length,
                decays: visualizer.draw_decay == 1,
            })));
        }
        if let Some(visualizer) = find!(timingvisualizer) {
            let colors = [
                &*visualizer.pg,
                &*visualizer.gr,
                &*visualizer.gd,
                &*visualizer.bd,
                &*visualizer.pr,
            ];
            return Some(boxed(SkinTimingVisualizer::new(TimingVisualizerSettings {
                width: visualizer.width,
                judge_width_millis: visualizer.judge_width_millis,
                line_width: visualizer.line_width,
                line_color: visualizer.line_color.clone(),
                center_color: visualizer.center_color.clone(),
                judge_colors: JudgeColors::parse(colors, visualizer.transparent == 1),
                decays: visualizer.draw_decay == 1,
            })));
        }
        if let Some(graph) = find!(timingdistributiongraph) {
            let colors = [&*graph.pg, &*graph.gr, &*graph.gd, &*graph.bd, &*graph.pr];
            let settings = TimingDistributionSettings {
                width: graph.width,
                line_width: graph.line_width,
                graph_color: graph.graph_color.clone(),
                average_color: graph.average_color.clone(),
                deviation_color: graph.deviation_color.clone(),
                judge_colors: JudgeColors::parse(colors, false),
                shows_average: graph.draw_average == 1,
                shows_deviation: graph.draw_deviation == 1,
            };
            return Some(boxed(SkinTimingDistributionGraph::new(settings)));
        }
        let is_gauge = model.gauge.as_ref().is_some_and(|gauge| gauge.id == id);
        is_gauge.then(|| self.gauge()).flatten().map(boxed)
    }

    fn skin_image(&self, image: &Image) -> Option<SkinImage> {
        let source = self.sources.get(image.src.as_str())?;
        let movie = source.is_movie().then(|| self.movie(source)).flatten();
        let mut object = if let Some(movie) = movie {
            SkinImage::from(movie)
        } else {
            let regions = cut!(image).regions(&source.texture()?);
            let animation = |regions: &[Region]| {
                SkinSource::images(regions.to_vec(), image.timer.clone(), image.cycle)
            };
            match usize::try_from(image.len) {
                Ok(length @ 2..) => {
                    let size = regions.len() / length;
                    let sources = (0..length)
                        .map(|index| Some(animation(&regions[index * size..(index + 1) * size])));
                    let index = property::integer::image_index_by_id(image.reference);
                    SkinImage::new(sources.collect(), index)
                }
                _ => SkinImage::from(animation(&regions)),
            }
        };
        set_click(&mut object, image.act.as_ref(), image.click);
        Some(object)
    }

    /// 名前の画像。画像でない(動画の)ものは使えない
    pub fn image_sources(&self, ids: &[String]) -> Vec<Option<SkinSource>> {
        let sources = ids.iter().map(|id| self.image_source(self.image(id)?));
        sources.collect()
    }

    fn image_set(&self, images: &ImageSet) -> SkinImage {
        let index = images.value.clone();
        let index = index.or_else(|| property::integer::image_index_by_id(images.reference));
        let mut object = SkinImage::new(self.image_sources(&images.images), index);
        set_click(&mut object, images.act.as_ref(), images.click);
        object
    }

    /// 整数の画像。24枚ごとなら正負の画像が別、10枚ごとなら 0-9、それ以外は 0-9 と裏ゼロ
    fn number(&self, value: &Number) -> Option<SkinNumber> {
        let regions = self.regions(&value.src, &cut!(value))?;
        if !regions.len().is_multiple_of(24) {
            return Some(self.plain_number(value, &regions, value.padding, value.align));
        }
        let (plus, minus) = signed_sets(&regions, 12);
        let animation = |sets| Animation::new(sets, value.timer.clone(), value.cycle);
        let mut number = SkinNumber::new(
            animation(plus),
            Some(animation(minus)),
            number_property(value),
            usize::try_from(value.digit).unwrap_or(0),
            value.zeropadding,
            value.space,
            Align::from_id(value.align),
        );
        number.set_digit_offsets(digit_offsets(&value.offset));
        Some(number)
    }

    /// 正の数だけの画像
    fn plain_number(
        &self,
        value: &Number,
        regions: &[Region],
        padding: i32,
        align: i32,
    ) -> SkinNumber {
        let size = if regions.len().is_multiple_of(10) {
            10
        } else {
            11
        };
        let mut images = sets(regions, size);
        images.truncate(cut!(value).count() / size);
        let mut number = SkinNumber::new(
            Animation::new(images, value.timer.clone(), value.cycle),
            None,
            number_property(value),
            usize::try_from(value.digit).unwrap_or(0),
            if size > 10 { 2 } else { padding },
            value.space,
            Align::from_id(align),
        );
        number.set_digit_offsets(digit_offsets(&value.offset));
        number
    }

    /// 他の画像と一緒に置く数
    pub fn attached_number(&self, id: &str, align: Option<i32>) -> Option<(SkinNumber, i32)> {
        let value = self.model.value.iter().find(|value| value.id == id)?;
        let regions = self.regions(&value.src, &cut!(value))?;
        let align = align.unwrap_or(value.align);
        let value = Number {
            value: None,
            ..value.clone()
        };
        let number = self.plain_number(&value, &regions, 0, align);
        Some((number, value.digit))
    }

    /// 小数の画像
    ///
    /// - 26の倍数: 符号あり、正負の画像が別
    /// - 24の倍数: 符号なし、正負の画像が別
    /// - 22の倍数: 符号なし、正負の画像が別、裏ゼロを 0 と共有
    /// - 11の倍数: 符号なし、正負の画像が同じ、裏ゼロを 0 と共有
    /// - それ以外: 符号なし、正負の画像が同じ
    fn float(&self, value: &FloatNumber) -> Option<SkinFloat> {
        let regions = self.regions(&value.src, &cut!(value))?;
        let count = regions.len();
        let (plus, minus, has_sign) = if count.is_multiple_of(26) {
            let (plus, minus) = signed_sets(&regions, 13);
            (plus, Some(minus), value.is_sign_visible)
        } else if count.is_multiple_of(24) {
            let (plus, minus) = signed_sets(&regions, 12);
            (plus, Some(minus), false)
        } else if count.is_multiple_of(22) {
            let (plus, minus) = signed_sets(&with_blank_zero(&regions), 12);
            (plus, Some(minus), false)
        } else if count.is_multiple_of(12) || !count.is_multiple_of(11) {
            (sets(&regions, 12), None, false)
        } else {
            (sets(&with_blank_zero(&regions), 12), None, false)
        };
        let animation = |sets| Animation::new(sets, value.timer.clone(), value.cycle);
        let property = value.value.clone();
        let mut float = SkinFloat::new(
            animation(plus),
            minus.map(animation),
            property.or_else(|| property::float::by_id(value.reference)),
            FloatFormatter::new(
                value.integer_digits,
                value.fraction_digits,
                has_sign,
                value.zeropadding,
            ),
            value.gain,
            value.space,
            Align::from_id(value.align),
        );
        float.set_digit_offsets(digit_offsets(&value.offset));
        Some(float)
    }

    fn slider(&self, slider: &Slider) -> Option<SkinSlider> {
        let regions = self.regions(&slider.src, &cut!(slider))?;
        let source = SkinSource::images(regions, slider.timer.clone(), slider.cycle);
        let (dx, dy) = self.ratio();
        let ratio = if matches!(slider.angle, 1 | 3) {
            dx
        } else {
            dy
        };
        let range = (ratio * slider.range as f32) as i32;
        let (value, writer) = if slider.value.is_some() {
            (slider.value.clone(), slider.event.clone())
        } else if slider.is_number {
            let rate = rate_property(slider.slider_type, slider.min, slider.max);
            (Some(rate), None)
        } else {
            let writer = slider.changeable.then_some(slider.slider_type);
            (
                property::float::rate_by_id(slider.slider_type),
                writer.and_then(property::float::rate_writer_by_id),
            )
        };
        Some(SkinSlider::new(source, slider.angle, range, value, writer))
    }

    fn graph(&self, graph: &Graph) -> Option<SkinGraph> {
        let regions = self.regions(&graph.src, &cut!(graph))?;
        let source = SkinSource::images(regions, graph.timer.clone(), graph.cycle);
        let value = if graph.value.is_some() {
            graph.value.clone()
        } else if graph.is_number {
            Some(rate_property(graph.graph_type, graph.min, graph.max))
        } else {
            property::float::rate_by_id(graph.graph_type)
        };
        Some(SkinGraph::new(source, value, graph.angle))
    }

    /// フォルダのランプやランクの分布
    pub fn distribution_graph(&self, graph: &Graph) -> Option<SkinDistributionGraph> {
        let regions = self.regions(&graph.src, &cut!(graph))?;
        let kind = if graph.graph_type == -1 {
            DistributionKind::Lamp
        } else {
            DistributionKind::Rank
        };
        let count = kind.image_count();
        let length = regions.len() / count;
        let sources = (0..count).map(|kind| {
            let frames = regions.iter().skip(kind).step_by(count).take(length);
            SkinSource::images(frames.cloned().collect(), graph.timer.clone(), graph.cycle)
        });
        Some(SkinDistributionGraph::new(kind, Some(sources.collect())))
    }

    fn gauge(&self) -> Option<SkinGauge> {
        const IMAGES: usize = 36;
        const FOUR: [&[usize]; 4] = [
            &[0, 4, 6, 10, 12, 16, 18, 22, 24, 28, 30, 34],
            &[1, 5, 7, 11, 13, 17, 19, 23, 25, 29, 31, 35],
            &[2, 8, 14, 20, 26, 32],
            &[3, 9, 15, 21, 27, 33],
        ];
        const EIGHT: [&[usize]; 8] = [
            &[12, 16, 18, 22],
            &[13, 17, 19, 23],
            &[14, 20],
            &[15, 21],
            &[0, 4, 6, 10, 24, 28, 30, 34],
            &[1, 5, 7, 11, 25, 29, 31, 35],
            &[2, 8, 26, 32],
            &[3, 9, 27, 33],
        ];
        const TWELVE: [&[usize]; 12] = [
            &[12, 18],
            &[13, 19],
            &[14, 20],
            &[15, 21],
            &[0, 6, 24, 30],
            &[1, 7, 25, 31],
            &[2, 8, 26, 32],
            &[3, 9, 27, 33],
            &[16, 22],
            &[17, 23],
            &[4, 10, 28, 34],
            &[5, 11, 29, 35],
        ];
        let gauge = self.model.gauge.as_ref()?;
        let targets: &[&[usize]] = match gauge.nodes.len() {
            4 => &FOUR,
            8 => &EIGHT,
            12 => &TWELVE,
            _ => &[],
        };
        let mut nodes = vec![Vec::new(); IMAGES];
        for (index, id) in gauge.nodes.iter().enumerate() {
            let image = self.image(id);
            let regions = image.and_then(|image| self.regions(&image.src, &cut!(image)));
            let Some(regions) = regions else { continue };
            for &target in targets.get(index).copied().unwrap_or(&[index]) {
                if let Some(node) = nodes.get_mut(target) {
                    node.clone_from(&regions);
                }
            }
        }
        let length = nodes.iter().map(Vec::len).max().unwrap_or(0);
        let frames = (0..length).map(|frame| {
            let images = nodes.iter().map(|node| node.get(frame).cloned().flatten());
            images.collect::<Digits>()
        });
        let mut object = SkinGauge::new(
            Animation::new(frames.collect(), None, 0),
            gauge.parts,
            gauge.gauge_type,
            gauge.range,
            gauge.cycle,
        );
        object.start_time = gauge.starttime.into();
        object.end_time = gauge.endtime.into();
        Some(object)
    }

    pub fn text(&mut self, text: &Text) -> Option<SkinText> {
        let font = self.model.font.iter().find(|font| font.id == text.font)?;
        let path = self.directory.join(&font.path);
        let fonts = &self.state.main.fonts;
        let fallbacks = font.fallback.iter().filter(|font| !font.path.is_empty());
        let (bitmaps, vectors): (Vec<_>, Vec<_>) =
            fallbacks.partition(|font| is_bitmap_font(&font.path));
        let vectors = vectors.iter().map(|font| self.directory.join(&font.path));
        let vectors = vectors.collect::<Vec<_>>();
        let font = if is_bitmap_font(&font.path) {
            let load = || {
                let main = fonts.bitmap(&path, BitmapFontType::from_id(font.font_type))?;
                let fallbacks = bitmaps.iter().filter_map(|font| {
                    let font_type = BitmapFontType::from_id(font.font_type);
                    fonts.bitmap(&self.directory.join(&font.path), font_type)
                });
                Some((main, fallbacks.collect()))
            };
            let fonts_of_id = self.bitmap_fonts.entry(&font.id);
            let (main, bitmaps) = fonts_of_id.or_insert_with(load).clone()?;
            let chain = match vectors.split_first() {
                Some((primary, vectors)) => fonts.chain(Some(primary), vectors),
                None => fonts.chain(None, &[]),
            };
            TextFont::Bitmap {
                typeface: BitmapTypeface::new(main, bitmaps, chain),
                size: text.size as f32 * self.ratio().0,
            }
        } else {
            let chain = fonts.chain(Some(&path), &vectors);
            TextFont::Vector(VectorTypeface::new(chain, text.size)?)
        };
        let property = text.value.clone();
        let property = property.or_else(|| property::string::by_id(text.reference));
        let mut object = SkinText::new(font, property);
        object.constant.clone_from(&text.constant_text);
        let writer = text.event.clone();
        object.writer = writer.or_else(|| string_writer_by_id(text.reference));
        object.is_editable = text.editable || (text.event.is_none() && object.writer.is_some());
        object.align = TextAlign::from_id(text.align);
        object.is_wrapping = text.wrapping;
        object.overflow = Overflow::from_id(text.overflow);
        let color = |hex: &str| Color::from_hex(hex).unwrap_or(Color::WHITE);
        object.set_effects(TextEffects {
            outline_color: color(&text.outline_color),
            outline_width: text.outline_width,
            shadow_color: color(&text.shadow_color),
            shadow_offset: (text.shadow_offset_x, text.shadow_offset_y),
            shadow_smoothness: text.shadow_smoothness,
        });
        Some(object)
    }

    /// 元データからの比率
    pub fn ratio(&self) -> (f32, f32) {
        (
            self.resolution.width() as f32 / self.model.w as f32,
            self.resolution.height() as f32 / self.model.h as f32,
        )
    }

    /// 書かれた場所に置く
    pub fn place(&self, object: &mut dyn SkinObject, destination: &Destination) {
        let mut previous = Frame {
            time: Some(0),
            x: Some(0),
            y: Some(0),
            w: Some(0),
            h: Some(0),
            acc: Some(0),
            a: Some(255),
            r: Some(255),
            g: Some(255),
            b: Some(255),
            angle: Some(0),
            ..Frame::default()
        };
        object
            .placement_mut()
            .set_offset_center(destination.offsetcenter);
        let area =
            |x: i32, y: i32, w: i32, h: i32| Rectangle::new(x as f32, y as f32, w as f32, h as f32);
        for frame in &destination.dst {
            let frame = frame.or(&previous);
            let value = |value: Option<i32>| value.unwrap_or(0);
            self.skin.add_destination(
                object,
                DestinationEntry {
                    time: value(frame.time).into(),
                    area: area(
                        value(frame.x),
                        value(frame.y),
                        value(frame.w),
                        value(frame.h),
                    ),
                    acceleration: value(frame.acc),
                    color: [
                        value(frame.r),
                        value(frame.g),
                        value(frame.b),
                        value(frame.a),
                    ],
                    blend: destination.blend,
                    filter: destination.filter,
                    angle: value(frame.angle),
                    center: destination.center,
                    loop_time: destination.loop_time,
                    timer: destination.timer.clone(),
                },
            );
            let clip = (frame.clip_x, frame.clip_y, frame.clip_w, frame.clip_h);
            if let (Some(x), Some(y), Some(w), Some(h)) = clip {
                let clip = self.skin.scaled(area(x, y, w, h));
                let time = value(frame.time).into();
                object.placement_mut().set_clip(time, clip);
            }
            previous = frame;
        }
        let placement = object.placement_mut();
        if !destination.dst.is_empty() {
            if placement.conditions.is_empty() {
                placement.set_conditions(conditions(destination));
            }
            if let Some(rect) = &destination.mouse_rect {
                let area = area(rect.x, rect.y, rect.w, rect.h);
                placement.mouse_area = Some(self.skin.scaled(area));
            }
        }
        let mut offsets = destination.offsets.clone();
        offsets.push(destination.offset);
        placement.set_offset_ids(&offsets);
        if destination.stretch >= 0 {
            placement.set_stretch(destination.stretch);
        }
    }
}

fn conditions(destination: &Destination) -> Conditions {
    let ids = destination.op.iter().filter_map(|option| match option {
        DestinationOption::Id(id) => Some(*id),
        DestinationOption::Property(_) => None,
    });
    let mut conditions = Conditions::from_ids(&ids.collect::<Vec<_>>());
    let properties = destination.op.iter().filter_map(|option| match option {
        DestinationOption::Id(_) => None,
        DestinationOption::Property(property) => Some(property),
    });
    let properties = properties.chain(&destination.draw).cloned();
    conditions.properties.extend(properties);
    conditions
}

fn number_property(value: &Number) -> Option<property::IntegerProperty> {
    let property = value.value.clone();
    property.or_else(|| property::integer::by_id(value.reference))
}

fn set_click(object: &mut SkinImage, event: Option<&property::Event>, kind: i32) {
    if let Some(event) = event {
        object.placement_mut().click = Some(Click {
            event: event.clone(),
            kind: ClickType::from_id(kind),
        });
    }
}

fn gauge_graph_colors(graph: &GaugeGraph) -> [GaugeGraphColors; 6] {
    let color = |hex: &str| Color::from_hex(hex).unwrap_or(Color::BLACK);
    if let Some(colors) = &graph.color {
        let get = |index: usize| colors.get(index).map_or(Color::BLACK, |hex| color(hex));
        return std::array::from_fn(|gauge| {
            let index = gauge * 4;
            GaugeGraphColors::new(get(index), get(index + 1), get(index + 2), get(index + 3))
        });
    }
    let soft = |line: &str, background: &str| {
        GaugeGraphColors::new(
            color(&graph.borderline),
            color(&graph.border),
            color(line),
            color(background),
        )
    };
    let hard = |line: &str, background: &str| {
        let (line, background) = (color(line), color(background));
        GaugeGraphColors::new(line, background, Color::BLACK, Color::BLACK)
    };
    [
        soft(&graph.assist_clear_line, &graph.assist_clear_background),
        soft(
            &graph.assist_easy_fail_line,
            &graph.assist_easy_fail_background,
        ),
        soft(&graph.groove_fail_line, &graph.groove_fail_background),
        hard(&graph.groove_clear_line, &graph.groove_clear_background),
        hard(&graph.ex_hard_line, &graph.ex_hard_background),
        hard(&graph.hazard_line, &graph.hazard_background),
    ]
}

/// タイマーのID。IDのないタイマーなら `None`
pub fn timer_id(timer: Option<&TimerProperty>) -> Option<i32> {
    match timer? {
        TimerProperty::Id(id) => Some(*id),
        TimerProperty::Function(_) => None,
    }
}

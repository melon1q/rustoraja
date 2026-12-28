use std::sync::OnceLock;

use super::lane_renderer::{Area, LaneCanvas, LaneLine, LaneSkin, NoteImage, SkinLane};
use crate::graphics::{Color, Pixmap, Rectangle, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{
    Canvas, DestinationEntry, Frame, Paint, Placement, SkinImage, SkinObject, SkinSource, nudged,
    placed,
};
use crate::skin::text::SystemFont;

/// ロングノートの画像の種類の数
pub const LANE_LONG_IMAGES: usize = 10;

/// 線の説明の文字の大きさ
const LABEL_SIZE: i32 = 18;

/// 1レーンのノーツ画像
pub struct NoteSources {
    pub note: SkinSource,
    pub long: [SkinSource; LANE_LONG_IMAGES],
    pub mine: SkinSource,
    /// 不可視ノーツ画像
    pub hidden: SkinSource,
    /// 処理済ノーツ画像
    pub processed: SkinSource,
}

/// 今の画像
#[derive(Default)]
struct NoteFrames {
    note: Frame,
    long: [Frame; LANE_LONG_IMAGES],
    mine: Frame,
    hidden: Frame,
    processed: Frame,
}

/// 画像がないときの四角形
fn plain(color: Color, is_filled: bool) -> SkinSource {
    let mut pixmap = Pixmap::new(32, 8);
    if is_filled {
        pixmap.fill(color);
    } else {
        pixmap.draw_rectangle(0, 0, 32, 8, color);
        pixmap.draw_rectangle(1, 1, 30, 6, color);
    }
    TextureRegion::from_pixmap(pixmap).into()
}

impl NoteSources {
    fn new(
        note: Option<SkinSource>,
        long: [Option<SkinSource>; LANE_LONG_IMAGES],
        mine: Option<SkinSource>,
    ) -> Self {
        Self {
            note: note.unwrap_or_else(|| plain(Color::WHITE, true)),
            long: long.map(|image| image.unwrap_or_else(|| plain(Color::YELLOW, true))),
            mine: mine.unwrap_or_else(|| plain(Color::RED, true)),
            hidden: plain(Color::ORANGE, false),
            processed: plain(Color::CYAN, false),
        }
    }

    fn frames(&mut self, time: i64, state: StateRef) -> NoteFrames {
        NoteFrames {
            note: self.note.image(time, state),
            long: self.long.each_mut().map(|image| image.image(time, state)),
            mine: self.mine.image(time, state),
            hidden: self.hidden.image(time, state),
            processed: self.processed.image(time, state),
        }
    }
}

/// スキンに書かれた1レーンの設定
#[derive(Default)]
pub struct LaneSource {
    pub region: Rectangle,
    /// ノートの高さ
    pub scale: f32,
    /// 見逃したノートが落ちる位置(PMS)
    pub missed_note_y: Option<i32>,
    pub note: Option<SkinSource>,
    /// 番号は描き方で決まる。LN の終端、始端、押している間、離している間、HCN の終端、始端、
    /// 押している間、離している間、ダメージ、回復
    pub long: [Option<SkinSource>; LANE_LONG_IMAGES],
    pub mine: Option<SkinSource>,
}

/// 小節線など。プレイヤーごと
#[derive(Default)]
pub struct LaneLines {
    pub section: Vec<Option<SkinImage>>,
    pub time: Vec<Option<SkinImage>>,
    pub bpm: Vec<Option<SkinImage>>,
    pub stop: Vec<Option<SkinImage>>,
}

impl LaneLines {
    pub fn get_mut(&mut self, line: LaneLine) -> &mut Vec<Option<SkinImage>> {
        match line {
            LaneLine::Section => &mut self.section,
            LaneLine::Time => &mut self.time,
            LaneLine::Bpm => &mut self.bpm,
            LaneLine::Stop => &mut self.stop,
        }
    }

    fn get(&self, line: LaneLine) -> &[Option<SkinImage>] {
        match line {
            LaneLine::Section => &self.section,
            LaneLine::Time => &self.time,
            LaneLine::Bpm => &self.bpm,
            LaneLine::Stop => &self.stop,
        }
    }
}

/// ノーツオブジェクト
pub struct SkinNote {
    placement: Placement,
    lanes: Vec<SkinLane>,
    /// レーンごとの画像
    pub sources: Vec<NoteSources>,
    frames: Vec<NoteFrames>,
    pub lines: LaneLines,
    /// プレイヤーごとのレーンの範囲
    pub groups: Vec<Rectangle>,
    width: f32,
    time: i64,
}

impl SkinNote {
    /// `width`: スキンの幅
    pub fn new(lanes: Vec<LaneSource>, width: f32) -> Self {
        let mut placement = Placement::default();
        placement.add_destination(DestinationEntry {
            color: [255, 255, 255, 0],
            ..DestinationEntry::default()
        });
        let (mut areas, mut sources) = (Vec::new(), Vec::new());
        for lane in lanes {
            areas.push(SkinLane {
                region: lane.region,
                scale: lane.scale,
                missed_note_y: lane.missed_note_y,
            });
            sources.push(NoteSources::new(lane.note, lane.long, lane.mine));
        }
        Self {
            placement,
            lanes: areas,
            sources,
            frames: Vec::new(),
            lines: LaneLines::default(),
            groups: Vec::new(),
            width,
            time: 0,
        }
    }

    pub fn lanes(&self) -> &[SkinLane] {
        &self.lanes
    }

    /// 大きさを変えても、1より小さくならないか
    pub fn can_migrate_size(&self, delta: (i32, i32), offset: (i32, i32)) -> bool {
        let is_large =
            |size: f32, delta: i32, offset: i32| delta == 0 || size + offset as f32 >= 1.0;
        !self.lanes.is_empty()
            && self.lanes.iter().all(|lane| {
                is_large(lane.region.width, delta.0, offset.0)
                    && is_large(lane.scale, delta.1, offset.1)
            })
    }
}

impl SkinObject for SkinNote {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.is_visible = false;
        let Some(play) = state.screen.play().filter(|play| play.parts().is_some()) else {
            return;
        };
        self.time = time;
        self.placement.prepare(time, state, (0.0, 0.0));
        let sources = self.sources.iter_mut();
        self.frames = sources.map(|source| source.frames(time, state)).collect();
        let time = play.chart_time(state.main, time);
        let LaneLines {
            section,
            time: times,
            bpm,
            stop,
        } = &mut self.lines;
        for line in [section, times, bpm, stop].into_iter().flatten().flatten() {
            line.prepare(time, state);
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let Some(play) = state.screen.play_mut() else {
            return;
        };
        let count = self.lanes.len();
        let is_split = play.is_battle();
        let sides = if is_split {
            vec![0..count / 2, count / 2..count]
        } else {
            vec![0..count; 1]
        };
        let mut offset = Area::default();
        for other in &self.placement.offsets {
            offset.x += other.x;
            offset.y += other.y;
            offset.width += other.w;
            offset.height += other.h;
        }
        let skin = state.main.skin.play.as_ref();
        let note_expansion_rate = skin.map_or([100, 100], |skin| skin.note_expansion_rate);
        let font = &state.main.config.systemfontpath;
        let font = state.main.fonts.system(font, LABEL_SIZE);
        for (side, lanes) in sides.into_iter().enumerate() {
            if lanes.is_empty() {
                continue;
            }
            let skin = LaneSkin {
                time: self.time,
                first_lane: lanes.start,
                lanes: &self.lanes[lanes],
                offset,
                offset_center: self.placement.offset_center() as usize,
                note_expansion_rate,
            };
            let mut canvas = SkinLaneCanvas {
                canvas,
                font: font.as_ref(),
                note: self,
                side: is_split.then_some(side),
                alpha: 1.0,
            };
            play.draw_lanes(state.main, side, &skin, &mut canvas);
        }
    }
}

struct SkinLaneCanvas<'a> {
    canvas: &'a mut dyn Canvas,
    font: Option<&'a SystemFont>,
    note: &'a SkinNote,
    /// BATTLE なら、描いているプレイヤー
    side: Option<usize>,
    alpha: f32,
}

impl SkinLaneCanvas<'_> {
    fn is_shown(&self, index: usize) -> bool {
        self.side.is_none_or(|side| side == index)
    }
}

impl LaneCanvas for SkinLaneCanvas<'_> {
    fn set_alpha(&mut self, alpha: f32) {
        self.alpha = alpha;
    }

    fn draw_note(&mut self, lane: usize, image: NoteImage, area: Area) {
        let frames = &self.note.frames[lane];
        let image = match image {
            NoteImage::Normal => &frames.note,
            NoteImage::Processed => &frames.processed,
            NoteImage::Mine => &frames.mine,
            NoteImage::Hidden => &frames.hidden,
            NoteImage::Long(index) => &frames.long[index],
        };
        if let Some(image) = image {
            let paint = Paint::new(Color::new(1.0, 1.0, 1.0, self.alpha));
            self.canvas.draw(image, nudged(area), None, &paint);
        }
    }

    fn draw_judge_area(&mut self, _lane: usize, judge: usize, area: Area) {
        const COLORS: [(f32, f32, f32); 5] = [
            (0.0, 0.0, 1.0),
            (0.0, 1.0, 0.0),
            (1.0, 1.0, 0.0),
            (1.0, 128.0 / 255.0, 0.0),
            (1.0, 0.0, 0.0),
        ];
        let (red, green, blue) = COLORS[judge];
        let paint = Paint::new(Color::new(red, green, blue, 32.0 / 255.0));
        self.canvas.draw(white_pixel(), nudged(area), None, &paint);
    }

    fn draw_line(&mut self, line: LaneLine, offset: i32) {
        for (index, image) in self.note.lines.get(line).iter().enumerate() {
            if let Some(image) = image
                && self.is_shown(index)
            {
                image.draw_at(self.canvas, 0.0, offset as f32);
            }
        }
    }

    fn draw_label(&mut self, line: LaneLine, text: &str, y: f32) {
        let (color, is_centered) = match line {
            LaneLine::Time => ([0x40, 0xc0, 0xc0, 0xff], false),
            LaneLine::Bpm => ([0x00, 0xc0, 0x00, 0xff], true),
            LaneLine::Stop => ([0xc0, 0xc0, 0x00, 0xff], true),
            LaneLine::Section => return,
        };
        for (index, group) in self.note.groups.iter().enumerate() {
            if self.is_shown(index) {
                let x = if is_centered { group.width / 2.0 } else { 4.0 };
                let position = (group.x + x, y);
                if let Some(font) = self.font {
                    font.draw(self.canvas, text, position, Color::from_rgba8(color));
                }
            }
        }
    }

    fn push_clip(&mut self, bottom: f32, height: f32) -> bool {
        let area = Rectangle::new(0.0, bottom, self.note.width, height);
        self.canvas.push_clip(area)
    }

    fn pop_clip(&mut self) {
        self.canvas.pop_clip();
    }
}

/// 白い1画素
pub(crate) fn white_pixel() -> &'static TextureRegion {
    static PIXEL: OnceLock<TextureRegion> = OnceLock::new();
    PIXEL.get_or_init(|| {
        let mut pixmap = Pixmap::new(1, 1);
        pixmap.fill(Color::WHITE);
        TextureRegion::from_pixmap(pixmap)
    })
}

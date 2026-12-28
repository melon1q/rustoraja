use std::sync::Arc;

use super::{draw_revealed, rgb};
use crate::bms::model::{BmsModel, LongNoteType, Mode, Note};
use crate::graphics::{Color, Pixmap, Rectangle, TextureRegion};
use crate::main_state::{PlayState, StateMut, StateRef};
use crate::play::practice_configuration::PracticeProperty;
use crate::skin::object::{Canvas, Placement, SkinObject, placed};
use crate::skin::skin_property::TIMER_PLAY;
use crate::song::{SongData, SongInformation};

/// 1秒と1ノーツの画像の大きさ
const CELL: i32 = 5;
/// 判定の表示を更新する間隔(ms)
const UPDATE_INTERVAL: i64 = 750;
/// 今の位置の表示を更新する間隔(ms)
const CURSOR_INTERVAL: i64 = 50;
const CURSOR_WIDTH: i32 = 3;
/// 種類の指定がないロングノートを、終端のないロングノートとして扱う設定
const LNTYPE_LONG_NOTE: i32 = 0;

/// 数えるもの
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteDistributionKind {
    /// ノーツの種類
    Normal,
    /// 判定
    Judge,
    /// 判定と、その早い遅い
    EarlyLate,
}

impl NoteDistributionKind {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Judge, Self::EarlyLate];

    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(id).ok()?).copied()
    }

    fn colors(self, mode: Option<Mode>) -> &'static [Color] {
        const NORMAL: [Color; 7] = [
            rgb(0x44ff44),
            rgb(0x228822),
            rgb(0xff4444),
            rgb(0x4444ff),
            rgb(0x222288),
            rgb(0xcccccc),
            rgb(0x880000),
        ];
        const JUDGE: [Color; 6] = [
            rgb(0x555555),
            rgb(0x0088ff),
            rgb(0x00ff88),
            rgb(0xffff00),
            rgb(0xff8800),
            rgb(0xff0000),
        ];
        const PMS_JUDGE: [Color; 6] = [
            rgb(0x555555),
            rgb(0xff5eb0),
            rgb(0xffbe32),
            rgb(0xdc463c),
            rgb(0x6cc6ff),
            rgb(0x6cc6ff),
        ];
        const EARLY_LATE: [Color; 10] = early_late(0x44ff44);
        const PMS_EARLY_LATE: [Color; 10] = early_late(0xff5eb0);
        match (self, mode == Some(Mode::Popn9K)) {
            (Self::Normal, _) => &NORMAL,
            (Self::Judge, false) => &JUDGE,
            (Self::Judge, true) => &PMS_JUDGE,
            (Self::EarlyLate, false) => &EARLY_LATE,
            (Self::EarlyLate, true) => &PMS_EARLY_LATE,
        }
    }

    fn len(self) -> usize {
        self.colors(None).len()
    }

    /// 判定の列
    fn bucket(self, note: &Note) -> usize {
        let is_late = self == Self::EarlyLate && note.state > 1 && note.play_time() < 0;
        let bucket = if is_late { note.state + 4 } else { note.state };
        usize::try_from(bucket).unwrap_or(usize::MAX)
    }
}

const fn early_late(perfect: u32) -> [Color; 10] {
    [
        rgb(0x555555),
        rgb(perfect),
        rgb(0x0088ff),
        rgb(0x0066cc),
        rgb(0x004488),
        rgb(0x002244),
        rgb(0xff8800),
        rgb(0xcc6600),
        rgb(0x884400),
        rgb(0x442200),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteDistributionStyle {
    /// 全部表示するまでの時間(ms)
    pub delay: i32,
    pub has_background: bool,
    pub is_order_reversed: bool,
    /// ノーツの間を縦に空けるか
    pub has_gap: bool,
    /// 秒の間を横に空けるか
    pub has_horizontal_gap: bool,
}

impl Default for NoteDistributionStyle {
    fn default() -> Self {
        Self {
            delay: 500,
            has_background: true,
            is_order_reversed: false,
            has_gap: true,
            has_horizontal_gap: true,
        }
    }
}

/// 演奏する範囲(ms)と再生速度
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayedRange {
    pub start: i32,
    pub end: i32,
    pub speed: f32,
}

impl PlayedRange {
    pub fn of_practice(property: &PracticeProperty) -> Self {
        Self {
            start: property.starttime,
            end: property.endtime,
            speed: property.freq as f32 / 100.0,
        }
    }
}

struct Images {
    background: TextureRegion,
    shape: TextureRegion,
    cursor: Option<TextureRegion>,
}

/// ノーツ分布を表示するグラフ
pub struct SkinNoteDistributionGraph {
    placement: Placement,
    kind: NoteDistributionKind,
    style: NoteDistributionStyle,
    colors: Option<&'static [Color]>,
    song: Option<Arc<SongData>>,
    has_model: bool,
    /// 1秒ごとの、種類ごとの数
    data: Vec<Vec<i32>>,
    /// 縦の目盛りの上限
    max: i32,
    images: Option<Images>,
    range: Option<PlayedRange>,
    rate: f32,
    /// 描いたときの処理済みノート数
    past_notes: i32,
    updated: Option<i64>,
    cursor_updated: Option<i64>,
}

fn limit(max: i32, count: i32) -> i32 {
    if max < count {
        (count / 10 * 10 + 10).min(100)
    } else {
        max
    }
}

impl SkinNoteDistributionGraph {
    pub fn new(kind: NoteDistributionKind) -> Self {
        Self::with_style(kind, NoteDistributionStyle::default())
    }

    pub fn with_style(kind: NoteDistributionKind, style: NoteDistributionStyle) -> Self {
        Self {
            placement: Placement::default(),
            kind,
            style,
            colors: None,
            song: None,
            has_model: false,
            data: Vec::new(),
            max: 20,
            images: None,
            range: None,
            rate: 1.0,
            past_notes: 0,
            updated: None,
            cursor_updated: None,
        }
    }

    /// 決まった範囲に描く準備をする
    pub fn prepare_in(&mut self, time: i64, region: Rectangle, range: PlayedRange) {
        self.placement.region = region;
        self.placement.color = Color::WHITE;
        self.placement.is_visible = true;
        self.set_time(time, Some(range));
    }

    fn set_time(&mut self, time: i64, range: Option<PlayedRange>) {
        let delay = i64::from(self.style.delay);
        self.rate = if time >= delay {
            1.0
        } else {
            time as f32 / delay as f32
        };
        self.range = range;
    }

    fn count(&mut self, model: &BmsModel) {
        let seconds = usize::try_from(model.last_time() / 1000 + 1).unwrap_or(0);
        self.data = vec![vec![0; self.kind.len()]; seconds];
        self.max = 20;
        self.recount(model, true);
    }

    fn recount(&mut self, model: &BmsModel, adjusts_max: bool) {
        self.data.iter_mut().for_each(|counts| counts.fill(0));
        let mode = model.mode();
        let is_long_note = model.lntype() == LNTYPE_LONG_NOTE;
        let ignores_end = match model.lnmode {
            LongNoteType::LongNote => true,
            LongNoteType::Undefined => is_long_note,
            _ => false,
        };
        let is_normal = self.kind == NoteDistributionKind::Normal;
        let (mut position, mut count) = (None, 0);
        for timeline in &model.timelines {
            let second = (timeline.time() / 1000) as usize;
            if second >= self.data.len() {
                break;
            }
            if position != Some(second) {
                if adjusts_max {
                    self.max = limit(self.max, count);
                }
                position = Some(second);
                let held = &self.data[second];
                count = if is_normal { held[1] + held[4] } else { 0 };
            }
            for key in 0..mode.key() {
                let Some(note) = timeline.note(key).map(|id| &model.notes[id]) else {
                    continue;
                };
                let ends_ignored = ignores_end && note.is_long_end();
                if !is_normal {
                    let bucket = self.kind.bucket(note);
                    if !note.is_mine() && !ends_ignored && bucket < self.kind.len() {
                        self.data[second][bucket] += 1;
                        count += 1;
                    }
                    continue;
                }
                let column = if mode.is_scratch_key(key) { 0 } else { 3 };
                if note.is_mine() {
                    self.data[second][6] += 1;
                    count += 1;
                } else if note.is_normal() {
                    self.data[second][column + 2] += 1;
                    count += 1;
                } else {
                    if !note.is_long_end() {
                        let end = note
                            .pair()
                            .map_or(second, |pair| (model.notes[pair].time() / 1000) as usize);
                        for counts in self.data.iter_mut().take(end + 1).skip(second) {
                            counts[column + 1] += 1;
                        }
                        count += 1;
                    }
                    if ends_ignored {
                        self.data[second][column] += 1;
                        self.data[second][column + 1] -= 1;
                    }
                }
            }
        }
        if adjusts_max {
            self.max = limit(self.max, count);
        }
    }

    fn use_distribution(&mut self, distribution: &[[i32; 7]]) {
        self.data = distribution.iter().map(|counts| counts.to_vec()).collect();
        let counts = distribution.iter().map(|counts| counts.iter().sum());
        self.max = counts.fold(20, limit);
    }

    fn size(&self) -> (u32, u32) {
        (self.data.len() as u32 * 5, self.max as u32 * 5)
    }

    fn background(&self) -> TextureRegion {
        let (width, height) = self.size();
        let mut pixmap = Pixmap::new(width, height);
        if self.style.has_background {
            pixmap.fill(Color::new(0.0, 0.0, 0.0, 0.8));
            for count in (10..self.max).step_by(10) {
                let level = 0.007 * count as f32;
                let color = Color::new(level, level, 0.0, 1.0);
                pixmap.fill_rectangle(0, count * CELL, width as i32, 50, color);
            }
            for second in (0..self.data.len() as i32).step_by(10) {
                // x軸補助線描画
                let level = if second % 60 == 0 { 0.25 } else { 0.125 };
                let color = Color::new(level, level, level, 1.0);
                let x = second * CELL;
                pixmap.draw_line(x, 0, x, height as i32, color);
            }
        }
        TextureRegion::from_pixmap(pixmap)
    }

    fn shape(&self) -> TextureRegion {
        let (width, height) = self.size();
        let mut pixmap = Pixmap::new(width, height);
        let chip_width = CELL - i32::from(self.style.has_horizontal_gap);
        let chip_height = CELL - i32::from(self.style.has_gap);
        for (x, counts) in (0..).step_by(CELL as usize).zip(&self.data) {
            let colors = self.colors.unwrap_or_default();
            let mut kinds: Vec<_> = counts.iter().zip(colors).collect();
            if self.style.is_order_reversed {
                kinds.reverse();
            }
            let chips = kinds.into_iter().flat_map(|(count, color)| {
                std::iter::repeat_n(*color, usize::try_from(*count).unwrap_or(0))
            });
            for (row, color) in (0..self.max).zip(chips) {
                pixmap.fill_rectangle(x, row * CELL, chip_width, chip_height, color);
            }
        }
        TextureRegion::from_pixmap(pixmap)
    }

    /// 縦に引き伸ばして描くので、高さは1でよい
    fn cursor(&self, state: StateRef) -> TextureRegion {
        let width = self.size().0;
        let mut pixmap = Pixmap::new(width, 1);
        let duration = self.data.len() as f32 * 1000.0;
        let mut mark = |time: f32, color: Color| {
            let x = (time * width as f32 / duration) as i32;
            pixmap.fill_rectangle(x, 0, CURSOR_WIDTH, 1, color);
        };
        if let Some(range) = self.range {
            let light = 128.0 / 255.0;
            if range.start >= 0 {
                mark(range.start as f32, Color::new(light, 1.0, light, 1.0));
            }
            if range.end >= 0 {
                mark(range.end as f32, Color::new(1.0, light, light, 1.0));
            }
        }
        if state.main.timer.is_on(TIMER_PLAY) {
            let time = state.main.timer.elapsed(TIMER_PLAY).unwrap_or(0) as f32;
            let speed = self.range.map(|range| range.speed);
            let speed = speed.filter(|speed| *speed > 0.0).unwrap_or(1.0);
            mark(time * speed, Color::WHITE);
        }
        TextureRegion::from_pixmap(pixmap)
    }

    fn update(&mut self, state: StateRef) {
        let main = state.main;
        let song = &main.resource.song;
        let play = state.screen.play();
        let song_model = song.as_ref().and_then(|song| song.model());
        let chart = match play.and_then(|play| play.model()) {
            Some(model) => Some(model),
            None => song_model.map(|model| &**model),
        };
        let mode = chart.map(|model| model.mode());
        self.colors.get_or_insert_with(|| self.kind.colors(mode));
        // 1秒ごとに描くので、長すぎる譜面では巨大な画像になる。空のグラフにする
        let model = chart.filter(|model| SongInformation::is_analyzable(model));
        let is_same_song = match (&self.song, song) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if self.images.is_none() || !is_same_song || (!self.has_model && model.is_some()) {
            self.song.clone_from(song);
            self.has_model = model.is_some();
            let information = song.as_ref().and_then(|song| song.information());
            let information = information.filter(|_| self.kind == NoteDistributionKind::Normal);
            match (information, model) {
                (Some(information), _) => self.use_distribution(information.distribution_values()),
                (None, Some(model)) => self.count(model),
                (None, None) => (self.data, self.max) = (Vec::new(), 20),
            }
            self.images = Some(Images {
                background: self.background(),
                shape: self.shape(),
                cursor: None,
            });
        }
        let (Some(model), Some(play)) = (model, play) else {
            return;
        };
        // プレイ時、判定をリアルタイムで更新する
        let now = main.timer.now_time();
        let is_due = |updated: Option<i64>, interval| updated.is_none_or(|at| now > at + interval);
        if is_due(self.updated, UPDATE_INTERVAL) {
            self.updated = Some(now);
            let past_notes = play.parts().map_or(0, |parts| parts.judge.past_notes(0));
            if self.kind != NoteDistributionKind::Normal && past_notes != self.past_notes {
                self.past_notes = past_notes;
                self.recount(model, false);
                let shape = self.shape();
                self.images.as_mut().expect("the images were made").shape = shape;
            }
        }
        if is_due(self.cursor_updated, CURSOR_INTERVAL) {
            self.cursor_updated = Some(now);
            let cursor = self.cursor(state);
            self.images.as_mut().expect("the images were made").cursor = Some(cursor);
        }
    }
}

impl SkinObject for SkinNoteDistributionGraph {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        let play = state.screen.play();
        let practice = play.filter(|play| play.state() == PlayState::Practice);
        let range = practice.map(|play| PlayedRange::of_practice(&play.practice().property));
        self.set_time(time, range);
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        self.update(state.as_ref());
        let Some(images) = self.images.as_ref().filter(|_| !self.data.is_empty()) else {
            return;
        };
        let width = self.placement.region.width;
        draw_revealed(&self.placement, canvas, &images.background, 1.0, width);
        let revealed = width * self.rate;
        draw_revealed(&self.placement, canvas, &images.shape, self.rate, revealed);
        if let Some(cursor) = &images.cursor {
            draw_revealed(&self.placement, canvas, cursor, 1.0, width);
        }
    }
}

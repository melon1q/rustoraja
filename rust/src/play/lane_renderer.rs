//! レーンの描画。何をどこに描くかだけを決め、描画は [`LaneCanvas`] に任せる

use super::judge_property::{JudgeWindow, NoteType};
use super::{NotePositionSmoother, NoteVisibility};
use crate::bms::model::{BmsModel, LongNoteType, Note, NoteId, TimeLine};
pub use crate::graphics::Rectangle as Area;
use crate::java_hash::{hash_f64, sort_as_hash_map};
use crate::java_math::round_half_up;
use crate::{PlayConfig, PlayerConfig};

/// 4分から最大拡大までの時間(ms)
const EXPANSION_TIME: f32 = 9.0;
/// 最大拡大から通常サイズに戻るまでの時間(ms)
const CONTRACTION_TIME: f32 = 150.0;

/// スキンのレーン
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SkinLane {
    pub region: Area,
    /// ノートの高さ
    pub scale: f32,
    /// 見逃したノートが落ちる位置(PMS)
    pub missed_note_y: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteImage {
    Normal,
    /// 処理済みのノート
    Processed,
    Mine,
    Hidden,
    /// ロングノートの画像の番号
    Long(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneLine {
    /// 小節線
    Section,
    /// プラクティスでの1秒ごとの線
    Time,
    Bpm,
    Stop,
}

/// [`LaneRenderer`] が描く先
pub trait LaneCanvas {
    /// ノートと線の不透明度
    fn set_alpha(&mut self, alpha: f32);
    fn draw_note(&mut self, lane: usize, image: NoteImage, area: Area);
    fn draw_judge_area(&mut self, lane: usize, judge: usize, area: Area);
    /// `offset`: 判定線からの高さ
    fn draw_line(&mut self, line: LaneLine, offset: i32);
    /// 線の説明
    fn draw_label(&mut self, line: LaneLine, text: &str, y: f32);
    /// 範囲の外を描かないようにする。描ける部分がなければ `false`
    fn push_clip(&mut self, bottom: f32, height: f32) -> bool;
    fn pop_clip(&mut self);
}

/// 描画に必要な判定の状態
pub trait LaneJudge {
    /// 押しているロングノートの終点
    fn processing_long_note(&self, lane: usize) -> Option<NoteId>;
    /// 判定線を通過中の HCN の始点
    fn passing_long_note(&self, lane: usize) -> Option<NoteId>;
    fn is_hell_charge_held(&self, lane: usize) -> bool;
    fn is_scratch(&self, lane: usize) -> bool;
    fn judge_window(&self) -> &JudgeWindow;
}

impl LaneJudge for super::JudgeManager {
    fn processing_long_note(&self, lane: usize) -> Option<NoteId> {
        self.processing_long_note(lane)
    }

    fn passing_long_note(&self, lane: usize) -> Option<NoteId> {
        self.passing_long_note(lane)
    }

    fn is_hell_charge_held(&self, lane: usize) -> bool {
        self.is_hell_charge_held(lane)
    }

    fn is_scratch(&self, lane: usize) -> bool {
        self.is_scratch(lane)
    }

    fn judge_window(&self) -> &JudgeWindow {
        self.judge_window()
    }
}

/// 1フレームの状態
#[derive(Debug, Clone, Copy)]
pub struct LaneFrame<'a> {
    pub model: &'a BmsModel,
    /// 譜面上の時刻(ms)
    pub time: i64,
    /// プラクティスの設定画面か。`time` は演奏開始時間にする
    pub practice: bool,
    /// ノートの位置の補正(us)。[`NotePositionSmoother::sample`] を参照
    pub note_time_offset: i64,
    /// 最後の4分のタイミングからの時間(ms)
    pub since_quarter_note: i64,
    pub lanes: &'a [SkinLane],
    /// `lanes` の最初のレーンの番号
    pub first_lane: usize,
    /// スキンで設定したノートの位置と大きさの補正
    pub offset: Area,
    /// 大きさの補正の基準。1から9はテンキーの位置
    pub offset_center: usize,
    /// 4分のタイミングでのノートの拡大率(%)。横, 縦
    pub note_expansion_rate: [i32; 2],
}

/// 描くレーンの、スキンの設定。項目は [`LaneFrame`] と同じ
#[derive(Debug, Clone, Copy)]
pub struct LaneSkin<'a> {
    /// 画面の時間(ms)
    pub time: i64,
    pub first_lane: usize,
    pub lanes: &'a [SkinLane],
    pub offset: Area,
    pub offset_center: usize,
    pub note_expansion_rate: [i32; 2],
}

/// レーンの状態に合わせて動かすスキンのオフセット
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LaneOffsets {
    pub lift: f32,
    pub lane_cover: f32,
    /// HIDDEN が無効なら `None`。レーンの高さに対する割合
    pub hidden: Option<f32>,
}

/// 大きさの補正の基準の位置(左端:0.0 - 右端:1.0, 下端:0.0 - 上端:1.0)
pub fn offset_center(center: usize) -> (f32, f32) {
    match center {
        1..=9 => {
            let position = center - 1;
            ((position % 3) as f32 * 0.5, (position / 3) as f32 * 0.5)
        }
        _ => (0.5, 0.5),
    }
}

/// レーン描画用クラス
#[derive(Debug, Clone)]
pub struct LaneRenderer {
    pub config: PlayConfig,
    base_hispeed: f32,
    hispeed_margin: f32,
    base_bpm: f64,
    /// 描画に関係する [`BmsModel::timelines`] の番号
    timelines: Vec<usize>,
    /// 最初に描画する `timelines` の番号
    position: usize,
    current_duration: i32,
    /// 現在のBPM。[`Self::draw`] で更新する
    pub now_bpm: f64,
    main_bpm: f64,
    min_bpm: f64,
    max_bpm: f64,
}

/// 最もノート数の多いBPM
fn main_bpm(model: &BmsModel) -> f64 {
    let mut counts: Vec<(f64, usize)> = Vec::new();
    for timeline in &model.timelines {
        // The original counts undefined long notes as LN, whatever the type of the chart is
        let notes = timeline.total_notes(&model.notes, 0);
        match counts.iter_mut().find(|(bpm, _)| *bpm == timeline.bpm) {
            Some((_, count)) => *count += notes,
            None => counts.push((timeline.bpm, notes)),
        }
    }
    sort_as_hash_map(&mut counts, |(bpm, _)| hash_f64(*bpm));
    let mut main = (0.0, 0);
    for (bpm, count) in counts {
        if count > main.1 {
            main = (bpm, count);
        }
    }
    main.0
}

fn scroll_start(timeline: &TimeLine) -> i64 {
    timeline.micro_time() + timeline.micro_stop
}

impl LaneRenderer {
    /// `no_speed`: コースの制約でハイスピードなどを使えないか
    pub fn new(model: &BmsModel, config: PlayConfig, no_speed: bool) -> Self {
        let mut this = Self {
            config,
            base_hispeed: 0.0,
            hispeed_margin: 0.25,
            base_bpm: 0.0,
            timelines: Vec::new(),
            position: 0,
            current_duration: 0,
            now_bpm: 0.0,
            main_bpm: 0.0,
            min_bpm: 0.0,
            max_bpm: 0.0,
        };
        this.init(model);
        if no_speed {
            let config = &mut this.config;
            config.hispeed = 1.0;
            config.lanecover = 0.0;
            config.lift = 0.0;
            config.hidden = 0.0;
            config.enable_constant = false;
        }
        this
    }

    /// 譜面が変わったときに呼ぶ
    pub fn init(&mut self, model: &BmsModel) {
        self.position = 0;
        self.timelines.clear();
        let mut previous = (model.bpm, 1.0, 1.0);
        for (i, timeline) in model.timelines.iter().enumerate() {
            let current = (timeline.bpm, timeline.scroll, timeline.speed);
            if current != previous
                || timeline.micro_stop > 0
                || timeline.has_speed_object()
                || timeline.section_line
                || timeline.has_notes()
                || timeline.has_hidden_notes()
            {
                self.timelines.push(i);
            }
            previous = current;
        }
        self.min_bpm = model.min_bpm();
        self.max_bpm = model.max_bpm();
        self.main_bpm = main_bpm(model);
        self.base_bpm = match self.config.fixhispeed {
            PlayConfig::FIX_HISPEED_STARTBPM => model.bpm,
            PlayConfig::FIX_HISPEED_MINBPM => self.min_bpm,
            PlayConfig::FIX_HISPEED_MAXBPM => self.max_bpm,
            PlayConfig::FIX_HISPEED_MAINBPM => self.main_bpm,
            _ => self.base_bpm,
        };
        self.set_lane_cover(self.config.lanecover);
        if self.is_hispeed_fixed() {
            self.base_hispeed = self.config.hispeed;
        }
        self.hispeed_margin = self.config.hispeedmargin;
    }

    fn is_hispeed_fixed(&self) -> bool {
        self.config.fixhispeed != PlayConfig::FIX_HISPEED_OFF
    }

    /// レーンに見えている時間(ms)
    pub fn current_duration(&self) -> i32 {
        self.current_duration
    }

    pub fn main_bpm(&self) -> f64 {
        self.main_bpm
    }

    pub fn min_bpm(&self) -> f64 {
        self.min_bpm
    }

    pub fn max_bpm(&self) -> f64 {
        self.max_bpm
    }

    pub fn set_duration(&mut self, duration: i32) {
        self.config.duration = duration.max(1);
        self.set_lane_cover(self.config.lanecover);
    }

    pub fn set_lift(&mut self, lift: f32) {
        self.config.lift = lift.clamp(0.0, 1.0);
    }

    pub fn set_lane_cover(&mut self, lane_cover: f32) {
        self.config.lanecover = lane_cover.clamp(0.0, 1.0);
        self.reset_hispeed(self.base_bpm);
    }

    pub fn set_hidden(&mut self, hidden: f32) {
        self.config.hidden = hidden.clamp(0.0, 1.0);
    }

    fn enabled_lane_cover(&self) -> f32 {
        if self.config.enablelanecover {
            self.config.lanecover
        } else {
            0.0
        }
    }

    /// 表示時間が設定の値になるハイスピードにする
    pub fn reset_hispeed(&mut self, target_bpm: f64) {
        if self.is_hispeed_fixed() {
            let visible = 1.0 - self.enabled_lane_cover();
            let whole = 2400.0 / (target_bpm / 100.0) / f64::from(self.config.duration);
            self.config.hispeed = (whole * f64::from(visible)) as f32;
        }
    }

    pub fn change_hispeed(&mut self, increase: bool) {
        let mut step = self.hispeed_margin * if increase { 1.0 } else { -1.0 };
        if self.is_hispeed_fixed() {
            step = self.base_hispeed * self.hispeed_margin * if increase { 1.0 } else { -1.0 };
        }
        let next = self.config.hispeed + step;
        if next > 0.0 && next < 20.0 {
            self.config.hispeed = next;
        }
    }

    /// Absolute adjustment, independent of the configured key step and fixed-HS multiplier.
    pub fn add_hispeed(&mut self, delta: f32) {
        let next = self.config.hispeed + delta;
        let next = next.clamp(PlayConfig::HISPEED_MIN, PlayConfig::HISPEED_MAX);
        self.config.hispeed = next;
        if self.is_hispeed_fixed() && self.base_bpm > 0.0 {
            // The green number is saved for fixed HS, so keep it consistent with the new speed.
            let visible = f64::from(1.0 - self.enabled_lane_cover());
            let duration = 240_000.0 * visible / self.base_bpm / f64::from(next);
            let duration = round_half_up(duration) as i32;
            self.config.duration =
                duration.clamp(PlayConfig::DURATION_MIN, PlayConfig::DURATION_MAX);
        }
    }

    /// 前後のSPEED値を現在の拍位置で補間する
    ///
    /// `next_timeline`: 現在時刻より後にある最初のタイムラインの番号
    fn current_speed(&self, model: &BmsModel, time: i64, next_timeline: usize) -> f64 {
        let timeline = |i: usize| &model.timelines[self.timelines[i]];
        let (mut previous, mut next) = (None, None);
        for i in 0..self.timelines.len() {
            let timeline = timeline(i);
            if !timeline.has_speed_object() {
                continue;
            }
            if timeline.micro_time() > time {
                next = Some(timeline);
                break;
            }
            previous = Some(timeline);
        }
        let Some(next) = next else {
            return previous.map_or(1.0, |previous| previous.speed);
        };
        let Some(previous) = previous else {
            return next.speed;
        };
        let (start, end) = (previous.section(), next.section());
        if end <= start {
            return next.speed;
        }
        let current = timeline(next_timeline - 1);
        let following = timeline(next_timeline);
        let scroll_start = scroll_start(current);
        let mut section = current.section();
        if time > scroll_start {
            section += (following.section() - section) * (time - scroll_start) as f64
                / (following.micro_time() - scroll_start) as f64;
        }
        let progress = ((section - start) / (end - start)).clamp(0.0, 1.0);
        previous.speed + (next.speed - previous.speed) * progress
    }

    /// 現在時刻より後にある最初のタイムラインと、現在のBPMとSCROLL
    fn next_timeline(&self, model: &BmsModel, time: i64) -> (usize, f64, f64) {
        let (mut next, mut bpm, mut scroll) = (self.position.saturating_sub(5), model.bpm, 1.0);
        while let Some(&i) = self.timelines.get(next)
            && model.timelines[i].micro_time() <= time
        {
            bpm = model.timelines[i].bpm;
            scroll = model.timelines[i].scroll;
            next += 1;
        }
        (next, bpm, scroll)
    }

    /// 1人分のレーンを描く
    pub fn draw(
        &mut self,
        canvas: &mut (impl LaneCanvas + ?Sized),
        frame: &LaneFrame,
        config: &PlayerConfig,
        judge: &impl LaneJudge,
    ) -> LaneOffsets {
        if frame.practice {
            self.position = 0;
        }
        let model = frame.model;
        let time = frame.time * 1000;
        let hispeed = if frame.practice {
            1.0
        } else {
            self.config.hispeed
        };
        let hispeed = f64::from(hispeed);
        let (next, bpm, scroll) = self.next_timeline(model, time);
        self.now_bpm = bpm;
        let constant = self.config.enable_constant && !frame.practice;
        let speed = if constant {
            1.0
        } else {
            self.current_speed(model, time, next)
        };
        let duration = if scroll > 0.0 {
            240_000.0 / bpm / hispeed / speed / scroll
        } else {
            0.0
        };
        let region = frame.lanes[0].region;
        let top = f64::from(region.y + region.height);
        let lift = if self.config.enablelift {
            region.y + region.height * self.config.lift
        } else {
            region.y
        };
        let bottom = f64::from(lift);
        let pixels_per_section = (top - bottom) * hispeed * speed;
        let mut note_offset = 0.0;
        if frame.note_time_offset != 0 && next > 0 && next < self.timelines.len() {
            let [previous, next] = [next - 1, next].map(|i| &model.timelines[self.timelines[i]]);
            let sections = (next.section() - previous.section()) * previous.scroll;
            note_offset = NotePositionSmoother::position_offset(
                time,
                frame.note_time_offset,
                scroll_start(previous),
                next.micro_time(),
                sections * pixels_per_section,
            );
        }
        let lane_cover = self.enabled_lane_cover();
        self.current_duration = round_half_up(duration * f64::from(1.0 - lane_cover)) as i32;
        let hidden = self
            .config
            .enablehidden
            .then_some(if self.config.enablelift {
                (1.0 - self.config.lift) * self.config.hidden
            } else {
                self.config.hidden
            });
        let offsets = LaneOffsets {
            lift: (bottom - f64::from(region.y)) as f32,
            lane_cover: ((bottom - top) * f64::from(lane_cover)) as f32,
            hidden,
        };
        let mut pass = Pass {
            canvas,
            frame,
            config,
            judge,
            timelines: self
                .timelines
                .iter()
                .map(|&i| &model.timelines[i])
                .collect(),
            position: self.position,
            time,
            top,
            bottom,
            pixels_per_section,
            note_offset,
            constant: constant.then(|| Constant {
                end: time + i64::from(self.config.duration * 1000),
                fade: (self.config.constant_fadein_time * 1000) as f32,
            }),
        };
        if config.showjudgearea {
            pass.draw_judge_areas();
        }
        pass.draw_lines(bpm);
        self.position = pass.position;
        // Practice always shows every note
        let visibility = if frame.practice {
            NoteVisibility::Off
        } else {
            NoteVisibility::of(self.config.note_visibility)
        };
        let clips = visibility != NoteVisibility::Off;
        if clips {
            // Use this side's visible field, including its own lane-cover amount and shared lift.
            let height = ((top - bottom) * f64::from(1.0 - lane_cover)) as f32;
            let low = visibility.bottom(bottom as f32, height);
            let clip_height = visibility.top(bottom as f32, height) - low;
            if !pass.canvas.push_clip(low, clip_height) {
                return offsets;
            }
        }
        let y = pass.draw_notes();
        if let Some(missed_note_y) = frame.lanes[0].missed_note_y {
            pass.draw_missed_notes(y, missed_note_y);
        }
        if clips {
            canvas.pop_clip();
        }
        offsets
    }
}

/// CONSTANT の設定
struct Constant {
    /// ノートが見える最後の時刻(us)
    end: i64,
    /// フェードインの時間(us)。負なら `end` より前にフェードインする
    fade: f32,
}

impl Constant {
    /// ノートの不透明度。見えなければ `None`
    fn alpha(&self, time: i64) -> Option<f32> {
        let difference = (time - self.end) as f32;
        if time >= self.end {
            let is_fading = self.fade >= 0.0 && difference < self.fade;
            is_fading.then(|| (self.fade - difference) / self.fade)
        } else if self.fade < 0.0 && difference > self.fade {
            Some(1.0 - (self.fade - difference) / self.fade)
        } else {
            Some(1.0)
        }
    }
}

struct Pass<'a, C: ?Sized, J> {
    canvas: &'a mut C,
    frame: &'a LaneFrame<'a>,
    config: &'a PlayerConfig,
    judge: &'a J,
    timelines: Vec<&'a TimeLine>,
    position: usize,
    /// 譜面上の時刻(us)
    time: i64,
    top: f64,
    bottom: f64,
    pixels_per_section: f64,
    note_offset: f64,
    constant: Option<Constant>,
}

impl<'a, C: LaneCanvas + ?Sized, J: LaneJudge> Pass<'a, C, J> {
    fn note(&self, id: Option<NoteId>) -> Option<&'a Note> {
        Some(&self.frame.model.notes[id?])
    }

    /// ロングノートの始点なら、終点
    fn long_note_end(&self, note: Option<&Note>) -> Option<&'a Note> {
        let long = note?.long_note().filter(|long| !long.end)?;
        self.note(long.pair)
    }

    /// `i` 番目のタイムラインまでの、描画済みの位置からの高さ
    fn advance(&self, i: usize) -> f64 {
        let timeline = self.timelines[i];
        let rest = (timeline.micro_time() - self.time) as f64;
        let Some(previous) = i.checked_sub(1).map(|i| self.timelines[i]) else {
            return timeline.section() * rest / timeline.micro_time() as f64
                * self.pixels_per_section;
        };
        let sections = (timeline.section() - previous.section()) * previous.scroll;
        if scroll_start(previous) > self.time {
            sections * self.pixels_per_section
        } else {
            let whole = timeline.micro_time() - previous.micro_time() - previous.micro_stop;
            sections * rest / whole as f64 * self.pixels_per_section
        }
    }

    fn draw_judge_areas(&mut self) {
        let mut timelines = self.timelines.iter().enumerate().skip(self.position);
        let next = timelines.find(|(_, timeline)| timeline.micro_time() >= self.time);
        let Some((i, timeline)) = next else { return };
        let previous = i.checked_sub(1).map(|i| self.timelines[i]);
        let (section, scroll, start) = previous.map_or((0.0, 1.0, 0), |previous| {
            (previous.section(), previous.scroll, scroll_start(previous))
        });
        let rate = (timeline.section() - section) * scroll * self.pixels_per_section
            / (timeline.micro_time() - start) as f64;
        let window = self.judge.judge_window();
        for (i, skin) in self.frame.lanes.iter().enumerate() {
            let lane = self.frame.first_lane + i;
            let note_type = if self.judge.is_scratch(lane) {
                NoteType::Scratch
            } else {
                NoteType::Note
            };
            for judge in (0..5).rev() {
                let start = match judge {
                    0 => 0,
                    _ => window.time(note_type, judge - 1, true),
                };
                let length = window.time(note_type, judge, true) - start;
                let area = Area {
                    x: skin.region.x,
                    y: (self.bottom + start as f64 * rate) as f32,
                    width: skin.region.width,
                    height: (length as f64 * rate) as f32,
                };
                self.canvas.draw_judge_area(lane, judge, area);
            }
        }
    }

    /// 小節線などを描き、描き終わったタイムラインを飛ばす
    fn draw_lines(&mut self, mut bpm: f64) {
        let practice = self.frame.practice;
        let mut y = self.bottom;
        for i in self.position..self.timelines.len() {
            if y > self.top || y.is_nan() {
                break;
            }
            let timeline = self.timelines[i];
            if timeline.micro_time() < self.time {
                if i > 0 && self.position == i - 1 && self.is_finished(i) {
                    self.position = i;
                }
                continue;
            }
            if let Some(constant) = &self.constant {
                let Some(alpha) = constant.alpha(timeline.micro_time()) else {
                    continue;
                };
                self.canvas.set_alpha(alpha);
            }
            y += self.advance(i);
            let offset = (y - self.bottom) as i32;
            let mut line = |line, text: Option<String>| {
                self.canvas.draw_line(line, offset);
                if let Some(text) = text {
                    self.canvas.draw_label(line, &text, (y + 20.0) as f32);
                }
            };
            let time = timeline.time();
            if practice && i > 0 && time / 1000 > self.timelines[i - 1].time() / 1000 {
                line(LaneLine::Time, Some(practice_time(time)));
            }
            if self.config.bpmguide || practice {
                if timeline.bpm != bpm {
                    line(LaneLine::Bpm, Some(format!("BPM{}", timeline.bpm as i32)));
                }
                if timeline.stop() > 0 {
                    line(LaneLine::Stop, Some(format!("STOP {}ms", timeline.stop())));
                }
            }
            if timeline.section_line {
                line(LaneLine::Section, None);
            }
            bpm = timeline.bpm;
        }
    }

    /// `i` 番目のタイムラインより前に、描くものが残っていないか
    fn is_finished(&self, i: usize) -> bool {
        let is_visible = |note: Option<&Note>| note.is_some_and(|it| it.micro_time >= self.time);
        let mut lanes = self.lanes();
        !lanes.any(|lane| {
            let started = self.note(self.timelines[self.position].note(lane));
            if self.constant.is_some() && is_visible(self.long_note_end(started)) {
                return true;
            }
            let note = self.note(self.timelines[i].note(lane));
            note.is_some_and(|note| match note.long_note() {
                Some(long) if long.end => is_visible(Some(note)),
                Some(_) => is_visible(self.long_note_end(Some(note))),
                None => self.config.showpastnote && note.is_normal() && note.state == 0,
            })
        })
    }

    fn lanes(&self) -> std::ops::Range<usize> {
        let first = self.frame.first_lane;
        first..first + self.frame.lanes.len()
    }

    fn skin(&self, lane: usize) -> &'a SkinLane {
        &self.frame.lanes[lane - self.frame.first_lane]
    }

    fn is_anchored(&self) -> bool {
        (1..=9).contains(&self.frame.offset_center)
    }

    /// ノートのスキンの補正。`always` でなければ、基準を指定した場合だけ補正する
    fn offset(&self, always: bool) -> Area {
        let mut offset = self.frame.offset;
        if self.is_anchored() {
            let (x, y) = offset_center(self.frame.offset_center);
            offset.x -= offset.width * x;
            offset.y -= offset.height * y;
            offset
        } else if always {
            offset
        } else {
            Area::default()
        }
    }

    /// 4分のタイミングでノートを拡大する。`width`, `height`: 拡大の中心を決める大きさ
    fn expand(&self, area: Area, width: f32, height: f32) -> Area {
        let rates = self.frame.note_expansion_rate;
        let time = self.frame.since_quarter_note as f32;
        if rates == [100, 100] {
            return area;
        }
        let expanded = |length: f32, rate: i32| {
            let extra = rate as f32 / 100.0 - 1.0;
            if time < EXPANSION_TIME {
                length * (1.0 + extra * time / EXPANSION_TIME)
            } else {
                let rest = CONTRACTION_TIME - (time - EXPANSION_TIME);
                length * (1.0 + extra * rest / CONTRACTION_TIME)
            }
        };
        if time > EXPANSION_TIME + CONTRACTION_TIME {
            return area;
        }
        let expanded_width = expanded(area.width, rates[0]);
        let expanded_height = expanded(area.height, rates[1]);
        Area {
            x: area.x - (expanded_width - width) / 2.0,
            y: area.y - (expanded_height - height) / 2.0,
            width: expanded_width,
            height: expanded_height,
        }
    }

    /// 最後のタイムラインの高さを返す
    fn draw_notes(&mut self) -> f64 {
        self.canvas.set_alpha(1.0);
        let mut y = self.bottom;
        for i in self.position..self.timelines.len() {
            if y > self.top || y.is_nan() {
                break;
            }
            let timeline = self.timelines[i];
            if let Some(constant) = &self.constant {
                let Some(alpha) = constant.alpha(timeline.micro_time()) else {
                    continue;
                };
                self.canvas.set_alpha(alpha);
            }
            if timeline.micro_time() >= self.time {
                y += self.advance(i);
            }
            // Keep timeline traversal, visibility and lane state on the uncorrected clock.
            let note_y = if timeline.micro_time() > self.time {
                y + self.note_offset
            } else {
                y
            };
            for lane in self.lanes() {
                if let Some(id) = timeline.note(lane) {
                    self.draw_note(i, lane, id, y, note_y);
                }
                let is_visible = self.config.showhiddennote && timeline.micro_time() >= self.time;
                if is_visible && timeline.hidden_note(lane).is_some() {
                    let (skin, offset) = (self.skin(lane), self.offset(false));
                    let area = Area {
                        x: skin.region.x + offset.x,
                        y: note_y as f32 + offset.y,
                        width: skin.region.width + offset.width,
                        height: skin.scale + offset.height,
                    };
                    self.canvas.draw_note(lane, NoteImage::Hidden, area);
                }
            }
        }
        y
    }

    /// `i`: タイムラインの番号
    fn draw_note(&mut self, i: usize, lane: usize, id: NoteId, y: f64, note_y: f64) {
        let note = &self.frame.model.notes[id];
        let skin = self.skin(lane);
        let is_coming = self.timelines[i].micro_time() >= self.time;
        let (offset, anchored) = (self.offset(true), self.offset(false));
        let area = Area {
            x: skin.region.x + offset.x,
            y: note_y as f32 + offset.y,
            width: skin.region.width + offset.width,
            height: skin.scale + offset.height,
        };
        // Explicit anchors affect offsets only; the beat animation remains centered on the resized
        // note.
        let width = skin.region.width + anchored.width;
        let area = self.expand(area, width, skin.scale + anchored.height);
        if note.is_normal() {
            let is_visible = if skin.missed_note_y.is_some() {
                is_coming && (note.state == 0 || note.state >= 4)
            } else {
                is_coming || (self.config.showpastnote && note.state == 0)
            };
            if is_visible {
                let image = if self.config.markprocessednote && note.state != 0 {
                    NoteImage::Processed
                } else {
                    NoteImage::Normal
                };
                self.canvas.draw_note(lane, image, area);
            }
        } else if note.is_mine() {
            if note.state == 0 && is_coming {
                self.canvas.draw_note(lane, NoteImage::Mine, area);
            }
        } else if let Some(end) = self.long_note_end(Some(note))
            && end.micro_time >= self.time
        {
            let (mut length, clipped) = self.long_note_length(i, end);
            if length > 0.0 && self.note_offset != 0.0 {
                // Move the visible end, keeping held starts and CONSTANT's clipping edge fixed.
                let fixed = clipped || end.micro_time == self.time;
                let end_offset = if fixed { 0.0 } else { self.note_offset };
                length += end_offset - (note_y - y);
            }
            if length > 0.0 {
                let extra = if area.height > skin.scale {
                    (area.height - skin.scale) / 2.0
                } else {
                    0.0
                };
                let bottom = if self.is_anchored() {
                    skin.region.y + (area.y - note_y as f32)
                } else {
                    skin.region.y - extra
                };
                let height = if area.y < bottom {
                    area.y - bottom
                } else {
                    length as f32
                };
                let y = (f64::from(area.y) + length) as f32;
                let whole = Area { y, height, ..area };
                self.draw_long_note(lane, id, whole, area.height, !clipped_end(self, end));
            }
        }
    }

    /// `i` 番目のタイムラインから始まるロングノートの長さと、CONSTANT で途中までしか見えないか
    fn long_note_length(&self, i: usize, end: &Note) -> (f64, bool) {
        let limit = self
            .constant
            .as_ref()
            .map_or(i64::MAX, |constant| constant.end);
        let (mut length, mut previous) = (0.0, self.timelines[i]);
        for &timeline in &self.timelines[i + 1..] {
            if previous.section() == end.section {
                break;
            }
            if timeline.micro_time() >= self.time {
                // 区間の全長と、譜面が実際に進む時間。STOP中は進まないので除く
                let sections = (timeline.section() - previous.section()) * previous.scroll;
                let full = sections * self.pixels_per_section;
                let start = scroll_start(previous);
                let span = timeline.micro_time() - start;
                if timeline.micro_time() > limit {
                    // 表示境界をまたぐ区間は境界までの分だけ伸ばして打ち切る
                    if span > 0 {
                        let visible = (limit - self.time.max(start)).max(0);
                        length += full * visible as f64 / span as f64;
                    }
                    return (length, true);
                }
                length += if start > self.time {
                    full
                } else {
                    full * (timeline.micro_time() - self.time) as f64 / span as f64
                };
            }
            previous = timeline;
        }
        (length, false)
    }

    /// - `area`: 終点の位置と、始点までの高さ
    /// - `scale`: 端の高さ
    fn draw_long_note(&mut self, lane: usize, id: NoteId, area: Area, scale: f32, show_end: bool) {
        let note = self.frame.model.notes[id].long_note();
        let (own_type, pair) = note.map_or((LongNoteType::Undefined, None), |long| {
            (long.note_type, long.pair)
        });
        let note_type = match own_type {
            LongNoteType::Undefined => LongNoteType::of(self.frame.model.lntype() + 1),
            own_type => Some(own_type),
        };
        let is_processing = self.judge.processing_long_note(lane) == pair;
        let (body, end, start) = match note_type {
            Some(LongNoteType::HellChargeNote) => {
                let is_judged = self.frame.model.notes[id].state != 0;
                let body = if is_processing {
                    6
                } else if self.judge.passing_long_note(lane) == Some(id) && is_judged {
                    if self.judge.is_hell_charge_held(lane) {
                        8
                    } else {
                        9
                    }
                } else {
                    7
                };
                (body, show_end.then_some(4), 5)
            }
            Some(LongNoteType::ChargeNote) => {
                (if is_processing { 2 } else { 3 }, show_end.then_some(0), 1)
            }
            _ => (if is_processing { 2 } else { 3 }, None, 1),
        };
        let mut draw = |image, y, height| {
            let area = Area { y, height, ..area };
            self.canvas.draw_note(lane, NoteImage::Long(image), area);
        };
        // Fill the missing endpoint's area with body, keeping the resized start unchanged.
        let body_height = if show_end {
            area.height - scale
        } else {
            area.height
        };
        draw(body, area.y - area.height + scale, body_height);
        if let Some(end) = end {
            draw(end, area.y, scale);
        }
        draw(start, area.y - area.height, scale);
    }

    /// PMS見逃しPOOR描画。遅BADからノースピの速度で落下する
    fn draw_missed_notes(&mut self, mut y: f64, missed_note_y: i32) {
        // TODO missed_note_yをレーン毎に変更
        let window = self.judge.judge_window();
        let bad_time = window.time(NoteType::Note, 4, false).abs();
        let height = f64::from(self.frame.lanes[0].region.height);
        let lowest = f64::from(missed_note_y).max(-height).min(self.bottom);
        // 4分の画面上での長さ whole / 4 [pixel] 4分の時間 60 / BPM [second]
        // 落下速度 whole * BPM / 240 [pixel/second]
        let whole = self.top - self.bottom;
        let last = self.timelines.len() - 1;
        let is_coming = |i: &usize| self.timelines[*i].micro_time() >= self.time;
        let now = (self.position..=last).find(is_coming).unwrap_or(last);
        for i in (0..=now).rev() {
            if y < lowest || y.is_nan() {
                break;
            }
            let timeline = self.timelines[i];
            let fall_start = scroll_start(timeline) + bad_time;
            let fall = |from: &TimeLine, until: i64| {
                let from_time = scroll_start(from);
                let stop = (fall_start - from_time).max(0);
                (until - from_time - stop) as f64 * whole * from.bpm / 240_000_000.0
            };
            y = self.bottom;
            let mut j = i;
            while j < last && self.timelines[j + 1].micro_time() < self.time {
                let next = self.timelines[j + 1].micro_time();
                if next > fall_start {
                    y -= fall(self.timelines[j], next);
                }
                j += 1;
            }
            if scroll_start(self.timelines[j]) < self.time && self.time > fall_start {
                y -= fall(self.timelines[j], self.time);
            }
            for lane in self.lanes() {
                let Some(note) = self.note(timeline.note(lane)).filter(|it| it.is_normal()) else {
                    continue;
                };
                let is_missed = note.state == 0 || note.state >= 4;
                if !is_missed || timeline.micro_time() > self.time || y < lowest {
                    continue;
                }
                let (skin, offset) = (self.skin(lane), self.offset(false));
                let normal = Area {
                    x: skin.region.x + offset.x,
                    y: y as f32 + offset.y,
                    width: skin.region.width + offset.width,
                    height: skin.scale + offset.height,
                };
                let mut area = self.expand(normal, normal.width, normal.height);
                if y > self.bottom {
                    let raised = (area.height - normal.height) / 2.0;
                    area.y = (self.bottom + f64::from(offset.y) - f64::from(raised)) as f32;
                }
                self.canvas.draw_note(lane, NoteImage::Normal, area);
            }
        }
    }
}

/// ロングノートの終点が CONSTANT で見えないか
fn clipped_end<C: ?Sized, J>(pass: &Pass<C, J>, end: &Note) -> bool {
    let constant = pass.constant.as_ref();
    constant.is_some_and(|constant| end.micro_time > constant.end)
}

/// 分:秒.1/10秒
pub(super) fn practice_time(time: i32) -> String {
    let (minutes, seconds) = (time / 60000, (time / 1000) % 60);
    format!("{minutes:2}:{seconds:02}.{}", (time / 100) % 10)
}

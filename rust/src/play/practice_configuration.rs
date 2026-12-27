//! プラクティスモードの設定

use std::path::{Path, PathBuf};
use std::{fs, io};

use log::warn;
use serde::{Deserialize, Serialize};

use super::lane_renderer::practice_time;
use super::{BmsPlayerRule, GaugeChart, GaugeProperty, GrooveGauge};
use crate::Config;
use crate::bms::model::{BmsModel, Mode};
use crate::gdx_json;
use crate::input::GameInput;
use crate::input::keyboard::ControlKey;

const GAUGES: [&str; 9] = [
    "ASSIST EASY",
    "EASY",
    "NORMAL",
    "HARD",
    "EX-HARD",
    "HAZARD",
    "GRADE",
    "EX GRADE",
    "EXHARD GRADE",
];
const RANDOMS: [&str; 10] = [
    "NORMAL",
    "MIRROR",
    "RANDOM",
    "R-RANDOM",
    "S-RANDOM",
    "SPIRAL",
    "H-RANDOM",
    "ALL-SCR",
    "RANDOM-EX",
    "S-RANDOM-EX",
];
const DOUBLE_OPTIONS: [&str; 2] = ["NORMAL", "FLIP"];
const GRAPH_TYPES: [&str; 3] = ["NOTETYPE", "JUDGE", "EARLYLATE"];

/// プラクティスの各種設定値
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PracticeProperty {
    /// 演奏開始時間(ms)
    pub starttime: i32,
    /// 演奏終了時間(ms)
    pub endtime: i32,
    /// 選択ゲージカテゴリ。`None` ならモードに合ったもの
    pub gaugecategory: Option<GaugeProperty>,
    /// 選択ゲージタイプ
    pub gaugetype: i32,
    /// 開始ゲージ量
    pub startgauge: i32,
    /// 1P側オプション
    pub random: i32,
    /// 2P側オプション
    pub random2: i32,
    /// DPオプション
    pub doubleop: i32,
    /// 判定幅
    pub judgerank: i32,
    /// 再生速度倍率
    pub freq: i32,
    /// TOTAL値
    pub total: f64,
    pub graphtype: i32,
}

impl Default for PracticeProperty {
    fn default() -> Self {
        Self {
            starttime: 0,
            endtime: 10000,
            gaugecategory: None,
            gaugetype: 2,
            startgauge: 20,
            random: 0,
            random2: 0,
            doubleop: 0,
            judgerank: 100,
            freq: 100,
            total: 0.0,
            graphtype: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PracticeElement {
    StartTime,
    EndTime,
    GaugeType,
    GaugeCategory,
    GaugeValue,
    JudgeRank,
    Total,
    Freq,
    GraphType,
    Option1P,
    Option2P,
    OptionDp,
}

impl PracticeElement {
    pub const ALL: [Self; 12] = [
        Self::StartTime,
        Self::EndTime,
        Self::GaugeType,
        Self::GaugeCategory,
        Self::GaugeValue,
        Self::JudgeRank,
        Self::Total,
        Self::Freq,
        Self::GraphType,
        Self::Option1P,
        Self::Option2P,
        Self::OptionDp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::StartTime => "START TIME",
            Self::EndTime => "END TIME",
            Self::GaugeType => "GAUGE TYPE",
            Self::GaugeCategory => "GAUGE CATEGORY",
            Self::GaugeValue => "GAUGE VALUE",
            Self::JudgeRank => "JUDGERANK",
            Self::Total => "TOTAL",
            Self::Freq => "FREQUENCY",
            Self::GraphType => "GRAPHTYPE",
            Self::Option1P => "OPTION-1P",
            Self::Option2P => "OPTION-2P",
            Self::OptionDp => "OPTION-DP",
        }
    }

    /// アナログ入力の1目盛りごとに動かすか
    fn uses_fine_analog_ticks(self) -> bool {
        matches!(
            self,
            Self::StartTime
                | Self::EndTime
                | Self::GaugeValue
                | Self::JudgeRank
                | Self::Total
                | Self::Freq
        )
    }
}

fn round_down(value: i32, base: i32) -> i32 {
    value / base * base
}

/// `current` から1つ次か1つ前。端では反対側に移る
fn rotate(current: i32, count: i32, increment: bool) -> i32 {
    (current + if increment { 1 } else { count - 1 }) % count
}

impl PracticeProperty {
    fn gauge_element(&self) -> &'static super::gauge_property::GaugeElement {
        let category = self.gaugecategory.unwrap_or(GaugeProperty::SevenKeys);
        &category.elements()[self.gaugetype as usize]
    }

    fn value(&self, element: PracticeElement) -> String {
        let choice = |choices: &[&str], index: i32| {
            let choice = usize::try_from(index).ok().and_then(|i| choices.get(i));
            choice.map_or(String::new(), |choice| (*choice).to_owned())
        };
        match element {
            PracticeElement::StartTime => practice_time(self.starttime),
            PracticeElement::EndTime => practice_time(self.endtime),
            PracticeElement::GaugeType => choice(&GAUGES, self.gaugetype),
            PracticeElement::GaugeCategory => {
                self.gaugecategory.map_or("", GaugeProperty::name).into()
            }
            PracticeElement::GaugeValue => self.startgauge.to_string(),
            PracticeElement::JudgeRank => self.judgerank.to_string(),
            PracticeElement::Total => (self.total as i32).to_string(),
            PracticeElement::Freq => self.freq.to_string(),
            PracticeElement::GraphType => choice(&GRAPH_TYPES, self.graphtype),
            PracticeElement::Option1P => choice(&RANDOMS, self.random),
            PracticeElement::Option2P => choice(&RANDOMS, self.random2),
            PracticeElement::OptionDp => choice(&DOUBLE_OPTIONS, self.doubleop),
        }
    }
}

/// 設定する譜面
#[derive(Debug, Clone)]
struct Chart {
    sha256: String,
    mode: Mode,
    /// 最後のタイムラインの時間(ms)
    last_time: i32,
}

/// プラクティスモードの設定の表示と編集
#[derive(Debug)]
pub struct PracticeConfiguration {
    directory: PathBuf,
    pub property: PracticeProperty,
    chart: Option<Chart>,
    cursor: usize,
    item_offset: usize,
    visible_item_count: usize,
    controls: Controls,
}

impl Default for PracticeConfiguration {
    fn default() -> Self {
        Self::new("practice")
    }
}

/// 設定ファイルを読む。なければ `None`
pub fn load_property(path: &Path) -> Option<PracticeProperty> {
    if !path.is_file() {
        return None;
    }
    let shown = path.display();
    let property = match fs::read_to_string(path) {
        Ok(text) => gdx_json::from_str::<Option<PracticeProperty>>(&text),
        Err(error) => {
            warn!("プラクティス設定の読み込み失敗 : {shown} : {error}");
            return None;
        }
    };
    match property {
        Ok(None) => warn!("プラクティス設定がnullです : {shown}"),
        Ok(property) => return property,
        Err(error) => warn!("プラクティス設定の読み込み失敗 : {shown} : {error}"),
    }
    None
}

impl PracticeConfiguration {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            property: PracticeProperty::default(),
            chart: None,
            cursor: 0,
            item_offset: 0,
            visible_item_count: 10,
            controls: Controls::default(),
        }
    }

    fn file(&self, sha256: &str) -> PathBuf {
        self.directory.join(format!("{sha256}.json"))
    }

    /// 譜面の設定を始める。保存した設定があれば使う
    pub fn create(&mut self, model: &BmsModel, config: &Config) {
        self.cursor = 0;
        self.item_offset = 0;
        self.controls.initialize(config);
        let last_time = model.timelines.last().map_or(0, |timeline| timeline.time());
        let sha256 = model.sha256.clone();
        let saved = load_property(&self.file(&sha256));
        self.property = saved.unwrap_or_else(|| PracticeProperty {
            judgerank: model.judgerank,
            endtime: model.last_time() + 1000,
            ..PracticeProperty::default()
        });
        let default_gauge = || BmsPlayerRule::for_mode(model.mode()).gauge();
        self.property
            .gaugecategory
            .get_or_insert_with(default_gauge);
        if self.property.total == 0.0 {
            self.property.total = model.total;
        }
        self.chart = Some(Chart {
            sha256,
            mode: model.mode(),
            last_time,
        });
    }

    pub fn save(&self) -> io::Result<()> {
        let sha256 = self.chart.as_ref().map_or("null", |chart| &chart.sha256);
        fs::create_dir_all(&self.directory)?;
        fs::write(self.file(sha256), gdx_json::to_string(&self.property))
    }

    pub fn gauge(&self, model: &BmsModel) -> GrooveGauge {
        let (chart, property) = (GaugeChart::from(model), &self.property);
        let gauge_type = property.gaugetype as usize;
        let category = property.gaugecategory;
        let mut gauge = GrooveGauge::with_property(&chart, gauge_type, false, category);
        gauge.set_value(property.startgauge as f32);
        gauge
    }

    pub fn is_available(&self, element: PracticeElement) -> bool {
        use PracticeElement::{Option2P, OptionDp};
        let is_double = self
            .chart
            .as_ref()
            .is_some_and(|chart| chart.mode.player() == 2);
        is_double || !matches!(element, Option2P | OptionDp)
    }

    /// カーソルのある項目
    pub fn selected(&self) -> PracticeElement {
        PracticeElement::ALL[self.cursor]
    }

    pub fn value(&self, element: PracticeElement) -> String {
        self.property.value(element)
    }

    /// Configures how many Practice settings are exposed through the skin slots.
    pub fn set_visible_item_count(&mut self, count: usize) {
        self.visible_item_count = count.clamp(1, PracticeElement::ALL.len());
        self.ensure_cursor_visible();
    }

    fn available(&self) -> impl Iterator<Item = PracticeElement> {
        let elements = PracticeElement::ALL.into_iter();
        elements.filter(|&element| self.chart.is_some() && self.is_available(element))
    }

    /// スキンの `index` 番目の枠の項目
    pub fn visible_item(&self, index: usize) -> Option<PracticeElement> {
        let is_visible = index < self.visible_item_count;
        is_visible.then(|| self.available().nth(self.item_offset + index))?
    }

    pub fn visible_item_text(&self, index: usize) -> Option<String> {
        let element = self.visible_item(index)?;
        Some(format!("{} : {}", element.label(), self.value(element)))
    }

    fn move_cursor(&mut self, element: PracticeElement) {
        self.cursor = element as usize;
    }

    pub fn select_visible_item(&mut self, index: usize) {
        if let Some(element) = self.visible_item(index) {
            self.move_cursor(element);
        }
    }

    pub fn change_visible_item(&mut self, index: usize, increment: bool) {
        if let Some(element) = self.visible_item(index) {
            self.move_cursor(element);
            self.change(element, increment, false, false);
        }
    }

    fn max_item_offset(&self) -> usize {
        let count = self.available().count();
        count.saturating_sub(self.visible_item_count)
    }

    pub fn item_scroll_position(&self) -> f32 {
        match self.max_item_offset() {
            0 => 0.0,
            max => self.item_offset as f32 / max as f32,
        }
    }

    pub fn set_item_scroll_position(&mut self, position: f32) {
        let offset = position.clamp(0.0, 1.0) * self.max_item_offset() as f32;
        self.item_offset = offset.round() as usize;
        self.select_visible_item(0);
    }

    fn ensure_cursor_visible(&mut self) {
        let selected = self.selected();
        let index = self.available().position(|element| element == selected);
        let Some(index) = index else { return };
        let offset = if index < self.item_offset {
            index
        } else {
            let count = self.visible_item_count;
            self.item_offset.max((index + 1).saturating_sub(count))
        };
        self.item_offset = offset.min(self.max_item_offset());
    }

    pub fn process_input(&mut self, input: &mut GameInput, now_ms: i64) {
        let Some(chart) = &self.chart else { return };
        self.controls.read_input(input, chart.mode, now_ms);
        let turbo = self.controls.turbo;
        let ticks = self.controls.take_y_ticks();
        for _ in 0..ticks.abs() {
            let count = PracticeElement::ALL.len();
            let step = if ticks > 0 { 1 } else { count - 1 };
            self.cursor = (self.cursor + step) % count;
            while !self.is_available(self.selected()) {
                self.cursor = (self.cursor + step) % count;
            }
        }
        self.ensure_cursor_visible();
        let selected = self.selected();
        let ticks = self.controls.take_x_ticks();
        for _ in 0..ticks.abs() {
            self.change(selected, ticks > 0, false, turbo);
        }
        let ticks = self
            .controls
            .take_analog_x_ticks(selected.uses_fine_analog_ticks());
        for _ in 0..ticks.abs() {
            self.change(selected, ticks > 0, true, turbo);
        }
    }

    /// `is_analog`: アナログ入力による変更か
    fn change(&mut self, element: PracticeElement, inc: bool, is_analog: bool, turbo: bool) {
        let Some(chart) = &self.chart else { return };
        let is_popn = matches!(chart.mode, Mode::Popn5K | Mode::Popn9K);
        let property = &mut self.property;
        let step = |normal: i32, fast: i32| if turbo { fast } else { normal };
        let signed = |change: i32| if inc { change } else { -change };
        let time_step = step(100, if is_analog { 1000 } else { 2500 });
        match element {
            PracticeElement::StartTime if inc => {
                let max = round_down(chart.last_time - 2000, 100);
                property.starttime = (property.starttime + time_step).min(max);
                property.endtime = property.endtime.max(property.starttime + 1000);
            }
            PracticeElement::StartTime => {
                property.starttime = (property.starttime - time_step).max(0);
            }
            PracticeElement::EndTime if inc => {
                let max = round_down(chart.last_time + 1000, 100);
                property.endtime = (property.endtime + time_step).min(max);
            }
            PracticeElement::EndTime => {
                let min = round_down(property.starttime + 1000, 100);
                property.endtime = (property.endtime - time_step).max(min);
            }
            PracticeElement::GaugeType => {
                property.gaugetype = rotate(property.gaugetype, 9, inc);
                if is_popn && property.gaugetype >= 3 {
                    property.startgauge = property.startgauge.min(100);
                }
            }
            PracticeElement::GaugeCategory => {
                let categories = GaugeProperty::ALL;
                let current = categories
                    .iter()
                    .position(|&it| Some(it) == property.gaugecategory);
                let next = current.map(|it| rotate(it as i32, categories.len() as i32, inc));
                property.gaugecategory = next.map(|next| categories[next as usize]);
                property.startgauge = property.gauge_element().init as i32;
            }
            PracticeElement::GaugeValue => {
                let max = property.gauge_element().max as i32;
                property.startgauge = if inc && turbo && property.startgauge == 1 {
                    max.min(10)
                } else {
                    (property.startgauge + signed(step(1, 10))).clamp(1, max)
                };
            }
            PracticeElement::JudgeRank => {
                property.judgerank = if inc && turbo && property.judgerank == 1 {
                    25
                } else {
                    (property.judgerank + signed(step(1, 25))).clamp(1, 400)
                };
            }
            PracticeElement::Total => {
                let change = if is_analog { step(1, 20) } else { step(5, 25) };
                let total = property.total + f64::from(signed(change));
                property.total = total.clamp(10.0, 5000.0);
            }
            PracticeElement::Freq => {
                let change = if is_analog { step(1, 10) } else { step(5, 25) };
                property.freq = (property.freq + signed(change)).clamp(50, 200);
            }
            PracticeElement::GraphType => property.graphtype = rotate(property.graphtype, 3, inc),
            PracticeElement::Option1P => {
                let count = if is_popn { 7 } else { 10 };
                property.random = rotate(property.random, count, inc);
            }
            PracticeElement::Option2P => property.random2 = rotate(property.random2, 10, inc),
            PracticeElement::OptionDp => property.doubleop = (property.doubleop + 1) % 2,
        }
    }

    pub fn is_horizontal_input_mode(&self) -> bool {
        self.controls.horizontal
    }

    pub fn is_input_turbo(&self) -> bool {
        self.controls.turbo
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Directions {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
}

/// 設定画面でのキーの役割
#[derive(Default)]
struct KeyRoles {
    up: &'static [usize],
    down: &'static [usize],
    left: &'static [usize],
    right: &'static [usize],
    turbo: &'static [usize],
    /// スクラッチの上回しと下回しのキー
    scratches: &'static [[usize; 2]],
}

fn key_roles(mode: Mode) -> KeyRoles {
    match mode {
        //  1 3 5 7
        // 0 2 4 6 8
        Mode::Popn9K => KeyRoles {
            up: &[1, 7],
            down: &[2, 6],
            left: &[3],
            right: &[5],
            turbo: &[4],
            scratches: &[],
        },
        //  1 3 5
        // 0 2 4 6
        Mode::Beat5K => KeyRoles {
            turbo: &[3],
            scratches: &[[6, 5]],
            ..KeyRoles::default()
        },
        Mode::Beat7K => KeyRoles {
            turbo: &[3],
            scratches: &[[8, 7]],
            ..KeyRoles::default()
        },
        //  1 3    8 10
        // 0 2 4  7 9 11
        Mode::Beat10K => KeyRoles {
            up: &[8, 10],
            down: &[9],
            left: &[7],
            right: &[11],
            turbo: &[3],
            scratches: &[[6, 5], [13, 12]],
        },
        //  1 3 5    10 12 14
        // 0 2 4 6  9 11 13 15
        Mode::Beat14K => KeyRoles {
            up: &[10, 14],
            down: &[11, 13],
            left: &[9],
            right: &[15],
            turbo: &[3, 12],
            scratches: &[[8, 7], [17, 16]],
        },
        //  1 3   6 8 10
        // 0 2 4 5 7 9 11
        Mode::Keyboard24K | Mode::Keyboard24KDouble => KeyRoles {
            up: &[6, 10],
            down: &[7, 9],
            left: &[5],
            right: &[11],
            turbo: &[3, 8],
            scratches: if mode == Mode::Keyboard24K {
                &[[25, 24]]
            } else {
                &[[25, 24], [51, 50]]
            },
        },
        Mode::Popn5K => KeyRoles {
            turbo: &[3],
            ..KeyRoles::default()
        },
    }
}

#[derive(Debug, Default)]
struct Controls {
    pressed: Directions,
    turbo: bool,
    /// スクラッチで値を変えるか
    horizontal: bool,
    next_hold_tick: i64,
    x_ticks: i32,
    y_ticks: i32,
    x_analog: i32,
    y_analog: i32,
    scroll_duration_low: i64,
    scroll_duration_high: i64,
    analog_ticks_per_scroll: i32,
}

impl Controls {
    fn initialize(&mut self, config: &Config) {
        self.scroll_duration_low = config.scrolldurationlow.into();
        self.scroll_duration_high = config.scrolldurationhigh.into();
        self.analog_ticks_per_scroll = config.analog_ticks_per_scroll;
    }

    fn read_input(&mut self, input: &mut GameInput, mode: Mode, now_ms: i64) {
        let roles = key_roles(mode);
        let any = |keys: &[usize]| keys.iter().any(|&key| input.is_pressed(key));
        let mut pressed = Directions {
            up: input.is_control_pressed(ControlKey::Up) || any(roles.up),
            down: input.is_control_pressed(ControlKey::Down) || any(roles.down),
            left: input.is_control_pressed(ControlKey::Left) || any(roles.left),
            right: input.is_control_pressed(ControlKey::Right) || any(roles.right),
        };
        self.turbo = any(roles.turbo);
        if mode == Mode::Popn9K {
            self.x_analog = 0;
            self.y_analog = 0;
        } else {
            // The keys of the second side only make the change faster
            let horizontal = input.is_pressed(1) || input.is_pressed(3);
            let reset = horizontal != self.horizontal;
            if reset {
                self.x_analog = 0;
                self.y_analog = 0;
                self.horizontal = horizontal;
            }
            for scratch in roles.scratches {
                for (key, is_up) in scratch.iter().copied().zip([true, false]) {
                    self.read_scratch(input, &mut pressed, key, is_up, reset, now_ms);
                }
            }
        }
        let Directions {
            up,
            down,
            left,
            right,
        } = pressed;
        if self.pressed != pressed {
            self.next_hold_tick = 0;
        }
        self.pressed = pressed;
        if pressed == Directions::default() || self.next_hold_tick > now_ms {
            return;
        }
        self.next_hold_tick = now_ms
            + if self.next_hold_tick == 0 {
                self.scroll_duration_low
            } else {
                self.scroll_duration_high
            };
        if right {
            self.x_ticks += 1;
        } else if left {
            self.x_ticks -= 1;
        } else if down {
            self.y_ticks += 1;
        } else if up {
            self.y_ticks -= 1;
        }
    }

    fn read_scratch(
        &mut self,
        input: &mut GameInput,
        pressed: &mut Directions,
        key: usize,
        is_up: bool,
        reset: bool,
        now_ms: i64,
    ) {
        if input.is_analog(key) {
            if reset {
                input.reset_analog(key, now_ms);
            }
            let diff = input.take_analog_diff(key, 200, now_ms);
            if self.horizontal {
                self.x_analog += if is_up { diff } else { -diff };
            } else {
                self.y_analog += if is_up { -diff } else { diff };
            }
        } else if input.is_pressed(key) {
            let direction = match (self.horizontal, is_up) {
                (true, true) => &mut pressed.right,
                (true, false) => &mut pressed.left,
                (false, true) => &mut pressed.up,
                (false, false) => &mut pressed.down,
            };
            *direction = true;
        }
    }

    fn take_analog_x_ticks(&mut self, fine: bool) -> i32 {
        let per_scroll = if fine {
            1
        } else {
            self.analog_ticks_per_scroll
        };
        let ticks = self.x_analog / per_scroll;
        self.x_analog %= per_scroll;
        ticks
    }

    fn take_x_ticks(&mut self) -> i32 {
        std::mem::take(&mut self.x_ticks)
    }

    fn take_y_ticks(&mut self) -> i32 {
        let ticks = self.y_analog / self.analog_ticks_per_scroll;
        self.y_analog %= self.analog_ticks_per_scroll;
        ticks + std::mem::take(&mut self.y_ticks)
    }
}

/// Port of `PracticeConfigurationTest.java`, and input handling.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bms::model::{Note, TimeLine};

    fn model(mode: Mode, notes: usize, total: f64) -> BmsModel {
        let mut model = BmsModel::new(mode);
        model.total = total;
        for i in 0..notes {
            let mut timeline = TimeLine::new(i as f64, i as i64 * 1000, mode.key());
            let note = model.notes.add(Note::normal(0));
            timeline.set_note(&mut model.notes, 0, Some(note));
            model.timelines.push(timeline);
        }
        model
    }

    #[test]
    fn invalid_files_are_ignored() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("practice.json");
        assert_eq!(load_property(&file), None);
        for text in ["null", "{invalid"] {
            fs::write(&file, text).unwrap();
            assert_eq!(load_property(&file), None);
        }
        fs::write(&file, "{gaugecategory:LR2,freq:80}").unwrap();
        let property = load_property(&file).unwrap();
        assert_eq!(property.gaugecategory, Some(GaugeProperty::Lr2));
        assert_eq!((property.freq, property.startgauge), (80, 20));
    }

    #[test]
    fn lr2_damage() {
        let mut practice = PracticeConfiguration::default();
        practice.property.gaugecategory = Some(GaugeProperty::Lr2);
        practice.property.startgauge = 100;
        practice.property.gaugetype = GrooveGauge::HARD as i32;
        let check = |practice: &PracticeConfiguration, notes, total, judge, expected: f32| {
            let mut gauge = practice.gauge(&model(Mode::Beat7K, notes, total));
            gauge.update(judge);
            let value = gauge.value();
            assert!((value - expected).abs() < 0.001, "{notes} notes: {value}");
        };
        // Empty POOR has base damage 2, so the result is observable even at 10x.
        for (notes, multiplier) in [
            (1001, 1.0),
            (1000, 1.0),
            (999, 1.002),
            (500, 2.0),
            (499, 2.004),
            (250, 3.0),
            (249, 3.008),
            (125, 4.0),
            (124, 4.0 + 1.0 / 65.0),
            (60, 5.0),
            (59, 5.0 + 1.0 / 15.0),
            (30, 7.0),
            (29, 8.2),
            (20, 10.0),
            (19, 10.0),
        ] {
            check(&practice, notes, 240.0, 5, 100.0 - 2.0 * multiplier);
        }
        // TOTAL and note-count scaling use the larger multiplier.
        check(&practice, 1000, 100.0, 5, 80.0);
        check(&practice, 30, 200.0, 5, 86.0);
        practice.property.gaugetype = GrooveGauge::EXHARD as i32;
        check(&practice, 500, 240.0, 3, 76.0);
        practice.property.gaugecategory = Some(GaugeProperty::FiveKeys);
        check(&practice, 500, 240.0, 3, 90.0);
    }

    #[test]
    fn settings_are_saved_for_the_chart() {
        let directory = tempfile::tempdir().unwrap();
        let mut practice = PracticeConfiguration::new(directory.path().join("practice"));
        let mut model = model(Mode::Beat7K, 60, 300.0);
        model.sha256 = "abc".into();
        let config = Config::default();
        practice.create(&model, &config);
        assert_eq!(practice.property.endtime, 1059);
        assert_eq!(
            practice.property.gaugecategory,
            Some(GaugeProperty::SevenKeys)
        );
        practice.property.freq = 150;
        practice.save().unwrap();
        practice.create(&model, &config);
        assert_eq!(
            (practice.property.freq, practice.property.total),
            (150, 300.0)
        );
    }
}

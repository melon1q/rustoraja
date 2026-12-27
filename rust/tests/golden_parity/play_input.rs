use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use beatoraja::bms::model::{BmsModel, Mode};
use beatoraja::input::controller::{AnalogScratch, AnalogScratchAlgorithm, compute_analog_diff};
use beatoraja::input::keyboard::ControlKey;
use beatoraja::input::{GameInput, KeyEvent};
use beatoraja::play::control_input_processor::ControlContext;
use beatoraja::play::{
    ControlInputProcessor, GaugeProperty, KeyBeamProcessor, LaneProperty, LaneRenderer,
    PracticeConfiguration, RhythmTimerProcessor,
};
use beatoraja::skin::skin_property::TIMER_PLAY;
use beatoraja::{BmsPlayerMode, Config, PlayConfig, TimerManager};

use crate::chart_dump::hash;
use crate::sample_chart::SampleChart;
use crate::{Line, b, bits32, join, replay};

/// `Float.toString` and `Double.toString` for the few short decimals that occur
fn decimal(value: f64) -> String {
    let text = value.to_string();
    if text.contains('.') {
        text
    } else {
        text + ".0"
    }
}

fn describe(practice: &PracticeConfiguration) -> String {
    let mut text = String::new();
    for i in 0..13 {
        let Some(item) = practice.visible_item(i) else {
            break;
        };
        text += &practice.visible_item_text(i).unwrap().replace(' ', "_");
        let is_selected = item == practice.selected();
        text += if is_selected { "*;" } else { ";" };
    }
    let property = &practice.property;
    let position = practice.item_scroll_position().to_string();
    let gauge = property.gaugecategory.map_or("null", GaugeProperty::name);
    for value in [
        decimal(position.parse().unwrap()),
        property.starttime.to_string(),
        property.endtime.to_string(),
        gauge.to_string(),
        property.gaugetype.to_string(),
        property.startgauge.to_string(),
        property.random.to_string(),
        property.random2.to_string(),
        property.doubleop.to_string(),
        property.judgerank.to_string(),
        property.freq.to_string(),
        decimal(property.total),
        property.graphtype.to_string(),
    ] {
        write!(text, "{value},").unwrap();
    }
    hash(&text)
}

struct Controls {
    processor: ControlInputProcessor,
    lanes: LaneRenderer,
    window_hold: bool,
}

struct Timers {
    clock: Arc<AtomicI64>,
    manager: TimerManager,
    rhythm: RhythmTimerProcessor,
    beams: KeyBeamProcessor,
    lanes: LaneProperty,
    automatic: bool,
    auto_press_times: Vec<Option<i64>>,
}

impl Timers {
    fn new(model: &BmsModel, automatic: bool, quarters: bool) -> Self {
        let clock = Arc::new(AtomicI64::new(0));
        let nanos = Arc::clone(&clock);
        let lanes = LaneProperty::new(model.mode());
        Self {
            manager: TimerManager::with_clock(move || nanos.load(Ordering::Relaxed)),
            clock,
            rhythm: RhythmTimerProcessor::new(model, quarters),
            beams: KeyBeamProcessor::new(&lanes),
            lanes,
            automatic,
            auto_press_times: vec![None; 256],
        }
    }

    fn advance(&mut self, now: i64) {
        self.clock.store(now * 1000, Ordering::Relaxed);
        self.manager.update();
    }

    fn update(&mut self, line: &Line, input: &GameInput) -> String {
        self.advance(line.arg(0));
        let timers = &mut self.manager;
        timers.switch(TIMER_PLAY, line.flag(2));
        self.beams.judge_started = line.flag(3);
        self.beams.stopped = line.flag(4);
        let (delta, bpm) = (line.arg(1), line.f64(5));
        self.rhythm
            .update(timers, delta, bpm, line.arg(6), line.arg(7));
        let keys = (!self.automatic).then_some(&input.keys);
        let angles = self
            .beams
            .update(timers, &self.lanes, keys, &self.auto_press_times);
        let mut angles = angles.iter().copied();
        let mut text = String::new();
        for id in (0..2999).filter(|&id| id != TIMER_PLAY) {
            if let Some(time) = timers.get(id) {
                write!(text, "{id}:{time},").unwrap();
            }
        }
        if text.is_empty() {
            text = "\"\"".into();
        }
        let mut angle = || angles.next().unwrap_or(0);
        let quarter = self.rhythm.now_quarter_note_time();
        format!("{quarter} {} {} {text}", angle(), angle())
    }
}

#[test]
fn play_input() {
    let directory = tempfile::tempdir().unwrap();
    let mut model = None;
    let mut input = GameInput::default();
    let mut practice = None;
    let mut controls = None;
    let mut now = 1_000_000;
    let mut timers = None;
    let mut scratches = [None, None];
    let golden = include_str!("../golden/play_input.txt");
    replay("play_input", golden, |line: &Line| {
        match line.name {
            "chart" => {
                model = Some(SampleChart::new(line).decode());
                input = GameInput::default();
            }
            "key" => input.keys.set(KeyEvent {
                key: line.arg(0),
                pressed: line.flag(1),
                time: 0,
            }),
            "analog" => input.set_analog(line.arg(0), line.flag(1), line.f32(2)),
            "control" => {
                let id: usize = line.arg(0);
                let key = ControlKey::all().nth(id).unwrap();
                input.set_control(key, line.flag(1));
            }
            "practice" => {
                let mut config = Config::default();
                config.scrolldurationlow = line.arg(0);
                config.scrolldurationhigh = line.arg(1);
                config.analog_ticks_per_scroll = line.arg(2);
                let mut configuration = PracticeConfiguration::new(directory.path());
                configuration.create(model.as_ref().unwrap(), &config);
                configuration.set_visible_item_count(line.arg(3));
                return Some(describe(practice.insert(configuration)));
            }
            "select" => practice.as_mut().unwrap().select_visible_item(line.arg(0)),
            "change" => {
                let practice = practice.as_mut().unwrap();
                practice.change_visible_item(line.arg(0), line.flag(1));
            }
            "scroll" => {
                let practice = practice.as_mut().unwrap();
                practice.set_item_scroll_position(line.f32(0));
            }
            "process" => {
                now += line.arg::<i64>(0);
                let practice = practice.as_mut().unwrap();
                practice.process_input(&mut input, now);
                return Some(describe(practice));
            }
            "controls" => {
                let model = model.as_ref().unwrap();
                let config = PlayConfig {
                    hispeed: 2.0,
                    analog_scratch_hispeed: line.flag(3),
                    fixhispeed: line.arg(4),
                    hispeedautoadjust: line.flag(5),
                    enablelanecover: line.flag(6),
                    enablelift: line.flag(7),
                    enablehidden: line.flag(8),
                    lanecovermarginlow: line.f32(9),
                    lanecovermarginhigh: line.f32(10),
                    lanecoverswitchduration: line.arg(11),
                    ..PlayConfig::default()
                };
                let mode = if line.flag(0) {
                    BmsPlayerMode::AUTOPLAY
                } else {
                    BmsPlayerMode::PLAY
                };
                let exit_press_duration = line.arg(2);
                let mut lanes = LaneRenderer::new(model, config.clone(), false);
                lanes.now_bpm = line.f64(12);
                let key_mode: Mode = model.mode();
                controls = Some(Controls {
                    processor: ControlInputProcessor::new(
                        key_mode,
                        mode,
                        &config,
                        exit_press_duration,
                        None,
                    ),
                    lanes,
                    window_hold: line.flag(1),
                });
            }
            "button" => {
                let pressed = line.flag(1);
                match line.arg(0) {
                    0 | 1 => input.set_start(None, pressed),
                    2 => {
                        input.set_start(Some(0), pressed);
                        input.set_start(Some(1), pressed);
                    }
                    3 | 4 => input.set_select(None, pressed),
                    _ => input.set_select(Some(1), pressed),
                }
            }
            "wheel" => input.add_scroll(0.0, line.f32(0)),
            "enable" => {
                let processor = &mut controls.as_mut().unwrap().processor;
                processor.enable_control = line.flag(0);
                processor.enable_cursor = line.flag(0);
            }
            "input" => {
                now += line.arg::<i64>(0);
                let controls = controls.as_mut().unwrap();
                let context = ControlContext {
                    playing: line.flag(1),
                    note_end: line.flag(2),
                    window_hold: controls.window_hold,
                    now_ms: now,
                };
                let lanes = &mut controls.lanes;
                let actions = controls.processor.input(&mut input, lanes, &context);
                let config = &lanes.config;
                return Some(format!(
                    "{} {} {} {} {} {} {} {}",
                    b(actions.stop),
                    actions.play_speed.unwrap_or(0),
                    bits32(config.hispeed),
                    config.duration,
                    [config.lanecover, config.lift, config.hidden]
                        .map(bits32)
                        .join(" "),
                    b(config.enablelanecover),
                    b(input.is_start_pressed(None)),
                    b(input.is_select_pressed(None)),
                ));
            }
            "scratch" => {
                use AnalogScratchAlgorithm::{Version1, Version2};
                let new = |version| Some(AnalogScratch::new(version, line.arg(0)));
                scratches = [Version1, Version2].map(new);
            }
            "scratch_reset" => {
                for scratch in scratches.iter_mut().flatten() {
                    scratch.reset(line.f32(0));
                }
            }
            "turn" => {
                let (position, plus) = (line.f32(0), line.flag(1));
                let turns = scratches.iter_mut().flatten();
                let turns: Vec<_> = turns.map(|it| b(it.input(position, plus))).collect();
                let ticks = compute_analog_diff(line.f32(2), position);
                return Some(format!("{} {} {ticks}", turns[0], turns[1]));
            }
            "timers" => {
                let model = model.as_ref().unwrap();
                let state = timers.insert(Timers::new(model, line.flag(0), line.flag(1)));
                let quarters = state.rhythm.quarter_note_times();
                return Some(join(quarters, |time| time.to_string()));
            }
            "press" => {
                let timers = timers.as_mut().unwrap();
                let (key, pressed) = (line.arg(0), line.flag(3));
                timers.auto_press_times[key] = line.flag(2).then_some(1);
                let event = KeyEvent {
                    key,
                    pressed,
                    time: 0,
                };
                input.keys.set(event);
            }
            "beam" => {
                let timers = timers.as_mut().unwrap();
                timers.advance(line.arg(1));
                timers.beams.stopped = line.flag(2);
                let lanes = &timers.lanes;
                timers.beams.key_on(&mut timers.manager, lanes, line.arg(0));
            }
            "time" => return Some(timers.as_mut().unwrap().update(line, &input)),
            name => panic!("{name}"),
        }
        None
    });
}

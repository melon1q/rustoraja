use std::fmt::Write;

use beatoraja::bms::model::NoteId;
use beatoraja::play::judge_property::{JudgeRank, JudgeWindow};
use beatoraja::play::lane_renderer::{
    Area, LaneCanvas, LaneFrame, LaneJudge, LaneLine, NoteImage, SkinLane,
};
use beatoraja::play::{JudgeProperty, LaneProperty, LaneRenderer};
use beatoraja::{PlayConfig, PlayerConfig};

use crate::chart_dump::hash;
use crate::sample_chart::SampleChart;
use crate::{Line, bits32, bits64, list, replay};

#[derive(Default)]
struct Canvas {
    text: String,
    draws: usize,
    alpha: f32,
    shows_lines: bool,
}

impl Canvas {
    fn write(&mut self, image: usize, values: &[f32]) {
        self.draws += 1;
        write!(self.text, "{image}").unwrap();
        for value in values {
            let value = if value.is_nan() {
                0x7fc0_0000
            } else {
                value.to_bits()
            };
            write!(self.text, " {value:08x}").unwrap();
        }
        self.text.push('\n');
    }

    fn write_area(&mut self, image: usize, area: Area, color: f32) {
        // The original moves every image a little
        let (x, y) = (area.x + 0.01, area.y + 0.01);
        self.write(image, &[x, y, area.width, area.height, color]);
    }
}

impl LaneCanvas for Canvas {
    fn set_alpha(&mut self, alpha: f32) {
        self.alpha = alpha;
    }

    fn draw_note(&mut self, _: usize, image: NoteImage, area: Area) {
        let image = match image {
            NoteImage::Normal => 0,
            NoteImage::Processed => 1,
            NoteImage::Mine => 2,
            NoteImage::Hidden => 3,
            NoteImage::Long(i) => 4 + i,
        };
        self.write_area(image, area, self.alpha);
    }

    fn draw_judge_area(&mut self, _: usize, judge: usize, area: Area) {
        self.write_area(14, area, if judge < 2 { 0.0 } else { 1.0 });
    }

    fn draw_line(&mut self, line: LaneLine, offset: i32) {
        if self.shows_lines {
            self.write(15 + line as usize, &[offset as f32 + 0.01]);
        }
    }

    fn draw_label(&mut self, _: LaneLine, _: &str, _: f32) {}

    fn push_clip(&mut self, _: f32, _: f32) -> bool {
        unreachable!("notes are always visible")
    }

    fn pop_clip(&mut self) {}
}

struct Judge {
    window: JudgeWindow,
    scratches: Vec<bool>,
    processing: Vec<Option<NoteId>>,
    passing: Vec<Option<NoteId>>,
    held: Vec<bool>,
}

impl LaneJudge for Judge {
    fn processing_long_note(&self, lane: usize) -> Option<NoteId> {
        self.processing[lane]
    }

    fn passing_long_note(&self, lane: usize) -> Option<NoteId> {
        self.passing[lane]
    }

    fn is_hell_charge_held(&self, lane: usize) -> bool {
        self.held[lane]
    }

    fn is_scratch(&self, lane: usize) -> bool {
        self.scratches[lane]
    }

    fn judge_window(&self) -> &JudgeWindow {
        &self.window
    }
}

#[test]
fn lanes() {
    let mut chart = SampleChart::default();
    let mut model = None;
    let mut skin = Vec::new();
    let (mut renderer, mut judge) = (None::<LaneRenderer>, None::<Judge>);
    let mut settings = PlayerConfig::default();
    replay(
        "lanes",
        include_str!("../golden/lanes.txt"),
        |line: &Line| {
            match line.name {
                "chart" => {
                    chart = SampleChart::new(line);
                    model = Some(chart.decode());
                    settings = PlayerConfig::default();
                }
                "lanes" => {
                    let mode = model.as_ref().unwrap().mode();
                    let missed_note_y = line.optional(3, |y| y.parse().unwrap());
                    let lane = |i: usize| SkinLane {
                        region: Area {
                            x: 50.0 + i as f32 * 31.5,
                            y: line.f32(0),
                            width: 30.0,
                            height: line.f32(1),
                        },
                        scale: line.f32(2) + (i % 2) as f32,
                        missed_note_y,
                    };
                    skin = (0..mode.key()).map(lane).collect();
                    let property = match mode {
                        beatoraja::bms::model::Mode::Popn9K => JudgeProperty::Pms,
                        _ => JudgeProperty::SevenKeys,
                    };
                    let lanes = LaneProperty::new(mode);
                    let none = vec![None; mode.key()];
                    judge = Some(Judge {
                        window: JudgeWindow::new(property, JudgeRank::Uniform(100), [100; 3]),
                        scratches: lanes
                            .lane_to_scratch()
                            .iter()
                            .map(Option::is_some)
                            .collect(),
                        processing: none.clone(),
                        passing: none,
                        held: vec![false; mode.key()],
                    });
                }
                "init" => {
                    let config = PlayConfig {
                        fixhispeed: line.arg(0),
                        duration: line.arg(1),
                        ..PlayConfig::default()
                    };
                    let mut lanes = LaneRenderer::new(model.as_ref().unwrap(), config, false);
                    let is_fixed = lanes.config.fixhispeed != PlayConfig::FIX_HISPEED_OFF;
                    if is_fixed {
                        assert_eq!(lanes.config.hispeed, line.f32(2));
                    } else {
                        lanes.config.hispeed = line.f32(2);
                    }
                    let bpms = [lanes.main_bpm(), lanes.min_bpm(), lanes.max_bpm()];
                    let result = bpms.map(bits64).join(" ");
                    renderer = Some(lanes);
                    return Some(result);
                }
                "judge" => {
                    let model = model.as_mut().unwrap();
                    let judge = judge.as_mut().unwrap();
                    let timeline = &model.timelines[line.arg::<usize>(0)];
                    for (lane, state) in list(line.args[1]).enumerate() {
                        let Some(id) = timeline.note(lane) else {
                            continue;
                        };
                        let note = &mut model.notes[id];
                        note.state = state.parse().unwrap();
                        judge.processing[lane] = None;
                        if let Some(long) = note.long_note().filter(|long| !long.end) {
                            // "held" tells whether it is held
                            judge.processing[lane] = long.pair;
                            judge.passing[lane] = Some(id);
                        }
                    }
                }
                "held" => {
                    let judge = judge.as_mut().unwrap();
                    for (lane, state) in line.args[0].as_bytes().chunks(2).enumerate() {
                        if state[0] == b'-' {
                            judge.processing[lane] = None;
                        }
                        judge.held[lane] = state[1] == b'h';
                    }
                }
                "config" => {
                    let config = &mut renderer.as_mut().unwrap().config;
                    config.lanecover = line.f32(0);
                    config.lift = line.f32(1);
                    config.hidden = line.f32(2);
                    config.enablelanecover = line.flag(3);
                    config.enablelift = line.flag(4);
                    config.enablehidden = line.flag(5);
                    config.enable_constant = line.flag(6);
                    config.constant_fadein_time = line.arg(7);
                    settings.bpmguide = line.flag(8);
                    settings.showjudgearea = line.flag(9);
                    settings.markprocessednote = line.flag(10);
                    settings.showhiddennote = line.flag(11);
                    settings.showpastnote = line.flag(12);
                }
                "draw" => {
                    let offset = line.f32s(2);
                    let time: i64 = line.arg(0);
                    let frame = LaneFrame {
                        model: model.as_ref().unwrap(),
                        time,
                        practice: line.flag(1),
                        note_time_offset: 0,
                        since_quarter_note: line.arg(4),
                        lanes: &skin,
                        first_lane: 0,
                        offset: Area {
                            x: offset[0],
                            y: offset[1],
                            width: offset[2],
                            height: offset[3],
                        },
                        offset_center: line.arg(3),
                        note_expansion_rate: line.array(5),
                    };
                    let mut canvas = Canvas {
                        // The original does not show images before their time
                        shows_lines: time >= 0,
                        ..Canvas::default()
                    };
                    let renderer = renderer.as_mut().unwrap();
                    let offsets =
                        renderer.draw(&mut canvas, &frame, &settings, judge.as_ref().unwrap());
                    let height = skin[0].region.height;
                    let hidden = offsets.hidden.map_or(-1.0, |hidden| hidden * height);
                    return Some(format!(
                        "{} {} {} {} {}",
                        canvas.draws,
                        hash(&canvas.text),
                        bits64(renderer.now_bpm),
                        renderer.current_duration(),
                        [offsets.lift, offsets.lane_cover, hidden]
                            .map(bits32)
                            .join(" "),
                    ));
                }
                name => panic!("{name}"),
            }
            None
        },
    );
}

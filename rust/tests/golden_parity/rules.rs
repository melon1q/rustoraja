use std::fmt::Write;

use beatoraja::bms::model::{BmsModel, Mode};
use beatoraja::input::KeyInputLog;
use beatoraja::play::angolmois_engine::{ChartObject, Judgement, Listener};
use beatoraja::play::{
    AngolmoisChart, BmsPlayerRule, ChartParameters, GaugeChart, GaugeProperty, GrooveGauge,
    LaneProperty, LunaticRave2Rules, ScoringEligibility, SecondaryScoringRule, battle_sides,
};
use beatoraja::select::DifficultyFilter;
use beatoraja::song::SongData;
use beatoraja::{BmsPlayerMode, CourseDataConstraint, PlayerConfig, Validatable};

use crate::chart_dump::{bits, hash};
use crate::sample_chart::SampleChart;
use crate::{Line, b, bits32, bits64, join, replay};

pub fn mode(name: &str) -> Mode {
    Mode::ALL
        .into_iter()
        .find(|mode| mode.name() == name)
        .unwrap()
}

#[test]
fn rules() {
    let mut chart = SampleChart::default();
    let mut model = BmsModel::new(Mode::Beat7K);
    let mut parameters = ChartParameters::new(2, 0.0);
    let mut gauge = GrooveGauge::angolmois();
    let mut song = SongData::default();
    replay("rules", include_str!("../golden/rules.txt"), |line| {
        Some(match line.name {
            "chart" => {
                chart = SampleChart::new(line);
                model = chart.decode();
                return None;
            }
            "gauge_element" => gauge_element(line),
            "rule" => {
                let rule = BmsPlayerRule::ALL[line.arg::<usize>(0)];
                format!(
                    "{} {} {}",
                    rule.name(),
                    rule.gauge() as i32,
                    rule.judge() as i32
                )
            }
            "secondary_rule" => {
                let rule = SecondaryScoringRule::ALL[line.arg::<usize>(0)];
                assert_eq!(SecondaryScoringRule::by_id(rule.id()), Some(rule));
                let graphs = join(0..9, |gauge| {
                    b(rule.supports_gauge_graph(gauge)).to_string()
                });
                let name = rule.to_string().replace(' ', "_");
                let (id, suffix) = (rule.id(), rule.database_suffix());
                format!("{id} {name} {} {suffix} {graphs}", rule.score_rule().name())
            }
            "constraint" => {
                let constraint = CourseDataConstraint::ALL[line.arg::<usize>(0)];
                let name = constraint.table_name();
                assert_eq!(
                    CourseDataConstraint::from_table_name(name),
                    Some(constraint)
                );
                format!("{} {name} {}", constraint.name(), constraint.kind())
            }
            "lanes" => {
                let mut lanes = LaneProperty::new(mode(line.args[0]));
                if line.arg::<i32>(1) == 0 {
                    lane_property(&lanes)
                } else {
                    format!("{} {}", b(lanes.swap_player_sides()), lane_property(&lanes))
                }
            }
            "eligibility" => eligibility(line),
            "lr2" => lunatic_rave2(line),
            "parameters" => {
                parameters = ChartParameters::from_bms(&model);
                let mut moved = String::from("[");
                for tl in &model.timelines {
                    let time = tl.micro_time();
                    let shifted = time.wrapping_add(5000);
                    let lr2 = parameters.note_times.get(shifted, 5000);
                    if lr2 != shifted {
                        write!(moved, "{time}:{lr2};").unwrap();
                    }
                }
                let (rank, total) = (parameters.rank, bits64(parameters.total));
                format!("{rank} {total} {} {moved}", parameters.note_times.lead_ms())
            }
            "battle" => {
                let player = line.arg(0);
                let side = battle_sides::gauge_chart(&model, player, Some(Mode::Beat7K));
                let notes = battle_sides::notes(&model, player);
                let (total, mode) = (bits64(side.total), side.mode.name());
                format!("{notes} {total} {} {mode}", side.notes)
            }
            "autoplay" => {
                let log = KeyInputLog::create_autoplay_log(&model);
                let entry = |key: &KeyInputLog| {
                    format!("{},{},{};", key.time(), key.keycode, b(key.pressed))
                };
                let text: String = log.iter().map(entry).collect();
                format!("{} {}", text.len(), hash(&text))
            }
            "select" => {
                let play = if line.flag(2) {
                    BmsPlayerMode::PLAY
                } else {
                    BmsPlayerMode::PRACTICE
                };
                BmsPlayerRule::select(
                    BmsPlayerRule::ALL[line.arg::<usize>(0)],
                    &model,
                    mode(line.args[1]),
                    play,
                    line.flag(3),
                    line.arg(4),
                    Some(&parameters),
                )
                .name()
                .into()
            }
            "validate" => {
                BmsPlayerRule::validate(&mut model);
                format!(
                    "{} {} {}",
                    model.judgerank,
                    bits64(model.total),
                    model.total_notes()
                )
            }
            "gauge_property" => {
                let property =
                    line.optional(2, |i| GaugeProperty::ALL[i.parse::<usize>().unwrap()]);
                let chart = GaugeChart::from(&model);
                gauge = GrooveGauge::with_property(
                    &chart,
                    line.arg(0),
                    line.arg::<i32>(1) == 1,
                    property,
                );
                gauge_state(&gauge)
            }
            "gauge_pulsus" => {
                gauge = GrooveGauge::pulsus(&model, line.arg(0), None, false);
                gauge_state(&gauge)
            }
            "gauge_rule" => {
                let rule = BmsPlayerRule::ALL[line.arg::<usize>(0)];
                gauge = GrooveGauge::for_rule(rule, &model, line.arg(1), Some(&parameters), None);
                gauge_state(&gauge)
            }
            "gauge_add" => {
                gauge.add_value(line.f32(0));
                gauge_state(&gauge)
            }
            "gauge_mine" => {
                gauge.apply_mine(line.f64(0));
                gauge_state(&gauge)
            }
            "gauge_set" => {
                gauge.set_value(line.f32(0));
                gauge_state(&gauge)
            }
            "gauge_rate" => {
                gauge.update_with_rate(line.arg(0), line.f32(1));
                gauge_state(&gauge)
            }
            "gauge_shift" => {
                let mut config = PlayerConfig::default();
                config.gauge = line.arg(0);
                config.bottom_shiftable_gauge = line.arg(1);
                gauge.select_auto_shift_gauge(&config, line.flag(2));
                gauge_state(&gauge)
            }
            "gauge_judge" => {
                for _ in 0..line.arg(2) {
                    gauge.update_judgment(line.arg(0), line.arg(1));
                }
                gauge_state(&gauge)
            }
            "song" => {
                song = SongData::from_model(chart.decode(), line.flag(0));
                song_data(&mut song)
            }
            "info" => match song.information.clone() {
                None => "null null null null".into(),
                Some(mut info) => {
                    let valid = info.validate();
                    let counts = join([info.n, info.ln, info.s, info.ls], |n| n.to_string());
                    let values = [
                        info.density,
                        info.peakdensity,
                        info.enddensity,
                        info.total,
                        info.mainbpm,
                    ];
                    let speeds = match info.speedchange() {
                        "" => "\"\"".into(),
                        speeds if speeds.len() < 100 => speeds.into(),
                        speeds => hash(speeds),
                    };
                    let lanes = if info.lanenotes().is_empty() {
                        "\"\""
                    } else {
                        info.lanenotes()
                    };
                    format!(
                        "{counts},{},{} {} {speeds} {lanes}",
                        valid,
                        join(values, bits),
                        hash(info.distribution()),
                    )
                }
            },
            "difficulty" => join(DifficultyFilter::ALL, |filter| {
                b(filter.matches(&song)).to_string()
            }),
            "angolmois" => angolmois(line, &model),
            name => panic!("unknown line {name}"),
        })
    });
}

fn gauge_element(line: &Line) -> String {
    let element = &GaugeProperty::ALL[line.arg::<usize>(0)].elements()[line.arg::<usize>(1)];
    let java = |value: f32| format!("{value:?}");
    let guts: String = element
        .guts
        .iter()
        .map(|&[limit, rate]| format!("{}:{};", java(limit), java(rate)))
        .collect();
    let limits = [element.min, element.max, element.init, element.border].map(bits32);
    format!(
        "{} {} [{guts}",
        limits.join(" "),
        join(element.value, bits32)
    )
}

fn gauge_state(gauge: &GrooveGauge) -> String {
    let mut text = String::new();
    for item in gauge.gauges() {
        text += &bits64(item.raw_value());
        text.push(if item.is_failed() { 'f' } else { '-' });
        text.push(if item.is_qualified() { 'q' } else { '-' });
        text.push(if item.is_max() { 'm' } else { '-' });
    }
    format!(
        "{}:{:?}:{}{}:{}:{}",
        gauge.gauge_type(),
        gauge.clear_type(),
        b(gauge.is_type_changed()),
        b(gauge.is_course_gauge()),
        bits32(gauge.value()),
        hash(&text)
    )
}

fn lane_property(lanes: &LaneProperty) -> String {
    let list = |list: &[usize]| {
        format!(
            "[{}]",
            list.iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let lists = |lists: Vec<String>| format!("[{}]", lists.join(","));
    let scratches = lanes.lane_to_scratch().iter();
    let scratches = scratches
        .map(|s| s.map_or("-1".into(), |s| s.to_string()))
        .collect();
    [
        list(lanes.key_to_lane()),
        lists(lanes.lane_to_key().iter().map(|keys| list(keys)).collect()),
        lists(scratches),
        list(lanes.lane_to_skin_offset()),
        list(lanes.lane_to_player()),
        lists(
            lanes
                .scratch_to_key()
                .iter()
                .map(|keys| list(keys))
                .collect(),
        ),
    ]
    .concat()
}

fn eligibility(line: &Line) -> String {
    let rates: [i32; 7] = line.array(2);
    let mut config = PlayerConfig::default();
    config.custom_judge = line.flag(1);
    config.key_judge_window_rate_perfect_great = rates[0];
    config.key_judge_window_rate_great = rates[1];
    config.key_judge_window_rate_good = rates[2];
    config.scratch_judge_window_rate_perfect_great = rates[3];
    config.scratch_judge_window_rate_great = rates[4];
    config.scratch_judge_window_rate_good = rates[5];
    config.longnote_margin_rate = rates[6];
    let rule = SecondaryScoringRule::ALL[line.arg::<usize>(0)];
    let result =
        ScoringEligibility::resolve(rule, &config, line.flag(3), line.arg(4), line.flag(5));
    format!("{} {}", b(result.update_score), result.assist)
}

fn lunatic_rave2(line: &Line) -> String {
    let notes = line.arg(2);
    let times: Vec<i64> = line.list(3);
    let rules = LunaticRave2Rules::new(&ChartParameters::new(line.arg(0), line.f64(1)), notes);
    let judges = join(&times, |&time| {
        rules
            .judge(time)
            .map_or("-1".into(), |judge| judge.to_string())
    });
    let flags = join(times.iter().enumerate(), |(i, &time)| {
        let release = rules.is_early_long_note_release(1000, 1000 - time);
        let late = rules.is_late(1000 + time, 1_000_400, i % 2 == 0);
        let mine = rules.is_mine_press(1000, 1_000_000 + time * 999);
        format!("{},{}", b(release), b(late || mine))
    });
    let area = join(rules.judge_area().as_flattened(), i32::to_string);
    let misses = [true, false].map(|head| rules.miss_at_ms(12_345_678, head).to_string());
    let changes = [
        GrooveGauge::EASY,
        GrooveGauge::NORMAL,
        GrooveGauge::HARD,
        GrooveGauge::HAZARD,
    ]
    .map(|gauge| join(rules.gauge_changes(gauge, notes).unwrap(), bits64));
    format!(
        "{judges} {flags} {area} {} {}",
        misses.join(" "),
        changes.join(" ")
    )
}

fn song_data(song: &mut SongData) -> String {
    let valid = b(song.validate());
    let text = [
        song.full_title(),
        song.full_artist(),
        song.genre.clone(),
        song.preview.clone(),
    ];
    let numbers = [
        song.level,
        song.mode,
        song.difficulty,
        song.judge,
        song.minbpm,
        song.maxbpm,
        song.feature,
        song.length,
        song.notes,
        song.content,
    ];
    format!(
        "{} {} {} {} {} {}",
        hash(&text.join("\n")),
        if song.md5.is_empty() { "-" } else { &song.md5 },
        song.sha256(),
        numbers.map(|number| number.to_string()).join(" "),
        song.charthash.clone().unwrap(),
        valid
    )
}

struct Calls<'a> {
    notes: Vec<String>,
    text: &'a mut String,
}

impl Listener for Calls<'_> {
    fn judge(&mut self, judgement: Judgement) {
        let note = &self.notes[judgement.object.source];
        let (grade, signed) = (judgement.grade, bits(judgement.signed_ms));
        write!(self.text, "j{note},{grade},{signed};").unwrap();
    }

    fn release(&mut self, object: &ChartObject) {
        write!(self.text, "r{};", self.notes[object.source]).unwrap();
    }

    fn sound(&mut self, object: &ChartObject) {
        write!(self.text, "s{};", self.notes[object.source]).unwrap();
    }
}

fn angolmois(line: &Line, model: &BmsModel) -> String {
    let AngolmoisChart { mut engine, notes } = match AngolmoisChart::new(model) {
        Ok(chart) => chart,
        Err(error) => {
            let message = error.to_string();
            let is_java_error = message.starts_with("For input") || message.starts_with("Index ");
            return if is_java_error {
                "invalid".into()
            } else {
                message.replace(' ', "_")
            };
        }
    };
    if line.args[0] == "-" {
        return "divided_by_zero".into();
    }
    let names = notes.iter().map(|&note| {
        let Some(note) = note else {
            return "null".into();
        };
        for tl in &model.timelines {
            for lane in 0..tl.lane_count() {
                for (kind, found) in [("n", tl.note(lane)), ("h", tl.hidden_note(lane))] {
                    if found == Some(note) {
                        return format!("{kind}{lane}:{}", tl.micro_time());
                    }
                }
            }
        }
        panic!("the note is not in the chart")
    });
    let mut text = String::new();
    let mut calls = Calls {
        notes: names.collect(),
        text: &mut text,
    };
    let mut now = 0;
    for (i, input) in line.list::<i64>(0).into_iter().enumerate() {
        now += input % 100_000;
        engine
            .offer((input / 100_000) as usize, i % 3 != 2, now)
            .unwrap();
        engine.advance(now, &mut calls).unwrap();
    }
    engine.advance(now + 20_000_000, &mut calls).unwrap();
    let mut gauge = GrooveGauge::angolmois();
    gauge.sync_angolmois(&engine);
    format!(
        "{} {} {} {} {} {} {}",
        engine.notes(),
        engine.max_score(),
        engine.score(),
        engine.gauge(),
        engine.origin_delay_us(),
        gauge_state(&gauge),
        hash(&text)
    )
}

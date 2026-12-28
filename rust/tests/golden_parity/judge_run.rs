use std::cell::Cell;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use beatoraja::bms::model::{BmsModel, Note, NoteId, bms_model_utils};
use beatoraja::input::{KeyEvent, KeyStates};
use beatoraja::play::judge_manager::{
    JudgeContext, JudgeOutput, JudgeSettings, NoteJudged, PlayEnd,
};
use beatoraja::play::notes_display_timing_auto_adjuster::shift_timing;
use beatoraja::play::primary_scoring_selection::PrimaryScoringSelection;
use beatoraja::play::secondary_judging_group::{Judgment, Outcome};
use beatoraja::play::{
    BmsPlayerRule, ChartParameters, GrooveGauge, JudgeAlgorithm, JudgeManager, KeyPressLog,
    LaneProperty, SecondaryJudgingGroup, SecondaryScoringRule,
};
use beatoraja::skin::skin_property_mapper::key_judge_value_id;
use beatoraja::{BmsPlayerMode, CourseDataConstraint, PlayerConfig, TimerManager};

use crate::chart_dump::hash;
use crate::sample_chart::SampleChart;
use crate::{Line, b, join, replay};

fn name(note: &Note) -> String {
    let kind = if note.is_long() {
        'L'
    } else if note.is_mine() {
        'M'
    } else {
        'N'
    };
    format!("{kind}{}", note.micro_time)
}

/// The names of all notes, since the output cannot look at the model
struct Events {
    names: Vec<(NoteId, String, i64)>,
    text: String,
    judgetiming: Rc<Cell<i32>>,
}

impl Events {
    fn name(&self, id: NoteId) -> &str {
        let index = self.names.binary_search_by_key(&id, |(id, ..)| *id);
        &self.names[index.unwrap()].1
    }

    fn add(&mut self, event: String) {
        self.text += &event;
        self.text += "\n";
    }
}

impl JudgeOutput for Events {
    fn play_note(&mut self, note: NoteId) {
        self.add(format!("play {} 0", self.name(note)));
    }

    fn stop_note(&mut self, note: NoteId) {
        self.add(format!("stop {}", self.name(note)));
    }

    fn set_note_audible(&mut self, note: NoteId, audible: bool) {
        self.add(format!("setVolume {} {audible}", self.name(note)));
    }

    fn play_judge_sound(&mut self, judge: usize, fast: bool) {
        self.add(format!("play {judge} {fast}"));
    }

    fn lane_pressed(&mut self, lane: usize) {
        self.add(format!("press {lane}"));
    }

    fn note_judged(&mut self, judged: &NoteJudged) {
        let NoteJudged {
            player,
            judge,
            time,
            score,
            combo,
        } = judged;
        let score = score.rule_score();
        self.add(format!("judge {player} {judge} {time} {score} {combo}"));
    }

    fn shift_display_timing(&mut self, step: i32) {
        let mut config = PlayerConfig::default();
        config.judgetiming = self.judgetiming.get();
        shift_timing(&mut config, step);
        self.judgetiming.set(config.judgetiming);
    }

    fn autoplay_presses(&self, note: NoteId) -> bool {
        let index = self.names.binary_search_by_key(&note, |(id, ..)| *id);
        self.names[index.unwrap()].2 / 1000 % 11 != 0
    }
}

struct Play {
    model: BmsModel,
    config: PlayerConfig,
    judge: JudgeManager,
    group: Option<SecondaryJudgingGroup>,
    gauges: Vec<GrooveGauge>,
    timers: TimerManager,
    clock: Arc<AtomicI64>,
    input: KeyStates,
    log: KeyPressLog,
    events: Events,
    autoplay: bool,
    margin: i64,
    steps: usize,
}

fn rule(name: &str) -> BmsPlayerRule {
    let mut rules = BmsPlayerRule::ALL.into_iter();
    rules.find(|rule| rule.name() == name).unwrap()
}

impl Play {
    fn new(line: &Line, chart: &SampleChart) -> Self {
        let mut model = chart.decode();
        let is_bmson = model.path().unwrap().ends_with(".bmson");
        let chart = (!is_bmson).then(|| ChartParameters::from_bms(&model));
        let margin = bms_model_utils::set_start_note_time(&mut model, 1000);
        BmsPlayerRule::validate(&mut model);
        let rule = rule(line.args[0]);
        let autoplay = line.flag(1);
        let battle = line.flag(2);
        let gauge: usize = line.arg(3);
        let rates: [i32; 7] = line.array(6);
        let adjust: i32 = line.arg(8);
        let mut config = PlayerConfig::default();
        config.gauge = gauge as i32;
        config.gauge_auto_shift = line.arg(4);
        config.custom_judge = line.flag(5);
        config.key_judge_window_rate_perfect_great = rates[0];
        config.key_judge_window_rate_great = rates[1];
        config.key_judge_window_rate_good = rates[2];
        config.scratch_judge_window_rate_perfect_great = rates[3];
        config.scratch_judge_window_rate_great = rates[4];
        config.scratch_judge_window_rate_good = rates[5];
        config.longnote_margin_rate = rates[6];
        config.guide_se_at_ln_start = line.flag(7);
        config.set_notes_display_timing_auto_adjust_mode(adjust);
        let constraints = match line.arg(9) {
            0 => vec![CourseDataConstraint::NoGood],
            1 => vec![CourseDataConstraint::NoGreat],
            _ => vec![],
        };
        let course_combo: i32 = line.arg(13);
        let mode = model.mode();
        let settings = JudgeSettings {
            model: &model,
            lanes: &LaneProperty::new(mode),
            original_mode: mode,
            play_mode: if autoplay {
                BmsPlayerMode::AUTOPLAY
            } else {
                BmsPlayerMode::PLAY
            },
            chart: chart.as_ref(),
            margin_time: margin,
            player_config: &config,
            scoring_config: &config,
            judge_algorithm: JudgeAlgorithm::from_name(line.args[12]).unwrap(),
            constraints: &constraints,
            course_combo: (course_combo >= 0).then_some((course_combo, course_combo + 7)),
            battle,
            judge_regions: line.arg(10),
            bomb_judge: line.arg(11),
        };
        let mut judge = JudgeManager::new(&settings, rule).unwrap();
        let mut log = KeyPressLog::new();
        log.configure(judge.log_lanes());
        judge.set_key_press_recorder(Some(log.recorder()));
        let gauges = (0..if battle { 2 } else { 1 })
            .map(|_| GrooveGauge::for_rule(rule, &model, gauge, chart.as_ref(), None));
        let gauges: Vec<_> = gauges.collect();
        let end = model.last_note_milli_time() * 1000 + 1_500_000;
        let primary = SecondaryScoringRule::ALL.into_iter();
        let primary = primary
            .take(5)
            .find(|secondary| secondary.score_rule() == rule);
        let primary = primary
            .filter(|rule| {
                use SecondaryScoringRule as Rule;
                !matches!(rule, Rule::Raindrop | Rule::Bemuse)
            })
            .unwrap_or(SecondaryScoringRule::Beatoraja);
        let primary = PrimaryScoringSelection {
            requested: primary,
            effective: primary,
            reason: String::new(),
        };
        let ids = [
            "lr2",
            "pulsus",
            "raindrop",
            "bemuse",
            "angolmois",
            "beatoraja",
        ];
        let ids = ids.map(String::from);
        let rules = SecondaryJudgingGroup::select_rules(&ids, &primary);
        let group = line
            .flag(14)
            .then(|| SecondaryJudgingGroup::new(&settings, &rules, false, end - 200_000, gauge));
        let mut input = KeyStates::new();
        input.begin_judge(line.list(15), true);
        let clock = Arc::new(AtomicI64::new(0));
        let timers = {
            let clock = Arc::clone(&clock);
            TimerManager::with_clock(move || clock.load(Ordering::Relaxed))
        };
        let lanes = model.timelines.iter();
        let ids = lanes.flat_map(|tl| {
            let lanes = 0..tl.lane_count();
            lanes.flat_map(|lane| [tl.note(lane), tl.hidden_note(lane)])
        });
        let ids = ids.flatten();
        let mut names: Vec<_> = ids
            .map(|id| (id, name(&model.notes[id]), model.notes[id].micro_time))
            .collect();
        names.sort();
        let events = Events {
            names,
            text: String::new(),
            judgetiming: Rc::new(Cell::new(0)),
        };
        Self {
            group: group.flatten(),
            judge,
            gauges,
            timers,
            clock,
            input,
            log,
            events,
            autoplay,
            margin,
            steps: 0,
            model,
            config,
        }
    }

    /// One update for each of the steps, which are times followed by inputs
    fn play(&mut self, steps: &str) -> String {
        let mut text = String::new();
        for step in steps.split(';') {
            let mut parts = step.split('/');
            let now: i64 = parts.next().unwrap().parse().unwrap();
            for input in parts {
                let (key, time) = input.split_once(['+', '-']).unwrap();
                self.input.set(KeyEvent {
                    key: key.parse().unwrap(),
                    pressed: input.contains('+'),
                    time: time.parse().unwrap(),
                });
            }
            self.clock.store(now * 1000, Ordering::Relaxed);
            self.timers.update();
            let mut context = JudgeContext {
                model: &mut self.model,
                gauges: &mut self.gauges,
                timers: Some(&mut self.timers),
                output: &mut self.events,
            };
            if self.autoplay && self.steps.is_multiple_of(2) {
                self.judge.update_autoplay(&mut context, now);
            } else {
                let group = self.group.as_mut();
                let result = self.judge.update(&mut context, now, &mut self.input, group);
                result.unwrap();
            }
            self.steps += 1;
            let failed = self.gauges[0].is_failed();
            let failed = self.gauges[0].update_auto_shift(&self.config, failed);
            let failed = if failed { " failed" } else { "" };
            writeln!(text, "{now}{failed}").unwrap();
            self.state(&mut text, now);
        }
        hash(&text)
    }

    fn state(&mut self, s: &mut String, now: i64) {
        s.push_str(&std::mem::take(&mut self.events.text));
        for id in 0..TimerManager::COUNT as i32 {
            if let Some(time) = self.timers.get(id) {
                write!(s, "{id}:{time} ").unwrap();
            }
        }
        s.push('\n');
        let judge = &self.judge;
        for (player, gauge) in self.gauges.iter().enumerate() {
            let score = judge.score(player);
            let rule_score = score.rule_score();
            let (exscore, passed) = (score.exscore(), score.passnotes);
            let (max_combo, combo) = (score.maxcombo, judge.combo(player));
            write!(s, "{exscore} {passed} {max_combo} {rule_score} {combo}").unwrap();
            for i in 0..12 {
                write!(s, " {}", score.judge_count_side(i / 2, i % 2 == 0)).unwrap();
            }
            write!(s, " {}", gauge.gauge_type()).unwrap();
            for gauge in gauge.gauges() {
                write!(s, " {}", gauge.value().to_bits() as i32).unwrap();
            }
            s.push('\n');
        }
        let (combo, max_combo) = judge.course_combo();
        let end = match judge.play_end(now / 1000, 5000) {
            PlayEnd::Unsynchronized => "UNSYNCHRONIZED",
            PlayEnd::Playing => "PLAYING",
            PlayEnd::Failed => "FAILED",
            PlayEnd::Finished => "FINISHED",
        };
        let timing = self.events.judgetiming.get();
        let recent = judge.recent_judges().1;
        writeln!(s, "{combo} {max_combo} {end} {timing} {recent}").unwrap();
        for i in 0..4 {
            let region = judge.region_judgement(i);
            let (now, combo, timing) = (region.judge, region.combo, region.micro_timing);
            write!(s, "{now} {combo} {timing} ").unwrap();
            for scratch in [false, true] {
                if let Some(split) = judge.split_judgement(i, scratch) {
                    write!(s, "{},{}", split.rank, split.timing_ms).unwrap();
                }
                s.push(' ');
            }
        }
        s.push('\n');
        for lane in 0..self.model.mode().key() {
            let notes = [
                judge.processing_long_note(lane),
                judge.passing_long_note(lane),
            ];
            for note in notes {
                s.push_str(&note.map_or("-".into(), |note| name(&self.model.notes[note])));
                s.push(' ');
            }
            write!(s, "{} ", judge.is_hell_charge_held(lane)).unwrap();
        }
        s.push('\n');
        for player in 0..2 {
            for offset in 0..30 {
                let laser = judge.laser(key_judge_value_id(player, offset).unwrap());
                write!(s, "{} ", laser.unwrap_or(-1)).unwrap();
            }
        }
        let times = judge.auto_press_times().iter();
        let times = times.map(|time| time.map_or("-".into(), |time| time.to_string()));
        writeln!(s, "\n[{}]", times.collect::<Vec<_>>().join(", ")).unwrap();
    }

    fn result(&mut self) -> String {
        self.judge.complete_score_statistics();
        if let Some(step) = self.judge.finish_timing_auto_adjust() {
            self.events.shift_display_timing(step);
        }
        let mut s = String::new();
        let judge = &self.judge;
        for player in 0..self.gauges.len() {
            let score = judge.score(player);
            writeln!(
                s,
                "{:?} {} {} {} {} {} {} {}",
                judge.ghost(player),
                score.avgjudge,
                score.total_duration,
                score.judge_algorithm.unwrap().name(),
                score.rule.unwrap().name(),
                score.rule_max_score(),
                score.sha256,
                score
                    .decode_ghost()
                    .map_or("null".into(), |ghost| format!("{ghost:?}")),
            )
            .unwrap();
        }
        for tl in &self.model.timelines {
            for note in tl.lane_notes().iter().flatten() {
                let note = &self.model.notes[*note];
                let (state, time) = (note.state, note.micro_play_time);
                writeln!(s, "{} {state} {time}", name(note)).unwrap();
            }
        }
        let clear = judge.completed_combo_clear(&self.gauges[0]);
        let clear = clear.map_or("null".into(), |clear| format!("{clear:?}"));
        let timings = judge.timing_data().timings;
        writeln!(s, "{timings:?} {} {clear}", self.events.judgetiming.get()).unwrap();
        let log = &mut self.log;
        log.drain(0);
        for index in 0..log.lane_count() {
            let lane = log.lane(index).unwrap();
            let count = log.press_count(index);
            write!(s, "{} {} {count}", lane.player, lane.offset).unwrap();
            for press in (0..KeyPressLog::SLOTS).filter_map(|slot| log.press(index, slot)) {
                let release = press.release_time.unwrap_or(i64::MIN);
                let judge = press.judge.map_or(-1, |judge| judge as i32);
                write!(s, " {},{release},{judge},{}", press.time, press.fast_micro).unwrap();
            }
            s.push('\n');
        }
        s
    }
}

fn secondary(j: &Judgment) -> String {
    let outcome = match j.outcome {
        Outcome::Running => "RUNNING",
        Outcome::Finished => "FINISHED",
        Outcome::Failed => "FAILED",
        Outcome::Interrupted => "INTERRUPTED",
        Outcome::InputLost => "INPUT_LOST",
    };
    let (score, max_score) = j.native_score.unwrap_or((-1, -1));
    let mut s = String::new();
    writeln!(
        s,
        "{outcome} {} {} {} {:?} {} {} {} {} {:?} {score} {max_score} {}",
        j.passed,
        j.exscore,
        j.max_combo,
        j.judge_counts,
        j.gauge_type,
        j.gauge_value.to_bits() as i32,
        j.notes,
        j.min_bp,
        j.clear,
        j.gauge_changed,
    )
    .unwrap();
    let history = &j.gauge_history;
    let (times, duration) = (&history.times_us, history.duration_us);
    writeln!(s, "{times:?} {duration} {}", history.gauge.gauge_type()).unwrap();
    for values in &history.values {
        let bits: Vec<_> = values.iter().map(|value| value.to_bits() as i32).collect();
        writeln!(s, "{bits:?}").unwrap();
    }
    let details = &j.details;
    let maxima = &details.rule_progress_maxima;
    writeln!(
        s,
        "{} {} {} {} {} {}",
        details.avgjudge,
        details.total_duration,
        details.judge_algorithm.unwrap().name(),
        details.rule.unwrap().name(),
        details.playmode().name(),
        maxima
            .as_ref()
            .map_or("null".into(), |maxima| format!("{maxima:?}")),
    )
    .unwrap();
    let area = j.timing.judge_area.as_flattened();
    writeln!(s, "{:?}{area:?}", j.timing.timings).unwrap();
    s
}

#[test]
fn judge_runs() {
    let mut chart = SampleChart::default();
    let mut play = None;
    let mut results = Vec::new();
    replay(
        "judge_run",
        include_str!("../golden/judge_run.txt"),
        |line| {
            if line.name == "chart" {
                chart = SampleChart::new(line);
                return None;
            }
            if line.name == "run" {
                play = Some(Play::new(line, &chart));
                return None;
            }
            let play = play.as_mut().unwrap();
            Some(match line.name {
                "start" => {
                    let area = play.judge.timing_judge_area();
                    let area = join(area.as_flattened(), |time| time.to_string());
                    let has_group = b(play.group.is_some());
                    let notes = play.judge.score(0).notes;
                    format!("{has_group} {notes} {area} {}", play.margin)
                }
                "play" => play.play(line.args[0]),
                "end" => {
                    results = play.group.take().map_or(vec![], |group| group.finish(true));
                    results.reverse();
                    hash(&play.result())
                }
                "secondary" => match results.pop() {
                    Some((rule, judgment)) if rule.id() == line.args[0] => {
                        hash(&secondary(&judgment))
                    }
                    result => format!("{:?}", result.map(|(rule, _)| rule)),
                },
                "secondary_end" => {
                    assert!(results.is_empty());
                    return None;
                }
                name => panic!("unknown line {name}"),
            })
        },
    );
}

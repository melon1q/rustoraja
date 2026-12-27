//! Replays the calls recorded from the original Java classes (`parity/generate.sh`) and compares
//! every result. Lines are `name argument... = result...`, floats are raw bits.

mod angolmois;
mod chart;
mod chart_dump;
mod controller;
mod data;
mod database;
mod effects;
mod judge;
mod judge_run;
mod key_press;
mod pattern;
mod rules;
mod sample_chart;
mod scores;
mod song_database;
mod song_files;
mod tables;

use std::cell::Cell;
use std::fmt::{Debug, LowerHex};
use std::str::FromStr;

use beatoraja::audio::{
    AudioBus, EffectTarget, EffectType, Equalizer, EqualizerSettings, OutputLimiter,
};
use beatoraja::input::mouse::{
    Batch, MouseMotionQueue, MouseScratchGeometry, MouseScratchPosition, WindowGeometry,
    coordinates,
};
use beatoraja::ir::{
    IrFavoriteUpdate, IrResponse, IrReview, IrReviewState, IrSubmissionResponse, SimpleIrResponse,
};
use beatoraja::pattern::PatternModifyLog;
use beatoraja::play::{NotePositionSmoother, NoteVisibility, PulsusNoteRules};
use beatoraja::preview::PreviewClock;
use beatoraja::skin::FloatFormatter;
use beatoraja::song::SongReview;
use beatoraja::{
    BmsPlayerMode, ClearType, PlayerData, PlayerInformation, Resolution, Validatable,
    remove_invalid_elements,
};

struct Line<'a> {
    name: &'a str,
    args: Vec<&'a str>,
    expected: String,
}

impl Line<'_> {
    fn arg<T: FromStr<Err: Debug>>(&self, index: usize) -> T {
        self.args[index].parse().unwrap()
    }

    fn flag(&self, index: usize) -> bool {
        self.args[index] == "1"
    }

    fn f32(&self, index: usize) -> f32 {
        parse_f32(self.args[index])
    }

    fn f64(&self, index: usize) -> f64 {
        parse_f64(self.args[index])
    }

    fn f32s(&self, index: usize) -> Vec<f32> {
        list(self.args[index]).map(parse_f32).collect()
    }

    fn f64s(&self, index: usize) -> Vec<f64> {
        list(self.args[index]).map(parse_f64).collect()
    }

    fn flags(&self, index: usize) -> Vec<bool> {
        list(self.args[index]).map(|flag| flag == "1").collect()
    }

    fn list<T: FromStr<Err: Debug>>(&self, index: usize) -> Vec<T> {
        list(self.args[index]).map(|v| v.parse().unwrap()).collect()
    }

    fn array<T: FromStr<Err: Debug> + Debug, const N: usize>(&self, index: usize) -> [T; N] {
        self.list(index).try_into().unwrap()
    }

    /// `None` for the argument `null`
    fn optional<T>(&self, index: usize, parse: impl Fn(&str) -> T) -> Option<T> {
        Some(self.args[index])
            .filter(|arg| *arg != "null")
            .map(parse)
    }
}

/// Runs `replay` for every line of a golden file. It returns the results in the recorded format,
/// or `None` for a line that only changes state.
fn replay(name: &str, golden: &str, mut replay: impl FnMut(&Line) -> Option<String>) {
    let (mut compared, mut failures) = (0, Vec::new());
    for (number, text) in golden.lines().enumerate() {
        let (call, expected) = match text.split_once('=') {
            Some((call, expected)) => (call, Some(expected.trim())),
            None => (text, None),
        };
        let mut words = call.split_whitespace();
        let line = Line {
            name: words.next().unwrap(),
            args: words.collect(),
            expected: expected.unwrap_or_default().to_string(),
        };
        let actual = replay(&line);
        assert_eq!(
            actual.is_some(),
            expected.is_some(),
            "{name}:{}",
            number + 1
        );
        if let Some(actual) = actual {
            compared += 1;
            if actual != line.expected {
                let expected = &line.expected;
                let number = number + 1;
                failures.push(format!(
                    "{name}:{number}: {call}\n  java {expected}\n  rust {actual}"
                ));
            }
        }
    }
    let shown = failures[..failures
        .len()
        .min(std::env::var("SHOWN").map_or(5, |n| n.parse().unwrap()))]
        .join("\n");
    assert!(
        failures.is_empty(),
        "{} of {compared} differ:\n{shown}",
        failures.len()
    );
    assert!(compared > 0);
}

fn parse_f32(bits: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(bits, 16).unwrap())
}

fn parse_f64(bits: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(bits, 16).unwrap())
}

fn list(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').filter(|item| *item != "-")
}

fn join<T>(values: impl IntoIterator<Item = T>, format: impl Fn(T) -> String) -> String {
    let items: Vec<_> = values.into_iter().map(format).collect();
    if items.is_empty() {
        "-".into()
    } else {
        items.join(",")
    }
}

fn hex<T: LowerHex>(bits: T) -> String {
    format!("{bits:0width$x}", width = size_of::<T>() * 2)
}

fn bits32(value: f32) -> String {
    hex(value.to_bits())
}

fn bits64(value: f64) -> String {
    hex(value.to_bits())
}

/// `sin`, `cos`, `pow` and `exp` may differ in the last bit between platforms, so the filters that
/// use them only have to match exactly on the platform the golden files are recorded on.
const LIBM_TOLERANCE: f64 = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    0.0
} else {
    1e-6
};

/// The NaN sign and payload depend on the hardware; only NaN-ness is part of the contract.
fn same_sample(java: f32, rust: f32) -> bool {
    java.to_bits() == rust.to_bits()
        || java.is_nan() && rust.is_nan()
        || LIBM_TOLERANCE > 0.0
            && f64::from((java - rust).abs()) <= LIBM_TOLERANCE * f64::from(java.abs().max(1.0))
}

/// The recorded bits if `rust` is within the tolerance, otherwise the bits of `rust`.
fn near_bits64(java: &str, rust: f64, tolerance: f64) -> String {
    let recorded = parse_f64(java);
    let tolerance = tolerance * recorded.abs().max(1.0);
    if recorded.to_bits() == rust.to_bits() || (recorded - rust).abs() <= tolerance {
        java.into()
    } else {
        bits64(rust)
    }
}

/// [`near_bits64`] for each value of a list
fn near_bits64s(java: &str, rust: &[f64], tolerance: f64) -> String {
    let java = list(java).chain(std::iter::repeat("0"));
    join(java.zip(rust), |(java, &rust)| {
        near_bits64(java, rust, tolerance)
    })
}

/// Returns the recorded samples if they are the same apart from NaN bits.
fn samples(java: &str, rust: &[f32]) -> String {
    let java_samples: Vec<_> = list(java).map(parse_f32).collect();
    let same = java_samples.len() == rust.len()
        && java_samples
            .iter()
            .zip(rust)
            .all(|(&j, &r)| same_sample(j, r));
    if same {
        java.into()
    } else {
        join(rust, |&v| bits32(v))
    }
}

fn b(value: bool) -> u8 {
    value.into()
}

fn text(value: Option<&str>) -> &str {
    match value {
        None => "null",
        Some("") => "\"\"",
        Some(text) => text,
    }
}

/// `HiddenSudden` and `HIDDEN_SUDDEN` both become `HIDDENSUDDEN`.
fn java_name(value: impl Debug) -> String {
    format!("{value:?}").to_uppercase()
}

#[test]
fn enums_and_values() {
    replay("enums", include_str!("../golden/enums.txt"), |line| {
        Some(match line.name {
            "resolution" => {
                let r = Resolution::ALL[line.arg::<usize>(0)];
                let display = r.to_string().replace(' ', "_");
                format!("{} {} {} {display}", r.name(), r.width(), r.height())
            }
            "clear" => {
                let clear = ClearType::ALL[line.arg::<usize>(0)];
                let gauges = join(clear.gauge_types(), i32::to_string);
                format!("{clear:?} {} {gauges}", clear.id())
            }
            "clear_by_id" => format!("{:?}", ClearType::from_id(line.arg(0))),
            "clear_by_gauge" => ClearType::from_gauge(line.arg(0))
                .map_or("null".into(), |clear| format!("{clear:?}")),
            "replay_mode" => BmsPlayerMode::replay_mode(line.arg(0))
                .map_or("null".into(), |m| format!("{}:{}", java_name(m.mode), m.id)),
            "pattern_valid" => {
                let modify = line.flag(1).then(|| vec![1]);
                let section = line.f64(0);
                b(PatternModifyLog { section, modify }.validate()).to_string()
            }
            "pattern_default" => {
                let mut log = PatternModifyLog::default();
                format!("{} {}", bits64(log.section), b(log.validate()))
            }
            "player_information" => PlayerInformation::default().sync_revision.to_string(),
            "player_data" => {
                let [
                    date,
                    playcount,
                    clear,
                    epg,
                    lpg,
                    egr,
                    lgr,
                    egd,
                    lgd,
                    ebd,
                    lbd,
                    epr,
                    lpr,
                    ems,
                    lms,
                    playtime,
                    maxcombo,
                ] = line.array(0);
                let mut data = PlayerData {
                    date,
                    playcount,
                    clear,
                    epg,
                    lpg,
                    egr,
                    lgr,
                    egd,
                    lgd,
                    ebd,
                    lbd,
                    epr,
                    lpr,
                    ems,
                    lms,
                    playtime,
                    maxcombo,
                };
                let counts = join(-1..7, |judge| {
                    let (fast, slow) = (
                        data.judge_count(judge, true),
                        data.judge_count(judge, false),
                    );
                    format!("{},{fast},{slow}", data.total_judge_count(judge))
                });
                format!("{} {counts}", b(data.validate()))
            }
            "remove_invalid" => {
                let sections = line.args[0].trim_start_matches('[').split_terminator(';');
                let kept = remove_invalid_elements(sections.map(|section| {
                    (section != "x").then(|| PatternModifyLog {
                        section: section.parse().unwrap(),
                        modify: Some(vec![]),
                    })
                }));
                let kept: String = kept.iter().map(|log| format!("{};", log.section)).collect();
                format!("[{kept} [{kept}")
            }
            name => panic!("unknown line {name}"),
        })
    });
}

#[test]
fn audio() {
    let mut limiter = OutputLimiter::new(1);
    let mut eq = Equalizer::new(1);
    let mut channels = 1;
    let gains = |eq: &Equalizer| join(0..EqualizerSettings::BANDS, |i| bits64(eq.current_gain(i)));
    replay("audio", include_str!("../golden/audio.txt"), |line| {
        Some(match line.name {
            "effect_type" => {
                let value = EffectType::of(line.arg(0));
                format!("{} {}", java_name(value), value as i32)
            }
            "effect_target" => {
                let value = EffectTarget::of(line.arg(0));
                format!("{} {}", java_name(value), value as i32)
            }
            "audio_bus" => java_name(AudioBus::ALL[line.arg::<usize>(0)]),
            "band" => bits32(EqualizerSettings::band_frequency(line.arg(0))),
            "settings" => {
                let s = EqualizerSettings::new(line.flag(0), &line.f32s(1));
                let effective = bits32(s.effective_gain(1));
                format!("{} {} {effective}", join(s.gains(), bits32), b(s.is_flat()))
            }
            "limiter_new" => {
                channels = line.arg(0);
                limiter = OutputLimiter::new(channels);
                return None;
            }
            "limiter" => {
                let mut buf = line.f32s(2);
                limiter.process(&mut buf, line.arg(0), line.arg(1));
                let (java, java_state) = line.expected.split_once(' ').unwrap();
                let java_gain = java_state.split(' ').next().unwrap();
                let gain = near_bits64(java_gain, limiter.gain(), LIBM_TOLERANCE);
                format!("{} {gain} {}", samples(java, &buf), b(limiter.is_idle()))
            }
            "limiter_silence" => {
                let frames = line.arg(0);
                limiter.process(&mut vec![0.0; frames * channels], frames, line.arg(1));
                let java_gain = line.expected.split(' ').next().unwrap();
                let gain = near_bits64(java_gain, limiter.gain(), LIBM_TOLERANCE);
                format!("{gain} {}", b(limiter.is_idle()))
            }
            "eq_new" => {
                channels = line.arg(0);
                eq = Equalizer::new(channels);
                return None;
            }
            "eq_set" => {
                eq.set_settings(EqualizerSettings::new(line.flag(0), &line.f32s(1)));
                return None;
            }
            "eq" => {
                let mut buf = line.f32s(2);
                let changed = eq.process(&mut buf, line.arg(0), line.arg(1));
                let java = line.expected.split(' ').nth(1).unwrap();
                format!("{} {} {}", b(changed), samples(java, &buf), gains(&eq))
            }
            "eq_tail" => {
                let frames = line.arg(0);
                let mut buf = vec![0.0; frames * channels];
                let changed = eq.process(&mut buf, frames, line.arg(1));
                let java: Vec<_> = line.expected.split(' ').collect();
                let first = samples(java[1], &buf[..1]);
                let last = samples(java[2], &buf[buf.len() - 1..]);
                format!("{} {first} {last}", b(changed))
            }
            "eq_silence" => {
                let frames = line.arg(0);
                let changed = eq.process(&mut vec![0.0; frames * channels], frames, line.arg(1));
                format!("{} {}", b(changed), gains(&eq))
            }
            name => panic!("unknown line {name}"),
        })
    });
}

#[test]
fn mouse() {
    let mut position = MouseScratchPosition::default();
    let geometry = MouseScratchGeometry::default();
    let mut queue = MouseMotionQueue::new();
    let mut batch = Batch::new();
    let state = |p: &MouseScratchPosition| {
        format!("{},{},{},{}", p.dx(), p.dy(), p.delivered(), p.recenter())
    };
    replay("mouse", include_str!("../golden/mouse.txt"), |line| {
        Some(match line.name {
            "skin_xy" => {
                let (value, skin, window) = (line.arg(0), line.arg(1), line.arg(2));
                let x = coordinates::skin_x(value, skin, window);
                format!("{x} {}", coordinates::skin_y(value, skin, window))
            }
            "position" => {
                let (x, y, width, height) = (line.arg(2), line.arg(3), line.arg(4), line.arg(5));
                position.sample(line.flag(0), line.flag(1), x, y, width, height);
                state(&position)
            }
            "position_invalidate" => {
                position.invalidate();
                state(&position)
            }
            "geometry" => b(geometry.sample(WindowGeometry {
                handle: line.arg(0),
                fullscreen_monitor: line.arg(1),
                width: line.arg(2),
                height: line.arg(3),
                buffer_width: line.arg(4),
                buffer_height: line.arg(5),
                window_x: line.arg(6),
                window_y: line.arg(7),
                scale_x: line.f32(8),
                scale_y: line.f32(9),
                focused: line.flag(10),
                iconified: line.flag(11),
            }))
            .to_string(),
            "queue_sum" => {
                let (x, y) = queue.drain_sum();
                format!("{x} {y}")
            }
            "queue_drain" => {
                queue.drain(&mut batch);
                let (dx, dy) = (batch.dx(), batch.dy());
                format!("{} {}", join(dx, i32::to_string), join(dy, i32::to_string))
            }
            "queue_state" => {
                format!(
                    "{} {}",
                    b(queue.is_current(&batch)),
                    b(queue.is_overflowed())
                )
            }
            name => {
                match name {
                    "geometry_invalidate" => geometry.invalidate(),
                    "queue_new" => queue = MouseMotionQueue::with_capacity(line.arg(0)),
                    "queue_fill" => (1..=line.arg(0)).for_each(|i| queue.add(i, -i)),
                    "queue_add" => queue.add(line.arg(0), line.arg(1)),
                    "queue_clear" => queue.clear(),
                    _ => panic!("unknown line {name}"),
                }
                return None;
            }
        })
    });
}

#[test]
fn ir() {
    replay("ir", include_str!("../golden/ir.txt"), |line| {
        if line.name == "favorite" {
            return Some(b(IrFavoriteUpdate::new(line.arg(0), true).is_ok()).to_string());
        }
        let result = |result: Result<String, beatoraja::ir::InvalidReview>| {
            Some(result.unwrap_or_else(|error| error.to_string().replace(' ', "_")))
        };
        if line.name == "review_state" {
            return result(
                IrReviewState::new(line.args[0].trim_matches('"'), line.arg(1), line.arg(2)).map(
                    |s| {
                        let (sha256, mode) = (s.sha256(), s.ln_mode());
                        format!("{sha256}:{mode}:{}", s.favorite())
                    },
                ),
            );
        }
        if line.name == "review" {
            let review = IrReview::new(
                line.args[0].trim_matches('"'),
                line.optional(1, parse_f64),
                line.optional(2, |length| "c".repeat(length.parse().unwrap())),
                line.flag(3)
                    .then(|| IrFavoriteUpdate::new(4, true).unwrap()),
                line.optional(4, |mode| mode.parse().unwrap()),
            );
            return result(review.map(|review| review.sha256().to_string()));
        }
        let message = match line.args[0] {
            "null" => None,
            "\"\"" => Some(String::new()),
            message => Some(message.to_string()),
        };
        let response: Box<dyn IrResponse<i32>> = match line.name {
            "simple_ok" => Box::new(SimpleIrResponse::new(true, message, Some(5))),
            "simple_failed" => Box::new(SimpleIrResponse::new(false, message, None)),
            "submission" => Box::new(IrSubmissionResponse::unknown(message)),
            "review_unsupported" => Box::new(IrReview::unsupported()),
            "review_state_unsupported" => {
                let response = IrReviewState::unsupported();
                let message = response.message().map(str::to_string);
                assert!(response.data().is_none());
                Box::new(SimpleIrResponse::new(
                    response.is_succeeded(),
                    message,
                    None,
                ))
            }
            name => panic!("unknown line {name}"),
        };
        Some(format!(
            "{} {} {} {}",
            b(response.is_succeeded()),
            text(response.message()).replace(' ', "_"),
            response.data().map_or("null".into(), i32::to_string),
            b(response.is_outcome_unknown())
        ))
    });
}

#[test]
fn play() {
    let mut smoother = NotePositionSmoother::default();
    replay("play", include_str!("../golden/play.txt"), |line| {
        Some(match line.name {
            "visibility" => {
                let v = NoteVisibility::of(line.arg(0));
                let (origin, height) = (line.f32(1), line.f32(2));
                let (bottom, top) = (v.bottom(origin, height), v.top(origin, height));
                format!("{} {} {}", v.label(), bits32(bottom), bits32(top))
            }
            "pulsus" => {
                let rules = PulsusNoteRules::for_rank(line.args[0].parse().ok());
                let time = line.arg(1);
                format!("{} {}", rules.judge(time, false), rules.judge(time, true))
            }
            "smoother_reset" => {
                smoother.reset();
                return None;
            }
            "smoother" => smoother
                .sample(line.arg(0), line.arg(1), line.arg(2))
                .to_string(),
            "smoother_capped" => smoother
                .sample_capped(line.arg(0), line.arg(1), line.arg(2), line.arg(3))
                .to_string(),
            "position_offset" => bits64(NotePositionSmoother::position_offset(
                line.arg(0),
                line.arg(1),
                line.arg(2),
                line.arg(3),
                line.f64(4),
            )),
            name => panic!("unknown line {name}"),
        })
    });
}

#[test]
fn preview() {
    let time = Cell::new(0);
    let new_clock = || PreviewClock::new(|| time.get());
    let mut clock = new_clock();
    replay("preview", include_str!("../golden/preview.txt"), |line| {
        match line.name {
            "clock_new" => {
                clock = new_clock();
                return None;
            }
            name => {
                time.set(line.arg(0));
                match name {
                    "clock_pause" => clock.set_paused(line.flag(1)),
                    "clock_skip" => clock.skip(line.arg(1)),
                    _ => panic!("unknown line {name}"),
                }
            }
        }
        Some(format!("{} {}", clock.now(), b(clock.is_paused())))
    });
}

#[test]
fn skin() {
    let mut formatter = FloatFormatter::new(0, 0, false, 0);
    let digits = |digits: &[i32]| join(digits, i32::to_string);
    replay("skin", include_str!("../golden/skin.txt"), |line| {
        Some(match line.name {
            "formatter_new" => {
                formatter =
                    FloatFormatter::new(line.arg(0), line.arg(1), line.flag(2), line.arg(3));
                let f = &formatter;
                format!(
                    "{} {} {} {} {} {}",
                    f.integer_digits(),
                    f.fraction_digits(),
                    f.sign(),
                    f.zero_padding(),
                    f.len(),
                    digits(f.digits())
                )
            }
            "format" => digits(formatter.calculate(line.f64(0))),
            name => panic!("unknown line {name}"),
        })
    });
}

#[test]
fn song() {
    let mut review = SongReview::default();
    replay("song", include_str!("../golden/song.txt"), |line| {
        let level = |review: &SongReview| {
            let text = text(Some(review.level_review_text())).to_string();
            format!("{} {text}", bits64(review.level_review()))
        };
        Some(match line.name {
            "review_new" => format!(
                "{} {} {} {} {} {}",
                review.favorite(),
                review.hidden(),
                level(&review),
                text(review.sha256.as_deref()),
                text(review.tag.as_deref()),
                text(review.comment.as_deref())
            ),
            "review_level" => {
                review.set_level_review(line.f64(0));
                level(&review)
            }
            name => {
                match name {
                    "review_favorite" => review.set_favorite(line.arg(0)),
                    "review_hidden" => review.set_hidden(line.arg(0)),
                    _ => panic!("unknown line {name}"),
                }
                format!("{} {}", review.favorite(), review.hidden())
            }
        })
    });
}

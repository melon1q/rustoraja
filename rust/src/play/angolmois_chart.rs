use std::collections::HashSet;
use std::fmt;
use std::io;

use super::AngolmoisEngine;
use super::angolmois_engine::{BGA, BGM, BPM, ChartObject, END, HEAD, HIDDEN, MINE, NOTE, STOP};
use crate::bms::model::{BmsModel, NoteId, NoteKind};
use crate::java_text::{is_whitespace, parse_double, parse_int, parse_int_radix};

/// Why a chart cannot be played with the Angolmois rule.
#[derive(Debug)]
pub enum AngolmoisChartError {
    Unsupported(String),
    Io(io::Error),
}

impl fmt::Display for AngolmoisChartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(reason) => f.write_str(reason),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for AngolmoisChartError {}

impl From<io::Error> for AngolmoisChartError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

const LANES: usize = 8;

type Result<T> = std::result::Result<T, AngolmoisChartError>;

fn unsupported<T>(reason: impl Into<String>) -> Result<T> {
    Err(AngolmoisChartError::Unsupported(reason.into()))
}

fn integer(text: &str) -> Result<i32> {
    parse_int(text).map_or_else(|| not_a_number(text), Ok)
}

fn integer_radix(text: &str, radix: u32) -> Result<i32> {
    parse_int_radix(text, radix).map_or_else(
        || unsupported(format!("For input string: \"{text}\" under radix {radix}")),
        Ok,
    )
}

fn number(text: &str) -> Result<f64> {
    parse_double(text).map_or_else(|| not_a_number(text), Ok)
}

fn not_a_number<T>(text: &str) -> Result<T> {
    unsupported(match text {
        "" => "empty String".into(),
        _ => format!("For input string: \"{text}\""),
    })
}

/// An engine for the arranged chart, and the note behind each object given to the engine.
pub struct AngolmoisChart {
    pub engine: AngolmoisEngine,
    /// Indexed by [`ChartObject::source`]
    pub notes: Vec<Option<NoteId>>,
}

impl AngolmoisChart {
    /// Converts the arranged BMS lanes back from cumulative section lengths to C's measure positions.
    pub fn new(model: &BmsModel) -> Result<Self> {
        if model.base() != 36 {
            return unsupported("Angolmois requires base-36 BMS");
        }
        let source = SourceLines::read(model)?;
        let boundaries: Vec<_> = model
            .timelines
            .iter()
            .filter(|tl| tl.section_line)
            .collect();
        if boundaries.is_empty() {
            return unsupported("Missing BMS measure boundaries");
        }
        let lanes = model.mode().key();
        if lanes < LANES {
            return unsupported(format!("Index {lanes} out of bounds for length {lanes}"));
        }
        let mut objects = source.controls()?;
        let mut notes = vec![None; objects.len()];

        let mut measure = 0;
        for tl in &model.timelines {
            while boundaries
                .get(measure + 1)
                .is_some_and(|next| next.section() <= tl.section())
            {
                measure += 1;
            }
            let in_measure = tl.section() - boundaries[measure].section();
            let position = measure as f64 + in_measure / source.measure_length(measure)?;
            if !position.is_finite() || tl.bpm <= 0.0 || !tl.bpm.is_finite() {
                return unsupported("Invalid Angolmois timing");
            }
            for lane in 0..LANES {
                if let Some(hidden) = tl.hidden_note(lane) {
                    objects.push(ChartObject::new(position, lane, HIDDEN, 0.0));
                    notes.push(Some(hidden));
                }
                let Some(id) = tl.note(lane) else { continue };
                let (kind, value) = match &model.notes[id].kind {
                    NoteKind::Normal => (NOTE, 0.0),
                    NoteKind::Long(ln) if ln.pair.is_none() => {
                        return unsupported("Angolmois requires paired LN");
                    }
                    NoteKind::Long(ln) => (if ln.end { END } else { HEAD }, 0.0),
                    // Damage is in units of 1/512 of the gauge; -1 fails at once
                    NoteKind::Mine { damage } if *damage == 1295.0 => (MINE, -1.0),
                    NoteKind::Mine { damage } => (MINE, (damage * 512.0 / 200.0).trunc()),
                };
                if kind == MINE && (value == 0.0 || value > 512.0) {
                    continue;
                }
                objects.push(ChartObject::new(position, lane, kind, value));
                notes.push(Some(id));
            }
            // These objects also participate in C's global miss cursor, even though they are never scored.
            for _ in tl.background_notes() {
                objects.push(ChartObject::new(position, BGM, 0, 0.0));
                notes.push(None);
            }
        }
        let engine = AngolmoisEngine::new(&objects, model.bpm, &source.lengths, source.rank);
        Ok(Self { engine, notes })
    }
}

/// The commands of the chart file that apply with the selected random branches.
struct SourceLines {
    active: Vec<String>,
    lengths: Vec<f64>,
    rank: i32,
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{85}')
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r')
}

fn strip(text: &str) -> &str {
    text.trim_matches(is_whitespace)
}

/// Splits `#{measure}{channel}:{data}`.
fn channel_line(line: &str) -> Option<(usize, &str, &str)> {
    let (header, data) = line.split_at_checked(7)?;
    let digits = header.strip_prefix('#')?.strip_suffix(':')?;
    let (measure, channel) = digits.split_at_checked(3)?;
    let is_measure = measure.bytes().all(|c| c.is_ascii_digit());
    is_measure.then(|| (measure.parse().expect("three digits"), channel, strip(data)))
}

/// Splits `{name}{id} {value}`, where the id has two characters.
fn definition<'a>(line: &'a str, name: &str) -> Option<(usize, &'a str)> {
    let (id, value) = line.strip_prefix(name)?.split_at_checked(2)?;
    let is_id = id
        .bytes()
        .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase());
    (is_id && value.starts_with(is_space)).then(|| {
        (
            parse_int_radix(id, 36).expect("two digits") as usize,
            strip(value),
        )
    })
}

impl SourceLines {
    fn read(model: &BmsModel) -> Result<Self> {
        let is_bmson = |location: &str| location.to_lowercase().ends_with(".bmson");
        let info = model.chart_information.as_ref();
        let Some(info) = info.filter(|info| !info.source.location().is_some_and(is_bmson)) else {
            return unsupported("Angolmois requires a BMS source");
        };
        // All metadata read here is ASCII, irrespective of the title/artist encoding.
        let text: String = info.source.read()?.into_iter().map(char::from).collect();

        let mut lines = Self {
            active: Vec::new(),
            lengths: vec![1.0; 1000],
            rank: 2,
        };
        let mut selected = info.selected_randoms.iter().flatten();
        let mut random = Vec::new();
        let mut skip = Vec::new();
        for raw in text.split(is_line_break) {
            let line = strip(raw).to_uppercase();
            if !line.starts_with('#') {
                continue;
            }
            let (command, argument) = match line.split_once(is_space) {
                Some((command, argument)) => (command, Some(argument.trim_start_matches(is_space))),
                None => (line.as_str(), None),
            };
            match command {
                "#RANDOM" => match selected.next() {
                    Some(&branch) => random.push(branch),
                    None => return unsupported("Missing selected BMS random branch"),
                },
                "#IF" => {
                    let skips = match random.last() {
                        None => true,
                        Some(&branch) => match argument {
                            Some(argument) => branch != integer(argument)?,
                            None => return unsupported("Index 1 out of bounds for length 1"),
                        },
                    };
                    skip.push(skips);
                }
                "#ENDIF" => {
                    skip.pop();
                }
                "#ENDRANDOM" => {
                    random.pop();
                }
                // The shared decoder does not implement these branches. Do not pretend its notes match C's parser.
                "#ELSE" | "#ELSEIF" | "#SETRANDOM" => {
                    return unsupported(format!("Unsupported BMS branch for Angolmois: {command}"));
                }
                _ if skip.last() == Some(&true) => {}
                _ => {
                    if let ("#RANK", Some(rank)) = (command, argument) {
                        lines.rank = integer(rank)?;
                    }
                    if let Some((measure, "02", rate)) = channel_line(&line) {
                        let rate = number(rate)?;
                        lines.lengths[measure] = if rate > 0.001 { rate } else { 1.0 };
                    }
                    lines.active.push(line);
                }
            }
        }
        Ok(lines)
    }

    fn measure_length(&self, measure: usize) -> Result<f64> {
        match self.lengths.get(measure) {
            Some(&length) => Ok(length),
            None => unsupported(format!("Index {measure} out of bounds for length 1000")),
        }
    }

    /// The BGA, BPM and STOP objects.
    fn controls(&self) -> Result<Vec<ChartObject>> {
        let mut bpms = vec![0.0; 1296];
        let mut stops = vec![0.0; 1296];
        for line in &self.active {
            if let Some((id, bpm)) = definition(line, "#BPM") {
                bpms[id] = number(bpm)?;
            }
            if let Some((id, stop)) = definition(line, "#STOP") {
                stops[id] = f64::from(integer(stop)?) / 192.0;
            }
            if line.starts_with("#STP ") {
                return unsupported("Shared decoder does not preserve STP");
            }
        }
        const CHANNELS: [&str; 7] = ["03", "04", "06", "07", "08", "09", "0A"];
        let mut lines: Vec<_> = self
            .active
            .iter()
            .filter_map(|line| channel_line(line))
            .filter(|(_, channel, _)| CHANNELS.contains(channel))
            .collect();
        lines.sort_by_key(|&(measure, channel, _)| (measure, channel));

        let mut objects = Vec::new();
        let mut poor_at_zero = false;
        let mut bpm_positions = HashSet::new();
        for (measure, channel, data) in lines {
            let data: Vec<_> = data
                .split(is_space)
                .next()
                .unwrap_or_default()
                .chars()
                .collect();
            for (i, id) in data.as_chunks::<2>().0.iter().enumerate() {
                let text: String = id.iter().collect();
                let id = integer_radix(&text, 36)?;
                if id == 0 {
                    continue;
                }
                let position = measure as f64 + (i * 2) as f64 / data.len() as f64;
                let layer = match channel {
                    "04" => Some(0),
                    "06" => Some(3),
                    "07" => Some(1),
                    "0A" => Some(2),
                    _ => None,
                };
                if let Some(layer) = layer {
                    objects.push(ChartObject::new(position, BGA, layer, 0.0));
                    poor_at_zero |= channel == "06" && position == 0.0;
                    continue;
                }
                let defined = |values: &[f64]| match values.get(id as usize) {
                    Some(&value) => Ok(value),
                    None => unsupported(format!("Index {id} out of bounds for length 1296")),
                };
                let (lane, kind, value) = match channel {
                    "03" => (BPM, 0, integer_radix(&text, 16)?.into()),
                    "08" => (BPM, 1, defined(&bpms)?),
                    _ => (STOP, 0, defined(&stops)?),
                };
                if value <= 0.0 || !value.is_finite() {
                    return unsupported("Invalid Angolmois control");
                }
                // C sanitization keeps the first BPM of the lowest type. Channel 03 sorts before 08.
                if lane == STOP || bpm_positions.insert(position.to_bits()) {
                    objects.push(ChartObject::new(position, lane, kind, value));
                }
            }
        }
        if !poor_at_zero {
            objects.push(ChartObject::new(0.0, BGA, 3, 0.0));
        }
        Ok(objects)
    }
}

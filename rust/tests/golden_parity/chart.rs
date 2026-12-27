use std::fs;
use std::path::Path;

use beatoraja::bms::model::bms_model_utils::{self as utils, Side, TotalNotesType};
use beatoraja::bms::model::{
    BmsDecoder, BmsModel, BmsonDecoder, ByteArrayChartSource, ChartDecoder, ChartInformation,
    Encoding, Mode,
};

use crate::chart_dump::{self, hash};
use crate::{Line, b, bits64, join, replay};

const ENCODINGS: [Encoding; 8] = [
    Encoding::Ms932,
    Encoding::EucKr,
    Encoding::Ms949,
    Encoding::Utf8,
    Encoding::Utf16Be,
    Encoding::Utf16Le,
    Encoding::Utf32Be,
    Encoding::Utf32Le,
];

fn unhex(text: &str) -> Vec<u8> {
    let digit = |c: u8| char::from(c).to_digit(16).unwrap() as u8;
    text.as_bytes()
        .as_chunks()
        .0
        .iter()
        .map(|&[high, low]| digit(high) << 4 | digit(low))
        .collect()
}

#[test]
fn chart() {
    replay("chart", include_str!("../golden/chart.txt"), |line| {
        Some(match line.name {
            "mode" => {
                let mode = Mode::ALL[line.arg::<usize>(0)];
                assert_eq!(Mode::from_hint(mode.hint()), Some(mode));
                let (name, id, hint) = (mode.name(), mode.id(), mode.hint());
                let scratches = join(mode.scratch_key(), usize::to_string);
                format!(
                    "{name} {id} {hint} {} {} {scratches}",
                    mode.player(),
                    mode.key()
                )
            }
            "decode" => {
                let encoding = ENCODINGS.iter().find(|e| e.name() == line.args[0]).unwrap();
                let first = line.arg(1);
                let text: String = (0..=255)
                    .map(|second| encoding.decode_to_string(&[first, second, b'a', first]))
                    .collect();
                hash(&text)
            }
            "detect" => {
                let bytes = match line.args[0] {
                    "-" => vec![],
                    bytes => unhex(bytes),
                };
                Encoding::detect(&bytes).name().into()
            }
            "file" => {
                let repository = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
                let data = fs::read(repository.join(line.args[0])).unwrap();
                decode(line, data)
            }
            _ => decode(line, unhex(line.args[0])),
        })
    });
}

fn decode(line: &Line, data: Vec<u8>) -> String {
    let source = ByteArrayChartSource::new(Some(line.args[1].into()), data);
    let randoms = line.optional(3, |_| line.list(3));
    let info = ChartInformation::new(source, line.arg(2), randoms);
    let mut decoder: Box<dyn ChartDecoder> = match line.name {
        "bmson" => Box::new(BmsonDecoder::new()),
        _ => Box::new(BmsDecoder::new()),
    };
    let model = decoder.decode(&info);
    let log = chart_dump::log(decoder.decode_log());
    let Some(mut model) = model else {
        // Failures in the JSON parser and `#RANDOM` without a selected value have other messages.
        return if line.expected == "invalid" {
            "invalid".into()
        } else {
            hash(&log)
        };
    };
    let (start, end, margin) = (line.arg(4), line.arg(5), line.arg(7));
    let totals = TotalNotesType::ALL.into_iter().flat_map(|note_type| {
        [Side::Both, Side::Player1, Side::Player2]
            .map(|side| utils::total_notes_in(&model, start, end, note_type, side))
    });
    let mut result = [
        hash(&chart_dump::header(&model)),
        hash(&chart_dump::timelines(&model)),
        hash(&log),
        hash(&model.to_chart_string()),
        hash(&lanes(&model)),
        join(totals, |total| total.to_string()),
        model.total_notes().to_string(),
        model.last_time().to_string(),
        model.last_note_time().to_string(),
        bits64(model.min_bpm()),
        bits64(model.max_bpm()),
        bits64(utils::max_notes_per_time(&model, 1000)),
        bits64(utils::average_notes_per_time(&model, start, end)),
        format!(
            "{}{}{}",
            b(model.contains_long_note()),
            b(model.contains_undefined_long_note()),
            b(model.contains_mine_note())
        ),
    ]
    .to_vec();
    utils::change_frequency(&mut model, line.f32(6));
    result.push(hash(&chart_dump::timelines(&model)));
    let mut delayed = decoder.decode(&info).unwrap();
    result.push(utils::set_start_note_time(&mut delayed, margin).to_string());
    result.push(hash(&chart_dump::timelines(&delayed)));
    result.join(" ")
}

fn lanes(model: &BmsModel) -> String {
    let marks = [0, 700, 3000, 1500, 100_000, 10];
    let time = |time: Option<i64>| time.map_or(" x".into(), |time| format!(" {time}"));
    let mut text = String::new();
    for mut lane in model.lanes() {
        let note = |id| time(Option::map(id, |id| model.notes[id].micro_time));
        text += &format!("{} {}", lane.notes().len(), lane.hiddens().len());
        for mark in marks {
            lane.mark(mark);
            for _ in 0..2 {
                text += &note(lane.next_note());
                text += &note(lane.next_hidden());
            }
            lane.reset();
            text += &note(lane.next_note());
        }
        text.push('\n');
    }
    let timeline = |index| {
        time(Option::map(index, |i: usize| {
            model.timelines[i].micro_time()
        }))
    };
    let mut events = model.event_lane();
    text += &format!(
        "{} {} ",
        events.sections().len(),
        events.bpm_changes().len()
    );
    text += &events.stops().len().to_string();
    for mark in marks {
        events.mark(mark);
        for _ in 0..2 {
            text += &timeline(events.next_section());
            text += &timeline(events.next_bpm());
            text += &timeline(events.next_stop());
        }
        events.reset();
        text += &timeline(events.next_bpm());
    }
    text
}

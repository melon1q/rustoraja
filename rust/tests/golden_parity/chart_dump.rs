//! The text of `parity/java/bms/player/beatoraja/ChartDump.java`

use std::collections::BTreeMap;
use std::fmt::Write;

use beatoraja::bms::model::{BmsModel, DecodeLog, LongNoteType, NoteId, NoteKind};

/// With the environment variable `DUMP=directory` the text is also written to a file named after
/// the hash, to compare it with the text of the Java side.
pub fn hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let name = format!("{hash:016x}");
    if let Some(directory) = std::env::var_os("DUMP") {
        std::fs::write(std::path::Path::new(&directory).join(&name), text).unwrap();
    }
    name
}

pub fn bits(value: f64) -> String {
    let value = if value.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        value.to_bits()
    };
    format!("{value:016x}")
}

pub fn log(logs: &[DecodeLog]) -> String {
    logs.iter().fold(String::new(), |mut text, log| {
        let state = format!("{:?}", log.state).to_uppercase();
        _ = writeln!(text, "{state} {}", log.message);
        text
    })
}

pub fn header(m: &BmsModel) -> String {
    let rank = |rank: Option<i32>| rank.map_or("null".into(), |rank| rank.to_string());
    let mut text = format!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
        m.mode().name(),
        m.player,
        bits(m.bpm),
        m.difficulty,
        m.judgerank,
        m.judgerank_type as i32,
        rank(m.judge_type.bms_rank),
        rank(m.judge_type.bms_defex_rank),
        rank(m.judge_type.bmson_judge_rank),
        bits(m.total),
        m.total_type as i32,
        m.volwav,
        m.base(),
        m.lnmode as i32,
        m.lnobj,
        m.lntype(),
        m.random().map_or("null".into(), |r| format!("{r:?}")),
    );
    for line in [
        &m.title,
        &m.subtitle,
        &m.genre,
        &m.artist,
        &m.subartist,
        &m.banner,
        &m.stagefile,
        &m.backbmp,
        &m.preview,
        &m.playlevel,
        &m.md5,
        &m.sha256,
        m.path().unwrap_or_default(),
        &m.full_title(),
        &m.full_artist(),
    ] {
        text += line;
        text.push('\n');
    }
    for wav in &m.wav_list {
        _ = writeln!(text, "W {wav}");
    }
    for bga in &m.bga_list {
        _ = writeln!(text, "B {bga}");
    }
    for (name, value) in m.values.iter().collect::<BTreeMap<_, _>>() {
        _ = writeln!(text, "V {name}={value}");
    }
    text
}

pub fn timelines(m: &BmsModel) -> String {
    let mut text = String::new();
    for tl in &m.timelines {
        _ = write!(
            text,
            "{} {} {} {} {} {} {}{} {} {}",
            bits(tl.section()),
            tl.micro_time(),
            tl.micro_stop,
            bits(tl.bpm),
            bits(tl.scroll),
            bits(tl.speed),
            u8::from(tl.has_speed_object()),
            u8::from(tl.section_line),
            tl.bga,
            tl.layer
        );
        for layer in &tl.event_layer {
            let event = layer.event;
            _ = write!(text, " E{}:{}", event.event_type as i32, event.interval);
            for sequence in &layer.sequence {
                text += " S";
                for s in sequence {
                    let id = s.id.map_or("end".into(), |id| id.to_string());
                    _ = write!(text, "{}:{id},", s.time);
                }
            }
        }
        for &id in tl.lane_notes() {
            text += " |";
            note(&mut text, m, id);
        }
        for lane in 0..tl.lane_count() {
            text += " h";
            note(&mut text, m, tl.hidden_note(lane));
        }
        for &id in tl.background_notes() {
            text += " b";
            note(&mut text, m, Some(id));
        }
        text.push('\n');
    }
    text
}

fn note(text: &mut String, m: &BmsModel, id: Option<NoteId>) {
    let Some(n) = id.map(|id| &m.notes[id]) else {
        text.push('-');
        return;
    };
    _ = write!(
        text,
        "{}:{}:{}:{}:{}:{}:{}",
        n.wav,
        bits(n.section),
        n.micro_time,
        n.micro_start_time,
        n.micro_duration,
        n.state,
        n.micro_play_time
    );
    match n.kind {
        NoteKind::Normal => text.push('N'),
        NoteKind::Mine { damage } => *text += &format!("M{}", bits(damage)),
        NoteKind::Long(ln) => {
            let edge = if ln.end { 'e' } else { 's' };
            let note_type: LongNoteType = ln.note_type;
            let pair = ln.pair.map(|pair| &m.notes[pair]);
            let pair = pair.map_or("none".into(), |p| format!("{}/{}", p.micro_time, p.wav));
            _ = write!(text, "L{}{edge}{pair}", note_type as i32);
        }
    }
    for &layered in &n.layered_notes {
        text.push('{');
        note(text, m, Some(layered));
        text.push('}');
    }
}

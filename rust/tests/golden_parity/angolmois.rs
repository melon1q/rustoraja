use std::fmt::Write;

use beatoraja::play::AngolmoisEngine;
use beatoraja::play::angolmois_engine::{ChartObject, Judgement, Listener};

use super::{b, bits64, join, replay};

/// Writes down the calls in the recorded format.
struct Calls(String);

impl Listener for Calls {
    fn judge(&mut self, judgement: Judgement) {
        let Judgement {
            score: _,
            object,
            grade,
            signed_ms,
            frame_us,
            vanish,
        } = judgement;
        let (source, signed, vanish) = (object.source, bits64(signed_ms), b(vanish));
        write!(self.0, "j,{source},{grade},{signed},{frame_us},{vanish};").unwrap();
    }

    fn release(&mut self, object: &ChartObject) {
        write!(self.0, "r,{};", object.source).unwrap();
    }

    fn sound(&mut self, object: &ChartObject) {
        write!(self.0, "s,{};", object.source).unwrap();
    }
}

#[test]
fn angolmois() {
    let mut engine = AngolmoisEngine::new(&[], 120.0, &[], 2);
    replay(
        "angolmois",
        include_str!("../golden/angolmois.txt"),
        |line| {
            Some(match line.name {
                "engine_new" => {
                    let objects: Vec<_> = line
                        .f64s(0)
                        .into_iter()
                        .zip(line.list(1))
                        .zip(line.list(2))
                        .zip(line.f64s(3))
                        .map(|(((position, lane), kind), value)| {
                            ChartObject::new(position, lane, kind, value)
                        })
                        .collect();
                    engine =
                        AngolmoisEngine::new(&objects, line.f64(4), &line.f64s(5), line.arg(6));
                    let maxima = join(engine.progress_maxima(), i32::to_string);
                    let (notes, max_score) = (engine.notes(), engine.max_score());
                    format!("{notes} {max_score} {maxima} {}", engine.origin_delay_us())
                }
                "offer" => match engine.offer(line.arg(0), line.flag(1), line.arg(2)) {
                    Ok(()) => "ok".into(),
                    Err(error) => error.to_string().replace(' ', "_"),
                },
                "advance" => {
                    let mut calls = Calls("[".into());
                    engine.advance(line.arg(0), &mut calls).unwrap();
                    format!(
                        "{} {} {} {} {} {} {} {} {} {} {}",
                        engine.score(),
                        engine.gauge(),
                        engine.combo(),
                        engine.max_combo(),
                        engine.passed(),
                        b(engine.is_failed()),
                        join(engine.counts(), i32::to_string),
                        b(engine.is_settled()),
                        engine.next_frame_us(),
                        engine.processed_us(),
                        calls.0
                    )
                }
                name => panic!("unknown line {name}"),
            })
        },
    );
}

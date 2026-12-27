use beatoraja::play::JudgeProperty;
use beatoraja::play::judge_property::{
    JudgeRank, JudgeWindow, JudgeWindowRule, MissCondition, NoteType,
};

use super::{b, join, replay};

#[test]
fn judge() {
    let flags = |flags: &[bool]| join(flags, |&flag| b(flag).to_string());
    replay("judge", include_str!("../golden/judge.txt"), |line| {
        let property = JudgeProperty::ALL[line.arg::<usize>(0) % JudgeProperty::ALL.len()];
        let note_type = |index| NoteType::ALL[line.arg::<usize>(index)];
        let windows = |rank| {
            let windows = property.judge_window(note_type(3), rank, line.array(2));
            join(windows.as_flattened(), i64::to_string)
        };
        let window = JudgeWindow::new(property, JudgeRank::Uniform(75), [50, 80, 100]);
        Some(match line.name {
            "property" => format!(
                "{} {} {} {} {} {} {}",
                property.long_note_margin(),
                property.long_scratch_margin(),
                flags(&property.combo()),
                b(property.miss() == MissCondition::Always),
                flags(&property.judge_vanish()),
                b(property.window_rule() == JudgeWindowRule::Pms),
                flags(&property.window_rule().fix_judge())
            ),
            "uniform" => windows(JudgeRank::Uniform(line.arg(1))),
            "ranks" => windows(JudgeRank::PerJudge(line.array(1))),
            "millis" => {
                let rank = JudgeRank::Uniform(line.arg(1));
                let millis = NoteType::ALL.map(|note_type| {
                    let windows = property.judge_window_millis(note_type, rank, line.array(2));
                    join(windows.as_flattened(), i32::to_string)
                });
                millis.join(" ")
            }
            "time" => {
                let (note_type, judge) = (note_type(1), line.arg(2));
                let [late, early] = [false, true].map(|early| window.time(note_type, judge, early));
                format!("{late} {early} {}", b(window.has_window(note_type, judge)))
            }
            "judge" => window.judge(note_type(1), line.arg(2)).to_string(),
            "rule" => {
                let rule = [JudgeWindowRule::Normal, JudgeWindowRule::Pms][line.arg::<usize>(0)];
                join(rule.judge_rank()[line.arg::<usize>(1)], |rate| {
                    rate.to_string()
                })
            }
            name => panic!("unknown line {name}"),
        })
    });
}

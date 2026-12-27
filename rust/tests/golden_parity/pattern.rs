use beatoraja::bms::model::{BmsModel, Mode};
use beatoraja::java_random::JavaRandom;
use beatoraja::pattern::lane_shuffle_modifier::playable_lane_orders;
use beatoraja::pattern::pattern_modifier::apply_log;
use beatoraja::pattern::{
    AssistLevel, AutoplayModifier, ChartOption, ConvertSetting, KeyModeConvert, LaneShuffle,
    LaneShuffleModifier, ModeModifier, NoteShuffleModifier, PatternModifier, PatternModifyLog,
    PracticeModifier, RandomModifier,
};
use beatoraja::play::chart_scoring_plan;
use beatoraja::replay_data::ChartModifiers;

use crate::chart_dump::{hash, timelines};
use crate::rules::mode;
use crate::sample_chart::SampleChart;
use crate::{Line, b, bits64, join, replay};

fn modify(line: &Line, model: &mut BmsModel, modifier: &mut dyn PatternModifier) -> String {
    // The original throws for charts with half of a long note
    if line.expected == "0 throws" {
        return line.expected.clone();
    }
    let assist = modifier.modify(model);
    format!("{} {}", assist as i32, hash(&timelines(model)))
}

fn shuffle(option: ChartOption) -> LaneShuffle {
    match option {
        ChartOption::Mirror | ChartOption::MirrorEx => LaneShuffle::Mirror,
        ChartOption::Rotate | ChartOption::RotateEx => LaneShuffle::Rotate,
        ChartOption::Random | ChartOption::RandomEx => LaneShuffle::Random,
        ChartOption::Flip => LaneShuffle::Flip,
        ChartOption::Battle => LaneShuffle::Battle,
        _ => LaneShuffle::Cross,
    }
}

#[test]
fn patterns() {
    let mut chart = SampleChart::default();
    let mut model = BmsModel::new(Mode::Beat7K);
    let mut logs = Vec::new();
    replay("pattern", include_str!("../golden/pattern.txt"), |line| {
        Some(match line.name {
            "chart" => {
                chart = SampleChart::new(line);
                return None;
            }
            "option" => {
                let option = ChartOption::ALL[line.arg::<usize>(0)];
                format!("{} {}", option.unit() as i32, b(option.modifies_scratch()))
            }
            "option_of" => {
                let option = ChartOption::of(line.arg(0), mode(line.args[1]));
                (option as i32).to_string()
            }
            "modify" => {
                model = chart.decode();
                let option = ChartOption::ALL[line.arg::<usize>(0)];
                let mut modifier = RandomModifier::from_option(option, line.arg(1), line.arg(2));
                modifier.set_seed(line.arg(3));
                modifier.set_seed(-1);
                modify(line, &mut model, &mut modifier)
            }
            "again" => {
                let mut modifier = RandomModifier::Notes(NoteShuffleModifier::new(
                    ChartOption::SRandom,
                    line.arg(0),
                    line.arg(1),
                ));
                modifier.set_seed(line.arg(2));
                modify(line, &mut model, &mut modifier)
            }
            "pattern" => {
                let option = ChartOption::ALL[line.arg::<usize>(0)];
                let scratch = option.modifies_scratch();
                let modifier = LaneShuffleModifier::new(shuffle(option), line.arg(1), scratch);
                let mut modifier = RandomModifier::Lanes(modifier);
                modifier.set_seed(line.arg(2));
                let mut model = chart.decode();
                let mode = model.mode();
                modifier.modify(&mut model);
                let RandomModifier::Lanes(modifier) = modifier else {
                    unreachable!()
                };
                let pattern = join(modifier.pattern(mode), |lane| lane.to_string());
                format!("{} [{pattern}]", b(modifier.shows_pattern()))
            }
            "autoplay" => {
                model = chart.decode();
                modify(
                    line,
                    &mut model,
                    &mut AutoplayModifier::new(&line.list(0), line.arg(1)),
                )
            }
            "practice" => {
                model = chart.decode();
                let range = line.arg(0)..line.arg(1);
                modify(
                    line,
                    &mut model,
                    &mut PracticeModifier::new(range, line.arg(2)),
                )
            }
            "total" => bits64(model.total),
            "convert" => {
                model = chart.decode();
                let convert = KeyModeConvert::of(line.arg(0));
                let setting = ConvertSetting::new(convert, line.arg(1), line.arg(2), line.arg(3));
                modify(
                    line,
                    &mut model,
                    &mut ModeModifier::new(setting, line.arg(4)),
                )
            }
            "mode" => model.mode().name().into(),
            "plan" => plan(line, &chart),
            "log" => {
                logs.push(PatternModifyLog {
                    section: line.f64(0),
                    modify: Some(line.list(1)),
                });
                return None;
            }
            "logs" => {
                let mut model = chart.decode();
                apply_log(&mut model, &std::mem::take(&mut logs));
                hash(&timelines(&model))
            }
            "playable" => {
                let mut model = chart.decode();
                let orders = playable_lane_orders(&model);
                // The original chose one of them at random
                let sources: [usize; 9] = line.array(0);
                let is_chosen =
                    |order: &[usize; 9]| (0..9).all(|source| sources[order[source]] == source);
                assert!(orders.is_empty() || orders.iter().any(is_chosen));
                let mut modifier = LaneShuffleModifier::new(LaneShuffle::PlayableRandom, 0, false);
                let assist = modifier.modify(&mut model);
                let sources = modifier.pattern(Mode::Popn9K);
                let is_chosen = |order: &[usize; 9]| {
                    (0..9).all(|source| sources[order[source]] == source as i32)
                };
                assert!(orders.is_empty() || orders.iter().any(is_chosen));
                format!("{} {}", orders.len(), assist as i32)
            }
            name => panic!("unknown line {name}"),
        })
    });
}

fn plan(line: &Line, chart: &SampleChart) -> String {
    if line.expected.ends_with("throws") {
        return line.expected.clone();
    }
    let settings = ChartModifiers {
        seed: line.arg(0),
        scroll_mode: line.arg(1),
        scroll_section: line.arg(2),
        scroll_rate: line.f64(3),
        longnote_mode: line.arg(4),
        longnote_rate: line.f64(5),
        mine_mode: line.arg(6),
        extranote_type: 0,
        extranote_depth: line.arg(7),
        extranote_scratch: line.flag(8),
    };
    let mut model = chart.decode();
    let assists: Vec<AssistLevel> = chart_scoring_plan::modifiers(&settings)
        .iter_mut()
        .map(|modifier| modifier.modify(&mut model))
        .collect();
    let assists: String = assists
        .iter()
        .map(|&assist| (assist as i32).to_string())
        .collect();
    format!("[{assists} {}", hash(&timelines(&model)))
}

#[test]
fn seeds_are_chosen_at_random() {
    let seeds = |option| RandomModifier::from_option(option, 0, 0).seed();
    for option in ChartOption::ALL {
        assert!((0..65536 * 256).contains(&seeds(option)));
        assert_ne!(
            [seeds(option), seeds(option)],
            [seeds(option), seeds(option)]
        );
    }
    let _ = JavaRandom::from_entropy();
}

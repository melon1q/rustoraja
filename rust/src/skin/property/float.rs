use super::{
    CLEARED, Entry, FULL_COMBO, FloatProperty, IR_CLEAR_RATES, Writer, clear_count, entry,
    finished_ranking, hispeed_play_config, rival_score,
};
use crate::audio::{effect_control, equalizer_control};
use crate::main_state::{StateMut, StateRef};
use crate::skin::skin_property::{SLIDER_PRACTICE_POSITION, TIMER_PLAY};
use crate::song::SongInformation;
use crate::{ClearType, MainStateType, ScoreData};
use std::rc::Rc;

type Value = Option<f32>;

/// グラフとスライダーの割合(0.0 - 1.0)
pub fn rate_by_id(id: i32) -> Option<FloatProperty> {
    find(RATES, |entry| entry.id == id)
}

pub fn rate_by_name(name: &str) -> Option<FloatProperty> {
    find(RATES, |entry| entry.name == name)
}

pub fn rate_writer_by_id(id: i32) -> Option<Writer<f32>> {
    writer(WRITERS.iter().find(|writer| writer.id == id)?)
}

pub fn rate_writer_by_name(name: &str) -> Option<Writer<f32>> {
    let id = RATES.iter().find(|entry| entry.name == name)?.id;
    rate_writer_by_id(id)
}

/// 数字として表示する値
pub fn by_id(id: i32) -> Option<FloatProperty> {
    ir_clear_rate(|(other, _)| other == id)
        .or_else(|| find(VALUES, |entry| entry.id == id))
        .or_else(|| rate_by_id(id))
}

pub fn by_name(name: &str) -> Option<FloatProperty> {
    // 旧来の名前の綴りが違っている
    let name = match name {
        "timing_stddev" => "timign_stddev",
        name => name,
    };
    ir_clear_rate(|(_, other)| other == name)
        .or_else(|| find(VALUES, |entry| entry.name == name))
        .or_else(|| rate_by_name(name))
}

fn find(
    entries: &[Entry<Value>],
    matches: impl Fn(&Entry<Value>) -> bool,
) -> Option<FloatProperty> {
    entries
        .iter()
        .find(|entry| matches(entry))
        .map(Entry::property)
}

fn ir_clear_rate(matches: impl Fn((i32, &str)) -> bool) -> Option<FloatProperty> {
    let index = IR_CLEAR_RATES.iter().position(|&entry| matches(entry))?;
    let clear = [ClearType::ALL[index]];
    Some(Rc::new(move |state| clear_rate(state, &clear)))
}

fn clear_rate(state: StateRef, clears: &[ClearType]) -> Value {
    let ranking = finished_ranking(state)?;
    let total = ranking.total_player();
    (total > 0).then(|| clear_count(ranking, clears) as f32 / total as f32)
}

fn music_progress(state: StateRef, _: i32) -> Value {
    let progress = state.screen.play().and_then(|play| {
        let elapsed = state.main.timer.elapsed(TIMER_PLAY)?;
        Some((elapsed as f32 / play.playtime() as f32).min(1.0))
    });
    Some(progress.unwrap_or(0.0))
}

/// リフトで縮んだレーンの中の、レーンカバーの位置
fn lane_cover(state: StateRef, side: i32) -> Value {
    let config = state
        .play_parts()
        .map(|parts| &parts.lane(side as usize).config);
    let cover = config
        .filter(|config| config.enablelanecover)
        .map(|config| {
            if config.enablelift {
                config.lanecover * (1.0 - config.lift)
            } else {
                config.lanecover
            }
        });
    Some(cover.unwrap_or(0.0))
}

fn equalizer(state: StateRef, band: i32) -> Value {
    let gain = state.main.config.audio.equalizer_gain(band as usize);
    Some(equalizer_control::gain_to_rate(gain))
}

/// `index` は効果の番号と、二つある値のどちらか
fn effect(state: StateRef, index: i32) -> Value {
    let index = index as usize;
    let param = state.main.config.audio.effect_param(index / 2, index % 2);
    Some(effect_control::param_to_rate(param))
}

/// レベルを、モードごとの最大のレベルで割った値。`difficulty` が 0 以上なら、その難易度だけ
fn level(state: StateRef, difficulty: i32) -> Value {
    Some(selected_level(state, difficulty).unwrap_or(0.0))
}

fn selected_level(state: StateRef, difficulty: i32) -> Value {
    let song = state.screen.select()?.selected_bar()?.song()?.song();
    if difficulty >= 0 && song.difficulty != difficulty {
        return None;
    }
    let maximum = match song.mode {
        5 | 10 => 9,
        7 | 14 => 12,
        9 => 50,
        25 | 50 => 10,
        _ => return None,
    };
    Some(song.level as f32 / maximum as f32)
}

const EX_SCORE: i32 = -1;
const MAX_COMBO: i32 = -2;

/// ノーツ数に対する割合。`value` は判定の番号か [`EX_SCORE`]、[`MAX_COMBO`]
fn score_rate(state: StateRef, value: i32) -> Value {
    Some(selected_score_rate(state, value).unwrap_or(0.0))
}

fn selected_score_rate(state: StateRef, value: i32) -> Value {
    let get = |score: &ScoreData| match value {
        EX_SCORE => score.rule_score(),
        MAX_COMBO => score.maxcombo,
        judge => score.judge_count(judge as usize),
    } as f32;
    let is_ex_score = value == EX_SCORE;
    let Some(select) = state.screen.select() else {
        let score = match state.screen.result() {
            Some(result) => result.display_score()?,
            None if state.kind() == MainStateType::Play => state.screen.score_data()?,
            None => return None,
        };
        let divisor = if is_ex_score { 2.0 } else { 1.0 };
        return (score.notes > 0).then(|| get(score) / score.notes as f32 / divisor);
    };
    let bar = select.selected_bar()?;
    let score = bar.score()?;
    let notes = if bar.song().is_some() {
        score.notes
    } else {
        let songs = bar.grade()?.songs().iter();
        songs
            .map(|song| Some(song.as_ref()?.notes))
            .sum::<Option<i32>>()?
    };
    let maximum = match is_ex_score {
        true if score.native_max_score >= 0 => score.rule_max_score(),
        true => notes * 2,
        false => notes,
    };
    (maximum > 0).then(|| get(&score) / maximum as f32)
}

fn target_rate(state: StateRef, _: i32) -> Value {
    let rate = state.score().rival().rate;
    Some(if state.is_target_available() {
        rate
    } else {
        0.0
    })
}

fn load_progress(state: StateRef, _: i32) -> Value {
    Some(state.main.resource.bms.progress())
}

const RATES: &[Entry<Value>] = &[
    entry(1, "musicselect_position", 0, |state, _| {
        Some(
            state
                .screen
                .select()
                .map_or(0.0, |select| select.selected_position()),
        )
    }),
    entry(4, "lanecover", 0, lane_cover),
    entry(5, "lanecover2", 1, lane_cover),
    entry(6, "music_progress", 0, music_progress),
    entry(7, "skinselect_position", 0, |state, _| {
        let screen = state.screen.skin_config();
        Some(screen.map_or(0.0, |screen| screen.skin_select_position()))
    }),
    entry(8, "ranking_position", 0, |state, _| {
        if let Some(select) = state.screen.select() {
            return Some(select.ranking_position());
        }
        let result = state.screen.result();
        Some(result.map_or(0.0, |result| result.ranking_position()))
    }),
    entry(10, "equalizer0", 0, equalizer),
    entry(11, "equalizer1", 1, equalizer),
    entry(12, "equalizer2", 2, equalizer),
    entry(13, "equalizer3", 3, equalizer),
    entry(14, "equalizer4", 4, equalizer),
    entry(15, "equalizer5", 5, equalizer),
    entry(16, "equalizer6", 6, equalizer),
    entry(17, "mastervolume", 0, |state, _| {
        Some(state.main.config.audio.systemvolume)
    }),
    entry(18, "keyvolume", 0, |state, _| {
        Some(state.main.config.audio.keyvolume)
    }),
    entry(19, "bgmvolume", 0, |state, _| {
        Some(state.main.config.audio.bgvolume)
    }),
    entry(20, "effect0_param0", 0, effect),
    entry(21, "effect0_param1", 1, effect),
    entry(22, "effect1_param0", 2, effect),
    entry(23, "effect1_param1", 3, effect),
    entry(24, "effect2_param0", 4, effect),
    entry(25, "effect2_param1", 5, effect),
    entry(
        SLIDER_PRACTICE_POSITION,
        "practice_position",
        0,
        |state, _| {
            let play = state.screen.play();
            Some(play.map_or(0.0, |play| play.practice().item_scroll_position()))
        },
    ),
    entry(101, "music_progress_bar", 0, music_progress),
    entry(102, "load_progress", 0, load_progress),
    entry(103, "level", -1, level),
    entry(105, "level_beginner", 1, level),
    entry(106, "level_normal", 2, level),
    entry(107, "level_hyper", 3, level),
    entry(108, "level_another", 4, level),
    entry(109, "level_insane", 5, level),
    entry(110, "scorerate", 0, |state, _| Some(state.score().rate())),
    entry(111, "scorerate_final", 0, |state, _| {
        Some(state.score().now_rate())
    }),
    entry(112, "bestscorerate_now", 0, |state, _| {
        Some(state.score().best().now_rate)
    }),
    entry(113, "bestscorerate", 0, |state, _| {
        Some(state.score().best().rate)
    }),
    entry(114, "targetscorerate_now", 0, |state, _| {
        let rate = state.score().rival().now_rate;
        Some(if state.is_target_available() {
            rate
        } else {
            0.0
        })
    }),
    entry(115, "targetscorerate", 0, target_rate),
    entry(140, "rate_pgreat", 0, score_rate),
    entry(141, "rate_great", 1, score_rate),
    entry(142, "rate_good", 2, score_rate),
    entry(143, "rate_bad", 3, score_rate),
    entry(144, "rate_poor", 4, score_rate),
    entry(145, "rate_maxcombo", MAX_COMBO, score_rate),
    entry(147, "rate_exscore", EX_SCORE, score_rate),
];

/// スライダーで変えられる値
struct WriterEntry {
    id: i32,
    param: i32,
    set: fn(&mut StateMut, i32, f32),
}

const fn writer_entry(id: i32, param: i32, set: fn(&mut StateMut, i32, f32)) -> WriterEntry {
    WriterEntry { id, param, set }
}

fn writer(entry: &WriterEntry) -> Option<Writer<f32>> {
    let (set, param) = (entry.set, entry.param);
    Some(Rc::new(move |state, value| set(state, param, value)))
}

fn set_equalizer(state: &mut StateMut, band: i32, rate: f32) {
    let main = &mut *state.main;
    let gain = equalizer_control::rate_to_gain(rate);
    equalizer_control::set_gain(
        &mut main.config.audio,
        Some(&*main.audio),
        band as usize,
        gain,
    );
}

fn set_effect(state: &mut StateMut, index: i32, rate: f32) {
    let (main, index) = (&mut *state.main, index as usize);
    let param = effect_control::rate_to_param(rate);
    effect_control::set_param(
        &mut main.config.audio,
        Some(&*main.audio),
        index / 2,
        index % 2,
        param,
    );
}

const WRITERS: &[WriterEntry] = &[
    writer_entry(1, 0, |state, _, position| {
        if let Some(select) = state.screen.select_mut() {
            select.move_to_position(state.main, position);
        }
    }),
    writer_entry(7, 0, |state, _, position| {
        if let Some(screen) = state.screen.skin_config_mut() {
            screen.set_skin_select_position(position);
        }
    }),
    writer_entry(8, 0, |state, _, position| {
        if let Some(select) = state.screen.select_mut() {
            select.set_ranking_position(position);
        } else if let Some(result) = state.screen.result_mut() {
            result.set_ranking_position(position);
        }
    }),
    writer_entry(10, 0, set_equalizer),
    writer_entry(11, 1, set_equalizer),
    writer_entry(12, 2, set_equalizer),
    writer_entry(13, 3, set_equalizer),
    writer_entry(14, 4, set_equalizer),
    writer_entry(15, 5, set_equalizer),
    writer_entry(16, 6, set_equalizer),
    writer_entry(17, 0, |state, _, volume| {
        state.main.config.audio.systemvolume = volume
    }),
    writer_entry(18, 0, |state, _, volume| {
        state.main.config.audio.keyvolume = volume
    }),
    writer_entry(19, 0, |state, _, volume| {
        state.main.config.audio.bgvolume = volume
    }),
    writer_entry(20, 0, set_effect),
    writer_entry(21, 1, set_effect),
    writer_entry(22, 2, set_effect),
    writer_entry(23, 3, set_effect),
    writer_entry(24, 4, set_effect),
    writer_entry(25, 5, set_effect),
    writer_entry(SLIDER_PRACTICE_POSITION, 0, |state, _, position| {
        if let Some(play) = state.screen.play_mut() {
            play.practice_mut().set_item_scroll_position(position);
        }
    }),
];

fn total_rate(state: StateRef, _: i32) -> Value {
    state.screen.score_data()?;
    Some(state.score().rate())
}

fn judge_rate(score: Option<&ScoreData>, judge: i32) -> Value {
    let score = score.filter(|score| score.notes > 0)?;
    Some(score.judge_count(judge as usize) as f32 / score.notes as f32)
}

fn player_judge_rate(state: StateRef, judge: i32) -> Value {
    judge_rate(state.screen.score_data(), judge)
}

fn rival_judge_rate(state: StateRef, judge: i32) -> Value {
    judge_rate(rival_score(state), judge)
}

fn information(state: StateRef, get: fn(&SongInformation) -> f64) -> Value {
    Some(get(state.song()?.information()?) as f32)
}

const VALUES: &[Entry<Value>] = &[
    entry(1102, "score_rate", 0, |state, _| {
        state.screen.score_data()?;
        Some(state.score().now_rate())
    }),
    entry(1115, "total_rate", 0, total_rate),
    entry(155, "score_rate2", 0, total_rate),
    entry(372, "duration_average", 0, |state, _| {
        let duration = state.screen.result()?.average_duration();
        Some(duration.map_or(0.0, |duration| duration as f32 / 1000.0))
    }),
    entry(374, "timing_average", 0, |state, _| {
        Some(state.screen.result()?.timing_distribution().average())
    }),
    entry(376, "timign_stddev", 0, |state, _| {
        let distribution = state.screen.result()?.timing_distribution();
        Some(distribution.standard_deviation())
    }),
    entry(85, "perfect_rate", 0, player_judge_rate),
    entry(86, "great_rate", 1, player_judge_rate),
    entry(87, "good_rate", 2, player_judge_rate),
    entry(88, "bad_rate", 3, player_judge_rate),
    entry(89, "poor_rate", 4, player_judge_rate),
    entry(285, "rival_perfect_rate", 0, rival_judge_rate),
    entry(286, "rival_great_rate", 1, rival_judge_rate),
    entry(287, "rival_good_rate", 2, rival_judge_rate),
    entry(288, "rival_bad_rate", 3, rival_judge_rate),
    entry(289, "rival_poor_rate", 4, rival_judge_rate),
    entry(183, "best_rate", 0, |state, _| {
        Some(state.score().best().rate)
    }),
    entry(122, "rival_rate", 0, target_rate),
    entry(135, "target_rate", 0, target_rate),
    entry(157, "target_rate2", 0, target_rate),
    entry(310, "hispeed", 0, |state, _| {
        Some(hispeed_play_config(state)?.hispeed)
    }),
    entry(1107, "groovegauge_1p", 0, |state, _| {
        if let Some(parts) = state.play_parts() {
            return Some(parts.gauge(0).value());
        }
        Some(state.screen.result()?.display_gauge_value(state.main))
    }),
    entry(367, "chart_averagedensity", 0, |state, _| {
        information(state, |info| info.density)
    }),
    entry(362, "chart_enddensity", 0, |state, _| {
        information(state, |info| info.enddensity)
    }),
    entry(360, "chart_peakdensity", 0, |state, _| {
        information(state, |info| info.peakdensity)
    }),
    entry(368, "chart_totalgauge", 0, |state, _| {
        information(state, |info| info.total)
    }),
    entry(165, "loading_progress", 0, load_progress),
    entry(227, "ir_totalclearrate", 0, |state, _| {
        clear_rate(state, &CLEARED)
    }),
    entry(229, "ir_totalfullcomborate", 0, |state, _| {
        clear_rate(state, &FULL_COMBO)
    }),
];

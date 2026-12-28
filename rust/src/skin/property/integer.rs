use std::rc::Rc;

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};

use super::{
    CLEARED, Entry, FULL_COMBO, IR_CLEAR_RATES, IntegerProperty, clear_count, entry,
    finished_ranking, hispeed_play_config, numbered, numbered_id, play_config, ranked_score,
    rival_score, song_play_config,
};
use crate::ir::ranking_data::PlayerType;
use crate::main_state::StateRef;
use crate::pattern::{
    ChartOption, KeyModeConvert, key_mode_convert, key_mode_convert::ConvertSetting,
};
use crate::score_data_property;
use crate::skin::skin_property::*;
use crate::skin::skin_property_mapper;
use crate::song::resource_check::ResourceType;
use crate::song::{SongData, SongInformation, resource_check_task};
use crate::{ClearType, MainStateType, ReplayData, ScoreData};

type Value = Option<i32>;

const ID_LENGTH: i32 = 65536;

/// 数字として表示する値
pub fn by_id(id: i32) -> Option<IntegerProperty> {
    if !(0..ID_LENGTH).contains(&id) {
        return None;
    }
    pattern_by_id(VALUE_PATTERNS, id)
        .or_else(|| computed(id))
        .or_else(|| find(VALUES, |entry| entry.id == id))
}

pub fn by_name(name: &str) -> Option<IntegerProperty> {
    // 旧来の名前の綴りが違っている
    let name = match name {
        "timing_stddev_afterdot" => "timing_atddev_afterdot",
        name => name,
    };
    pattern_by_name(VALUE_PATTERNS, name).or_else(|| find(VALUES, |entry| entry.name == name))
}

/// 画像を選ぶ番号
pub fn image_index_by_id(id: i32) -> Option<IntegerProperty> {
    if !(0..ID_LENGTH).contains(&id) {
        return None;
    }
    if let Some(skin) = skin_property_mapper::skin_select_type(id) {
        return Some(Rc::new(move |state| {
            Some(i32::from(state.screen.skin_config()?.skin_type() == skin))
        }));
    }
    if is_lr2_image_index_id(id) {
        return Some(Rc::new(move |state| {
            Some(state.screen.key_config()?.lr2_image_index(id))
        }));
    }
    if (VALUE_JUDGE_1P_SCRATCH..=VALUE_JUDGE_2P_KEY9).contains(&id)
        || (VALUE_JUDGE_1P_KEY10..=VALUE_JUDGE_2P_KEY99).contains(&id)
    {
        return Some(Rc::new(move |state| {
            let judge = state.play_parts().and_then(|parts| parts.judge.laser(id));
            Some(judge.unwrap_or(0))
        }));
    }
    pattern_by_id(INDEX_PATTERNS, id).or_else(|| find(INDICES, |entry| entry.id == id))
}

pub fn image_index_by_name(name: &str) -> Option<IntegerProperty> {
    pattern_by_name(INDEX_PATTERNS, name).or_else(|| find(INDICES, |entry| entry.name == name))
}

/// LR2 のキーコンフィグ画面のボタンの状態か
fn is_lr2_image_index_id(id: i32) -> bool {
    [
        BUTTON_KEYCONFIG_1P_KEY1..=BUTTON_KEYCONFIG_1P_SELECT,
        BUTTON_KEYCONFIG_2P_KEY1..=BUTTON_KEYCONFIG_2P_SELECT,
        BUTTON_KEYCONFIG_CURSOR_7KEY..=BUTTON_KEYCONFIG_MODE,
        BUTTON_KEYCONFIG_SLOT1..=BUTTON_KEYCONFIG_SLOT8,
    ]
    .iter()
    .any(|ids| ids.contains(&id))
}

fn find(
    entries: &[Entry<Value>],
    matches: impl Fn(&Entry<Value>) -> bool,
) -> Option<IntegerProperty> {
    entries
        .iter()
        .find(|entry| matches(entry))
        .map(Entry::property)
}

/// 番号の付いた値
struct Pattern {
    ids: Ids,
    names: Names,
    get: fn(StateRef, i32) -> Value,
}

enum Ids {
    /// 最初の番号と数
    From(i32, usize),
    List(&'static [i32]),
}

enum Names {
    /// `prefix1` から始まる
    Numbered(&'static str),
    /// 並びと末尾
    List(&'static [&'static str], &'static str),
}

impl Pattern {
    fn count(&self) -> usize {
        match self.ids {
            Ids::From(_, count) => count,
            Ids::List(ids) => ids.len(),
        }
    }

    fn property(&self, index: usize) -> IntegerProperty {
        let (get, index) = (self.get, index as i32);
        Rc::new(move |state| get(state, index))
    }
}

fn pattern_by_id(patterns: &[Pattern], id: i32) -> Option<IntegerProperty> {
    patterns.iter().find_map(|pattern| {
        let index = match pattern.ids {
            Ids::From(first, count) => numbered_id(id, first, count),
            Ids::List(ids) => ids.iter().position(|&other| other == id),
        };
        Some(pattern.property(index?))
    })
}

fn pattern_by_name(patterns: &[Pattern], name: &str) -> Option<IntegerProperty> {
    patterns.iter().find_map(|pattern| {
        let index = match pattern.names {
            Names::Numbered(prefix) => {
                let index = numbered(name, prefix, "", pattern.count())?;
                (name == format!("{prefix}{}", index + 1)).then_some(index)
            }
            Names::List(names, suffix) => {
                let name = name.strip_suffix(suffix)?;
                names.iter().position(|&other| other == name)
            }
        };
        Some(pattern.property(index?))
    })
}

const IR_CLEAR_NAMES: &[&str] = &[
    "ir_player_noplay",
    "ir_player_failed",
    "ir_player_assist",
    "ir_player_lightassist",
    "ir_player_easy",
    "ir_player_normal",
    "ir_player_hard",
    "ir_player_exhard",
    "ir_player_fullcombo",
    "ir_player_perfect",
    "ir_player_max",
];

const IR_CLEAR_RATE_IDS: [i32; 11] = {
    let mut ids = [0; 11];
    let mut index = 0;
    while index < ids.len() {
        ids[index] = IR_CLEAR_RATES[index].0;
        index += 1;
    }
    ids
};

const VALUE_PATTERNS: &[Pattern] = &[
    Pattern {
        ids: Ids::From(380, 10),
        names: Names::Numbered("ranking_exscore"),
        get: |state, index| Some(ranked_score(state, index as usize)?.score.exscore()),
    },
    Pattern {
        ids: Ids::From(390, 10),
        names: Names::Numbered("ranking_index"),
        get: |state, index| Some(ranked_score(state, index as usize)?.ranking),
    },
    Pattern {
        ids: Ids::List(&[202, 210, 204, 206, 212, 214, 216, 208, 218, 222, 224]),
        names: Names::List(IR_CLEAR_NAMES, ""),
        get: |state, index| Some(finished_ranking(state)?.clear_count(clear_type(index))),
    },
    Pattern {
        ids: Ids::List(&IR_CLEAR_RATE_IDS),
        names: Names::List(IR_CLEAR_NAMES, "_rate"),
        get: |state, index| ir_clear_permille(state, &[clear_type(index)], 100),
    },
    Pattern {
        ids: Ids::List(&[230, 234, 231, 232, 235, 236, 237, 233, 238, 239, 240]),
        names: Names::List(IR_CLEAR_NAMES, "_rate_afterdot"),
        get: |state, index| Some(ir_clear_permille(state, &[clear_type(index)], 1000)? % 10),
    },
    Pattern {
        ids: Ids::From(320, 11),
        names: Names::List(
            &[
                "folder_noplay",
                "folder_failed",
                "folder_assist",
                "folder_lightassist",
                "folder_easy",
                "folder_normal",
                "folder_hard",
                "folder_exhard",
                "folder_fullcombo",
                "folder_prefect",
                "folder_max",
            ],
            "",
        ),
        get: |state, index| Some(folder_lamps(state)?[index as usize]),
    },
];

const INDEX_PATTERNS: &[Pattern] = &[
    Pattern {
        ids: Ids::From(380, 10),
        names: Names::Numbered("playertype_ranking"),
        get: |state, index| {
            state.ranking()?;
            let score = ranked_score(state, index as usize);
            Some(
                match score.map_or(PlayerType::None, |score| score.player_type) {
                    PlayerType::None => 0,
                    PlayerType::You => 1,
                    PlayerType::Rival => 2,
                },
            )
        },
    },
    Pattern {
        ids: Ids::From(390, 10),
        names: Names::Numbered("cleartype_ranking"),
        get: |state, index| Some(ranked_score(state, index as usize)?.score.clear.id()),
    },
];

fn clear_type(index: i32) -> ClearType {
    ClearType::ALL[index as usize]
}

/// `unit` を全員としたときの、クリアした人の割合
fn ir_clear_permille(state: StateRef, clears: &[ClearType], unit: i32) -> Value {
    let ranking = finished_ranking(state)?;
    let total = i32::try_from(ranking.total_player()).ok()?;
    clear_count(ranking, clears)
        .wrapping_mul(unit)
        .checked_div(total)
}

/// 番号から計算する値
fn computed(id: i32) -> Option<IntegerProperty> {
    let index = |first: i32| (id - first) as usize;
    let property: IntegerProperty = match id {
        NUMBER_DURATION_LANECOVER_ON..=NUMBER_MAXBPM_DURATION_GREEN_LANECOVER_OFF => {
            let offset = id - NUMBER_DURATION_LANECOVER_ON;
            Rc::new(move |state| Some(lane_cover_duration(state, offset)))
        }
        NUMBER_PERFECT2..=NUMBER_POOR2 => {
            let judge = index(NUMBER_PERFECT2);
            Rc::new(move |state| Some(state.screen.score_data()?.judge_count(judge)))
        }
        NUMBER_PERFECT_RATE..=NUMBER_POOR_RATE => {
            let judge = index(NUMBER_PERFECT_RATE);
            Rc::new(move |state| judge_rate(state.screen.score_data()?, judge))
        }
        NUMBER_PERFECT..=NUMBER_POOR => {
            let judge = index(NUMBER_PERFECT);
            Rc::new(move |state| Some(judge_total(state, &[judge])))
        }
        NUMBER_EARLY_PERFECT..=NUMBER_LATE_POOR => {
            let index = index(NUMBER_EARLY_PERFECT);
            Rc::new(move |state| Some(state.screen.judge_count(index / 2, index % 2 == 0)))
        }
        NUMBER_RIVAL_PERFECT..=NUMBER_RIVAL_POOR => {
            let judge = index(NUMBER_RIVAL_PERFECT);
            Rc::new(move |state| Some(rival_score(state)?.judge_count(judge)))
        }
        NUMBER_RIVAL_PERFECT_RATE..=NUMBER_RIVAL_POOR_RATE => {
            let judge = index(NUMBER_RIVAL_PERFECT_RATE);
            Rc::new(move |state| judge_rate(rival_score(state)?, judge))
        }
        _ => return None,
    };
    Some(property)
}

fn judge_rate(score: &ScoreData, judge: usize) -> Value {
    (score.notes > 0).then(|| score.judge_count(judge).wrapping_mul(100) / score.notes)
}

/// 指定した判定の、早押しと遅押しの合計
fn judge_total(state: StateRef, judges: &[usize]) -> i32 {
    let count =
        |judge| state.screen.judge_count(judge, true) + state.screen.judge_count(judge, false);
    judges.iter().map(|&judge| count(judge)).sum()
}

/// ノーツの表示時間。`offset` は BPM の種類、レーンカバーの有無、緑数字かの組み合わせ
fn lane_cover_duration(state: StateRef, offset: i32) -> i32 {
    let Some(parts) = state.play_parts() else {
        return 0;
    };
    let lane = parts.lane(0);
    let bpm = match offset / 4 {
        0 => lane.now_bpm,
        1 => lane.main_bpm(),
        2 => lane.min_bpm(),
        3 => lane.max_bpm(),
        _ => 0.0,
    };
    let cover = if offset % 4 < 2 {
        1.0 - lane.config.lanecover
    } else {
        1.0
    };
    let green = if offset % 2 == 1 { 0.6 } else { 1.0 };
    let duration = 240000.0 / bpm / f64::from(lane.config.hispeed) * f64::from(cover) * green;
    crate::java_math::round_half_up(duration) as i32
}

fn song(state: StateRef, get: impl FnOnce(&SongData) -> i32) -> Value {
    state.song().map(get)
}

fn information(state: StateRef, get: impl FnOnce(&SongInformation) -> i32) -> Value {
    state.song()?.information().map(get)
}

/// 小数点以下 2 桁
fn hundredths(value: f64) -> i32 {
    (value * 100.0) as i32 % 100
}

fn target(state: StateRef, value: impl FnOnce() -> i32) -> Value {
    state.is_target_available().then(value)
}

/// BATTLE の 2P のスコア
fn battle_score(state: StateRef<'_>) -> Option<&ScoreData> {
    if state.kind() == MainStateType::Play {
        let judge = state.play_parts()?.judge;
        return judge.is_battle().then(|| judge.score(1));
    }
    state.screen.result()?;
    let resource = &state.main.resource;
    let is_battle = resource
        .replay
        .as_ref()
        .is_some_and(key_mode_convert::is_battle);
    resource.target_score.as_ref().filter(|_| is_battle)
}

fn folder_lamps(state: StateRef) -> Option<[i32; 11]> {
    let bar = state.screen.select()?.selected_bar()?;
    Some(bar.directory()?.lamps())
}

/// 曲がある画面のスコア。選曲画面では選択中のバーのスコア
fn last_play_date(state: StateRef) -> Option<i64> {
    let date = match state.screen.select() {
        Some(select) => select.selected_bar()?.score()?.date,
        None => state.screen.score_data()?.date,
    };
    (date > 0).then_some(date)
}

fn date_field(date: &DateTime<Local>, field: i32) -> i32 {
    match field {
        0 => date.year(),
        1 => date.month() as i32,
        2 => date.day() as i32,
        3 => date.hour() as i32,
        4 => date.minute() as i32,
        _ => date.second() as i32,
    }
}

fn last_play_field(state: StateRef, field: i32) -> Value {
    let date = Local.timestamp_opt(last_play_date(state)?, 0).earliest()?;
    Some(date_field(&date, field))
}

fn current_time(state: StateRef, field: i32) -> Value {
    Some(date_field(&state.main.local_time()?, field))
}

/// リソースのうち見つかった割合。`is_afterdot` なら小数点以下
fn resource_rate(state: StateRef, is_sound: bool, is_afterdot: bool) -> Value {
    let song = state.song().filter(|song| song.is_resource_checked())?;
    let is_missing = if is_sound {
        song.has_missing_sound()
    } else {
        song.has_missing_bga()
    };
    let permille = if is_missing {
        let check = resource_check_task::details(song, state.main.database())?;
        if is_sound {
            check.sound_rate_permille()
        } else {
            check.bga_rate_permille()
        }
    } else {
        1000
    };
    Some(if is_afterdot {
        permille % 10
    } else {
        permille / 10
    })
}

fn missing_files(state: StateRef, _: i32) -> Value {
    let song = state.song().filter(|song| song.is_resource_checked())?;
    if song.content & SongData::CONTENT_MISSING_RESOURCE == 0 {
        return Some(0);
    }
    let check = resource_check_task::details(song, state.main.database())?;
    let is_counted = |kind| matches!(kind, ResourceType::Wav | ResourceType::Bmp);
    let missing = check.missing.iter();
    Some(missing.filter(|file| is_counted(file.kind)).count() as i32)
}

fn play_level(state: StateRef, _: i32) -> Value {
    song(state, |song| song.level)
}

fn total_notes(state: StateRef, _: i32) -> Value {
    if let Some(result) = state.music_result() {
        return result.total_notes;
    }
    if let Some(parts) = state.play_parts() {
        return Some(parts.judge.score(0).notes);
    }
    let resource = &state.main.resource;
    if let Some(select) = state.screen.select() {
        let info = select.scoring_info(state.main).map(|info| info.notes);
        let score = || state.screen.score_data().map(|score| score.notes);
        if let Some(notes) = info.or_else(score) {
            return Some(notes);
        }
    }
    if state.kind() == MainStateType::CourseResult {
        let models = resource.course_models.as_ref()?;
        let notes = |model: &Option<std::sync::Arc<_>>| {
            let model: &crate::bms::model::BmsModel = model.as_deref()?;
            Some(model.total_notes() as i32)
        };
        return models.iter().map(notes).sum();
    }
    if let Some(song) = state.song() {
        return Some(song.notes);
    }
    let course = resource.course.as_ref()?;
    let songs = course.songs.iter();
    songs.map(|song| Some(song.as_ref()?.notes)).sum()
}

/// `form` 0: 整数部、1: 小数部、2: LR2 の 100 倍した値
fn hispeed(state: StateRef, form: i32) -> Value {
    let hispeed = hispeed_play_config(state)?.hispeed;
    Some(match form {
        0 => hispeed as i32,
        1 => (hispeed * 100.0) as i32 % 100,
        _ => (hispeed * 100.0) as i32,
    })
}

fn duration_2p(state: StateRef) -> Value {
    if let Some(parts) = state.play_parts() {
        return Some(parts.lane(1).current_duration());
    }
    let select = state.screen.select()?;
    Some(select.play_config(&state.main.player, 1)?.duration)
}

fn duration(state: StateRef) -> Value {
    if let Some(select) = state.screen.select() {
        return Some(select.play_config(&state.main.player, 0)?.duration);
    }
    if let Some(parts) = state.play_parts() {
        return Some(parts.lane(0).current_duration());
    }
    let mode = state.song()?.mode;
    Some(
        song_play_config(&state.main.player, mode)
            .playconfig
            .duration,
    )
}

fn score(state: StateRef, _: i32) -> Value {
    if let Some(result) = state.screen.result() {
        return Some(result.display_score()?.rule_score());
    }
    state.screen.score_data()?;
    Some(state.score().exscore())
}

fn high_score(state: StateRef, _: i32) -> Value {
    Some(match state.screen.result() {
        Some(result) => result.display_old_score().rule_score(),
        None => state.score().best().score,
    })
}

fn max_combo(state: StateRef, _: i32) -> Value {
    if state.kind() == MainStateType::MusicSelect {
        return Some(state.screen.score_data()?.maxcombo);
    }
    if let Some(parts) = state.play_parts() {
        return Some(parts.judge.score(0).maxcombo);
    }
    Some(state.screen.result()?.display_score()?.maxcombo)
}

fn miss_count(state: StateRef, _: i32) -> Value {
    if state.kind() == MainStateType::MusicSelect {
        return Some(state.screen.score_data()?.minbp);
    }
    Some(state.screen.result()?.display_score()?.minbp)
}

fn select_score(state: StateRef<'_>) -> Option<&ScoreData> {
    state.screen.select()?;
    state.screen.score_data()
}

fn gauge(state: StateRef, _: i32) -> Value {
    if let Some(parts) = state.play_parts() {
        return Some(parts.gauge(0).value() as i32);
    }
    Some(state.screen.result()?.display_gauge_value(state.main) as i32)
}

/// 0 でない値を 0 と表示しない
fn gauge_afterdot(state: StateRef, _: i32) -> Value {
    if let Some(parts) = state.play_parts() {
        let value = parts.gauge(0).value();
        return Some(if value > 0.0 && f64::from(value) < 0.1 {
            1
        } else {
            (value * 10.0) as i32 % 10
        });
    }
    let value = state.screen.result()?.display_gauge_value(state.main) * 10.0;
    Some(if value > 0.0 && value < 1.0 {
        1
    } else {
        value as i32 % 10
    })
}

fn battle_gauge(state: StateRef, _: i32) -> Value {
    if let Some(parts) = state.play_parts().filter(|parts| parts.judge.is_battle()) {
        return Some(parts.gauge(1).value() as i32);
    }
    state.screen.result()?;
    Some(state.main.resource.battle_groove_gauge.as_ref()?.value() as i32)
}

/// `part` 0: 整数部、1: 小数部
fn percent(rate: f32, part: i32) -> i32 {
    let (percent, afterdot) = score_data_property::percent(rate);
    if part == 0 { percent } else { afterdot }
}

fn now_rate(state: StateRef, part: i32) -> Value {
    state.screen.score_data()?;
    Some(percent(state.score().now_rate(), part))
}

fn total_rate(state: StateRef, part: i32) -> Value {
    state.screen.score_data()?;
    Some(percent(state.score().rate(), part))
}

fn target_score(state: StateRef, _: i32) -> Value {
    target(state, || state.score().rival().score)
}

fn target_rate(state: StateRef, part: i32) -> Value {
    target(state, || percent(state.score().rival().rate, part))
}

fn diff_rival(state: StateRef, _: i32) -> Value {
    let score = state.score();
    target(state, || {
        score.exscore().wrapping_sub(score.rival().now_score)
    })
}

fn diff_high_score(state: StateRef, _: i32) -> Value {
    let score = state.score();
    Some(score.exscore().wrapping_sub(score.best().now_score))
}

fn target_miss_count(state: StateRef, _: i32) -> Value {
    let miss_count = state.screen.result()?.display_old_score().minbp;
    (miss_count != i32::MAX).then_some(miss_count)
}

fn target_max_combo(state: StateRef, _: i32) -> Value {
    let combo = state.screen.result()?.display_old_score().maxcombo;
    (combo > 0).then_some(combo)
}

fn ir_total_player(state: StateRef, _: i32) -> Value {
    if state.screen.select().is_some() {
        return Some(finished_ranking(state)?.total_player() as i32);
    }
    let result = state
        .screen
        .result()
        .filter(|result| !result.is_offline())?;
    Some(result.ranking().map_or(0, |ranking| ranking.total_player()) as i32)
}

fn elapsed_play_ms(state: StateRef) -> i32 {
    state.main.timer.elapsed(TIMER_PLAY).unwrap_or(0) as i32
}

fn time_left_ms(state: StateRef) -> Value {
    let left = state.screen.play()?.playtime();
    let left = left.wrapping_sub(elapsed_play_ms(state)).wrapping_add(1000);
    Some(left.max(0))
}

/// 平均の緑数字(マイクロ秒)
fn average_duration(state: StateRef) -> Option<i64> {
    state.screen.result()?.average_duration()
}

fn timing_average(state: StateRef) -> Option<f32> {
    Some(state.screen.result()?.timing_distribution().average())
}

fn timing_deviation(state: StateRef) -> Option<f32> {
    let distribution = state.screen.result()?.timing_distribution();
    Some(distribution.standard_deviation())
}

fn split_judge_timing(state: StateRef, region: i32) -> Value {
    let judge = state.play_parts()?.judge;
    let judgement = judge.split_judgement(region as usize % 3, region >= 3)?;
    Some(judgement.timing_ms)
}

const VALUES: &[Entry<Value>] = &[
    entry(NUMBER_HISPEED_LR2, "hispeed_lr2", 2, hispeed),
    entry(NUMBER_HISPEED_LR2_2P, "hispeed_lr2_2p", 1, |state, side| {
        if let Some(parts) = state.play_parts() {
            return Some((parts.lane(1).config.hispeed * 100.0) as i32);
        }
        let config = state
            .screen
            .select()?
            .play_config(&state.main.player, side as usize)?;
        Some((config.hispeed * 100.0) as i32)
    }),
    entry(12, "notesdisplaytiming", 0, |state, _| {
        Some(state.main.player.judgetiming)
    }),
    entry(
        NUMBER_LANECOVER_LR2_2P,
        "lanecover_lr2_2p",
        1,
        |state, side| {
            Some((state.play_parts()?.lane(side as usize).config.lanecover * 1000.0) as i32)
        },
    ),
    entry(NUMBER_DURATION_2P, "duration2p", 0, |state, _| {
        duration_2p(state)
    }),
    entry(NUMBER_LANECOVER1, "lanecover1", 0, |state, _| {
        Some((state.play_parts()?.lane(0).config.lanecover * 1000.0) as i32)
    }),
    entry(NUMBER_LIFT1, "lift1", 0, |state, _| {
        Some((state.play_parts()?.lane(0).config.lift * 1000.0) as i32)
    }),
    entry(NUMBER_HIDDEN1, "hidden1", 0, |state, _| {
        Some((state.play_parts()?.lane(0).config.hidden * 1000.0) as i32)
    }),
    entry(NUMBER_LANECOVER2, "lanecover2", 1, |state, side| {
        let config = &state.play_parts()?.lane(side as usize).config;
        let cover = (1.0 - f64::from(config.lift)) * f64::from(config.lanecover);
        Some((cover * 1000.0) as i32)
    }),
    entry(17, "playtime_total_hour", 0, |state, _| {
        Some((state.main.resource.player_data.playtime / 3600) as i32)
    }),
    entry(18, "playtime_total_minute", 0, |state, _| {
        Some((state.main.resource.player_data.playtime / 60) as i32 % 60)
    }),
    entry(19, "playtime_totla_saecond", 0, |state, _| {
        Some(state.main.resource.player_data.playtime as i32 % 60)
    }),
    entry(20, "current_fps", 0, |state, _| Some(state.main.fps)),
    entry(21, "currenttime_year", 0, current_time),
    entry(22, "currenttime_month", 1, current_time),
    entry(23, "currenttime_day", 2, current_time),
    entry(24, "currenttime_hour", 3, current_time),
    entry(25, "currenttime_minute", 4, current_time),
    entry(26, "currenttime_saecond", 5, current_time),
    entry(27, "boottime_hour", 0, |state, _| {
        Some((state.main.uptime() / 3_600_000) as i32)
    }),
    entry(28, "boottime_minute", 0, |state, _| {
        Some((state.main.uptime() / 60000) as i32 % 60)
    }),
    entry(29, "boottime_second", 0, |state, _| {
        Some((state.main.uptime() / 1000) as i32 % 60)
    }),
    entry(30, "player_playcount", 0, |state, _| {
        Some(state.main.resource.player_data.playcount as i32)
    }),
    entry(31, "player_clearcount", 0, |state, _| {
        Some(state.main.resource.player_data.clear as i32)
    }),
    entry(32, "player_failcount", 0, |state, _| {
        let data = &state.main.resource.player_data;
        Some((data.playcount as i32).wrapping_sub(data.clear as i32))
    }),
    entry(33, "player_perfect", 0, player_judge),
    entry(34, "player_great", 1, player_judge),
    entry(35, "player_good", 2, player_judge),
    entry(36, "player_bad", 3, player_judge),
    entry(37, "player_poor", 4, player_judge),
    entry(333, "player_notes", 0, |state, _| {
        let data = &state.main.resource.player_data;
        Some(
            (0..4)
                .map(|judge| data.total_judge_count(judge))
                .sum::<i64>() as i32,
        )
    }),
    entry(50, "equalizer0", 0, equalizer),
    entry(51, "equalizer1", 1, equalizer),
    entry(52, "equalizer2", 2, equalizer),
    entry(53, "equalizer3", 3, equalizer),
    entry(54, "equalizer4", 4, equalizer),
    entry(55, "equalizer5", 5, equalizer),
    entry(56, "equalizer6", 6, equalizer),
    entry(57, "volume_system", 0, |state, _| {
        Some((state.main.config.audio.systemvolume * 100.0) as i32)
    }),
    entry(58, "volume_key", 0, |state, _| {
        Some((state.main.config.audio.keyvolume * 100.0) as i32)
    }),
    entry(59, "volume_background", 0, |state, _| {
        Some((state.main.config.audio.bgvolume * 100.0) as i32)
    }),
    entry(60, "effect0_param0", 0, effect_param),
    entry(61, "effect0_param1", 1, effect_param),
    entry(62, "effect1_param0", 2, effect_param),
    entry(63, "effect1_param1", 3, effect_param),
    entry(64, "effect2_param0", 4, effect_param),
    entry(65, "effect2_param1", 5, effect_param),
    entry(NUMBER_SCORE, "score", 0, score),
    entry(NUMBER_MAXSCORE, "maxscore", 0, |state, _| {
        let info = state
            .screen
            .select()
            .and_then(|select| select.scoring_info(state.main));
        let score = || {
            state
                .screen
                .score_data()
                .map_or(0, ScoreData::rule_max_score)
        };
        Some(info.map_or_else(score, |info| info.maximum_score))
    }),
    entry(NUMBER_TOTALNOTES, "totalnotes", 0, total_notes),
    entry(NUMBER_MAXCOMBO, "maxcombo", 0, max_combo),
    entry(NUMBER_MISSCOUNT, "misscount", 0, miss_count),
    entry(77, "playcount", 0, |state, _| {
        Some(select_score(state)?.playcount)
    }),
    entry(78, "clearcount", 0, |state, _| {
        Some(select_score(state)?.clearcount)
    }),
    entry(79, "failcount", 0, |state, _| {
        let score = select_score(state)?;
        Some(score.playcount.wrapping_sub(score.clearcount))
    }),
    entry(NUMBER_PLAYLEVEL, "playlevel", 0, play_level),
    entry(
        NUMBER_FOLDER_BEGINNER,
        "folder_level_beginner",
        0,
        play_level,
    ),
    entry(NUMBER_FOLDER_NORMAL, "folder_level_normal", 0, play_level),
    entry(NUMBER_FOLDER_HYPER, "folder_level_hyper", 0, play_level),
    entry(NUMBER_FOLDER_ANOTHER, "folder_level_another", 0, play_level),
    entry(NUMBER_FOLDER_INSANE, "folder_level_insane", 0, play_level),
    entry(90, "maxbpm", 0, |state, _| song(state, |song| song.maxbpm)),
    entry(91, "minbpm", 0, |state, _| song(state, |song| song.minbpm)),
    entry(92, "mainbpm", 0, |state, _| {
        information(state, |info| info.mainbpm as i32)
    }),
    entry(NUMBER_POINT, "point", 0, |state, _| {
        Some(state.score().point())
    }),
    entry(NUMBER_SCORE2, "score2", 0, score),
    entry(NUMBER_SCORE_RATE, "score_rate", 0, now_rate),
    entry(
        NUMBER_SCORE_RATE_AFTERDOT,
        "score_rate_afterdot",
        1,
        now_rate,
    ),
    entry(NUMBER_MAXCOMBO2, "maxcombo2", 0, max_combo),
    entry(NUMBER_TOTALNOTES2, "totalnotes2", 0, total_notes),
    entry(NUMBER_GROOVEGAUGE, "groovegauge", 0, gauge),
    entry(
        NUMBER_GROOVEGAUGE_AFTERDOT,
        "groovegauge_afterdot",
        0,
        gauge_afterdot,
    ),
    entry(NUMBER_DIFF_EXSCORE, "diff_exscore", 0, diff_rival),
    entry(NUMBER_TOTAL_RATE, "total_rate", 0, total_rate),
    entry(
        NUMBER_TOTAL_RATE_AFTERDOT,
        "total_rate_afterdot",
        1,
        total_rate,
    ),
    entry(NUMBER_TARGET_SCORE, "target_score", 0, target_score),
    entry(
        NUMBER_TARGET_SCORE_RATE,
        "target_score_rate",
        0,
        target_rate,
    ),
    entry(
        NUMBER_TARGET_SCORE_RATE_AFTERDOT,
        "target_score_rate_afterdot",
        1,
        target_rate,
    ),
    entry(NUMBER_DIFF_EXSCORE2, "diff_exscore2", 0, diff_rival),
    entry(
        NUMBER_TARGET_TOTAL_RATE,
        "target_total_rate",
        0,
        target_rate,
    ),
    entry(
        NUMBER_TARGET_TOTAL_RATE_AFTERDOT,
        "target_total_rate_afterdot",
        1,
        target_rate,
    ),
    entry(NUMBER_2P_POINT, "point_2p", 0, |state, _| {
        battle_score(state).map(score_data_property::point)
    }),
    entry(NUMBER_2P_COMBO, "combo_2p", 0, |state, _| {
        let judge = state.play_parts()?.judge;
        judge.is_battle().then(|| judge.combo(1))
    }),
    entry(NUMBER_2P_MAXCOMBO, "maxcombo_2p", 0, |state, _| {
        Some(battle_score(state)?.maxcombo)
    }),
    entry(NUMBER_2P_TOTALNOTES, "totalnotes_2p", 0, |state, _| {
        Some(battle_score(state)?.notes)
    }),
    entry(NUMBER_2P_GROOVEGAUGE, "groovegauge_2p", 0, battle_gauge),
    entry(NUMBER_2P_PERFECT, "perfect_2p", 0, battle_judge),
    entry(NUMBER_2P_GREAT, "great_2p", 1, battle_judge),
    entry(NUMBER_2P_GOOD, "good_2p", 2, battle_judge),
    entry(NUMBER_2P_BAD, "bad_2p", 3, battle_judge),
    entry(NUMBER_2P_POOR, "poor_2p", 4, battle_judge),
    entry(NUMBER_HIGHSCORE, "highscore", 0, high_score),
    entry(NUMBER_TARGET_SCORE2, "target_score2", 0, target_score),
    entry(NUMBER_DIFF_HIGHSCORE, "diff_highscore", 0, diff_high_score),
    entry(NUMBER_DIFF_TARGETSCORE, "diff_targetscore", 0, diff_rival),
    entry(NUMBER_DIFF_NEXTRANK, "diff_nextrank", 0, |state, _| {
        Some(state.score().next_rank())
    }),
    entry(NUMBER_SCORE_RATE2, "score_rate2", 0, total_rate),
    entry(
        NUMBER_SCORE_RATE_AFTERDOT2,
        "score_rate_afterdot2",
        1,
        total_rate,
    ),
    entry(
        NUMBER_TARGET_SCORE_RATE2,
        "target_score_rate2",
        0,
        target_rate,
    ),
    entry(
        NUMBER_TARGET_SCORE_RATE_AFTERDOT2,
        "target_score_rate_afterdot2",
        1,
        target_rate,
    ),
    entry(160, "nowbpm", 0, |state, _| {
        Some(state.play_parts()?.lane(0).now_bpm as i32)
    }),
    entry(161, "playtime_minute", 0, |state, _| {
        Some(elapsed_play_ms(state) / 60000)
    }),
    entry(162, "playtime_second", 0, |state, _| {
        Some(elapsed_play_ms(state) / 1000 % 60)
    }),
    entry(163, "timeleft_minute", 0, |state, _| {
        Some(time_left_ms(state)? / 60000)
    }),
    entry(164, "timeleft_second", 0, |state, _| {
        Some(time_left_ms(state)? / 1000 % 60)
    }),
    entry(165, "loading_progress", 0, |state, _| {
        Some((state.main.resource.bms.progress() * 100.0) as i32)
    }),
    entry(NUMBER_HIGHSCORE2, "highscore2", 0, high_score),
    entry(NUMBER_SCORE3, "score3", 0, score),
    entry(
        NUMBER_DIFF_HIGHSCORE2,
        "diff_highscore2",
        0,
        diff_high_score,
    ),
    entry(
        NUMBER_TARGET_MAXCOMBO,
        "target_maxcombo",
        0,
        target_max_combo,
    ),
    entry(NUMBER_MAXCOMBO3, "maxcombo3", 0, max_combo),
    entry(NUMBER_DIFF_MAXCOMBO, "diff_maxcombo", 0, |state, _| {
        let combo = state.screen.result()?.display_score()?.maxcombo;
        Some(combo - target_max_combo(state, 0)?)
    }),
    entry(
        NUMBER_TARGET_MISSCOUNT,
        "target_misscount",
        0,
        target_miss_count,
    ),
    entry(NUMBER_MISSCOUNT2, "misscount2", 0, miss_count),
    entry(NUMBER_DIFF_MISSCOUNT, "diff_misscount", 0, |state, _| {
        let miss_count = state.screen.result()?.display_score()?.minbp;
        Some(miss_count.wrapping_sub(target_miss_count(state, 0)?))
    }),
    entry(179, "ir_rank", 0, |state, _| {
        if state.screen.select().is_some() {
            return Some(finished_ranking(state)?.rank);
        }
        let result = state
            .screen
            .result()
            .filter(|result| !result.is_offline())?;
        Some(result.ranking().map_or(0, |ranking| ranking.rank))
    }),
    entry(NUMBER_IR_TOTALPLAYER, "ir_totalplayer", 0, ir_total_player),
    entry(182, "ir_prevrank", 0, |state, _| {
        let result = state
            .screen
            .result()
            .filter(|result| !result.is_offline())?;
        Some(result.ranking().map_or(0, |ranking| ranking.previous_rank))
    }),
    entry(NUMBER_BEST_RATE, "best_rate", 0, |state, part| {
        Some(percent(state.score().best().rate, part))
    }),
    entry(
        NUMBER_BEST_RATE_AFTERDOT,
        "best_rate_afterdot",
        1,
        |state, part| Some(percent(state.score().best().rate, part)),
    ),
    entry(
        NUMBER_IR_TOTALPLAYER2,
        "ir_totalplayer2",
        0,
        ir_total_player,
    ),
    entry(220, "ir_update_waiting", 0, |state, _| {
        let duration = state.screen.select()?.ranking_duration()?;
        let timer = &state.main.timer;
        // タイマーが止まっていれば、待ち時間は終わっている
        let time = timer.get(TIMER_SONGBAR_CHANGE)? / 1000 + duration - timer.now_time();
        (time > 0).then(|| (time / 1000 + 1) as i32)
    }),
    entry(226, "ir_totalclear", 0, |state, _| {
        Some(clear_count(finished_ranking(state)?, &CLEARED))
    }),
    entry(227, "ir_totalclearrate", 0, |state, _| {
        ir_clear_permille(state, &CLEARED, 100)
    }),
    entry(241, "ir_totalclearrate_afterdot", 0, |state, _| {
        Some(ir_clear_permille(state, &CLEARED, 1000)? % 10)
    }),
    entry(228, "ir_totalfullcombo", 0, |state, _| {
        Some(clear_count(finished_ranking(state)?, &FULL_COMBO))
    }),
    entry(229, "ir_totalfullcomborate", 0, |state, _| {
        ir_clear_permille(state, &FULL_COMBO, 100)
    }),
    entry(242, "ir_totalfullcomborate_afterdot", 0, |state, _| {
        Some(ir_clear_permille(state, &FULL_COMBO, 1000)? % 10)
    }),
    entry(243, "lastplay_timestamp", 0, |state, _| {
        last_play_date(state)?.try_into().ok()
    }),
    entry(244, "lastplay_year", 0, last_play_field),
    entry(245, "lastplay_month", 1, last_play_field),
    entry(246, "lastplay_day", 2, last_play_field),
    entry(247, "lastplay_hour", 3, last_play_field),
    entry(248, "lastplay_minute", 4, last_play_field),
    entry(249, "lastplay_second", 5, last_play_field),
    entry(NUMBER_RIVAL_SCORE, "rival_score", 0, target_score),
    entry(
        NUMBER_FOLDER_TOTALSONGS,
        "folder_totalsongs",
        0,
        |state, _| Some(folder_lamps(state)?.iter().sum()),
    ),
    entry(NUMBER_HISPEED, "hispeed", 0, hispeed),
    entry(NUMBER_HISPEED_AFTERDOT, "hispeed_afterdot", 1, hispeed),
    entry(312, "duration", 0, |state, _| duration(state)),
    entry(313, "duration_green", 0, |state, _| {
        Some(duration(state)?.wrapping_mul(3) / 5)
    }),
    entry(350, "chart_totalnote_n", 0, |state, _| {
        information(state, |info| info.n)
    }),
    entry(351, "chart_totalnote_ln", 0, |state, _| {
        information(state, |info| info.ln)
    }),
    entry(352, "chart_totalnote_s", 0, |state, _| {
        information(state, |info| info.s)
    }),
    entry(353, "chart_totalnote_ls", 0, |state, _| {
        information(state, |info| info.ls)
    }),
    entry(364, "chart_averagedensity", 0, |state, _| {
        information(state, |info| info.density as i32)
    }),
    entry(365, "chart_averagedensity_afterdot", 0, |state, _| {
        information(state, |info| hundredths(info.density))
    }),
    entry(362, "chart_enddensity", 0, |state, _| {
        information(state, |info| info.enddensity as i32)
    }),
    entry(363, "chart_enddensity_peak", 0, |state, _| {
        information(state, |info| hundredths(info.enddensity))
    }),
    entry(360, "chart_peakdensity", 0, |state, _| {
        information(state, |info| info.peakdensity as i32)
    }),
    entry(361, "chart_peakdensity_afterdot", 0, |state, _| {
        information(state, |info| hundredths(info.peakdensity))
    }),
    entry(
        NUMBER_RESOURCE_SOUND_RATE,
        "chart_resource_soundrate",
        0,
        |state, _| resource_rate(state, true, false),
    ),
    entry(
        NUMBER_RESOURCE_SOUND_RATE_AFTERDOT,
        "chart_resource_soundrate_afterdot",
        0,
        |state, _| resource_rate(state, true, true),
    ),
    entry(
        NUMBER_RESOURCE_BGA_RATE,
        "chart_resource_bgarate",
        0,
        |state, _| resource_rate(state, false, false),
    ),
    entry(
        NUMBER_RESOURCE_BGA_RATE_AFTERDOT,
        "chart_resource_bgarate_afterdot",
        0,
        |state, _| resource_rate(state, false, true),
    ),
    entry(
        NUMBER_RESOURCE_MISSING_FILES,
        "chart_resource_missingfiles",
        0,
        missing_files,
    ),
    entry(368, "chart_totalgauge", 0, |state, _| {
        information(state, |info| info.total as i32)
    }),
    entry(NUMBER_CLEAR, "clear", 0, |state, _| {
        Some(state.screen.result()?.display_score()?.clear)
    }),
    entry(NUMBER_TARGET_CLEAR, "target_clear", 0, |state, _| {
        Some(state.screen.result()?.display_old_score().clear)
    }),
    entry(372, "duration_average", 0, |state, _| {
        Some((average_duration(state)? / 1000) as i32)
    }),
    entry(373, "duration_average_afterdot", 0, |state, _| {
        Some((average_duration(state)? / 10 % 100) as i32)
    }),
    entry(374, "timing_average", 0, |state, _| {
        Some(timing_average(state)? as i32)
    }),
    entry(375, "timing_average_afterdot", 0, |state, _| {
        let average = timing_average(state)?;
        Some(if average >= 0.0 {
            (average * 100.0) as i32 % 100
        } else {
            (-(average.abs() * 100.0 % 100.0)) as i32
        })
    }),
    entry(376, "timing_stddev", 0, |state, _| {
        Some(timing_deviation(state)? as i32)
    }),
    entry(377, "timing_atddev_afterdot", 0, |state, _| {
        Some((timing_deviation(state)? * 100.0) as i32 % 100)
    }),
    entry(400, "judgerank", 0, |state, _| {
        song(state, |song| song.judge)
    }),
    entry(NUMBER_MISS, "miss", 0, |state, _| {
        Some(judge_total(state, &[5]))
    }),
    entry(NUMBER_EARLY_MISS, "early_miss", 0, |state, _| {
        Some(state.screen.judge_count(5, true))
    }),
    entry(NUMBER_LATE_MISS, "late_miss", 0, |state, _| {
        Some(state.screen.judge_count(5, false))
    }),
    entry(NUMBER_TOTALEARLY, "totalearly", 0, |state, _| {
        Some(
            (1..6)
                .map(|judge| state.screen.judge_count(judge, true))
                .sum(),
        )
    }),
    entry(NUMBER_TOTALLATE, "totallate", 0, |state, _| {
        Some(
            (1..6)
                .map(|judge| state.screen.judge_count(judge, false))
                .sum(),
        )
    }),
    entry(NUMBER_COMBOBREAK, "combobreak", 0, |state, _| {
        Some(judge_total(state, &[3, 4]))
    }),
    entry(NUMBER_POOR_PLUS_MISS, "poor_plus_miss", 0, |state, _| {
        Some(judge_total(state, &[4, 5]))
    }),
    entry(
        NUMBER_BAD_PLUS_POOR_PLUS_MISS,
        "bad_plus_poor_plus_miss",
        0,
        |state, _| Some(judge_total(state, &[3, 4, 5])),
    ),
    entry(525, "judge_duration1", 0, judge_timing),
    entry(526, "judge_duration2", 1, judge_timing),
    entry(527, "judge_duration3", 2, judge_timing),
    entry(
        VALUE_JUDGE_1P_KEYS_DURATION,
        "judge_duration_k1",
        0,
        split_judge_timing,
    ),
    entry(
        VALUE_JUDGE_2P_KEYS_DURATION,
        "judge_duration_k2",
        1,
        split_judge_timing,
    ),
    entry(
        VALUE_JUDGE_3P_KEYS_DURATION,
        "judge_duration_k3",
        2,
        split_judge_timing,
    ),
    entry(
        VALUE_JUDGE_1P_SCRATCH_DURATION,
        "judge_duration_s1",
        3,
        split_judge_timing,
    ),
    entry(
        VALUE_JUDGE_2P_SCRATCH_DURATION,
        "judge_duration_s2",
        4,
        split_judge_timing,
    ),
    entry(
        VALUE_JUDGE_3P_SCRATCH_DURATION,
        "judge_duration_s3",
        5,
        split_judge_timing,
    ),
    entry(1163, "chartlength_minute", 0, |state, _| {
        song(state, |song| song.length / 60000 % 60)
    }),
    entry(1164, "chartlength_second", 0, |state, _| {
        song(state, |song| song.length / 1000 % 60)
    }),
];

fn player_judge(state: StateRef, judge: i32) -> Value {
    let data = &state.main.resource.player_data;
    Some(data.total_judge_count(judge) as i32)
}

fn equalizer(state: StateRef, band: i32) -> Value {
    let gain = state.main.config.audio.equalizer_gain(band as usize);
    Some(crate::java_math::round_half_up(gain.into()) as i32)
}

/// `index` は効果の番号と、二つある値のどちらか
fn effect_param(state: StateRef, index: i32) -> Value {
    let index = index as usize;
    Some(state.main.config.audio.effect_param(index / 2, index % 2))
}

fn battle_judge(state: StateRef, judge: i32) -> Value {
    Some(battle_score(state)?.judge_count(judge as usize))
}

fn judge_timing(state: StateRef, region: i32) -> Value {
    let judgement = state
        .play_parts()
        .map(|parts| parts.judge.region_judgement(region as usize));
    Some(judgement.map_or(0, |judgement| (judgement.micro_timing / 1000) as i32))
}

fn flag(value: bool) -> Value {
    Some(i32::from(value))
}

fn play_config_flag(state: StateRef, get: fn(&crate::PlayConfig) -> bool) -> Value {
    flag(get(play_config(state, 0)?))
}

/// 0: なし、1: `favorite`、2: `invisible`
fn favorite(state: StateRef, favorite: i32, invisible: i32) -> Value {
    let flags = state.song()?.favorite_flags();
    Some(if flags & (favorite | invisible) == 0 {
        0
    } else if flags & invisible != 0 {
        2
    } else {
        1
    })
}

/// 使っている、または使った譜面のオプション。まだ決まっていなければ `Err` で設定を見る
fn chart_option(state: StateRef<'_>) -> Result<Option<&ReplayData>, ()> {
    let resource = &state.main.resource;
    if let Some(play) = state.screen.play() {
        Ok(Some(play.option_information()))
    } else if state.screen.result().is_some() {
        Ok(resource.replay.as_ref())
    } else if let Some(option) = resource.chart_option.as_ref().filter(|_| state.is_decide()) {
        Ok(Some(option))
    } else {
        Err(())
    }
}

/// キーモードの変換。リプレイに記録が無い場合、決定画面だけは設定を使う
fn convert_setting(state: StateRef) -> Option<ConvertSetting> {
    let config = ConvertSetting::from_config(&state.main.player);
    match chart_option(state) {
        Ok(option) => {
            let unspecified = if state.is_decide() {
                config
            } else {
                ConvertSetting::default()
            };
            Some(ConvertSetting::from_replay(option?, unspecified))
        }
        Err(()) => Some(config),
    }
}

fn double_option(state: StateRef, _: i32) -> Value {
    let doubleoption = match chart_option(state) {
        Ok(option) => option?.doubleoption,
        Err(()) => state.main.player.doubleoption(),
    };
    Some(convert_setting(state)?.legacy_double_option(doubleoption))
}

/// 比べる相手のオプションの桁
fn target_option(state: StateRef, unit: i32) -> Value {
    if !state.is_target_available() {
        return None;
    }
    let is_played = state.screen.play().is_some() || state.screen.result().is_some();
    let rival = if is_played {
        state.main.resource.target_score.as_ref()
    } else {
        state.screen.rival_score_data()
    };
    let option = rival?.option;
    (option >= 0).then(|| option / unit % 10)
}

/// ハイスピードの固定方法。コースでは全ての曲で同じ設定を使う場合だけ
fn fix_hispeed(state: StateRef, _: i32) -> Value {
    let player = &state.main.player;
    let config = |song: &SongData| song_play_config(player, song.mode);
    if let Some(song) = state.song() {
        return Some(config(song).playconfig.fixhispeed);
    }
    let songs = &state.main.resource.course.as_ref()?.songs;
    let mut configs = songs.iter().map(|song| {
        let song = song.as_ref().filter(|song| song.path().is_some())?;
        Some(config(song))
    });
    let first = configs.next()??;
    configs
        .all(|other| other.is_some_and(|other| std::ptr::eq(other, first)))
        .then_some(first.playconfig.fixhispeed)
}

fn judge_algorithm(state: StateRef, _: i32) -> Value {
    let algorithm = match state.screen.play() {
        Some(play) => play.judge_algorithm(state.main),
        None => play_config(state, 0)?.judge_algorithm(),
    };
    algorithm.index().map(|index| index as i32)
}

/// `side` が 0 なら自分、1 なら比べる相手
fn clear_lamp(state: StateRef, side: i32) -> Value {
    if let Some(select) = state.screen.select() {
        let bar = select.selected_bar()?;
        let score = if side == 0 {
            bar.score()
        } else {
            bar.rival_score()
        };
        return Some(score?.clear);
    }
    let result = state.screen.result()?;
    Some(if side == 0 {
        result.display_score()?.clear
    } else {
        result.display_old_score().clear
    })
}

/// 2P 側の番号を区別するために足す値
const SIDE_2P: i32 = 100;
const SCRATCH: i32 = 99;

/// 譜面の配置を変えるオプションで、`key` に来た元のレーン(1から)。`key` が
/// [`SCRATCH`] なら皿。レーンを入れ替えていなければ 0
fn assigned_lane(state: StateRef, key: i32) -> Value {
    Some(find_assigned_lane(state, key).unwrap_or(0))
}

fn find_assigned_lane(state: StateRef, key: i32) -> Value {
    let (side, key) = ((key / SIDE_2P) as usize, key % SIDE_2P);
    let (replay, mode) = match state.screen.play() {
        Some(play) => (play.option_information(), play.mode()?),
        None => {
            state.music_result()?;
            let resource = &state.main.resource;
            (resource.replay.as_ref()?, resource.model.as_ref()?.mode())
        }
    };
    let patterns = replay.lane_shuffle_pattern.as_ref()?;
    let option = if side == 1 {
        replay.randomoption2
    } else {
        replay.randomoption
    };
    let random = ChartOption::of(option, mode);
    if !matches!(
        random,
        ChartOption::Random | ChartOption::Rotate | ChartOption::Cross | ChartOption::RandomEx
    ) || side >= mode.player()
    {
        return None;
    }
    let keys = (mode.key() / mode.player()) as i32;
    let scratch = mode.scratch_key().first().map(|&key| key as i32);
    let index = if key == SCRATCH {
        scratch.filter(|_| random == ChartOption::RandomEx)?
    } else {
        (key < keys && Some(key) != scratch).then_some(key)?
    };
    let lane = patterns.get(side)?.get(index as usize)?;
    Some(lane + 1 - if side == 1 { keys } else { 0 })
}

const INDICES: &[Entry<Value>] = &[
    entry(1, "panel1", 1, panel),
    entry(2, "panel2", 2, panel),
    entry(3, "panel3", 3, panel),
    entry(4, "panel4", 4, panel),
    entry(5, "panel5", 5, panel),
    entry(6, "panel6", 6, panel),
    entry(7, "panel7", 7, panel),
    entry(20, "effect0_type", 0, effect_type),
    entry(21, "effect1_type", 1, effect_type),
    entry(22, "effect2_type", 2, effect_type),
    entry(23, "effect0", 0, effect_enabled),
    entry(24, "effect1", 1, effect_enabled),
    entry(25, "effect2", 2, effect_enabled),
    entry(26, "effect0_target", 0, effect_target),
    entry(27, "effect1_target", 1, effect_target),
    entry(28, "effect2_target", 2, effect_target),
    entry(29, "equalizer", 0, |state, _| {
        flag(state.main.config.audio.equalizer_enabled)
    }),
    entry(
        BUTTON_NOTE_VISIBILITY_1P,
        "note_visibility1p",
        0,
        note_visibility,
    ),
    entry(
        BUTTON_NOTE_VISIBILITY_2P,
        "note_visibility2p",
        1,
        note_visibility,
    ),
    entry(303, "showjudgearea", 0, |state, _| {
        flag(state.main.player.showjudgearea)
    }),
    entry(305, "markprocessednote", 0, |state, _| {
        flag(state.main.player.markprocessednote)
    }),
    entry(306, "bpmguide", 0, |state, _| {
        flag(state.main.player.bpmguide)
    }),
    entry(301, "customjudge", 0, |state, _| {
        flag(state.main.player.custom_judge)
    }),
    entry(308, "lnmode", 0, |state, _| {
        let shows_chart = matches!(
            state.kind(),
            MainStateType::Play | MainStateType::Result | MainStateType::Decide
        );
        let song = state.song().filter(|song| {
            shows_chart && song.has_any_long_note() && !song.has_undefined_long_note()
        });
        Some(match song {
            Some(song) if song.has_long_note() => 0,
            Some(song) if song.has_charge_note() => 1,
            Some(_) => 2,
            None => state.main.player.lnmode,
        })
    }),
    entry(75, "notesdisplaytimingautoadjust", 0, |state, _| {
        flag(state.main.player.notes_display_timing_auto_adjust)
    }),
    entry(78, "gaugeautoshift", 0, |state, _| {
        Some(state.main.player.gauge_auto_shift)
    }),
    entry(341, "bottomshiftablegauge", 0, |state, _| {
        Some(state.main.player.bottom_shiftable_gauge)
    }),
    entry(72, "bga", 0, |state, _| Some(state.main.config.bga)),
    entry(10, "difficulty", 0, |state, _| {
        state.screen.select()?;
        Some(state.main.player.difficulty_filter.skin_number())
    }),
    entry(11, "mode", 0, |state, _| {
        state.screen.select()?;
        Some(state.main.player.mode_filter().skin_number())
    }),
    entry(12, "sort", 0, |state, _| {
        state.screen.select()?;
        Some(state.main.player.sort())
    }),
    entry(40, "gaugetype_1p", 0, |state, _| {
        if let Some(parts) = state.play_parts() {
            return Some(parts.gauge(0).gauge_type() as i32);
        }
        let result = state.screen.result().map(|result| result.gauge_type());
        Some(result.unwrap_or(state.main.player.gauge))
    }),
    entry(41, "gaugetype_2p", 0, |state, _| {
        let gauge = state
            .play_parts()
            .map(|parts| parts.gauge(1).gauge_type() as i32);
        Some(gauge.unwrap_or_else(|| state.main.player.gauge_2p()))
    }),
    entry(42, "option_1p", 0, |state, _| match chart_option(state) {
        Ok(option) => Some(option?.randomoption),
        Err(()) => Some(state.main.player.random),
    }),
    entry(43, "option_2p", 0, |state, _| match chart_option(state) {
        Ok(option) => Some(option?.randomoption2),
        Err(()) => Some(state.main.player.random2),
    }),
    entry(54, "option_dp", 0, double_option),
    entry(55, "hsfix", 0, fix_hispeed),
    entry(61, "option_target1_1p", 1, target_option),
    entry(62, "option_target1_2p", 10, target_option),
    entry(63, "option_target1_dp", 100, target_option),
    entry(342, "hispeedautoadjust", 0, |state, _| {
        play_config_flag(state, |config| config.hispeedautoadjust)
    }),
    entry(80, "screen_mode", 0, |state, _| {
        flag(state.main.config.displaymode != crate::config::DisplayMode::Fullscreen)
    }),
    entry(82, "vsync", 0, |state, _| flag(state.main.config.vsync)),
    entry(89, "favorite_song", 0, |state, _| {
        favorite(state, SongData::FAVORITE_SONG, SongData::INVISIBLE_SONG)
    }),
    entry(90, "favorite_chart", 0, |state, _| {
        favorite(state, SongData::FAVORITE_CHART, SongData::INVISIBLE_CHART)
    }),
    entry(321, "autosave_replay1", 0, autosave_replay),
    entry(322, "autosave_replay2", 1, autosave_replay),
    entry(323, "autosave_replay3", 2, autosave_replay),
    entry(324, "autosave_replay4", 3, autosave_replay),
    entry(330, "lanecover", 0, |state, _| {
        play_config_flag(state, |config| config.enablelanecover)
    }),
    entry(331, "lift", 0, |state, _| {
        play_config_flag(state, |config| config.enablelift)
    }),
    entry(332, "hidden", 0, |state, _| {
        play_config_flag(state, |config| config.enablehidden)
    }),
    entry(340, "judgealgorithm", 0, judge_algorithm),
    entry(343, "guidese", 0, |state, _| {
        flag(state.main.player.guide_se)
    }),
    entry(350, "extranotedepth", 0, |state, _| {
        Some(state.main.player.extranote_depth)
    }),
    entry(351, "minemode", 0, |state, _| {
        Some(state.main.player.mine_mode)
    }),
    entry(352, "scrollmode", 0, |state, _| {
        Some(state.main.player.scroll_mode)
    }),
    entry(353, "longnotemode", 0, |state, _| {
        Some(state.main.player.longnote_mode)
    }),
    entry(355, "keymode_convert", 0, |state, _| {
        Some(convert_setting(state)?.convert.id())
    }),
    entry(56, "battle", 0, |state, _| {
        flag(convert_setting(state)?.convert == KeyModeConvert::Battle)
    }),
    entry(356, "double_mirror_scratch", 0, |state, _| {
        Some(convert_setting(state)?.double_mirror_scratch())
    }),
    entry(360, "seventonine_pattern", 0, |state, _| {
        Some(convert_setting(state)?.legacy_seven_to_nine_pattern())
    }),
    entry(361, "seventonine_type", 0, |state, _| {
        Some(state.main.player.seven_to_nine_type)
    }),
    entry(370, "cleartype", 0, clear_lamp),
    entry(371, "cleartype_target", 1, clear_lamp),
    entry(400, "constant", 0, |state, _| {
        let is_configuration = matches!(
            state.kind(),
            MainStateType::Config | MainStateType::SkinConfig
        );
        let config = play_config(state, 0).filter(|_| !is_configuration);
        Some(config.map_or(-1, |config| i32::from(config.enable_constant)))
    }),
    entry(450, "pattern_1p_1", 0, assigned_lane),
    entry(451, "pattern_1p_2", 1, assigned_lane),
    entry(452, "pattern_1p_3", 2, assigned_lane),
    entry(453, "pattern_1p_4", 3, assigned_lane),
    entry(454, "pattern_1p_5", 4, assigned_lane),
    entry(455, "pattern_1p_6", 5, assigned_lane),
    entry(456, "pattern_1p_7", 6, assigned_lane),
    entry(457, "pattern_1p_8", 7, assigned_lane),
    entry(458, "pattern_1p_9", 8, assigned_lane),
    entry(459, "pattern_1p_SCR", SCRATCH, assigned_lane),
    entry(460, "pattern_2p_1", SIDE_2P, assigned_lane),
    entry(461, "pattern_2p_2", SIDE_2P + 1, assigned_lane),
    entry(462, "pattern_2p_3", SIDE_2P + 2, assigned_lane),
    entry(463, "pattern_2p_4", SIDE_2P + 3, assigned_lane),
    entry(464, "pattern_2p_5", SIDE_2P + 4, assigned_lane),
    entry(465, "pattern_2p_6", SIDE_2P + 5, assigned_lane),
    entry(466, "pattern_2p_7", SIDE_2P + 6, assigned_lane),
    entry(469, "pattern_2p_SCR", SIDE_2P + SCRATCH, assigned_lane),
    entry(BUTTON_ASSIST_CONSTANT, "assist_constant", 0, |state, _| {
        flag(state.main.player.scroll_mode == 1)
    }),
    entry(BUTTON_ASSIST_LEGACY, "assist_legacy", 0, |state, _| {
        flag(state.main.player.longnote_mode == 1)
    }),
    entry(BUTTON_ASSIST_NOMINE, "assist_nomine", 0, |state, _| {
        flag(state.main.player.mine_mode == 1)
    }),
];

fn panel(state: StateRef, panel: i32) -> Value {
    flag(state.screen.panel_state() == panel)
}

fn effect_type(state: StateRef, slot: i32) -> Value {
    Some(state.main.config.audio.effect_type(slot as usize))
}

fn effect_enabled(state: StateRef, slot: i32) -> Value {
    flag(state.main.config.audio.is_effect_enabled(slot as usize))
}

fn effect_target(state: StateRef, slot: i32) -> Value {
    Some(state.main.config.audio.effect_target(slot as usize))
}

fn note_visibility(state: StateRef, side: i32) -> Value {
    Some(play_config(state, side as usize)?.note_visibility)
}

fn autosave_replay(state: StateRef, index: i32) -> Value {
    state
        .main
        .player
        .autosavereplay
        .get(index as usize)
        .copied()
}

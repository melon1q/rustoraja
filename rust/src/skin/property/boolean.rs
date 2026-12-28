use std::fmt;
use std::rc::Rc;

use super::{numbered, numbered_id, play_config};
use crate::ScoreData;
use crate::bms::model::Mode;
use crate::ir::RankingData;
use crate::ir::ranking_data::RankingState;
use crate::main_state::key_config::{KEY_ROWS, LIST_ROWS, SHORTCUT_VISIBLE_ROWS};
use crate::main_state::{KeyConfigFlag, PlayState, ReplayStatus, StateRef};
use crate::pattern::{KeyModeConvert, key_mode_convert, key_mode_convert::ConvertSetting};
use crate::skin::skin_property::*;
use crate::song::SongData;
use crate::{BmsPlayerMode, ClearType, CourseDataConstraint, MainStateType, SongTrophy};

/// 値が変わらない場合
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Static {
    Never,
    Always,
    /// 選曲画面以外
    ExceptSelect,
    /// スコアの表示を切り替えられないリザルト画面
    OnResult,
    /// 選曲画面と、スコアの表示を切り替えられるリザルト画面以外
    Trophy,
}

impl Static {
    fn applies(self, state: StateRef) -> bool {
        let can_switch = || {
            let result = state.music_result();
            result.map(|result| result.can_switch_score_display)
        };
        let is_select = state.kind() == MainStateType::MusicSelect;
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::ExceptSelect => !is_select,
            Self::OnResult => {
                state.kind() == MainStateType::CourseResult || can_switch() == Some(false)
            }
            Self::Trophy => !is_select && can_switch() != Some(true),
        }
    }
}

type Get = fn(StateRef, i32) -> bool;

/// 番号か名前で引く条件
struct Entry {
    id: i32,
    name: &'static str,
    timing: Static,
    param: i32,
    get: Get,
}

const fn entry(id: i32, name: &'static str, timing: Static, param: i32, get: Get) -> Entry {
    Entry {
        id,
        name,
        timing,
        param,
        get,
    }
}

/// 番号の付いた条件
struct Pattern {
    first_id: i32,
    count: usize,
    prefix: &'static str,
    suffix: &'static str,
    get: Get,
}

impl Pattern {
    fn property(&self, index: usize) -> BooleanProperty {
        let index = index as i32;
        BooleanProperty::builtin(self.first_id + index, Static::Never, index, self.get)
    }
}

#[derive(Clone)]
enum Source {
    Builtin {
        timing: Static,
        param: i32,
        get: Get,
    },
    /// スキンの関数。変わらない値かどうかは分からない
    Function(Rc<dyn Fn(StateRef) -> bool>),
}

/// スキンの描画条件
#[derive(Clone)]
pub struct BooleanProperty {
    source: Source,
    /// スキンの関数なら `None`
    id: Option<i32>,
    is_negated: bool,
}

impl fmt::Debug for BooleanProperty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BooleanProperty")
            .field("is_negated", &self.is_negated)
            .finish_non_exhaustive()
    }
}

impl BooleanProperty {
    pub fn from_function(get: impl Fn(StateRef) -> bool + 'static) -> Self {
        Self {
            source: Source::Function(Rc::new(get)),
            id: None,
            is_negated: false,
        }
    }

    fn builtin(id: i32, timing: Static, param: i32, get: Get) -> Self {
        Self {
            source: Source::Builtin { timing, param, get },
            id: Some(id),
            is_negated: false,
        }
    }

    /// 逆でない、この番号の条件か
    pub fn is_id(&self, id: i32) -> bool {
        self.id == Some(id) && !self.is_negated
    }

    pub fn negate(mut self) -> Self {
        self.is_negated = !self.is_negated;
        self
    }

    /// 負の番号は逆の条件
    pub fn from_id(id: i32) -> Option<Self> {
        let property = Self::find(id.checked_abs().filter(|&id| id < 65536)?)?;
        Some(if id < 0 { property.negate() } else { property })
    }

    fn find(id: i32) -> Option<Self> {
        let pattern = PATTERNS.iter().find_map(|pattern| {
            let index = numbered_id(id, pattern.first_id, pattern.count)?;
            Some(pattern.property(index))
        });
        pattern.or_else(|| Self::from_entry(|entry| entry.id == id))
    }

    /// `!` で始まる名前は逆の条件
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(name) = name.strip_prefix('!') {
            return Self::from_name(name).map(Self::negate);
        }
        let pattern = PATTERNS.iter().find_map(|pattern| {
            let index = numbered(name, pattern.prefix, pattern.suffix, pattern.count)?;
            Some(pattern.property(index))
        });
        pattern.or_else(|| Self::from_entry(|entry| entry.name == name))
    }

    fn from_entry(matches: impl Fn(&Entry) -> bool) -> Option<Self> {
        let entry = ENTRIES.iter().find(|entry| matches(entry))?;
        Some(Self::builtin(
            entry.id,
            entry.timing,
            entry.param,
            entry.get,
        ))
    }

    /// この画面では値が変わらないか。変わらない条件は、スキンを読んだ後に一度だけ調べる
    pub fn is_static(&self, state: StateRef) -> bool {
        match &self.source {
            Source::Builtin { timing, .. } => timing.applies(state),
            Source::Function(_) => false,
        }
    }

    pub fn get(&self, state: StateRef) -> bool {
        let value = match &self.source {
            Source::Builtin { param, get, .. } => get(state, *param),
            Source::Function(get) => get(state),
        };
        value != self.is_negated
    }
}

fn key_config(state: StateRef, flag: KeyConfigFlag) -> bool {
    let screen = state.screen.key_config();
    screen.is_some_and(|screen| screen.is(state.main, flag))
}

/// ショートカットの編集中だけ成り立つ状態
fn shortcut(state: StateRef, flag: KeyConfigFlag) -> bool {
    key_config(state, KeyConfigFlag::EditingShortcuts) && key_config(state, flag)
}

fn practice_item(state: StateRef, index: i32, is_selected: bool) -> bool {
    state.screen.play().is_some_and(|play| {
        let practice = play.practice();
        play.state() == PlayState::Practice
            && practice
                .visible_item(index as usize)
                .is_some_and(|item| !is_selected || item == practice.selected())
    })
}

const PATTERNS: &[Pattern] = &[
    Pattern {
        first_id: OPTION_PRACTICE_ITEM1,
        count: 16,
        prefix: "practice_item",
        suffix: "",
        get: |state, index| practice_item(state, index, false),
    },
    Pattern {
        first_id: OPTION_PRACTICE_ITEM1_SELECTED,
        count: 16,
        prefix: "practice_item",
        suffix: "_selected",
        get: |state, index| practice_item(state, index, true),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_WAITING_KEYBOARD,
        count: 4,
        prefix: "keyconfig_waiting_slot",
        suffix: "",
        get: |state, slot| key_config(state, KeyConfigFlag::Capturing(slot as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_SHORTCUT_ROW1,
        count: SHORTCUT_VISIBLE_ROWS,
        prefix: "keyconfig_shortcut",
        suffix: "",
        get: |state, row| shortcut(state, KeyConfigFlag::ShortcutRow(row as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_SHORTCUT_ROW1_SELECTED,
        count: SHORTCUT_VISIBLE_ROWS,
        prefix: "keyconfig_shortcut",
        suffix: "_selected",
        get: |state, row| shortcut(state, KeyConfigFlag::ShortcutRowSelected(row as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_KEY1,
        count: KEY_ROWS,
        prefix: "keyconfig_key",
        suffix: "",
        get: |state, key| key_config(state, KeyConfigFlag::Key(key as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_KEY1_SELECTED,
        count: KEY_ROWS,
        prefix: "keyconfig_key",
        suffix: "_selected",
        get: |state, key| key_config(state, KeyConfigFlag::KeySelected(key as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_KEY1_WAITING,
        count: KEY_ROWS,
        prefix: "keyconfig_key",
        suffix: "_waiting",
        get: |state, key| key_config(state, KeyConfigFlag::KeyWaiting(key as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_ROW1,
        count: LIST_ROWS,
        prefix: "keyconfig_row",
        suffix: "",
        get: |state, row| key_config(state, KeyConfigFlag::Row(row as usize)),
    },
    Pattern {
        first_id: OPTION_KEYCONFIG_ROW1_SELECTED,
        count: LIST_ROWS,
        prefix: "keyconfig_row",
        suffix: "_selected",
        get: |state, row| key_config(state, KeyConfigFlag::RowSelected(row as usize)),
    },
];

fn key_config_page(state: StateRef, page: i32) -> bool {
    let screen = state.screen.key_config();
    screen.is_some_and(|screen| screen.lr2_page() == page)
}

fn key_config_mode(state: StateRef, mode: i32) -> bool {
    let screen = state.screen.key_config();
    screen.is_some_and(|screen| screen.mode_index() == mode as usize)
}

/// 選択中のバーの種類
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
enum BarKind {
    Song,
    Directory,
    Grade,
    RandomCourse,
    Executable,
}

fn selected_bar(state: StateRef, kind: i32) -> bool {
    let bar = state
        .screen
        .select()
        .and_then(|select| select.selected_bar());
    bar.is_some_and(|bar| match kind {
        kind if kind == BarKind::Song as i32 => bar.song().is_some(),
        kind if kind == BarKind::Directory as i32 => bar.directory().is_some(),
        kind if kind == BarKind::Grade as i32 => bar.grade().is_some(),
        kind if kind == BarKind::RandomCourse as i32 => bar.random_course().is_some(),
        _ => bar.executable().is_some(),
    })
}

fn is_playable(state: StateRef, _: i32) -> bool {
    let bar = state
        .screen
        .select()
        .and_then(|select| select.selected_bar());
    bar.is_some_and(|bar| {
        bar.song().is_some_and(|bar| bar.song().path().is_some())
            || bar.grade().is_some_and(|bar| bar.exists_all_songs())
            || bar
                .random_course()
                .is_some_and(|bar| bar.exists_all_songs())
            || bar.executable().is_some()
    })
}

/// 選曲画面で、ライバルと比べられるかが `expected` と同じか
fn compares_rival(state: StateRef, expected: i32) -> bool {
    let select = state.screen.select();
    select.is_some_and(|select| {
        (select.rival().is_some() && select.can_compare_rival(state.main)) == (expected != 0)
    })
}

fn is_update_score(state: StateRef, expected: i32) -> bool {
    let updates = state.music_result().map_or_else(
        || state.main.resource.updates_score,
        |result| result.is_score_update_allowed,
    );
    updates == (expected != 0)
}

fn player_gauge_type(state: StateRef) -> Option<i32> {
    match state.play_parts() {
        Some(parts) => Some(parts.gauge(0).gauge_type() as i32),
        None => Some(state.screen.result()?.gauge_type()),
    }
}

fn battle_gauge_type(state: StateRef) -> Option<i32> {
    let parts = state.play_parts().filter(|parts| parts.judge.is_battle())?;
    Some(parts.gauge(1).gauge_type() as i32)
}

fn is_ex_gauge(gauge: i32) -> bool {
    matches!(gauge, 0 | 1 | 4 | 5 | 7 | 8)
}

/// `playing` に含まれるモードでプレイ中か
fn is_play_mode(state: StateRef, modes: &[crate::Mode]) -> bool {
    let mode: Option<BmsPlayerMode> = state.main.resource.play_mode;
    state.screen.play().is_some() && mode.is_some_and(|mode| modes.contains(&mode.mode))
}

fn is_play_state(state: StateRef, matches: impl FnOnce(PlayState) -> bool) -> bool {
    state
        .screen
        .play()
        .is_some_and(|play| matches(play.state()))
}

fn song(state: StateRef, matches: impl FnOnce(&SongData) -> bool) -> bool {
    state.song().is_some_and(matches)
}

fn song_mode(state: StateRef, mode: i32) -> bool {
    song(state, |song| song.mode == mode)
}

fn difficulty(state: StateRef, difficulty: i32) -> bool {
    song(state, |song| match song.difficulty {
        1..=5 => song.difficulty == difficulty,
        _ => difficulty == 0,
    })
}

/// `level` は 0 が VERY HARD、4 が VERY EASY
fn judge_rank(state: StateRef, level: i32) -> bool {
    song(state, |song| {
        let rank = match song.judge {
            judge @ 0..=4 => Some(judge),
            10..35 => Some(0),
            35..60 => Some(1),
            60..85 => Some(2),
            85..110 => Some(3),
            110.. => Some(4),
            _ => None,
        };
        rank == Some(level)
    })
}

fn bar_clear(state: StateRef, clear: i32) -> bool {
    let score = state
        .screen
        .select()
        .and_then(|_| state.screen.score_data());
    score.is_some_and(|score| score.clear == clear)
}

const EXISTS: i32 = 0;
const NOT_EXISTS: i32 = 10;
const SAVED: i32 = 20;

/// `param` はリプレイの番号と、状態の組み合わせ
fn replay(state: StateRef, param: i32) -> bool {
    let (index, status) = ((param % 10) as usize, param / 10 * 10);
    if let Some(select) = state.screen.select() {
        let bar = select.selected_bar().filter(|bar| bar.is_selectable());
        return bar.is_some_and(|bar| bar.has_replay(index) == (status == EXISTS));
    }
    let status = match status {
        EXISTS => ReplayStatus::Exist,
        NOT_EXISTS => ReplayStatus::NotExist,
        _ => ReplayStatus::Saved,
    };
    let result = state.screen.result();
    result.is_some_and(|result| result.replay_status(index) == Some(status))
}

fn selected_replay(state: StateRef, index: i32) -> bool {
    let select = state.screen.select();
    select.is_some_and(|select| select.selected_replay() == Some(index as usize))
}

fn constraint(state: StateRef, constraint: CourseDataConstraint) -> bool {
    let select = state.screen.select();
    select.is_some_and(|select| select.has_constraint(constraint))
}

/// 最後でない `index` 番目の曲か。`-1` なら最後の曲か
fn course_stage(state: StateRef, index: i32) -> bool {
    let resource = &state.main.resource;
    resource.course.as_ref().is_some_and(|course| {
        let is_last = resource.course_index + 1 == course.songs.len();
        if index < 0 {
            is_last
        } else {
            resource.course_index == index as usize && !is_last
        }
    })
}

/// `param` は表示領域と、判定の種類の組み合わせ
fn now_judge(state: StateRef, param: i32) -> bool {
    let Some(parts) = state.play_parts() else {
        return false;
    };
    let judgement = parts.judge.region_judgement((param / 10) as usize);
    let timing = judgement.micro_timing / 1000;
    match param % 10 {
        0 => judgement.judge == 1,
        1 => judgement.judge > 1 && timing > 0,
        2 => judgement.judge > 1 && timing < 0,
        kind => judgement.judge == kind as usize - 1,
    }
}

const SCRATCH: i32 = 10;
const LATE: i32 = 100;

/// 鍵盤と皿を分けた判定。`param` は表示領域と [`SCRATCH`]、[`LATE`] の組み合わせ
fn split_judge(state: StateRef, param: i32) -> bool {
    let judgement = state.play_parts().and_then(|parts| {
        let is_scratch = param / SCRATCH % 10 != 0;
        parts
            .judge
            .split_judgement((param % 10) as usize, is_scratch)
    });
    judgement.is_some_and(|judgement| {
        let is_expected = if param >= LATE {
            judgement.timing_ms < 0
        } else {
            judgement.timing_ms > 0
        };
        judgement.rank > 1 && is_expected
    })
}

/// `param` はプレイヤーと、表示中かの組み合わせ
fn poor_layer(state: StateRef, param: i32) -> bool {
    let (player, is_showing) = ((param / 10) as usize, param % 10 != 0);
    let Some((play, parts)) = state.screen.play().zip(state.play_parts()) else {
        return false;
    };
    (player == 0 || parts.judge.is_battle())
        && play.is_poor_layer_showing(state.main, player) == is_showing
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlayStyle {
    Single,
    Double,
    Battle,
}

impl From<Mode> for PlayStyle {
    fn from(mode: Mode) -> Self {
        if mode.player() == 2 {
            Self::Double
        } else {
            Self::Single
        }
    }
}

fn play_style(state: StateRef) -> PlayStyle {
    let resource = &state.main.resource;
    let style = |mode: Option<Mode>| mode.map_or(PlayStyle::Single, PlayStyle::from);
    if let Some(play) = state.screen.play() {
        return if play.is_battle() {
            PlayStyle::Battle
        } else {
            style(play.mode())
        };
    }
    if state.screen.result().is_some() {
        let is_battle = resource
            .replay
            .as_ref()
            .is_some_and(key_mode_convert::is_battle);
        return if is_battle {
            PlayStyle::Battle
        } else {
            style(resource.model.as_ref().map(|model| model.mode()))
        };
    }
    let mode = match state.screen.select() {
        Some(select) => {
            let bar = select.selected_bar().and_then(|bar| bar.song());
            bar.map(|bar| bar.song().mode)
        }
        None => state.song().map(|song| song.mode),
    };
    let mode = Mode::ALL.into_iter().find(|known| Some(known.id()) == mode);
    let mut setting = ConvertSetting::from_config(&state.main.player);
    if let Some(option) = resource.chart_option.as_ref().filter(|_| state.is_decide()) {
        setting = ConvertSetting::from_replay(option, setting);
    }
    let is_battle = setting.convert == KeyModeConvert::Battle;
    match mode {
        None if is_battle => PlayStyle::Battle,
        None => PlayStyle::Single,
        Some(mode) => match setting.convert.target(mode) {
            Some(_) if is_battle => PlayStyle::Battle,
            converted => converted.unwrap_or(mode).into(),
        },
    }
}

/// DJ LEVEL の下限(27 分のいくつか)。F から AAA の順
const RANKS: [usize; 9] = [0, 6, 9, 12, 15, 18, 21, 24, 28];

fn is_rank(rank: i32, qualifies: impl Fn(usize) -> bool) -> bool {
    let [low, high] = [0, 1].map(|offset| RANKS[rank as usize + offset]);
    qualifies(low) && (high > 27 || !qualifies(high))
}

fn now_rank(state: StateRef, rank: i32) -> bool {
    is_rank(rank, |index| state.score().qualifies_now_rank(index))
}

fn best_rank(state: StateRef, rank: i32) -> bool {
    is_rank(rank, |index| state.score().qualifies_best_rank(index))
}

fn battle_rank(state: StateRef, rank: i32) -> bool {
    let judge = state.play_parts().map(|parts| parts.judge);
    let Some(judge) = judge.filter(|judge| judge.is_battle()) else {
        return false;
    };
    let score = judge.score(1);
    if score.notes == 0 {
        return false;
    }
    let maximum = score.rule_progress_maximum(score.passnotes);
    let rate = if maximum == 0.0 {
        1.0
    } else {
        f64::from(score.rule_score()) / maximum
    };
    is_rank(rank, |index| rate >= index as f64 / 27.0)
}

fn result_2p_rank(state: StateRef, rank: i32) -> bool {
    if state.screen.result().is_none() || !state.is_target_available() {
        return false;
    }
    let rate = state.score().rival().rate;
    is_rank(rank, |index| rate >= index as f32 / 27.0)
}

fn rank(state: StateRef, index: i32) -> bool {
    state.score().qualifies_rank(index as usize)
}

fn judge_exists(state: StateRef, judge: i32) -> bool {
    let judge = judge as usize;
    state.screen.judge_count(judge, true) + state.screen.judge_count(judge, false) > 0
}

/// ゲージが最大値の `range` 割台か
fn gauge_range(state: StateRef, range: i32) -> bool {
    state.play_parts().is_some_and(|parts| {
        let gauge = parts.gauge(0).gauge();
        let border = |range: i32| range as f32 * 0.1 * gauge.property().max;
        (border(range)..border(range + 1)).contains(&gauge.value())
    })
}

fn trophy(state: StateRef, trophy: i32) -> bool {
    let trophy = SongTrophy::ALL[trophy as usize].character();
    let score = state.screen.score_data();
    score.is_some_and(|score| score.trophy.contains(trophy))
}

/// 表示中のスコアと前のスコアを比べる
fn compare_scores(state: StateRef, compare: fn(&ScoreData, &ScoreData) -> bool) -> bool {
    state.screen.result().is_some_and(|result| {
        let score = result.display_score();
        score.is_some_and(|score| compare(score, result.display_old_score()))
    })
}

fn compare_target(state: StateRef, compare: fn(&i32, &i32) -> bool) -> bool {
    let score = state
        .screen
        .result()
        .and_then(|result| result.display_score());
    state.is_target_available()
        && score.is_some_and(|score| compare(&score.rule_score(), &state.score().rival().score))
}

fn compare_battle(state: StateRef, compare: fn(&i32, &i32) -> bool) -> bool {
    let score = state.score();
    state.is_target_available() && compare(&score.exscore(), &score.rival().score)
}

/// 今の曲とコースのクリア
fn result_clears(state: StateRef) -> [Option<i32>; 2] {
    let resource = &state.main.resource;
    let score = match state.screen.result() {
        Some(result) if state.kind() == MainStateType::Result => result.display_score(),
        _ => resource.score.as_ref(),
    };
    [score, resource.course_score.as_ref()].map(|score| score.map(|score| score.clear))
}

fn select_ranking(state: StateRef<'_>) -> Option<Option<&RankingData>> {
    Some(state.screen.select()?.ranking())
}

fn is_ranking_state(state: StateRef, expected: RankingState) -> bool {
    let ranking = select_ranking(state).flatten();
    ranking.is_some_and(|ranking| ranking.state == expected)
}

const FAILED: i32 = ClearType::Failed.id();

use Static::{Always, ExceptSelect, Never, OnResult, Trophy};

const ENTRIES: &[Entry] = &[
    entry(
        OPTION_KEYCONFIG_PAGE_9KEY,
        "keyconfig_page_9key",
        Never,
        1,
        key_config_page,
    ),
    entry(
        OPTION_KEYCONFIG_PAGE_5KEY,
        "keyconfig_page_5key",
        Never,
        2,
        key_config_page,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_5KEYS,
        "keyconfig_mode_5keys",
        Never,
        0,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_5KEYS + 1,
        "keyconfig_mode_7keys",
        Never,
        1,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_5KEYS + 2,
        "keyconfig_mode_9keys",
        Never,
        2,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_5KEYS + 3,
        "keyconfig_mode_10keys",
        Never,
        3,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_5KEYS + 4,
        "keyconfig_mode_14keys",
        Never,
        4,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_5KEYS + 5,
        "keyconfig_mode_24keys",
        Never,
        5,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_MODE_24KEYS_DOUBLE,
        "keyconfig_mode_24keys_double",
        Never,
        6,
        key_config_mode,
    ),
    entry(
        OPTION_KEYCONFIG_2P_SIDE,
        "keyconfig_2p_side",
        Never,
        0,
        |state, _| key_config(state, KeyConfigFlag::RightSide),
    ),
    entry(
        OPTION_KEYCONFIG_WAITING_INPUT,
        "keyconfig_waiting_input",
        Never,
        0,
        |state, _| key_config(state, KeyConfigFlag::WaitingInput),
    ),
    entry(
        OPTION_KEYCONFIG_DEVICE_SELECTING,
        "keyconfig_device_selecting",
        Never,
        0,
        |state, _| key_config(state, KeyConfigFlag::SelectingDevice),
    ),
    entry(
        OPTION_KEYCONFIG_SHORTCUT_EDITOR,
        "keyconfig_shortcut_editor",
        Never,
        0,
        |state, _| key_config(state, KeyConfigFlag::EditingShortcuts),
    ),
    entry(
        OPTION_KEYCONFIG_SHORTCUT_CAPTURING,
        "keyconfig_shortcut_capturing",
        Never,
        0,
        |state, _| key_config(state, KeyConfigFlag::CapturingShortcut),
    ),
    entry(
        OPTION_KEYCONFIG_CONTROLLER2,
        "keyconfig_controller2",
        Never,
        0,
        |state, _| key_config(state, KeyConfigFlag::Controller2),
    ),
    entry(
        OPTION_RESULT_LEVEL_REVIEW_EDITABLE,
        "result_level_review_editable",
        Never,
        0,
        |state, _| {
            let result = state.music_result();
            result.is_some_and(|result| result.editable_level_review.is_some())
        },
    ),
    entry(
        OPTION_TABLE_SONG,
        "table_song",
        ExceptSelect,
        0,
        |state, _| !state.main.resource.table_name().is_empty(),
    ),
    entry(
        OPTION_RANDOMSELECTBAR,
        "randomselectbar",
        Never,
        BarKind::Executable as i32,
        selected_bar,
    ),
    entry(
        OPTION_RANDOMCOURSEBAR,
        "randomcoursebar",
        Never,
        BarKind::RandomCourse as i32,
        selected_bar,
    ),
    entry(OPTION_PLAYABLEBAR, "playablebar", Never, 0, is_playable),
    entry(
        OPTION_NOT_COMPARE_RIVAL,
        "not_compare_rival",
        Never,
        0,
        compares_rival,
    ),
    entry(
        OPTION_COMPARE_RIVAL,
        "compare_rival",
        Never,
        1,
        compares_rival,
    ),
    entry(
        OPTION_SELECT_BAR_NOT_PLAYED,
        "select_bar_not_played",
        Never,
        0,
        |state, _| {
            let is_song = selected_bar(state, BarKind::Song as i32);
            let score = state.screen.score_data();
            (is_song || selected_bar(state, BarKind::Grade as i32))
                && score.is_none_or(|score| score.clear == ClearType::NoPlay.id())
        },
    ),
    entry(
        OPTION_DISABLE_SAVE_SCORE,
        "disable_save_score",
        Never,
        0,
        is_update_score,
    ),
    entry(
        OPTION_ENABLE_SAVE_SCORE,
        "enable_save_score",
        Never,
        1,
        is_update_score,
    ),
    entry(
        OPTION_NO_SAVE_CLEAR,
        "no_save_clear",
        Never,
        1,
        is_update_score,
    ),
    entry(40, "bgaoff", ExceptSelect, 0, |state, _| {
        !state.main.resource.bms.is_bga_on()
    }),
    entry(41, "bgaon", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.is_bga_on()
    }),
    entry(42, "gauge_groove", Never, 0, |state, _| {
        player_gauge_type(state).is_some_and(|gauge| gauge <= 2)
    }),
    entry(43, "gauge_hard", Never, 0, |state, _| {
        player_gauge_type(state).is_some_and(|gauge| gauge >= 3)
    }),
    entry(33, "autoplay_on", Never, 0, |state, _| {
        is_play_mode(state, &[crate::Mode::Autoplay])
    }),
    entry(32, "autoplay_off", Never, 0, |state, _| {
        state.screen.play().is_some() && !is_play_mode(state, &[crate::Mode::Autoplay])
    }),
    entry(82, "replay_off", Never, 0, |state, _| {
        is_play_mode(state, &[crate::Mode::Play, crate::Mode::Practice])
    }),
    entry(84, "replay_playing", Never, 0, |state, _| {
        is_play_mode(state, &[crate::Mode::Replay])
    }),
    entry(
        OPTION_STATE_PRACTICE,
        "state_practice",
        Never,
        0,
        |state, _| is_play_state(state, |state| state == PlayState::Practice),
    ),
    entry(80, "now_loading", Never, 0, |state, _| {
        is_play_state(state, |state| state == PlayState::Preload)
    }),
    entry(81, "loaded", Never, 0, |state, _| {
        is_play_state(state, |state| state != PlayState::Preload)
    }),
    entry(174, "song_no_text", ExceptSelect, 0, |state, _| {
        song(state, |song| !song.has_document())
    }),
    entry(175, "song_text", ExceptSelect, 0, |state, _| {
        song(state, SongData::has_document)
    }),
    entry(172, "chart_no_ln", ExceptSelect, 0, |state, _| {
        song(state, |song| !song.has_any_long_note())
    }),
    entry(173, "chart_ln", ExceptSelect, 0, |state, _| {
        song(state, SongData::has_any_long_note)
    }),
    entry(170, "song_no_bga", ExceptSelect, 0, |state, _| {
        song(state, |song| !song.has_bga())
    }),
    entry(171, "song_bga", ExceptSelect, 0, |state, _| {
        song(state, SongData::has_bga)
    }),
    entry(
        178,
        "chart_no_randomsequence",
        ExceptSelect,
        0,
        |state, _| song(state, |song| !song.has_random_sequence()),
    ),
    entry(179, "chart_randomsequence", ExceptSelect, 0, |state, _| {
        song(state, SongData::has_random_sequence)
    }),
    entry(176, "chart_no_bpmchange", ExceptSelect, 0, |state, _| {
        song(state, |song| song.minbpm == song.maxbpm)
    }),
    entry(177, "chart_bpmchange", ExceptSelect, 0, |state, _| {
        song(state, |song| song.minbpm < song.maxbpm)
    }),
    entry(1177, "chart_bpmstop", ExceptSelect, 0, |state, _| {
        song(state, SongData::has_stop_sequence)
    }),
    entry(
        OPTION_RESOURCE_COMPLETE,
        "chart_resource_complete",
        Never,
        0,
        |state, _| {
            song(state, |song| {
                song.is_resource_checked() && song.content & SongData::CONTENT_MISSING_RESOURCE == 0
            })
        },
    ),
    entry(
        OPTION_RESOURCE_MISSING,
        "chart_resource_missing",
        Never,
        0,
        |state, _| {
            song(state, |song| {
                song.content & SongData::CONTENT_MISSING_RESOURCE != 0
            })
        },
    ),
    entry(
        OPTION_RESOURCE_SOUND_MISSING,
        "chart_resource_sound_missing",
        Never,
        0,
        |state, _| song(state, SongData::has_missing_sound),
    ),
    entry(
        OPTION_RESOURCE_BGA_MISSING,
        "chart_resource_bga_missing",
        Never,
        0,
        |state, _| song(state, SongData::has_missing_bga),
    ),
    entry(150, "chart_difficulty_0", ExceptSelect, 0, difficulty),
    entry(151, "chart_difficulty_1", ExceptSelect, 1, difficulty),
    entry(152, "chart_difficulty_2", ExceptSelect, 2, difficulty),
    entry(153, "chart_difficulty_3", ExceptSelect, 3, difficulty),
    entry(154, "chart_difficulty_4", ExceptSelect, 4, difficulty),
    entry(155, "chart_difficulty_5", ExceptSelect, 5, difficulty),
    entry(180, "chart_judge_veryhard", ExceptSelect, 0, judge_rank),
    entry(181, "chart_judge_hard", ExceptSelect, 1, judge_rank),
    entry(182, "chart_judge_normal", ExceptSelect, 2, judge_rank),
    entry(183, "chart_judge_easy", ExceptSelect, 3, judge_rank),
    entry(184, "chart_judge_veryeasy", ExceptSelect, 4, judge_rank),
    entry(160, "chart_7key", ExceptSelect, 7, song_mode),
    entry(161, "chart_5key", ExceptSelect, 5, song_mode),
    entry(162, "chart_14key", ExceptSelect, 14, song_mode),
    entry(163, "chart_10key", ExceptSelect, 10, song_mode),
    entry(164, "chart_9key", ExceptSelect, 9, song_mode),
    entry(
        OPTION_SELECT_BAR_FAILED,
        "select_bar_failed",
        Never,
        1,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_ASSIST_EASY_CLEARED,
        "select_bar_assist_easy",
        Never,
        2,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_LIGHT_ASSIST_EASY_CLEARED,
        "select_bar_light_assist_easy",
        Never,
        3,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_EASY_CLEARED,
        "select_bar_easy",
        Never,
        4,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_NORMAL_CLEARED,
        "select_bar_normal",
        Never,
        5,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_HARD_CLEARED,
        "select_bar_hard",
        Never,
        6,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_EXHARD_CLEARED,
        "select_bar_exhard",
        Never,
        7,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_FULL_COMBO_CLEARED,
        "select_bar_fullcombo",
        Never,
        8,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_PERFECT_CLEARED,
        "select_bar_perfect",
        Never,
        9,
        bar_clear,
    ),
    entry(
        OPTION_SELECT_BAR_MAX_CLEARED,
        "select_bar_max",
        Never,
        10,
        bar_clear,
    ),
    entry(
        OPTION_REPLAYDATA,
        "replaydata_exist_1",
        Never,
        EXISTS,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA2,
        "replaydata_exist_2",
        Never,
        EXISTS + 1,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA3,
        "replaydata_exist_3",
        Never,
        EXISTS + 2,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA4,
        "replaydata_exist_4",
        Never,
        EXISTS + 3,
        replay,
    ),
    entry(
        OPTION_NO_REPLAYDATA,
        "replaydata_no_1",
        Never,
        NOT_EXISTS,
        replay,
    ),
    entry(
        OPTION_NO_REPLAYDATA2,
        "replaydata_no_2",
        Never,
        NOT_EXISTS + 1,
        replay,
    ),
    entry(
        OPTION_NO_REPLAYDATA3,
        "replaydata_no_3",
        Never,
        NOT_EXISTS + 2,
        replay,
    ),
    entry(
        OPTION_NO_REPLAYDATA4,
        "replaydata_no_4",
        Never,
        NOT_EXISTS + 3,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA_SAVED,
        "replaydata_saved_1",
        Never,
        SAVED,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA2_SAVED,
        "replaydata_saved_2",
        Never,
        SAVED + 1,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA3_SAVED,
        "replaydata_saved_3",
        Never,
        SAVED + 2,
        replay,
    ),
    entry(
        OPTION_REPLAYDATA4_SAVED,
        "replaydata_saved_4",
        Never,
        SAVED + 3,
        replay,
    ),
    entry(
        OPTION_SELECT_REPLAYDATA,
        "select_replaydata_1",
        Never,
        0,
        selected_replay,
    ),
    entry(
        OPTION_SELECT_REPLAYDATA2,
        "select_replaydata_2",
        Never,
        1,
        selected_replay,
    ),
    entry(
        OPTION_SELECT_REPLAYDATA3,
        "select_replaydata_3",
        Never,
        2,
        selected_replay,
    ),
    entry(
        OPTION_SELECT_REPLAYDATA4,
        "select_replaydata_4",
        Never,
        3,
        selected_replay,
    ),
    entry(21, "select_panel1", Never, 1, panel),
    entry(22, "select_panel2", Never, 2, panel),
    entry(23, "select_panel3", Never, 3, panel),
    entry(24, "select_panel4", Never, 4, panel),
    entry(25, "select_panel5", Never, 5, panel),
    entry(26, "select_panel6", Never, 6, panel),
    entry(27, "select_panel7", Never, 7, panel),
    entry(
        2,
        "select_somgbar",
        Never,
        BarKind::Song as i32,
        selected_bar,
    ),
    entry(
        1,
        "select_folderbar",
        Never,
        BarKind::Directory as i32,
        selected_bar,
    ),
    entry(
        3,
        "select_coursebar",
        Never,
        BarKind::Grade as i32,
        selected_bar,
    ),
    entry(
        OPTION_GRADEBAR_CLASS,
        "course_class",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Class),
    ),
    entry(
        OPTION_GRADEBAR_MIRROR,
        "course_mirror",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Mirror),
    ),
    entry(
        OPTION_GRADEBAR_RANDOM,
        "course_random",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Random),
    ),
    entry(
        OPTION_GRADEBAR_NOSPEED,
        "course_nospeed",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::NoSpeed),
    ),
    entry(
        OPTION_GRADEBAR_NOGOOD,
        "course_nogood",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::NoGood),
    ),
    entry(
        OPTION_GRADEBAR_NOGREAT,
        "course_nogreat",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::NoGreat),
    ),
    entry(
        OPTION_GRADEBAR_GAUGE_LR2,
        "course_gauge_lr2",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::GaugeLr2),
    ),
    entry(
        OPTION_GRADEBAR_GAUGE_5KEYS,
        "course_gauge_5keys",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Gauge5Keys),
    ),
    entry(
        OPTION_GRADEBAR_GAUGE_7KEYS,
        "course_gauge_7keys",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Gauge7Keys),
    ),
    entry(
        OPTION_GRADEBAR_GAUGE_9KEYS,
        "course_gauge_9keys",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Gauge9Keys),
    ),
    entry(
        OPTION_GRADEBAR_GAUGE_24KEYS,
        "course_gauge_24keys",
        Never,
        0,
        |state, _| constraint(state, CourseDataConstraint::Gauge24Keys),
    ),
    entry(OPTION_GRADEBAR_LN, "course_ln", Never, 0, |state, _| {
        constraint(state, CourseDataConstraint::Ln)
    }),
    entry(OPTION_GRADEBAR_CN, "course_cn", Never, 0, |state, _| {
        constraint(state, CourseDataConstraint::Cn)
    }),
    entry(OPTION_GRADEBAR_HCN, "course_hcn", Never, 0, |state, _| {
        constraint(state, CourseDataConstraint::Hcn)
    }),
    entry(
        OPTION_COURSE_STAGE1,
        "course_stage1",
        ExceptSelect,
        0,
        course_stage,
    ),
    entry(
        OPTION_COURSE_STAGE2,
        "course_stage2",
        ExceptSelect,
        1,
        course_stage,
    ),
    entry(
        OPTION_COURSE_STAGE3,
        "course_stage3",
        ExceptSelect,
        2,
        course_stage,
    ),
    entry(
        OPTION_COURSE_STAGE4,
        "course_stage4",
        ExceptSelect,
        3,
        course_stage,
    ),
    entry(
        OPTION_COURSE_STAGE_FINAL,
        "course_stage_final",
        ExceptSelect,
        -1,
        course_stage,
    ),
    entry(
        OPTION_MODE_COURSE,
        "mode_course",
        ExceptSelect,
        0,
        |state, _| state.main.resource.course.is_some(),
    ),
    entry(191, "stagefile", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.stagefile().is_some()
    }),
    entry(190, "no_stagefile", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.stagefile().is_none()
    }),
    entry(195, "backbmp", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.backbmp.is_some()
    }),
    entry(194, "no_backbmp", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.backbmp.is_none()
    }),
    entry(193, "banner", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.banner().is_some()
    }),
    entry(192, "no_banner", ExceptSelect, 0, |state, _| {
        state.main.resource.bms.banner().is_none()
    }),
    entry(241, "judge_1p_perfect", Never, 0, now_judge),
    entry(1242, "judge_1p_early", Never, 1, now_judge),
    entry(1243, "judge_1p_late", Never, 2, now_judge),
    entry(261, "judge_2p_perfect", Never, 10, now_judge),
    entry(1262, "judge_2p_early", Never, 11, now_judge),
    entry(1263, "judge_2p_late", Never, 12, now_judge),
    entry(361, "judge_3p_perfect", Never, 20, now_judge),
    entry(1362, "judge_3p_early", Never, 21, now_judge),
    entry(1363, "judge_3p_late", Never, 22, now_judge),
    entry(OPTION_1P_GREAT, "judge_1p_great", Never, 3, now_judge),
    entry(OPTION_1P_GOOD, "judge_1p_good", Never, 4, now_judge),
    entry(OPTION_1P_BAD, "judge_1p_bad", Never, 5, now_judge),
    entry(OPTION_1P_POOR, "judge_1p_poor", Never, 6, now_judge),
    entry(OPTION_1P_MISS, "judge_1p_miss", Never, 7, now_judge),
    entry(OPTION_2P_GREAT, "judge_2p_great", Never, 13, now_judge),
    entry(OPTION_2P_GOOD, "judge_2p_good", Never, 14, now_judge),
    entry(OPTION_2P_BAD, "judge_2p_bad", Never, 15, now_judge),
    entry(OPTION_2P_POOR, "judge_2p_poor", Never, 16, now_judge),
    entry(OPTION_2P_MISS, "judge_2p_miss", Never, 17, now_judge),
    entry(OPTION_3P_GREAT, "judge_3p_great", Never, 23, now_judge),
    entry(OPTION_3P_GOOD, "judge_3p_good", Never, 24, now_judge),
    entry(OPTION_3P_BAD, "judge_3p_bad", Never, 25, now_judge),
    entry(OPTION_3P_POOR, "judge_3p_poor", Never, 26, now_judge),
    entry(OPTION_3P_MISS, "judge_3p_miss", Never, 27, now_judge),
    entry(
        OPTION_1P_POORBGA_OFF,
        "poorbga_1p_off",
        Never,
        0,
        poor_layer,
    ),
    entry(OPTION_1P_POORBGA_ON, "poorbga_1p_on", Never, 1, poor_layer),
    entry(
        OPTION_2P_POORBGA_OFF,
        "poorbga_2p_off",
        Never,
        10,
        poor_layer,
    ),
    entry(OPTION_2P_POORBGA_ON, "poorbga_2p_on", Never, 11, poor_layer),
    entry(
        OPTION_PLAYSTYLE_DOUBLE,
        "playstyle_double",
        ExceptSelect,
        0,
        |state, _| play_style(state) == PlayStyle::Double,
    ),
    entry(
        OPTION_PLAYSTYLE_BATTLE,
        "playstyle_battle",
        ExceptSelect,
        0,
        |state, _| play_style(state) == PlayStyle::Battle,
    ),
    entry(
        OPTION_PLAYSTYLE_DOUBLE_OR_BATTLE,
        "playstyle_double_or_battle",
        ExceptSelect,
        0,
        |state, _| play_style(state) != PlayStyle::Single,
    ),
    entry(
        OPTION_PLAYSTYLE_BATTLE_OR_GHOST_BATTLE,
        "playstyle_battle_or_ghost_battle",
        ExceptSelect,
        0,
        |state, _| play_style(state) == PlayStyle::Battle,
    ),
    entry(
        OPTION_1P_KEYS_EARLY,
        "judge_k1_early",
        Never,
        0,
        split_judge,
    ),
    entry(
        OPTION_1P_KEYS_LATE,
        "judge_k1_late",
        Never,
        LATE,
        split_judge,
    ),
    entry(
        OPTION_2P_KEYS_EARLY,
        "judge_k2_early",
        Never,
        1,
        split_judge,
    ),
    entry(
        OPTION_2P_KEYS_LATE,
        "judge_k2_late",
        Never,
        LATE + 1,
        split_judge,
    ),
    entry(
        OPTION_3P_KEYS_EARLY,
        "judge_k3_early",
        Never,
        2,
        split_judge,
    ),
    entry(
        OPTION_3P_KEYS_LATE,
        "judge_k3_late",
        Never,
        LATE + 2,
        split_judge,
    ),
    entry(
        OPTION_1P_SCRATCH_EARLY,
        "judge_s1_early",
        Never,
        SCRATCH,
        split_judge,
    ),
    entry(
        OPTION_1P_SCRATCH_LATE,
        "judge_s1_late",
        Never,
        LATE + SCRATCH,
        split_judge,
    ),
    entry(
        OPTION_2P_SCRATCH_EARLY,
        "judge_s2_early",
        Never,
        SCRATCH + 1,
        split_judge,
    ),
    entry(
        OPTION_2P_SCRATCH_LATE,
        "judge_s2_late",
        Never,
        LATE + SCRATCH + 1,
        split_judge,
    ),
    entry(
        OPTION_3P_SCRATCH_EARLY,
        "judge_s3_early",
        Never,
        SCRATCH + 2,
        split_judge,
    ),
    entry(
        OPTION_3P_SCRATCH_LATE,
        "judge_s3_late",
        Never,
        LATE + SCRATCH + 2,
        split_judge,
    ),
    entry(
        OPTION_PERFECT_EXIST,
        "judge_perfect_exist",
        OnResult,
        0,
        judge_exists,
    ),
    entry(
        OPTION_GREAT_EXIST,
        "judge_great_exist",
        OnResult,
        1,
        judge_exists,
    ),
    entry(
        OPTION_GOOD_EXIST,
        "judge_good_exist",
        OnResult,
        2,
        judge_exists,
    ),
    entry(
        OPTION_BAD_EXIST,
        "judge_bad_exist",
        OnResult,
        3,
        judge_exists,
    ),
    entry(
        OPTION_POOR_EXIST,
        "judge_poor_exist",
        OnResult,
        4,
        judge_exists,
    ),
    entry(
        OPTION_MISS_EXIST,
        "judge_miss_exist",
        OnResult,
        5,
        judge_exists,
    ),
    entry(
        OPTION_LANECOVER1_CHANGING,
        "lanecover1_changing",
        Never,
        0,
        |state, _| {
            let input = &state.main.input;
            input.is_start_pressed(None) || input.is_select_pressed(None)
        },
    ),
    entry(
        OPTION_LANECOVER1_ON,
        "lanecover1_on",
        Never,
        0,
        |state, _| {
            let parts = state.play_parts();
            parts.is_some_and(|parts| parts.lane(0).config.enablelanecover)
        },
    ),
    entry(OPTION_LIFT1_ON, "lift1_on", Never, 0, |state, _| {
        state
            .play_parts()
            .is_some_and(|parts| parts.lane(0).config.enablelift)
    }),
    entry(OPTION_HIDDEN1_ON, "hidden1_on", Never, 0, |state, _| {
        state
            .play_parts()
            .is_some_and(|parts| parts.lane(0).config.enablehidden)
    }),
    entry(
        OPTION_1P_BORDER_OR_MORE,
        "border_or_more_1p",
        Never,
        0,
        |state, _| {
            state
                .play_parts()
                .is_some_and(|parts| parts.gauge(0).gauge().is_qualified())
        },
    ),
    entry(OPTION_1P_0_9, "gauge_1p_0_10", OnResult, 0, gauge_range),
    entry(OPTION_1P_10_19, "gauge_1p_10_20", OnResult, 1, gauge_range),
    entry(OPTION_1P_20_29, "gauge_1p_20_30", OnResult, 2, gauge_range),
    entry(OPTION_1P_30_39, "gauge_1p_30_40", OnResult, 3, gauge_range),
    entry(OPTION_1P_40_49, "gauge_1p_40_50", OnResult, 4, gauge_range),
    entry(OPTION_1P_50_59, "gauge_1p_50_60", OnResult, 5, gauge_range),
    entry(OPTION_1P_60_69, "gauge_1p_60_70", OnResult, 6, gauge_range),
    entry(OPTION_1P_70_79, "gauge_1p_70_80", OnResult, 7, gauge_range),
    entry(OPTION_1P_80_89, "gauge_1p_80_90", OnResult, 8, gauge_range),
    entry(OPTION_1P_90_99, "gauge_1p_90_100", OnResult, 9, gauge_range),
    entry(OPTION_1P_100, "gauge_1p_100", OnResult, 10, gauge_range),
    entry(200, "rank_1p_aaa", OnResult, 7, now_rank),
    entry(201, "rank_1p_aa", OnResult, 6, now_rank),
    entry(202, "rank_1p_a", OnResult, 5, now_rank),
    entry(203, "rank_1p_b", OnResult, 4, now_rank),
    entry(204, "rank_1p_c", OnResult, 3, now_rank),
    entry(205, "rank_1p_d", OnResult, 2, now_rank),
    entry(206, "rank_1p_e", OnResult, 1, now_rank),
    entry(207, "rank_1p_f", OnResult, 0, now_rank),
    entry(OPTION_2P_AAA, "rank_2p_aaa", Never, 7, battle_rank),
    entry(OPTION_2P_AA, "rank_2p_aa", Never, 6, battle_rank),
    entry(OPTION_2P_A, "rank_2p_a", Never, 5, battle_rank),
    entry(OPTION_2P_B, "rank_2p_b", Never, 4, battle_rank),
    entry(OPTION_2P_C, "rank_2p_c", Never, 3, battle_rank),
    entry(OPTION_2P_D, "rank_2p_d", Never, 2, battle_rank),
    entry(OPTION_2P_E, "rank_2p_e", Never, 1, battle_rank),
    entry(OPTION_2P_F, "rank_2p_f", Never, 0, battle_rank),
    entry(
        OPTION_GAUGE_GROOVE_2P,
        "gauge_groove_2p",
        Never,
        0,
        |state, _| battle_gauge_type(state).is_some_and(|gauge| gauge <= 2),
    ),
    entry(
        OPTION_GAUGE_HARD_2P,
        "gauge_hard_2p",
        Never,
        0,
        |state, _| battle_gauge_type(state).is_some_and(|gauge| gauge >= 3),
    ),
    entry(OPTION_GAUGE_EX_2P, "gauge_ex_2p", Never, 0, |state, _| {
        battle_gauge_type(state).is_some_and(is_ex_gauge)
    }),
    entry(
        OPTION_RESULT_AAA_1P,
        "rank_result_1p_aaa",
        OnResult,
        7,
        now_rank,
    ),
    entry(
        OPTION_RESULT_AA_1P,
        "rank_result_1p_aa",
        OnResult,
        6,
        now_rank,
    ),
    entry(
        OPTION_RESULT_A_1P,
        "rank_result_1p_a",
        OnResult,
        5,
        now_rank,
    ),
    entry(
        OPTION_RESULT_B_1P,
        "rank_result_1p_b",
        OnResult,
        4,
        now_rank,
    ),
    entry(
        OPTION_RESULT_C_1P,
        "rank_result_1p_c",
        OnResult,
        3,
        now_rank,
    ),
    entry(
        OPTION_RESULT_D_1P,
        "rank_result_1p_d",
        OnResult,
        2,
        now_rank,
    ),
    entry(
        OPTION_RESULT_E_1P,
        "rank_result_1p_e",
        OnResult,
        1,
        now_rank,
    ),
    entry(
        OPTION_RESULT_F_1P,
        "rank_result_1p_f",
        OnResult,
        0,
        now_rank,
    ),
    entry(
        OPTION_RESULT_AAA_2P,
        "rank_result_2p_aaa",
        Never,
        7,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_AA_2P,
        "rank_result_2p_aa",
        Never,
        6,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_A_2P,
        "rank_result_2p_a",
        Never,
        5,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_B_2P,
        "rank_result_2p_b",
        Never,
        4,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_C_2P,
        "rank_result_2p_c",
        Never,
        3,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_D_2P,
        "rank_result_2p_d",
        Never,
        2,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_E_2P,
        "rank_result_2p_e",
        Never,
        1,
        result_2p_rank,
    ),
    entry(
        OPTION_RESULT_F_2P,
        "rank_result_2p_f",
        Never,
        0,
        result_2p_rank,
    ),
    entry(
        OPTION_DISABLE_RESULTFLIP,
        "resultflip_disabled",
        Always,
        0,
        |_, _| true,
    ),
    entry(
        OPTION_ENABLE_RESULTFLIP,
        "resultflip_enabled",
        Always,
        0,
        |_, _| false,
    ),
    entry(340, "rank_now_1p_aaa", OnResult, 7, now_rank),
    entry(341, "rank_now_1p_aa", OnResult, 6, now_rank),
    entry(342, "rank_now_1p_a", OnResult, 5, now_rank),
    entry(343, "rank_now_1p_b", OnResult, 4, now_rank),
    entry(344, "rank_now_1p_c", OnResult, 3, now_rank),
    entry(345, "rank_now_1p_d", OnResult, 2, now_rank),
    entry(346, "rank_now_1p_e", OnResult, 1, now_rank),
    entry(347, "rank_now_1p_f", OnResult, 0, now_rank),
    entry(320, "rank_best_1p_aaa", OnResult, 7, best_rank),
    entry(321, "rank_best_1p_aa", OnResult, 6, best_rank),
    entry(322, "rank_best_1p_a", OnResult, 5, best_rank),
    entry(323, "rank_best_1p_b", OnResult, 4, best_rank),
    entry(324, "rank_best_1p_c", OnResult, 3, best_rank),
    entry(325, "rank_best_1p_d", OnResult, 2, best_rank),
    entry(326, "rank_best_1p_e", OnResult, 1, best_rank),
    entry(327, "rank_best_1p_f", OnResult, 0, best_rank),
    entry(OPTION_AAA, "rank_aaa", OnResult, 24, rank),
    entry(OPTION_AA, "rank_aa", OnResult, 21, rank),
    entry(OPTION_A, "rank_a", OnResult, 18, rank),
    entry(OPTION_B, "rank_b", OnResult, 15, rank),
    entry(OPTION_C, "rank_c", OnResult, 12, rank),
    entry(OPTION_D, "rank_d", OnResult, 9, rank),
    entry(OPTION_E, "rank_e", OnResult, 6, rank),
    entry(OPTION_F, "rank_f", OnResult, 0, rank),
    entry(OPTION_UPDATE_SCORE, "update_score", Never, 0, |state, _| {
        compare_scores(state, |score, old| score.rule_score() > old.rule_score())
    }),
    entry(OPTION_DRAW_SCORE, "draw_score", Never, 0, |state, _| {
        compare_scores(state, |score, old| score.rule_score() == old.rule_score())
    }),
    entry(
        OPTION_UPDATE_MAXCOMBO,
        "update_maxcombo",
        Never,
        0,
        |state, _| compare_scores(state, |score, old| score.maxcombo > old.maxcombo),
    ),
    entry(
        OPTION_DRAW_MAXCOMBO,
        "draw_maxcombo",
        Never,
        0,
        |state, _| compare_scores(state, |score, old| score.maxcombo == old.maxcombo),
    ),
    entry(
        OPTION_UPDATE_MISSCOUNT,
        "update_misscount",
        Never,
        0,
        |state, _| compare_scores(state, |score, old| score.minbp < old.minbp),
    ),
    entry(
        OPTION_DRAW_MISSCOUNT,
        "draw_misscount",
        Never,
        0,
        |state, _| compare_scores(state, |score, old| score.minbp == old.minbp),
    ),
    entry(
        OPTION_UPDATE_SCORERANK,
        "update_scorerank",
        Never,
        0,
        |state, _| state.score().now_rate() > state.score().best().rate,
    ),
    entry(
        OPTION_DRAW_SCORERANK,
        "draw_scorerank",
        Never,
        0,
        |state, _| state.score().now_rate() == state.score().best().rate,
    ),
    entry(
        OPTION_UPDATE_TARGET,
        "update_target",
        Never,
        0,
        |state, _| compare_target(state, i32::gt),
    ),
    entry(OPTION_DRAW_TARGET, "draw_target", Never, 0, |state, _| {
        compare_target(state, i32::eq)
    }),
    entry(OPTION_RESULT_CLEAR, "result_clear", Never, 0, |state, _| {
        let [score, course] = result_clears(state);
        score.is_some_and(|clear| clear != FAILED) && course != Some(FAILED)
    }),
    entry(OPTION_RESULT_FAIL, "result_fail", Never, 0, |state, _| {
        result_clears(state).contains(&Some(FAILED))
    }),
    entry(352, "result_1pwin", Never, 0, |state, _| {
        compare_battle(state, i32::gt)
    }),
    entry(353, "result_2pwin", Never, 0, |state, _| {
        compare_battle(state, i32::lt)
    }),
    entry(354, "result_draw", Never, 0, |state, _| {
        compare_battle(state, i32::eq)
    }),
    entry(50, "ir_offline", Always, 0, |state, _| {
        state.main.ir.is_empty()
    }),
    entry(51, "ir_online", Always, 0, |state, _| {
        !state.main.ir.is_empty()
    }),
    entry(OPTION_IR_NOPLAYER, "ir_no_player", Never, 0, |state, _| {
        is_ranking_state(state, RankingState::Finish)
            && state
                .ranking()
                .is_some_and(|(ranking, _)| ranking.total_player() == 0)
    }),
    entry(OPTION_IR_FAILED, "ir_failed", Never, 0, |state, _| {
        is_ranking_state(state, RankingState::Fail)
    }),
    entry(OPTION_IR_BUSY, "ir_busy", Never, 0, |state, _| {
        is_ranking_state(state, RankingState::Access)
    }),
    entry(OPTION_IR_WAITING, "ir_waiting", Never, 0, |state, _| {
        select_ranking(state).is_some_and(|ranking| ranking.is_none())
    }),
    entry(1160, "chart_24key", ExceptSelect, 25, song_mode),
    entry(1161, "chart_48key", ExceptSelect, 50, song_mode),
    entry(1046, "gauge_ex", Never, 0, |state, _| {
        player_gauge_type(state).is_some_and(is_ex_gauge)
    }),
    entry(
        OPTION_CLEAR_EASY,
        "trophy_gauge_easy",
        Trophy,
        SongTrophy::Easy as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_GROOVE,
        "trophy_gauge_normal",
        Trophy,
        SongTrophy::Groove as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_HARD,
        "trophy_gauge_hard",
        Trophy,
        SongTrophy::Hard as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_EXHARD,
        "trophy_gauge_exhard",
        Trophy,
        SongTrophy::ExHard as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_NORMAL,
        "trophy_option_normal",
        Trophy,
        SongTrophy::Normal as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_MIRROR,
        "trophy_option_mirror",
        Trophy,
        SongTrophy::Mirror as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_RANDOM,
        "trophy_option_random",
        Trophy,
        SongTrophy::Random as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_RRANDOM,
        "trophy_option_rrandom",
        Trophy,
        SongTrophy::RRandom as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_SRANDOM,
        "trophy_option_srandom",
        Trophy,
        SongTrophy::SRandom as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_SPIRAL,
        "trophy_option_spiral",
        Trophy,
        SongTrophy::Spiral as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_HRANDOM,
        "trophy_option_hrandom",
        Trophy,
        SongTrophy::HRandom as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_ALLSCR,
        "trophy_option_allscr",
        Trophy,
        SongTrophy::AllScr as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_EXRANDOM,
        "trophy_option_exrandom",
        Trophy,
        SongTrophy::ExRandom as i32,
        trophy,
    ),
    entry(
        OPTION_CLEAR_EXSRANDOM,
        "trophy_option_exsrandom",
        Trophy,
        SongTrophy::ExSRandom as i32,
        trophy,
    ),
    entry(OPTION_CONSTANT, "constant", Never, 0, |state, _| {
        if state.screen.key_config().is_some() {
            return key_config_page(state, 0);
        }
        state.kind() != MainStateType::SkinConfig
            && play_config(state, 0).is_some_and(|config| config.enable_constant)
    }),
];

fn panel(state: StateRef, panel: i32) -> bool {
    state.screen.panel_state() == panel
}

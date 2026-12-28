use std::rc::Rc;
use std::sync::Arc;

use super::{Entry, StringProperty, entry, numbered, numbered_id, play_config, ranked_score};
use crate::main_context::{Request, VERSION};
use crate::main_state::key_config::{
    KEY_ROWS, LIST_ROWS, SHORTCUT_VISIBLE_ROWS, SLOT_CONTROLLER1, SLOT_CONTROLLER2, SLOT_COUNT,
    SLOT_KEYBOARD, SLOT_MIDI,
};
use crate::main_state::{KeyConfigText, StateMut, StateRef};
use crate::play::{NoteVisibility, SecondaryScoringRule};
use crate::skin::skin_property::*;
use crate::song::SongData;
use crate::{MainStateType, java_text};

/// 入力欄の内容を書く。入力を始めた時点の対象に書くため、[`bind`](StringWriter::bind) してから使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringWriter {
    Search,
    LevelReview,
}

/// 書く対象を決めた [`StringWriter`]
pub enum BoundWriter {
    Search,
    LevelReview { song: Arc<SongData>, lnmode: i32 },
}

impl StringWriter {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            30 => Some(Self::Search),
            STRING_LEVELREVIEW => Some(Self::LevelReview),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "searchword" => Some(Self::Search),
            "levelreview" => Some(Self::LevelReview),
            _ => None,
        }
    }

    /// 今の画面で書けなければ `None`
    pub fn bind(self, state: StateRef) -> Option<BoundWriter> {
        match self {
            Self::Search => Some(BoundWriter::Search),
            Self::LevelReview => {
                if let Some(result) = state.music_result() {
                    let (song, lnmode) = result.editable_level_review?;
                    let song = song.clone();
                    return Some(BoundWriter::LevelReview { song, lnmode });
                }
                let song = review_chart(state)?;
                let lnmode = state.main.review_ln_mode(&song);
                Some(BoundWriter::LevelReview { song, lnmode })
            }
        }
    }
}

impl BoundWriter {
    pub fn write(&self, state: &mut StateMut, value: &str) {
        match self {
            Self::Search => {
                if let Some(select) = state.screen.select_mut() {
                    select.search(state.main, value);
                }
            }
            Self::LevelReview { song, lnmode } => write_level_review(state, song, *lnmode, value),
        }
    }
}

/// 空欄は評価なし。負の値や数でないものは無視する
fn write_level_review(state: &mut StateMut, song: &Arc<SongData>, lnmode: i32, input: &str) {
    let text = input.trim_matches(java_text::is_whitespace);
    if java_text::utf16_len(text) > 1024 {
        return;
    }
    let Some(level) = parse_level(text) else {
        return;
    };
    if song
        .review()
        .is_some_and(|review| review.level_review() == level)
    {
        return;
    }
    let mut reviewed = SongData::clone(song);
    if !state
        .main
        .library
        .database
        .set_song_review_level(&mut reviewed, level)
    {
        return;
    }
    let sha256 = song.sha256().to_string();
    update_reviewed_song(state, &reviewed);
    state.main.request(Request::SyncReviewLevel {
        sha256,
        level,
        lnmode,
    });
}

/// 表示中の同じ譜面にも評価を反映する
fn update_reviewed_song(state: &mut StateMut, reviewed: &SongData) {
    let is_same = |song: &SongData| song.sha256() == reviewed.sha256();
    if let Some(song) = &mut state.main.resource.song
        && is_same(song)
    {
        Arc::make_mut(song).set_song_review(reviewed.review().cloned());
    }
    let bar = state
        .screen
        .select()
        .and_then(|select| select.selected_bar());
    if let Some(bar) = bar.and_then(|bar| bar.song())
        && is_same(&bar.song())
    {
        bar.update_song(|song| song.set_song_review(reviewed.review().cloned()));
    }
}

/// 十進数。0 以外の値が 0 に丸まるほど小さい数は受け付けない
fn parse_level(text: &str) -> Option<f64> {
    if text.is_empty() {
        return Some(0.0);
    }
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(index) => (&text[..index], Some(&text[index + 1..])),
        None => (text, None),
    };
    let digits = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
    let is_decimal = digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.contains(|c: char| c.is_ascii_digit())
        && exponent.is_none_or(|exponent| java_text::parse_int(exponent).is_some());
    let level: f64 = text.parse().ok().filter(|_| is_decimal)?;
    let is_zero = !digits.contains(|c: char| ('1'..='9').contains(&c));
    let is_positive = is_zero || !mantissa.starts_with('-');
    (is_positive && level.is_finite() && (level != 0.0 || is_zero)).then_some(level.abs())
}

/// 難易度を評価できる譜面
fn review_chart(state: StateRef) -> Option<Arc<SongData>> {
    if state.kind() == MainStateType::Result {
        let (song, _) = state.music_result()?.editable_level_review?;
        return Some(song.clone());
    }
    let bar = state.screen.select()?.selected_bar()?.song()?;
    Some(bar.song()).filter(|song| bar.exists_song() && !song.sha256().is_empty())
}

pub fn by_id(id: i32) -> Option<StringProperty> {
    let pattern = PATTERNS.iter().find_map(|pattern| {
        let index = numbered_id(id, pattern.first_id?, pattern.count)?;
        Some(pattern.property(index))
    });
    pattern.or_else(|| find(|entry| entry.id == id))
}

pub fn by_name(name: &str) -> Option<StringProperty> {
    let pattern = PATTERNS.iter().find_map(|pattern| {
        let index = pattern
            .names
            .iter()
            .find_map(|(prefix, suffix)| numbered(name, prefix, suffix, pattern.count))?;
        // 前のターゲットは近い順に番号が付く
        let index = if pattern.is_reversed {
            pattern.count - 1 - index
        } else {
            index
        };
        Some(pattern.property(index))
    });
    pattern.or_else(|| find(|entry| entry.name == name))
}

fn find(matches: impl Fn(&Entry<String>) -> bool) -> Option<StringProperty> {
    ENTRIES
        .iter()
        .find(|entry| matches(entry))
        .map(Entry::property)
}

/// 番号の付いた文字
struct Pattern {
    /// `None` なら名前でだけ参照できる
    first_id: Option<i32>,
    count: usize,
    names: &'static [(&'static str, &'static str)],
    is_reversed: bool,
    get: fn(StateRef, usize) -> String,
}

impl Pattern {
    fn property(&self, index: usize) -> StringProperty {
        let get = self.get;
        Rc::new(move |state| get(state, index))
    }
}

const fn pattern(
    first_id: i32,
    count: usize,
    names: &'static [(&'static str, &'static str)],
    get: fn(StateRef, usize) -> String,
) -> Pattern {
    Pattern {
        first_id: Some(first_id),
        count,
        names,
        is_reversed: false,
        get,
    }
}

fn key_config(state: StateRef, text: KeyConfigText) -> String {
    let screen = state.screen.key_config();
    screen.map_or_else(String::new, |screen| screen.text(state.main, text))
}

fn practice(
    state: StateRef,
    index: usize,
    get: fn(&crate::play::PracticeConfiguration, usize) -> Option<String>,
) -> String {
    let play = state.screen.play();
    play.and_then(|play| get(play.practice(), index))
        .unwrap_or_default()
}

const PATTERNS: &[Pattern] = &[
    Pattern {
        first_id: None,
        count: 54,
        names: &[("key", "")],
        is_reversed: false,
        get: |state, key| key_config(state, KeyConfigText::KeyAssign(key)),
    },
    pattern(
        STRING_KEYCONFIG_SLOT1,
        SLOT_COUNT,
        &[("keyconfig_slot", "")],
        |state, slot| key_config(state, KeyConfigText::Slot(slot)),
    ),
    pattern(
        STRING_KEYCONFIG_SHORTCUT_ROW1_LABEL,
        SHORTCUT_VISIBLE_ROWS,
        &[("keyconfig_shortcut", "_label")],
        |state, row| key_config(state, KeyConfigText::ShortcutLabel(row)),
    ),
    pattern(
        STRING_KEYCONFIG_SHORTCUT_ROW1_BINDING,
        SHORTCUT_VISIBLE_ROWS,
        &[("keyconfig_shortcut", "_binding")],
        |state, row| key_config(state, KeyConfigText::ShortcutBinding(row)),
    ),
    pattern(
        STRING_KEYCONFIG_SHORTCUT_ROW1_SCOPE,
        SHORTCUT_VISIBLE_ROWS,
        &[("keyconfig_shortcut", "_scope")],
        |state, row| key_config(state, KeyConfigText::ShortcutScope(row)),
    ),
    pattern(
        STRING_KEYCONFIG_KEY1_LABEL,
        KEY_ROWS,
        &[("keyconfig_key", "_label")],
        |state, key| key_config(state, KeyConfigText::KeyLabel(key)),
    ),
    pattern(
        STRING_KEYCONFIG_KEY1_KEYBOARD,
        KEY_ROWS,
        &[("keyconfig_key", "_keyboard")],
        |state, key| key_config(state, KeyConfigText::Key(key, SLOT_KEYBOARD)),
    ),
    pattern(
        STRING_KEYCONFIG_KEY1_CONTROLLER1,
        KEY_ROWS,
        &[("keyconfig_key", "_controller1")],
        |state, key| key_config(state, KeyConfigText::Key(key, SLOT_CONTROLLER1)),
    ),
    pattern(
        STRING_KEYCONFIG_KEY1_CONTROLLER2,
        KEY_ROWS,
        &[("keyconfig_key", "_controller2")],
        |state, key| key_config(state, KeyConfigText::Key(key, SLOT_CONTROLLER2)),
    ),
    pattern(
        STRING_KEYCONFIG_KEY1_MIDI,
        KEY_ROWS,
        &[("keyconfig_key", "_midi")],
        |state, key| key_config(state, KeyConfigText::Key(key, SLOT_MIDI)),
    ),
    pattern(
        STRING_KEYCONFIG_ROW1_LABEL,
        LIST_ROWS,
        &[("keyconfig_row", "_label")],
        |state, row| key_config(state, KeyConfigText::RowLabel(row)),
    ),
    pattern(
        STRING_KEYCONFIG_ROW1_KEYBOARD,
        LIST_ROWS,
        &[("keyconfig_row", "_keyboard")],
        |state, row| key_config(state, KeyConfigText::Row(row, SLOT_KEYBOARD)),
    ),
    pattern(
        STRING_KEYCONFIG_ROW1_CONTROLLER1,
        LIST_ROWS,
        &[("keyconfig_row", "_controller1")],
        |state, row| key_config(state, KeyConfigText::Row(row, SLOT_CONTROLLER1)),
    ),
    pattern(
        STRING_KEYCONFIG_ROW1_CONTROLLER2,
        LIST_ROWS,
        &[("keyconfig_row", "_controller2")],
        |state, row| key_config(state, KeyConfigText::Row(row, SLOT_CONTROLLER2)),
    ),
    pattern(
        STRING_KEYCONFIG_ROW1_MIDI,
        LIST_ROWS,
        &[("keyconfig_row", "_midi")],
        |state, row| key_config(state, KeyConfigText::Row(row, SLOT_MIDI)),
    ),
    pattern(
        STRING_SKIN_CUSTOMIZE_CATEGORY1,
        10,
        &[("skincategory", "")],
        |state, index| {
            let screen = state.screen.skin_config();
            screen.map_or_else(String::new, |screen| screen.category_name(index))
        },
    ),
    pattern(
        STRING_SKIN_CUSTOMIZE_ITEM1,
        10,
        &[("skinitem", "")],
        |state, index| {
            let screen = state.screen.skin_config();
            screen.map_or_else(String::new, |screen| screen.display_value(index))
        },
    ),
    pattern(
        STRING_RANKING1_NAME,
        10,
        &[("rankingname", "")],
        |state, index| {
            let ranked = ranked_score(state, index);
            ranked.map_or_else(String::new, |ranked| ranked.score.player.clone())
        },
    ),
    pattern(
        STRING_COURSE1_TITLE,
        10,
        &[("coursetitle", "")],
        |state, index| course_title(state, index).unwrap_or_default(),
    ),
    Pattern {
        first_id: Some(200),
        count: 10,
        names: &[("targetnamep", "")],
        is_reversed: true,
        get: |state, index| target_name(state, index as isize - 10),
    },
    pattern(210, 10, &[("targetnamen", "")], |state, index| {
        target_name(state, index as isize + 1)
    }),
    pattern(
        STRING_PRACTICE_ITEM1,
        16,
        &[("practice_item", "")],
        |state, index| {
            practice(state, index, |practice, index| {
                practice.visible_item_text(index)
            })
        },
    ),
    pattern(
        STRING_PRACTICE_ITEM_LABEL1,
        16,
        &[("practice_item", "_label"), ("practice_item_label", "")],
        |state, index| {
            practice(state, index, |practice, index| {
                Some(practice.visible_item(index)?.label().into())
            })
        },
    ),
    pattern(
        STRING_PRACTICE_ITEM_VALUE1,
        16,
        &[("practice_item", "_value"), ("practice_item_value", "")],
        |state, index| {
            practice(state, index, |practice, index| {
                Some(practice.value(practice.visible_item(index)?))
            })
        },
    ),
];

/// 今のターゲットから `offset` だけ離れたターゲットの名前
fn target_name(state: StateRef, offset: isize) -> String {
    let targets = &state.main.targets;
    let current = targets
        .iter()
        .position(|target| *target == state.main.player.targetid);
    current.map_or_else(String::new, |current| {
        let index = (current as isize + offset).rem_euclid(targets.len() as isize);
        state.main.target_name(&targets[index as usize])
    })
}

fn course_title(state: StateRef, index: usize) -> Option<String> {
    let title = |title: &str, exists: bool| {
        if exists {
            title.to_string()
        } else {
            format!("(no song) {title}")
        }
    };
    let Some(select) = state.screen.select() else {
        let course = state.main.resource.course.as_ref()?;
        return Some(course.songs.get(index)?.as_ref()?.title.clone());
    };
    let bar = select.selected_bar()?;
    if let Some(bar) = bar.grade() {
        return Some(match bar.songs().get(index)? {
            Some(song) => title(&song.title, song.path().is_some()),
            None => title("----", false),
        });
    }
    let course = bar.random_course()?.course();
    let stage = course.stages.get(index)?;
    Some(stage.title.clone().unwrap_or_else(|| "----".into()))
}

fn song(state: StateRef, get: impl FnOnce(&SongData) -> String) -> String {
    state.song().map_or_else(String::new, get)
}

/// フォルダやコースを選んでいるか、コースのプレイ中なら、その名前
fn list_title(state: StateRef) -> Option<String> {
    if let Some(select) = state.screen.select() {
        let bar = select.selected_bar()?;
        let is_list =
            bar.directory().is_some() || bar.grade().is_some() || bar.random_course().is_some();
        return is_list.then(|| bar.title());
    }
    let shows_course = matches!(
        state.kind(),
        MainStateType::Decide | MainStateType::CourseResult
    );
    let title = state.main.resource.course_title().filter(|_| shows_course);
    title.map(str::to_string)
}

fn note_visibility(state: StateRef, side: i32) -> String {
    let config = play_config(state, side as usize);
    config.map_or_else(String::new, |config| {
        NoteVisibility::of(config.note_visibility).label().into()
    })
}

/// スコア計算のルールの名前。`is_configured` が 1 なら設定された値、0 なら実際に使うもの
fn scoring_rule(state: StateRef, is_configured: i32) -> String {
    let is_configured = is_configured != 0;
    let rule = match state.kind() {
        MainStateType::MusicSelect => {
            let select = state.screen.select();
            select.and_then(|select| select.primary_scoring_rule(state.main, is_configured))
        }
        MainStateType::Play | MainStateType::Result | MainStateType::CourseResult => {
            let resource = &state.main.resource;
            let selection = resource.primary_scoring_selection();
            Some(
                if state.kind() == MainStateType::CourseResult || resource.course_models.is_some() {
                    SecondaryScoringRule::Beatoraja
                } else if is_configured {
                    selection.requested
                } else {
                    selection.effective
                },
            )
        }
        _ => None,
    };
    rule.map_or_else(String::new, |rule| rule.display_name().into())
}

fn rival_name(state: StateRef, _: i32) -> String {
    let resource = &state.main.resource;
    if let Some(select) = state.screen.select() {
        let rival = select
            .rival()
            .filter(|_| select.can_compare_rival(state.main));
        return rival
            .and_then(|rival| rival.name.clone())
            .unwrap_or_default();
    }
    if state.is_decide() {
        let rival = resource.rival_score.as_ref();
        return rival.map_or_else(String::new, |rival| rival.player.clone());
    }
    target_player(state)
}

fn target_player(state: StateRef) -> String {
    let is_played = state.screen.play().is_some() || state.screen.result().is_some();
    let target = state.main.resource.target_score.as_ref();
    target
        .filter(|_| !is_played || state.is_target_available())
        .map_or_else(String::new, |target| target.player.clone())
}

/// `field` が 0 なら名前、1 なら作者
fn skin_credit(state: StateRef, field: i32) -> String {
    let credit = match state.screen.skin_config() {
        Some(screen) => screen.selected_skin(),
        None => {
            let credit = state.main.skin.credit.as_ref();
            credit.map(|(name, author)| (name.as_str(), author.as_str()))
        }
    };
    let (name, author) = credit.unwrap_or_default();
    if field == 0 { name } else { author }.into()
}

const ENTRIES: &[Entry<String>] = &[
    entry(
        STRING_NOTE_VISIBILITY_1P,
        "note_visibility1p",
        0,
        note_visibility,
    ),
    entry(
        STRING_NOTE_VISIBILITY_2P,
        "note_visibility2p",
        1,
        note_visibility,
    ),
    entry(
        STRING_PRIMARY_SCORING_RULE,
        "primary_scoring_rule",
        0,
        scoring_rule,
    ),
    entry(
        STRING_DISPLAY_SCORING_RULE,
        "display_scoring_rule",
        0,
        |state, is_configured| match state.music_result() {
            Some(result) => result.scoring_rule_name,
            None => scoring_rule(state, is_configured),
        },
    ),
    entry(
        STRING_CONFIGURED_PRIMARY_SCORING_RULE,
        "configured_primary_scoring_rule",
        1,
        scoring_rule,
    ),
    entry(STRING_SCORING_RULE, "scoring_rule", 0, |state, _| {
        let result = state.music_result();
        result.map_or_else(String::new, |result| result.scoring_summary)
    }),
    entry(STRING_KEYCONFIG_MODE, "keyconfig_mode", 0, |state, _| {
        key_config(state, KeyConfigText::Mode)
    }),
    entry(
        STRING_KEYCONFIG_TARGET,
        "keyconfig_target",
        0,
        |state, _| key_config(state, KeyConfigText::Target),
    ),
    entry(
        STRING_KEYCONFIG_CONTROLLER1,
        "keyconfig_controller1",
        0,
        |state, _| key_config(state, KeyConfigText::Controller(0)),
    ),
    entry(
        STRING_KEYCONFIG_CONTROLLER2,
        "keyconfig_controller2",
        0,
        |state, _| key_config(state, KeyConfigText::Controller(1)),
    ),
    entry(
        STRING_KEYCONFIG_INPUT_DEVICE,
        "keyconfig_input_device",
        0,
        |state, _| key_config(state, KeyConfigText::InputDevice),
    ),
    entry(
        STRING_KEYCONFIG_STATUS,
        "keyconfig_status",
        0,
        |state, _| key_config(state, KeyConfigText::Status),
    ),
    entry(
        STRING_KEYCONFIG_MUSICSELECT_INPUT,
        "keyconfig_musicselect_input",
        0,
        |state, _| key_config(state, KeyConfigText::MusicSelectInput),
    ),
    entry(
        STRING_KEYCONFIG_POSITION,
        "keyconfig_position",
        0,
        |state, _| key_config(state, KeyConfigText::Position),
    ),
    entry(
        STRING_KEYCONFIG_SHORTCUT_STATUS,
        "keyconfig_shortcut_status",
        0,
        |state, _| key_config(state, KeyConfigText::ShortcutStatus),
    ),
    entry(
        STRING_KEYCONFIG_SHORTCUT_POSITION,
        "keyconfig_shortcut_position",
        0,
        |state, _| key_config(state, KeyConfigText::ShortcutPosition),
    ),
    entry(
        STRING_PRIMARY_SCORING_DETAILS,
        "primary_scoring_details",
        0,
        |state, _| {
            let result = state.music_result();
            result.map_or_else(String::new, |result| result.primary_scoring_details)
        },
    ),
    entry(1, "rival", 0, rival_name),
    entry(2, "player", 0, |state, _| state.main.player.name.clone()),
    entry(3, "target", 0, |state, _| {
        let Some(select) = state.screen.select() else {
            return target_player(state);
        };
        let id = &state.main.player.targetid;
        let is_other_player = id.starts_with("IR_") || id.starts_with("RIVAL_");
        if is_other_player && !select.can_compare_rival(state.main) {
            return String::new();
        }
        state.main.target_name(id)
    }),
    entry(10, "title", 0, |state, _| {
        list_title(state).unwrap_or_else(|| song(state, |song| song.title.clone()))
    }),
    entry(11, "subtitle", 0, |state, _| {
        song(state, |song| song.subtitle.clone())
    }),
    entry(12, "fulltitle", 0, |state, _| {
        list_title(state).unwrap_or_else(|| song(state, SongData::full_title))
    }),
    entry(13, "genre", 0, |state, _| {
        song(state, |song| song.genre.clone())
    }),
    entry(14, "artist", 0, |state, _| {
        song(state, |song| song.artist.clone())
    }),
    entry(15, "subartist", 0, |state, _| {
        song(state, |song| song.subartist.clone())
    }),
    entry(16, "fullartist", 0, |state, _| {
        song(state, SongData::full_artist)
    }),
    entry(STRING_LEVELREVIEW, "levelreview", 0, |state, _| {
        let song = review_chart(state);
        let review = song.as_ref().and_then(|song| song.review());
        review.map_or_else(String::new, |review| review.level_review_text().into())
    }),
    entry(30, "searchword", 0, |_, _| String::new()),
    entry(60, "mode", 0, |state, _| {
        state.main.player.mode_filter().display_name().into()
    }),
    entry(61, "sort", 0, |state, _| {
        state.main.player.sortid().unwrap_or_default().into()
    }),
    entry(62, "difficulty", 0, |state, _| {
        state.main.player.difficulty_filter.display_name().into()
    }),
    entry(86, "chartreplication", 0, |state, _| {
        state.main.player.chart_replication_mode.clone()
    }),
    entry(50, "skinname", 0, skin_credit),
    entry(51, "skinauthor", 1, skin_credit),
    entry(1000, "directory", 0, |state, _| {
        let select = state.screen.select();
        select.map_or_else(String::new, |select| select.directory_text().into())
    }),
    entry(1001, "tablename", 0, |state, _| {
        state.main.resource.table_name().into()
    }),
    entry(1002, "tablelevel", 0, |state, _| {
        state.main.resource.table_level().into()
    }),
    entry(1003, "tablefull", 0, |state, _| {
        state.main.resource.table_full_name().into()
    }),
    entry(1010, "version", 0, |_, _| VERSION.into()),
    entry(1020, "irname", 0, |state, _| {
        let config = state.main.player.irconfig.first();
        config.map_or_else(String::new, |config| config.irname.clone())
    }),
    entry(1021, "irUserName", 0, |state, _| {
        let status = state.main.ir.first();
        status
            .and_then(|status| status.player.name.clone())
            .unwrap_or_default()
    }),
    entry(1030, "songhashmd5", 0, |state, _| {
        song(state, |song| song.md5.clone())
    }),
    entry(1031, "songhashsha256", 0, |state, _| {
        song(state, |song| song.sha256().into())
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_decimal_numbers_from_zero() {
        assert_eq!(parse_level(""), Some(0.0));
        assert_eq!(parse_level("12.5"), Some(12.5));
        assert_eq!(parse_level("+1e2"), Some(100.0));
        assert_eq!(parse_level(".5"), Some(0.5));
        assert_eq!(parse_level("-0.0"), Some(0.0));
        for text in [
            "-1", "NaN", "inf", "1e999", "1e-999", "1.2.3", ".", "1 2", "12f",
        ] {
            assert_eq!(parse_level(text), None, "{text}");
        }
    }
}

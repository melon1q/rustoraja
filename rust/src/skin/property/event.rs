use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use super::{numbered, numbered_id};
use crate::audio::{effect_control, equalizer_control};
use crate::graphics::Color;
use crate::ir::{IrChartData, IrCourseData};
use crate::main_context::Request;
use crate::main_state::key_config::{
    KEY_ROWS, LIST_ROWS, SHORTCUT_VISIBLE_ROWS, SLOT_CONTROLLER1, SLOT_CONTROLLER2, SLOT_COUNT,
    SLOT_KEYBOARD, SLOT_MIDI,
};
use crate::main_state::{
    KeyConfigAction, KeyConfigFlag, PREVIEW_SEEK_MS, SelectView, SkinConfigView, StateMut,
};
use crate::message_queue::MessageScope;
use crate::pattern::{KeyModeConvert, key_mode_convert::ConvertSetting};
use crate::play::JudgeAlgorithm;
use crate::preview::preview_guard;
use crate::select::ChartReplicationMode;
use crate::select::bar::Bar;
use crate::skin::skin_property::*;
use crate::song::{SongData, archive};
use crate::system_sound_manager::SoundType;
use crate::{BmsPlayerMode, Config, MainContext, MainStateType, PlayConfig, PlayerConfig};

/// リプレイを自動で保存する条件の数
const REPLAY_CONSTRAINTS: i32 = 11;

/// イベントに渡す値
#[derive(Debug, Clone, Copy, Default)]
struct Args {
    /// 似たイベントを区別する番号
    param: i32,
    arg1: i32,
    arg2: i32,
}

impl Args {
    /// 選択肢を順に切り替えた次の値。`arg1` が負なら逆順
    fn cycle(self, value: i32, length: i32) -> i32 {
        (value + if self.arg1 >= 0 { 1 } else { length - 1 }) % length
    }

    fn step(self) -> i32 {
        if self.arg1 >= 0 { 1 } else { -1 }
    }
}

type Run = fn(&mut StateMut, Args);

struct Entry {
    id: i32,
    name: &'static str,
    param: i32,
    run: Run,
}

const fn entry(id: i32, name: &'static str, param: i32, run: Run) -> Entry {
    Entry {
        id,
        name,
        param,
        run,
    }
}

type EventFunction = dyn Fn(&mut StateMut, i32, i32);

/// スキンから起こす操作
#[derive(Clone)]
pub struct Event {
    run: Rc<EventFunction>,
    id: Option<i32>,
}

impl Event {
    pub fn from_function(run: impl Fn(&mut StateMut, i32, i32) + 'static) -> Self {
        Self {
            run: Rc::new(run),
            id: None,
        }
    }

    /// 番号で作ったものなら、その番号
    pub fn id(&self) -> Option<i32> {
        self.id
    }

    /// 画面や設定を変えるもの。スキンプレビュー中は何もしない
    fn guarded(run: impl Fn(&mut StateMut, i32, i32) + 'static) -> Self {
        Self::from_function(move |state, arg1, arg2| {
            if !preview_guard::blocks("event") {
                run(state, arg1, arg2);
            }
        })
    }

    fn builtin(run: Run, param: i32) -> Self {
        Self::guarded(move |state, arg1, arg2| run(state, Args { param, arg1, arg2 }))
    }

    /// 知らない番号は、画面ごとのイベントかスキンのイベントとして実行する
    pub fn from_id(id: i32) -> Self {
        let pattern = PATTERNS.iter().find_map(|pattern| {
            let index = pattern.ids.iter().find_map(|&(first, count, offset)| {
                Some(numbered_id(id, first, count)? + offset)
            })?;
            Some(pattern.event(index))
        });
        let entry = || ENTRIES.iter().find(|entry| entry.id == id);
        let event = pattern
            .or_else(|| entry().map(|entry| Self::builtin(entry.run, entry.param)))
            .unwrap_or_else(|| {
                Self::guarded(move |state, arg1, arg2| {
                    if !state.main.skin_calls.execute_event(id, arg1, arg2) {
                        state.screen.execute_event(state.main, id, arg1, arg2);
                    }
                })
            });
        Self {
            id: Some(id),
            ..event
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let pattern = PATTERNS.iter().find_map(|pattern| {
            let index = numbered(name, pattern.prefix, pattern.suffix, pattern.count)?;
            Some(pattern.event(index))
        });
        pattern.or_else(|| {
            let entry = ENTRIES.iter().find(|entry| entry.name == name)?;
            Some(Self::builtin(entry.run, entry.param))
        })
    }

    pub fn exec(&self, state: &mut StateMut, arg1: i32, arg2: i32) {
        (self.run)(state, arg1, arg2);
    }
}

/// 番号の付いたイベント
struct Pattern {
    /// 最初の ID、数、番号のずれ
    ids: &'static [(i32, usize, usize)],
    count: usize,
    prefix: &'static str,
    suffix: &'static str,
    run: Run,
}

impl Pattern {
    fn event(&self, index: usize) -> Event {
        Event::builtin(self.run, index as i32)
    }
}

const fn pattern(
    ids: &'static [(i32, usize, usize)],
    count: usize,
    prefix: &'static str,
    suffix: &'static str,
    run: Run,
) -> Pattern {
    Pattern {
        ids,
        count,
        prefix,
        suffix,
        run,
    }
}

fn key_config(state: &mut StateMut, action: KeyConfigAction) {
    if let Some(screen) = state.screen.key_config_mut() {
        screen.perform(state.main, action);
    }
}

/// LR2 のキーコンフィグ画面で割り当てるボタンの、1P 側の数
const LR2_BUTTONS: usize = (BUTTON_KEYCONFIG_1P_SELECT - BUTTON_KEYCONFIG_1P_KEY1 + 1) as usize;

const PATTERNS: &[Pattern] = &[
    pattern(&[], 54, "keyassign", "", |state, args| {
        key_config(state, KeyConfigAction::AssignKey(args.param as usize));
    }),
    pattern(
        &[
            (BUTTON_KEYCONFIG_1P_KEY1, LR2_BUTTONS, 0),
            (BUTTON_KEYCONFIG_2P_KEY1, LR2_BUTTONS, LR2_BUTTONS),
        ],
        LR2_BUTTONS * 2,
        "keyconfig_target",
        "",
        |state, args| {
            let index = args.param - LR2_BUTTONS as i32;
            let id = if index < 0 {
                BUTTON_KEYCONFIG_1P_KEY1 + args.param
            } else {
                BUTTON_KEYCONFIG_2P_KEY1 + index
            };
            key_config(state, KeyConfigAction::SelectLr2Button(id));
        },
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_SLOT1, SLOT_COUNT, 0)],
        SLOT_COUNT,
        "keyconfig_slot",
        "",
        |state, args| key_config(state, KeyConfigAction::AssignSlot(args.param as usize)),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_KEY1, KEY_ROWS, 0)],
        KEY_ROWS,
        "keyconfig_key",
        "",
        |state, args| key_config(state, KeyConfigAction::SelectKey(args.param as usize)),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_KEY1_KEYBOARD, KEY_ROWS, 0)],
        KEY_ROWS,
        "keyconfig_key",
        "_keyboard",
        |state, args| assign_key(state, args, SLOT_KEYBOARD),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_KEY1_CONTROLLER1, KEY_ROWS, 0)],
        KEY_ROWS,
        "keyconfig_key",
        "_controller1",
        |state, args| assign_key(state, args, SLOT_CONTROLLER1),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_KEY1_CONTROLLER2, KEY_ROWS, 0)],
        KEY_ROWS,
        "keyconfig_key",
        "_controller2",
        |state, args| assign_key(state, args, SLOT_CONTROLLER2),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_KEY1_MIDI, KEY_ROWS, 0)],
        KEY_ROWS,
        "keyconfig_key",
        "_midi",
        |state, args| assign_key(state, args, SLOT_MIDI),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_ROW1, LIST_ROWS, 0)],
        LIST_ROWS,
        "keyconfig_row",
        "",
        |state, args| key_config(state, KeyConfigAction::SelectRow(args.param as usize)),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_ROW1_KEYBOARD, LIST_ROWS, 0)],
        LIST_ROWS,
        "keyconfig_keyboard",
        "",
        |state, args| assign_row(state, args, SLOT_KEYBOARD),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_ROW1_CONTROLLER1, LIST_ROWS, 0)],
        LIST_ROWS,
        "keyconfig_controller1_",
        "",
        |state, args| assign_row(state, args, SLOT_CONTROLLER1),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_ROW1_CONTROLLER2, LIST_ROWS, 0)],
        LIST_ROWS,
        "keyconfig_controller2_",
        "",
        |state, args| assign_row(state, args, SLOT_CONTROLLER2),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_ROW1_MIDI, LIST_ROWS, 0)],
        LIST_ROWS,
        "keyconfig_midi",
        "",
        |state, args| assign_row(state, args, SLOT_MIDI),
    ),
    pattern(
        &[(BUTTON_KEYCONFIG_SHORTCUT_ROW1, SHORTCUT_VISIBLE_ROWS, 0)],
        SHORTCUT_VISIBLE_ROWS,
        "keyconfig_shortcut",
        "",
        |state, args| {
            key_config(
                state,
                KeyConfigAction::SelectShortcutRow(args.param as usize),
            )
        },
    ),
    pattern(
        &[(BUTTON_PRACTICE_ITEM1, 16, 0)],
        16,
        "practice_item",
        "",
        |state, args| {
            let id = BUTTON_PRACTICE_ITEM1 + args.param;
            state
                .screen
                .execute_event(state.main, id, args.arg1, args.arg2);
        },
    ),
];

fn assign_key(state: &mut StateMut, args: Args, slot: usize) {
    key_config(
        state,
        KeyConfigAction::AssignKeySlot(args.param as usize, slot),
    );
}

fn assign_row(state: &mut StateMut, args: Args, slot: usize) {
    key_config(state, KeyConfigAction::AssignRow(args.param as usize, slot));
}

/// 選曲画面でだけ動く操作
fn select(state: &mut StateMut, run: impl FnOnce(&mut dyn SelectView, &mut MainContext)) {
    if let Some(select) = state.screen.select_mut() {
        run(select, state.main);
    }
}

/// 選曲画面で設定を変えて音を鳴らす
fn change_config(state: &mut StateMut, change: impl FnOnce(&mut Config)) {
    select(state, |_, main| {
        change(&mut main.config);
        main.play(SoundType::OptionChange);
    });
}

fn change_player(state: &mut StateMut, change: impl FnOnce(&mut PlayerConfig)) {
    select(state, |_, main| {
        change(&mut main.player);
        main.play(SoundType::OptionChange);
    });
}

/// 設定を変えて、バーの並びも更新する
fn change_bars(state: &mut StateMut, change: impl FnOnce(&mut PlayerConfig)) {
    select(state, |select, main| {
        change(&mut main.player);
        select.update_bars(main);
        main.play(SoundType::OptionChange);
    });
}

/// 選択中の譜面のプレイ設定を変える。`change` が `false` なら変わっていない
fn change_play_config(
    state: &mut StateMut,
    side: usize,
    change: impl FnOnce(&mut PlayConfig) -> bool,
) {
    select(state, |select, main| {
        let config = select.play_config_mut(&mut main.player, side);
        if config.is_some_and(change) {
            main.play(SoundType::OptionChange);
        }
    });
}

fn toggle(flag: &mut bool) -> bool {
    *flag = !*flag;
    true
}

fn select_song(state: &mut StateMut, mode: BmsPlayerMode) {
    select(state, |select, main| select.select_song(main, mode));
}

fn change_state(state: &mut StateMut, next: MainStateType) {
    select(state, |_, main| main.request(Request::ChangeState(next)));
}

fn skin_config(state: &mut StateMut, run: impl FnOnce(&mut dyn SkinConfigView, &mut MainContext)) {
    if let Some(screen) = state.screen.skin_config_mut() {
        run(screen, state.main);
    }
}

fn change_sort(state: &mut StateMut, args: Args) {
    change_bars(state, |player| player.cycle_bar_sorter(args.arg1));
}

fn change_note_visibility(state: &mut StateMut, args: Args) {
    change_play_config(state, args.param as usize, |config| {
        config.note_visibility = (config.note_visibility + args.step()).rem_euclid(4);
        true
    });
}

/// 変わらなくても `is_always` なら音を鳴らす
fn change_hispeed(state: &mut StateMut, args: Args, is_always: bool) {
    change_play_config(state, args.param as usize, |config| {
        let hispeed = config.hispeed + args.step() as f32 * config.hispeedmargin;
        let hispeed = hispeed.clamp(PlayConfig::HISPEED_MIN, PlayConfig::HISPEED_MAX);
        let is_changed = hispeed != config.hispeed;
        config.hispeed = hispeed;
        is_changed || is_always
    });
}

fn change_double_option(state: &mut StateMut, args: Args) {
    change_player(state, |player| {
        let current = ConvertSetting::from_config(player);
        let next = args.cycle(current.legacy_double_option(player.doubleoption()), 4);
        if next < 2 && player.key_mode_convert() == KeyModeConvert::DoubleMirror {
            player.set_key_mode_convert(KeyModeConvert::Off);
        }
        player.set_doubleoption(next);
    });
}

fn change_seven_to_nine_pattern(state: &mut StateMut, args: Args) {
    change_player(state, |player| {
        let current = ConvertSetting::from_config(player).legacy_seven_to_nine_pattern();
        let next = args.cycle(current, 7);
        if next != 0 {
            player.set_seven_to_nine_pattern(next);
            player.set_key_mode_convert(KeyModeConvert::SevenToNine);
        } else if player.key_mode_convert() == KeyModeConvert::SevenToNine {
            player.set_key_mode_convert(KeyModeConvert::Off);
        }
    });
}

fn replay(state: &mut StateMut, args: Args) {
    if state.screen.select().is_some() {
        if let Some(mode) = BmsPlayerMode::replay_mode(args.param) {
            select_song(state, mode);
        }
    } else if let Some(result) = state.screen.result_mut() {
        result.save_replay(state.main, args.param as usize);
    }
}

fn change_autosave_replay(state: &mut StateMut, args: Args) {
    change_player(state, |player| {
        if let Some(constraint) = player.autosavereplay.get_mut(args.param as usize) {
            *constraint = args.cycle(*constraint, REPLAY_CONSTRAINTS);
        }
    });
}

fn effect(
    state: &mut StateMut,
    args: Args,
    change: fn(&mut crate::AudioConfig, Option<&dyn crate::audio::AudioDriver>, usize, bool),
) {
    let main = &mut *state.main;
    let is_forward = args.arg1 >= 0;
    change(
        &mut main.config.audio,
        Some(&*main.audio),
        args.param as usize,
        is_forward,
    );
}

fn toggle_effect(state: &mut StateMut, args: Args) {
    effect(state, args, |config, driver, slot, _| {
        effect_control::toggle(config, driver, slot);
    });
}

fn cycle_effect_type(state: &mut StateMut, args: Args) {
    effect(state, args, effect_control::cycle_type);
}

fn cycle_effect_target(state: &mut StateMut, args: Args) {
    effect(state, args, effect_control::cycle_target);
}

/// 選択中の曲。無ければ `None`
fn selected_song(state: &StateMut) -> Option<(Arc<Bar>, Arc<SongData>)> {
    let bar = state.screen.select()?.selected_bar()?.clone();
    let song = bar.song()?.song();
    Some((bar, song))
}

/// 曲と同じフォルダの文書を開く
fn open_documents(state: &mut StateMut, _: Args) {
    let Some((_, song)) = selected_song(state) else {
        return;
    };
    let Some(directory) = song.path().and_then(|path| Path::new(path).parent()) else {
        return;
    };
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!("{}: {error}", directory.display());
            return;
        }
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let is_text = path.to_string_lossy().to_lowercase().ends_with(".txt");
        if is_text && !path.is_dir() {
            state.main.request(Request::OpenPath(path));
        }
    }
}

fn open_ir(state: &mut StateMut, _: Args) {
    let Some(ir) = state.main.ir.first() else {
        return;
    };
    let ir = &ir.connection;
    let resource = &state.main.resource;
    let url = if let Some(select) = state.screen.select() {
        let bar = select.selected_bar();
        let song = bar.and_then(|bar| bar.song());
        let grade = bar.and_then(|bar| bar.grade());
        match (song, grade) {
            (Some(bar), _) => ir.song_url(&IrChartData::new(&bar.song())),
            (_, Some(bar)) => ir.course_url(&IrCourseData::new(&bar.course, -1)),
            _ => None,
        }
    } else {
        match state.screen.kind() {
            MainStateType::Result => {
                let song = resource.song.as_ref();
                song.and_then(|song| ir.song_url(&IrChartData::new(song)))
            }
            MainStateType::CourseResult => {
                let course = resource.course.as_ref();
                course.and_then(|course| ir.course_url(&IrCourseData::new(course, -1)))
            }
            _ => None,
        }
    };
    if let Some(url) = url {
        state.main.request(Request::OpenUri(url));
    }
}

fn update_folder(state: &mut StateMut, _: Args) {
    select(state, |select, main| {
        if select.update_local_table(main) {
            return;
        }
        let Some(bar) = select.selected_bar().cloned() else {
            return;
        };
        if let Some(directory) = bar.directory() {
            if let Some(folder) = directory.folder() {
                main.request(Request::UpdateSong(PathBuf::from(&folder.path)));
            } else if directory.table().is_some() {
                main.request(Request::UpdateTable(bar));
            }
        } else if let Some(song) = bar.song().map(|bar| bar.song())
            && let Some(directory) = song.path().and_then(|path| Path::new(path).parent())
        {
            main.request(Request::UpdateSong(directory.into()));
        }
    });
}

/// 曲のあるフォルダを開く。持っていない曲は、差分の元の曲か、題名の似た曲を探す
fn open_with_explorer(state: &mut StateMut, _: Args) {
    let Some(bar) = state
        .screen
        .select()
        .and_then(|select| select.selected_bar())
        .cloned()
    else {
        return;
    };
    if let Some(folder) = bar.directory().and_then(|bar| bar.folder()) {
        open_directory(state.main, &folder.path, true);
        return;
    }
    let Some(song) = bar.song() else {
        return;
    };
    let database = state.main.database();
    let is_owned = song.exists_song();
    let song = song.song();
    let songs = if is_owned {
        vec![SongData::clone(&song)]
    } else if let Some(md5) = &song.org_md5 {
        let hashes: Vec<_> = md5.iter().map(String::as_str).collect();
        database.songs_by_hashes(&hashes)
    } else {
        let title = bar.title();
        let Some(prefix) = title_prefix(&title) else {
            return;
        };
        database.songs_by_text(prefix)
    };
    if let Some(path) = songs.iter().find_map(SongData::path) {
        open_directory(state.main, path, false);
    }
}

/// 題名のうち、差分名などの括弧の前まで
fn title_prefix(title: &str) -> Option<&str> {
    let is_line_end = |c: char| matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let title = title.trim_start_matches(is_line_end);
    let first = title.chars().next()?.len_utf8();
    let rest = title[first..].find(['(', '[', '～', '~']);
    Some(&title[..rest.map_or(title.len(), |index| first + index)])
}

fn open_directory(main: &mut MainContext, path: &str, is_directory: bool) {
    let path = Path::new(path);
    let archive = archive::archive_path(path);
    let target = match &archive {
        Some(archive) => archive.parent(),
        None if is_directory => Some(path),
        None => path.parent(),
    };
    match target.filter(|target| target.is_dir()) {
        Some(target) => main.request(Request::OpenPath(target.into())),
        None => log::warn!(
            "エクスプローラーで開く対象が存在しません : {}",
            path.display()
        ),
    }
}

fn open_download_site(state: &mut StateMut, _: Args) {
    let Some((_, song)) = selected_song(state) else {
        return;
    };
    let download = state.main.download.as_ref();
    let fallback = download.and_then(|download| download.fallback_url(&song));
    let mut opened: Vec<String> = Vec::new();
    for url in [&song.url, &song.appendurl, &fallback]
        .into_iter()
        .flatten()
    {
        if !url.is_empty() && !opened.contains(url) {
            opened.push(url.clone());
            state.main.request(Request::OpenUri(url.clone()));
        }
    }
}

fn change_timing(state: &mut StateMut, args: Args) {
    let player = &mut state.main.player;
    let timing = player.judgetiming + args.step();
    let is_allowed = if args.arg1 >= 0 {
        player.judgetiming < PlayerConfig::JUDGETIMING_MAX
    } else {
        player.judgetiming > PlayerConfig::JUDGETIMING_MIN
    };
    if is_allowed {
        player.judgetiming = timing;
        play_in_select(state);
    }
}

fn play_in_select(state: &StateMut) {
    if state.screen.select().is_some() {
        state.main.play(SoundType::OptionChange);
    }
}

fn change_target(state: &mut StateMut, args: Args) {
    select(state, |_, main| {
        let targets = &main.targets;
        if targets.is_empty() {
            return;
        }
        let current = targets
            .iter()
            .position(|target| *target == main.player.targetid);
        let current = current.unwrap_or(targets.len());
        let step = if args.arg1 >= 0 { 1 } else { targets.len() - 1 };
        main.player.targetid = targets[(current + step) % targets.len()].clone();
    });
}

fn change_rival(state: &mut StateMut, args: Args) {
    select(state, |select, main| {
        // 0 はライバルなし
        let count = main.rivals.rivals().len() as i32 + 1;
        let current = select.rival_index().map_or(0, |index| index as i32 + 1);
        let next = args.cycle(current, count) - 1;
        select.set_rival(main, usize::try_from(next).ok());
        main.play(SoundType::OptionChange);
    });
}

/// お気に入りの種類。`flag` を付けると `opposite` は外れる
struct Favorite {
    flag: i32,
    opposite: i32,
    label: &'static str,
    /// 同じフォルダの全ての譜面に付けるか
    is_song: bool,
}

const FAVORITES: [Favorite; 4] = [
    Favorite {
        flag: SongData::FAVORITE_CHART,
        opposite: SongData::INVISIBLE_CHART,
        label: "Favorite Chart",
        is_song: false,
    },
    Favorite {
        flag: SongData::FAVORITE_SONG,
        opposite: SongData::INVISIBLE_SONG,
        label: "Favorite Song",
        is_song: true,
    },
    Favorite {
        flag: SongData::INVISIBLE_CHART,
        opposite: SongData::FAVORITE_CHART,
        label: "Invisible Chart",
        is_song: false,
    },
    Favorite {
        flag: SongData::INVISIBLE_SONG,
        opposite: SongData::FAVORITE_SONG,
        label: "Invisible Song",
        is_song: true,
    },
];

/// 選択中の曲か、リザルト画面の曲のお気に入りを切り替える
fn toggle_favorite(state: &mut StateMut, args: Args) {
    let favorite = &FAVORITES[args.param as usize];
    if let Some((bar, song)) = selected_song(state).filter(|(_, song)| song.path().is_some()) {
        let flags = favorite.toggle(state.main, &song);
        if let (Some(bar), Some(flags)) = (bar.song(), flags) {
            bar.update_song(|song| song.song_review().set_favorite(flags));
        }
        select(state, |select, main| {
            select.update_bars(main);
            main.play(SoundType::OptionChange);
        });
    } else if state.screen.kind() == MainStateType::Result
        && let Some(song) = state.main.resource.song.clone()
        && let Some(flags) = favorite.toggle(state.main, &song)
        && let Some(song) = &mut state.main.resource.song
    {
        Arc::make_mut(song).song_review().set_favorite(flags);
    }
}

impl Favorite {
    /// `song` の新しい値を返す。同じ譜面がデータベースに無ければ `None`
    fn toggle(&self, main: &MainContext, song: &SongData) -> Option<i32> {
        let is_removed = song.favorite_flags() & self.flag != 0;
        let change = |flags: i32| {
            if is_removed {
                flags & !(self.flag | self.opposite)
            } else {
                (flags | self.flag) & !self.opposite
            }
        };
        let mut songs = if self.is_song {
            main.database().songs_by("folder", &song.folder)
        } else {
            vec![song.clone()]
        };
        let message = if is_removed {
            format!("Removed from {}", self.label)
        } else {
            format!("Added to {}", self.label)
        };
        for song in &mut songs {
            let flags = change(song.favorite_flags());
            song.song_review().set_favorite(flags);
            main.show_message(
                message.as_str(),
                1200,
                Color::GREEN,
                MessageScope::MusicSelect,
            );
        }
        main.database().set_song_reviews(&mut songs);
        let same = songs.iter().find(|other| other.sha256() == song.sha256());
        same.map(SongData::favorite_flags)
    }
}

const ENTRIES: &[Entry] = &[
    entry(10, "difficulty", 0, |state, args| {
        change_bars(state, |player| {
            let filters = crate::select::DifficultyFilter::ALL;
            let current = filters
                .iter()
                .position(|&filter| filter == player.difficulty_filter);
            let current = current.unwrap_or(filters.len()) as i32;
            player.difficulty_filter = filters[args.cycle(current, filters.len() as i32) as usize];
        });
    }),
    entry(11, "mode", 0, |state, args| {
        change_bars(state, |player| {
            let enabled = player.enabled_mode_filters();
            player.set_mode_filter(player.mode_filter().next_enabled(&enabled, args.arg1));
        });
    }),
    entry(12, "sort", 0, change_sort),
    entry(312, "songbar_sort", 0, change_sort),
    entry(13, "keyconfig", 0, |state, _| {
        change_state(state, MainStateType::Config)
    }),
    entry(14, "skinconfig", 0, |state, _| {
        change_state(state, MainStateType::SkinConfig)
    }),
    entry(BUTTON_CHANGE_SKIN, "change_skin", 0, |state, args| {
        skin_config(state, |screen, main| screen.change_skin(main, args.arg1));
    }),
    entry(BUTTON_PREVIEW_RESTART, "preview_restart", 0, |state, _| {
        skin_config(state, |screen, main| screen.restart_preview(main));
    }),
    entry(BUTTON_PREVIEW_PAUSE, "preview_pause", 0, |state, _| {
        skin_config(state, |screen, main| screen.toggle_preview_pause(main));
    }),
    entry(BUTTON_PREVIEW_SEEK, "preview_seek", 0, |state, args| {
        let offset = i64::from(args.step()) * PREVIEW_SEEK_MS;
        skin_config(state, |screen, main| screen.seek_preview(main, offset));
    }),
    entry(
        BUTTON_PREVIEW_SCENARIO,
        "preview_scenario",
        0,
        |state, args| {
            skin_config(state, |screen, main| {
                screen.change_preview_scenario(main, args.arg1)
            });
        },
    ),
    entry(
        BUTTON_KEYCONFIG_CURSOR_7KEY,
        "keyconfig_cursor_7key",
        0,
        move_lr2_cursor,
    ),
    entry(
        BUTTON_KEYCONFIG_CURSOR_9KEY,
        "keyconfig_cursor_9key",
        0,
        move_lr2_cursor,
    ),
    entry(
        BUTTON_KEYCONFIG_CURSOR_5KEY,
        "keyconfig_cursor_5key",
        0,
        move_lr2_cursor,
    ),
    entry(BUTTON_KEYCONFIG_MODE, "keyconfig_mode", 0, |state, args| {
        key_config(state, KeyConfigAction::ChangeMode(args.arg1));
    }),
    entry(
        BUTTON_KEYCONFIG_CURSOR,
        "keyconfig_cursor",
        0,
        |state, args| {
            key_config(state, KeyConfigAction::MoveCursor(args.arg1));
        },
    ),
    entry(
        BUTTON_KEYCONFIG_ASSIGN,
        "keyconfig_assign",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::Assign);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_DELETE,
        "keyconfig_delete",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::Delete);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_CANCEL,
        "keyconfig_cancel",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::Cancel);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_CONTROLLER1,
        "keyconfig_controller1",
        0,
        cycle_controller,
    ),
    entry(
        BUTTON_KEYCONFIG_CONTROLLER2,
        "keyconfig_controller2",
        1,
        cycle_controller,
    ),
    entry(
        BUTTON_KEYCONFIG_SELECT_CONTROLLER1,
        "keyconfig_select_controller1",
        0,
        select_controller,
    ),
    entry(
        BUTTON_KEYCONFIG_SELECT_CONTROLLER2,
        "keyconfig_select_controller2",
        1,
        select_controller,
    ),
    entry(
        BUTTON_KEYCONFIG_DEFAULT_KEYBOARD,
        "keyconfig_default_keyboard",
        SLOT_KEYBOARD as i32,
        restore_default,
    ),
    entry(
        BUTTON_KEYCONFIG_DEFAULT_CONTROLLER,
        "keyconfig_default_controller",
        SLOT_CONTROLLER1 as i32,
        restore_default,
    ),
    entry(
        BUTTON_KEYCONFIG_DEFAULT_MIDI,
        "keyconfig_default_midi",
        SLOT_MIDI as i32,
        restore_default,
    ),
    entry(
        BUTTON_KEYCONFIG_MUSICSELECT_INPUT,
        "keyconfig_musicselect_input",
        0,
        |state, args| {
            key_config(state, KeyConfigAction::ChangeMusicSelectInput(args.arg1));
        },
    ),
    entry(
        BUTTON_KEYCONFIG_SHORTCUTS,
        "keyconfig_shortcuts",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::OpenShortcuts);
        },
    ),
    entry(BUTTON_KEYCONFIG_BACK, "keyconfig_back", 0, |state, _| {
        key_config(state, KeyConfigAction::Back);
    }),
    entry(
        BUTTON_KEYCONFIG_SHORTCUT_CURSOR,
        "keyconfig_shortcut_cursor",
        0,
        |state, args| {
            key_config(state, KeyConfigAction::MoveShortcutCursor(args.arg1));
        },
    ),
    entry(
        BUTTON_KEYCONFIG_SHORTCUT_ASSIGN,
        "keyconfig_shortcut_assign",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::CaptureShortcut);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_SHORTCUT_DISABLE,
        "keyconfig_shortcut_disable",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::DisableShortcut);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_SHORTCUT_DEFAULT,
        "keyconfig_shortcut_default",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::RestoreShortcutDefault);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_SHORTCUT_RESET_ALL,
        "keyconfig_shortcut_reset_all",
        0,
        |state, _| {
            key_config(state, KeyConfigAction::ResetAllShortcuts);
        },
    ),
    entry(
        BUTTON_KEYCONFIG_SHORTCUT_CLOSE,
        "keyconfig_shortcut_close",
        0,
        |state, _| {
            let screen = state.screen.key_config();
            let is_capturing = screen
                .is_some_and(|screen| screen.is(state.main, KeyConfigFlag::CapturingShortcut));
            let action = if is_capturing {
                KeyConfigAction::Cancel
            } else {
                KeyConfigAction::CloseShortcuts
            };
            key_config(state, action);
        },
    ),
    entry(15, "play", 0, |state, _| {
        select_song(state, BmsPlayerMode::PLAY)
    }),
    entry(16, "autoplay", 0, |state, _| {
        select_song(state, BmsPlayerMode::AUTOPLAY)
    }),
    entry(315, "practice", 0, |state, _| {
        select_song(state, BmsPlayerMode::PRACTICE)
    }),
    entry(1, "panel1", 1, toggle_panel),
    entry(2, "panel2", 2, toggle_panel),
    entry(3, "panel3", 3, toggle_panel),
    entry(4, "panel4", 4, toggle_panel),
    entry(5, "panel5", 5, toggle_panel),
    entry(6, "panel6", 6, toggle_panel),
    entry(7, "panel7", 7, toggle_panel),
    entry(29, "equalizer", 0, |state, _| {
        let main = &mut *state.main;
        equalizer_control::toggle(&mut main.config.audio, Some(&*main.audio));
    }),
    entry(20, "effect0_type", 0, cycle_effect_type),
    entry(21, "effect1_type", 1, cycle_effect_type),
    entry(22, "effect2_type", 2, cycle_effect_type),
    entry(23, "effect0", 0, toggle_effect),
    entry(24, "effect1", 1, toggle_effect),
    entry(25, "effect2", 2, toggle_effect),
    entry(26, "effect0_target", 0, cycle_effect_target),
    entry(27, "effect1_target", 1, cycle_effect_target),
    entry(28, "effect2_target", 2, cycle_effect_target),
    entry(17, "open_document", 0, open_documents),
    entry(40, "gauge1p", 0, |state, args| {
        change_player(state, |player| player.gauge = args.cycle(player.gauge, 6));
    }),
    entry(41, "gauge2p", 0, |state, args| {
        change_player(state, |player| {
            player.set_gauge_2p(args.cycle(player.gauge_2p(), 6))
        });
    }),
    entry(42, "option1p", 0, |state, args| {
        change_player(state, |player| {
            player.random = args.cycle(player.random, 10)
        });
    }),
    entry(43, "option2p", 0, |state, args| {
        change_player(state, |player| {
            player.random2 = args.cycle(player.random2, 10)
        });
    }),
    entry(54, "optiondp", 0, change_double_option),
    entry(55, "hsfix", 0, |state, args| {
        change_play_config(state, 0, |config| {
            config.fixhispeed = args.cycle(config.fixhispeed, 5);
            true
        });
    }),
    entry(
        BUTTON_NOTE_VISIBILITY_1P,
        "note_visibility1p",
        0,
        change_note_visibility,
    ),
    entry(
        BUTTON_NOTE_VISIBILITY_2P,
        "note_visibility2p",
        1,
        change_note_visibility,
    ),
    entry(57, "hispeed1p", 0, |state, args| {
        change_hispeed(state, args, false)
    }),
    entry(58, "hispeed2p", 1, |state, args| {
        change_hispeed(state, args, true)
    }),
    entry(59, "duration1p", 0, |state, args| {
        change_play_config(state, 0, |config| {
            let step = args.step() * if args.arg2 > 0 { args.arg2 } else { 1 };
            let duration = config.duration.saturating_add(step);
            let duration = duration.clamp(PlayConfig::DURATION_MIN, PlayConfig::DURATION_MAX);
            let is_changed = duration != config.duration;
            config.duration = duration;
            is_changed
        });
    }),
    entry(342, "hispeedautoadjust", 0, |state, _| {
        change_play_config(state, 0, |config| toggle(&mut config.hispeedautoadjust));
    }),
    entry(19, "replay1", 0, replay),
    entry(316, "replay2", 1, replay),
    entry(317, "replay3", 2, replay),
    entry(318, "replay4", 3, replay),
    entry(210, "open_ir", 0, open_ir),
    entry(211, "update_folder", 0, update_folder),
    entry(212, "open_with_explorer", 0, open_with_explorer),
    entry(213, "open_download_site", 0, open_download_site),
    entry(72, "bga", 0, |state, args| {
        change_config(state, |config| config.bga = args.cycle(config.bga, 3));
    }),
    entry(73, "bgaexpand", 0, |state, args| {
        change_config(state, |config| {
            config.bga_expand = args.cycle(config.bga_expand, 3)
        });
    }),
    entry(74, "notesdisplaytiming", 0, change_timing),
    entry(75, "notesdisplaytimingautoadjust", 0, |state, _| {
        toggle(&mut state.main.player.notes_display_timing_auto_adjust);
        play_in_select(state);
    }),
    entry(77, "target", 0, change_target),
    entry(78, "gaugeautoshift", 0, |state, args| {
        change_player(state, |player| {
            player.gauge_auto_shift = args.cycle(player.gauge_auto_shift, 5);
        });
    }),
    entry(341, "bottomshiftablegauge", 0, |state, args| {
        change_player(state, |player| {
            player.bottom_shiftable_gauge = args.cycle(player.bottom_shiftable_gauge, 3);
        });
    }),
    entry(79, "rival", 0, change_rival),
    entry(BUTTON_SCREEN_MODE, "screen_mode", 0, |state, _| {
        state.main.request(Request::ToggleScreenMode);
    }),
    entry(BUTTON_VSYNC, "vsync", 0, |state, _| {
        state.main.request(Request::ToggleVsync)
    }),
    entry(88, "review_reactions", 0, |state, _| {
        state.main.request(Request::OpenReviewReactions);
    }),
    entry(90, "favorite_chart", 0, toggle_favorite),
    entry(89, "favorite_song", 1, toggle_favorite),
    entry(290, "invisible_chart", 2, toggle_favorite),
    entry(289, "invisible_song", 3, toggle_favorite),
    entry(308, "lnmode", 0, |state, args| {
        change_bars(state, |player| player.lnmode = args.cycle(player.lnmode, 3));
    }),
    entry(321, "autosavereplay1", 0, change_autosave_replay),
    entry(322, "autosavereplay2", 1, change_autosave_replay),
    entry(323, "autosavereplay3", 2, change_autosave_replay),
    entry(324, "autosavereplay4", 3, change_autosave_replay),
    entry(330, "lanecover", 0, |state, _| {
        change_play_config(state, 0, |config| toggle(&mut config.enablelanecover));
    }),
    entry(331, "lift", 0, |state, _| {
        change_play_config(state, 0, |config| toggle(&mut config.enablelift));
    }),
    entry(332, "hidden", 0, |state, _| {
        change_play_config(state, 0, |config| toggle(&mut config.enablehidden));
    }),
    entry(340, "judgealgorithm", 0, |state, args| {
        change_play_config(state, 0, |config| {
            let algorithms = JudgeAlgorithm::SELECTABLE;
            let current = algorithms
                .iter()
                .position(|algorithm| algorithm.name() == config.judgetype);
            let Some(current) = current else {
                return false;
            };
            let next = args.cycle(current as i32, algorithms.len() as i32);
            config.judgetype = algorithms[next as usize].name().into();
            true
        });
    }),
    entry(343, "guidese", 0, |state, _| {
        change_player(state, |player| player.guide_se = !player.guide_se);
    }),
    entry(344, "chartreplicationmode", 0, |state, args| {
        change_player(state, |player| {
            let modes = ChartReplicationMode::SELECTABLE;
            let current = ChartReplicationMode::from_name(&player.chart_replication_mode);
            let current = modes.iter().position(|&mode| mode == current).unwrap_or(0);
            let next = args.cycle(current as i32, modes.len() as i32);
            player.chart_replication_mode = modes[next as usize].name().into();
        });
    }),
    entry(345, "scoring_rule", 0, |state, args| {
        if let Some(result) = state.screen.result_mut() {
            result.change_score_display(state.main, args.arg1);
        }
    }),
    entry(350, "extranotedepth", 0, |state, args| {
        change_player(state, |player| {
            player.extranote_depth = args.cycle(player.extranote_depth, 4);
        });
    }),
    entry(351, "minemode", 0, |state, args| {
        change_player(state, |player| {
            player.mine_mode = args.cycle(player.mine_mode, 5)
        });
    }),
    entry(352, "scrollmode", 0, |state, args| {
        change_player(state, |player| {
            player.scroll_mode = args.cycle(player.scroll_mode, 3)
        });
    }),
    entry(353, "longnotemode", 0, |state, args| {
        change_player(state, |player| {
            player.longnote_mode = args.cycle(player.longnote_mode, 6)
        });
    }),
    entry(355, "keymode_convert", 0, |state, args| {
        change_player(state, |player| {
            let next = args.cycle(
                player.key_mode_convert().id(),
                KeyModeConvert::ALL.len() as i32,
            );
            player.set_key_mode_convert(KeyModeConvert::of(next));
        });
    }),
    entry(56, "battle", 0, |state, _| {
        change_player(state, |player| {
            player.set_key_mode_convert(match player.key_mode_convert() {
                KeyModeConvert::Battle => KeyModeConvert::Off,
                _ => KeyModeConvert::Battle,
            });
        });
    }),
    entry(356, "double_mirror_scratch", 0, |state, _| {
        change_player(state, |player| {
            player.set_double_mirror_scratch(1 - player.double_mirror_scratch());
        });
    }),
    entry(360, "seventonine_pattern", 0, change_seven_to_nine_pattern),
    entry(361, "seventonine_type", 0, |state, args| {
        change_player(state, |player| {
            player.seven_to_nine_type = args.cycle(player.seven_to_nine_type, 3);
        });
    }),
    entry(OPTION_CONSTANT, "constant", 0, |state, _| {
        change_play_config(state, 0, |config| toggle(&mut config.enable_constant));
    }),
];

fn toggle_panel(state: &mut StateMut, args: Args) {
    state.screen.toggle_panel(state.main, args.param);
}

fn move_lr2_cursor(state: &mut StateMut, args: Args) {
    key_config(state, KeyConfigAction::MoveLr2Cursor(args.arg1));
}

fn cycle_controller(state: &mut StateMut, args: Args) {
    key_config(state, KeyConfigAction::CycleController(args.param as usize));
}

fn select_controller(state: &mut StateMut, args: Args) {
    key_config(
        state,
        KeyConfigAction::SelectControllerByPress(args.param as usize),
    );
}

fn restore_default(state: &mut StateMut, args: Args) {
    key_config(state, KeyConfigAction::RestoreDefault(args.param as usize));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_prefixes_end_before_brackets() {
        assert_eq!(title_prefix("Title [ANOTHER]"), Some("Title "));
        assert_eq!(title_prefix("(Title) ～A～"), Some("(Title) "));
        assert_eq!(title_prefix("Title"), Some("Title"));
        assert_eq!(title_prefix(""), None);
    }
}

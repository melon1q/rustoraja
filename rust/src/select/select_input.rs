use super::bar_manager::Target;
use super::music_select_key::MusicSelectKey as Key;
use super::music_select_key::MusicSelectKeyProperty;
use super::music_selector::{MusicSelectCommand, MusicSelector};
use crate::input::GameInput;
use crate::input::keyboard::{ControlKey, KeyboardShortcut};
use crate::main_context::Request;
use crate::main_state::SelectView;
use crate::skin::skin_property::TIMER_SONGBAR_CHANGE;
use crate::system_sound_manager::SoundType;
use crate::{BmsPlayerMode, Config, MainContext, PlayerConfig};

/// 前に動いた時刻からの、キーを押し続けたときの間隔(ms)
#[derive(Debug, Clone, Copy)]
struct ScrollSpeed {
    /// 押してから動き続けるまで
    first: i64,
    next: i64,
    analog_ticks: i32,
}

impl ScrollSpeed {
    fn new(config: &Config) -> Self {
        Self {
            first: config.scrolldurationlow.into(),
            next: config.scrolldurationhigh.into(),
            analog_ticks: config.analog_ticks_per_scroll,
        }
    }
}

/// ホイールとアナログ入力で動かす量。`down` と `up` は、正と負の向きに割り当てた操作
fn take_scroll(
    main: &mut MainContext,
    keys: MusicSelectKeyProperty,
    [down, up]: [Key; 2],
    buffer: &mut i32,
    speed: ScrollSpeed,
) -> i32 {
    let wheel = -main.input.vertical_scroll();
    main.input.reset_scroll();
    *buffer += keys.take_analog_change(&mut main.input, down, main.now);
    *buffer -= keys.take_analog_change(&mut main.input, up, main.now);
    let analog = *buffer / speed.analog_ticks;
    *buffer %= speed.analog_ticks;
    wheel + analog
}

/// 押している向き。正なら 1
fn held_direction(
    input: &GameInput,
    keys: MusicSelectKeyProperty,
    [down, up]: [Key; 2],
) -> Option<i32> {
    if keys.is_non_analog_pressed(input, down) || input.is_control_pressed(ControlKey::Down) {
        Some(1)
    } else if keys.is_non_analog_pressed(input, up) || input.is_control_pressed(ControlKey::Up) {
        Some(-1)
    } else {
        None
    }
}

/// 楽曲バーのスクロール
#[derive(Debug, Clone)]
pub struct BarScroll {
    speed: ScrollSpeed,
    /// バーの移動が終わる時刻(ms)。動いていなければ 0
    end: i64,
    /// バー1本を動かす時間(ms)。負なら逆向き
    angle: i64,
    is_key_pressed: bool,
    analog_buffer: i32,
}

impl BarScroll {
    /// バーを動かした量
    fn update(&mut self, main: &mut MainContext, keys: MusicSelectKeyProperty) -> i32 {
        let now = main.now;
        let directions = [Key::Up, Key::Down];
        let mut movement = take_scroll(main, keys, directions, &mut self.analog_buffer, self.speed);
        if movement != 0 {
            // set duration and angle for smooth song bar scroll animation
            let remaining = match self.angle {
                0 => 0,
                angle => (self.end - now).max(0) as i32 / angle as i32,
            };
            let remaining = (remaining + movement).clamp(-2, 2);
            if remaining == 0 {
                self.angle = 0;
                self.end = now;
            } else {
                let duration = 120 / remaining / remaining;
                self.angle = (duration / remaining).into();
                self.end = now + i64::from(duration);
            }
        }
        if let Some(direction) = held_direction(&main.input, keys, directions) {
            let duration = if self.end == 0 {
                self.is_key_pressed = true;
                Some(self.speed.first)
            } else {
                (now > self.end && self.is_key_pressed).then_some(self.speed.next)
            };
            if let Some(duration) = duration {
                movement = direction;
                self.end = now + duration;
                self.angle = duration * i64::from(direction);
            }
        } else {
            self.is_key_pressed = false;
        }
        if now > self.end && !self.is_key_pressed {
            self.end = 0;
        }
        movement
    }

    /// キー1回ぶんカーソルを動かしたときのアニメーションを始める
    pub fn animate(&mut self, now: i64, forward: bool) {
        self.end = now + self.speed.first;
        self.angle = if forward {
            self.speed.first
        } else {
            -self.speed.first
        };
    }

    fn finish(&mut self, now: i64) {
        if now > self.end {
            self.end = 0;
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::new(self.speed);
    }

    const fn new(speed: ScrollSpeed) -> Self {
        Self {
            speed,
            end: 0,
            angle: 0,
            is_key_pressed: false,
            analog_buffer: 0,
        }
    }

    /// 次のバーの位置から今の位置までの、残りの割合。逆向きなら負
    pub fn offset(&self, now: i64) -> Option<f32> {
        (self.end != 0 && self.end > now).then(|| {
            let remaining = (self.end - now) as f32;
            if self.angle < 0 {
                -remaining / self.angle as f32
            } else {
                remaining / self.angle as f32
            }
        })
    }

    /// 次のバーの向き
    pub fn is_forward(&self) -> bool {
        self.angle >= 0
    }
}

/// 選曲の入力処理用クラス
#[derive(Debug, Clone)]
pub struct SelectInput {
    speed: ScrollSpeed,
    pub bar_scroll: BarScroll,
    /// ターゲットを次に動かす時刻(ms)。動かしていなければ 0
    target_end: i64,
    target_analog_buffer: i32,
    is_option_open: bool,
    is_option_released: bool,
    /// ノーツ表示時間を次に変える時刻(ms)
    duration_end: i64,
    duration_changes: i32,
}

/// START を押しながらの操作
const PLAY_OPTIONS: [(Key, &str, i32); 10] = [
    (Key::Option1Down, "option1p", 1),
    (Key::Option1Up, "option1p", -1),
    (Key::GaugeDown, "gauge1p", 1),
    (Key::GaugeUp, "gauge1p", -1),
    (Key::OptionDpDown, "optiondp", 1),
    (Key::OptionDpUp, "optiondp", -1),
    (Key::Option2Down, "option2p", 1),
    (Key::Option2Up, "option2p", -1),
    (Key::HsFixDown, "hsfix", 1),
    (Key::HsFixUp, "hsfix", -1),
];

fn swap(value: &mut i32) {
    *value = i32::from(*value != 1);
}

type ToggleOption = fn(&mut PlayerConfig);

/// SELECT を押しながらの操作
const ASSIST_OPTIONS: [(Key, ToggleOption); 7] = [
    (Key::JudgeWindowUp, |config| {
        config.custom_judge = !config.custom_judge;
    }),
    (Key::Constant, |config| swap(&mut config.scroll_mode)),
    (Key::JudgeArea, |config| {
        config.showjudgearea = !config.showjudgearea;
    }),
    (Key::LegacyNote, |config| swap(&mut config.longnote_mode)),
    (Key::MarkNote, |config| {
        config.markprocessednote = !config.markprocessednote;
    }),
    (Key::BpmGuide, |config| config.bpmguide = !config.bpmguide),
    (Key::NoMine, |config| swap(&mut config.mine_mode)),
];

impl SelectInput {
    pub fn new(config: &Config) -> Self {
        let speed = ScrollSpeed::new(config);
        Self {
            speed,
            bar_scroll: BarScroll::new(speed),
            target_end: 0,
            target_analog_buffer: 0,
            is_option_open: false,
            is_option_released: false,
            duration_end: 0,
            duration_changes: 0,
        }
    }

    fn open_option(&mut self, main: &MainContext) {
        if self.is_option_released {
            self.is_option_open = true;
            self.is_option_released = false;
            main.play(SoundType::OptionOpen);
        }
    }

    /// 選曲画面の入力を処理する
    pub(super) fn update(select: &mut MusicSelector, main: &mut MainContext) {
        let current = select.selected().cloned();
        for (shortcut, event) in [
            (KeyboardShortcut::ModeFilter, "mode"),
            (KeyboardShortcut::Sort, "sort"),
            (KeyboardShortcut::LnMode, "lnmode"),
        ] {
            if main.input.shortcuts.take(shortcut) {
                select.run_event(main, event, 0, 0);
            }
        }
        if main.input.shortcuts.take(KeyboardShortcut::Search) {
            main.request(Request::OpenSearchInput);
        }

        let index = main.player.musicselectinput as usize;
        let keys = MusicSelectKeyProperty::ALL[index];
        let is_start_pressed = main.input.is_start_pressed(None);
        let is_select_pressed = main.input.is_select_pressed(None);
        let are_options_held = main.input.shortcuts.is_held(KeyboardShortcut::Options);
        let is_plain = !is_start_pressed && !is_select_pressed && !are_options_held;
        if is_plain {
            // オプションキー入力なし
            select.input.is_option_released = true;
            if std::mem::take(&mut select.input.is_option_open) {
                main.play(SoundType::OptionClose);
            }
        }
        if main.input.shortcuts.take(KeyboardShortcut::NextReplay)
            || (is_plain
                && select.click_panel() == 0
                && keys.take_press(&mut main.input, Key::NextReplay))
        {
            select.execute(main, MusicSelectCommand::NextReplay);
        }

        let panel = match (is_start_pressed, is_select_pressed) {
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
            (false, false) if are_options_held => 3,
            (false, false) => 0,
        };
        if panel != 0 {
            select.input.bar_scroll.finish(main.now);
            select.release_click_panel();
            select.set_panel(main, panel);
            select.input.open_option(main);
        }
        match panel {
            1 => Self::change_play_options(select, main, keys),
            2 => {
                for (key, change) in ASSIST_OPTIONS {
                    if keys.take_press(&mut main.input, key) {
                        change(&mut main.player);
                        main.play(SoundType::OptionChange);
                    }
                }
            }
            3 => Self::change_detail_options(select, main, keys),
            _ if select.click_panel() != 0 => {
                // クリックで開いたパネルを表示中: 曲リストの操作は受け付けず、ESCで閉じる
                select.input.bar_scroll.finish(main.now);
                main.input.reset_scroll();
                select.set_panel(main, select.click_panel());
                if main.input.take_control_press(ControlKey::Escape) {
                    select.close_panel(main);
                }
            }
            _ => Self::select_bar(select, main, keys),
        }

        // song bar moved
        let is_same = match (&current, select.selected()) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !is_same {
            select.selected_bar_moved(main);
        }
        main.timer.switch(TIMER_SONGBAR_CHANGE, true);
        for (shortcut, event) in [
            (KeyboardShortcut::UpdateFolder, "update_folder"),
            (KeyboardShortcut::OpenExplorer, "open_with_explorer"),
        ] {
            if main.input.shortcuts.take(shortcut) {
                select.run_event(main, event, 0, 0);
            }
        }
        for (shortcut, command) in [
            (
                KeyboardShortcut::CopySongMd5Hash,
                MusicSelectCommand::CopyMd5Hash,
            ),
            (
                KeyboardShortcut::CopySongSha256Hash,
                MusicSelectCommand::CopySha256Hash,
            ),
        ] {
            if main.input.shortcuts.take(shortcut) {
                select.execute(main, command);
            }
        }
        if main.input.take_control_press(ControlKey::Escape) {
            main.request(Request::Exit);
        }
    }

    /// show play option
    fn change_play_options(
        select: &mut MusicSelector,
        main: &mut MainContext,
        keys: MusicSelectKeyProperty,
    ) {
        for (key, event, direction) in PLAY_OPTIONS {
            if keys.take_press(&mut main.input, key) {
                select.run_event(main, event, direction, 0);
            }
        }
        let now = main.now;
        let directions = [Key::TargetUp, Key::TargetDown];
        let input = &mut select.input;
        let buffer = &mut input.target_analog_buffer;
        let mut movement = take_scroll(main, keys, directions, buffer, input.speed);
        match held_direction(&main.input, keys, directions) {
            Some(direction) if input.target_end == 0 => {
                movement = direction;
                input.target_end = now + input.speed.first;
            }
            Some(direction) if now > input.target_end => {
                movement = direction;
                input.target_end = now + input.speed.next;
            }
            None if now > input.target_end => input.target_end = 0,
            _ => {}
        }
        for _ in 0..movement.abs() {
            select.run_event(main, "target", -movement.signum(), 0);
            main.play(SoundType::Scratch);
        }
    }

    /// show detail option
    fn change_detail_options(
        select: &mut MusicSelector,
        main: &mut MainContext,
        keys: MusicSelectKeyProperty,
    ) {
        let press = |select: &mut MusicSelector, main: &mut MainContext, key, event, arg| {
            if keys.take_press(&mut main.input, key) {
                select.run_event(main, event, arg, 0);
            }
        };
        press(select, main, Key::BgaDown, "bga", 0);
        press(select, main, Key::GaugeAutoShiftDown, "gaugeautoshift", 0);
        press(
            select,
            main,
            Key::NotesDisplayTimingDown,
            "notesdisplaytiming",
            -1,
        );
        let direction = if keys.is_pressed(&main.input, Key::DurationDown) {
            Some(-1)
        } else {
            keys.is_pressed(&main.input, Key::DurationUp).then_some(1)
        };
        let now = main.now;
        let input = &mut select.input;
        match direction {
            Some(direction) if input.duration_end == 0 => {
                input.duration_end = now + input.speed.first;
                select.run_event(main, "duration1p", direction, 0);
            }
            Some(direction) if now > input.duration_end => {
                input.duration_changes += 1;
                input.duration_end = now + input.speed.next;
                let amount = if input.duration_changes > 50 { 10 } else { 0 };
                select.run_event(main, "duration1p", direction, amount);
            }
            Some(_) => {}
            None => {
                input.duration_end = 0;
                input.duration_changes = 0;
            }
        }
        press(
            select,
            main,
            Key::NotesDisplayTimingUp,
            "notesdisplaytiming",
            0,
        );
        press(
            select,
            main,
            Key::NotesDisplayTimingAutoAdjust,
            "notesdisplaytimingautoadjust",
            0,
        );
    }

    /// パネルを開いていないときの操作
    fn select_bar(
        select: &mut MusicSelector,
        main: &mut MainContext,
        keys: MusicSelectKeyProperty,
    ) {
        let current = select.selected().cloned();
        let movement = select.input.bar_scroll.update(main, keys);
        for _ in 0..movement.abs() {
            select.move_cursor(movement > 0);
            main.play(SoundType::Scratch);
        }
        select.set_panel(main, 0);

        let mut is_opened = |key| {
            keys.take_press(&mut main.input, key)
                || main.input.take_control_press(ControlKey::Right)
                || main.input.take_control_press(ControlKey::Enter)
        };
        let is_directory = current
            .as_ref()
            .is_some_and(|bar| bar.directory().is_some());
        match &current {
            Some(bar) if is_directory => {
                if is_opened(Key::FolderOpen)
                    && select.update_bar(main, Target::Directory(bar.clone()))
                {
                    main.play(SoundType::FolderOpen);
                }
            }
            Some(_) => {
                let replay = || {
                    let index = select.selected_replay()? as i32;
                    BmsPlayerMode::replay_mode(index)
                };
                let mode = if is_opened(Key::Play) {
                    Some(BmsPlayerMode::PLAY)
                } else {
                    let modes = [
                        (Key::Practice, BmsPlayerMode::PRACTICE),
                        (Key::Auto, BmsPlayerMode::AUTOPLAY),
                        (Key::Replay, replay().unwrap_or(BmsPlayerMode::PLAY)),
                    ];
                    let pressed = modes
                        .into_iter()
                        .find(|&(key, _)| keys.take_press(&mut main.input, key));
                    pressed.map(|(_, mode)| {
                        if main.player.event_mode {
                            BmsPlayerMode::PLAY
                        } else {
                            mode
                        }
                    })
                };
                if let Some(mode) = mode {
                    select.select_song(main, mode);
                }
            }
            None => {}
        }

        if main.input.shortcuts.take(KeyboardShortcut::Rival) {
            select.run_event(main, "rival", 0, 0);
        }
        if main.input.shortcuts.take(KeyboardShortcut::SameFolder) {
            select.execute(main, MusicSelectCommand::ShowSongsOnSameFolder);
        }
        if main.input.shortcuts.take(KeyboardShortcut::OpenDocument) {
            select.run_event(main, "open_document", 0, 0);
        }
        // close folder
        if keys.take_press(&mut main.input, Key::FolderClose)
            || main.input.take_control_press(ControlKey::Left)
        {
            main.input.keys.reset_changed_time(1);
            select.close_folder(main);
        }
        if main.input.shortcuts.take(KeyboardShortcut::AutoplayFolder) && is_directory {
            select.select_song(main, BmsPlayerMode::AUTOPLAY);
        }
        for (shortcut, event) in [
            (KeyboardShortcut::OpenIr, "open_ir"),
            (KeyboardShortcut::AddFavoriteSong, "favorite_song"),
            (KeyboardShortcut::AddFavoriteChart, "favorite_chart"),
        ] {
            if main.input.shortcuts.take(shortcut) {
                select.run_event(main, event, 0, 0);
            }
        }
    }
}

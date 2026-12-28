use std::collections::HashSet;

use crate::graphics::Color;
use crate::input::keyboard::ControlKey;
use crate::main_context::Request;
use crate::main_state::Screen;
use crate::message_queue::MessageScope;
use crate::skin::SkinType;
use crate::skin::skin_property::{TIMER_FADEOUT, TIMER_STARTINPUT};
use crate::song::resource_check::ResourceType;
use crate::song::resource_check_task;
use crate::system_sound_manager::SoundType;
use crate::{MainContext, MainStateType, ScoreData, ScoreDataProperty};

/// 曲決定部分
#[derive(Default)]
pub struct MusicDecide {
    is_cancelled: bool,
    score: ScoreDataProperty,
    /// Charts already warned about in this session.
    notified: HashSet<String>,
}

impl MusicDecide {
    pub fn new() -> Self {
        Self::default()
    }

    /// Warns before play when a noticeable share of key sounds will not sound. A missing BGA is
    /// left to skins (`OPTION_RESOURCE_BGA_MISSING`).
    fn notice_missing_resources(&mut self, main: &MainContext) {
        let config = &main.config;
        let Some(song) = &main.resource.song else {
            return;
        };
        let key = format!("{}|{}", song.path().unwrap_or_default(), song.sha256());
        if !config.missing_resource_notice
            || !song.has_missing_sound()
            || !self.notified.insert(key)
        {
            return;
        }
        let Some(check) = resource_check_task::details(song, main.database()) else {
            return;
        };
        let missing = 1000 - check.sound_rate_permille();
        if missing < config.missing_resource_notice_threshold * 10 {
            return;
        }
        let sounds = check.missing.iter();
        let files = sounds
            .filter(|missing| missing.kind == ResourceType::Wav)
            .count();
        let rate = f64::from(missing) / 10.0;
        main.show_message(
            format!("キー音ファイルが {files} 個不足しています (ノーツの {rate:.1}%)"),
            5000,
            Color::ORANGE,
            MessageScope::Everywhere,
        );
    }
}

impl Screen for MusicDecide {
    fn kind(&self) -> MainStateType {
        MainStateType::Decide
    }

    fn score(&self) -> &ScoreDataProperty {
        &self.score
    }

    fn score_data(&self) -> Option<&ScoreData> {
        None
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        Some(SkinType::Decide)
    }

    fn create(&mut self, main: &mut MainContext) {
        self.is_cancelled = false;
        main.resource.original_gauge_option = main.player.gauge;
        self.notice_missing_resources(main);
    }

    fn prepare(&mut self, main: &mut MainContext) {
        main.play(SoundType::Decide);
    }

    fn render(&mut self, main: &mut MainContext) {
        let now = main.timer.now_time();
        if now > main.skin.input {
            main.timer.switch(TIMER_STARTINPUT, true);
        }
        match main.timer.elapsed(TIMER_FADEOUT) {
            Some(elapsed) if elapsed > main.skin.fadeout => {
                main.request(Request::ChangeState(match self.is_cancelled {
                    true => MainStateType::MusicSelect,
                    false => MainStateType::Play,
                }));
            }
            None if now > main.skin.scene => main.timer.start(TIMER_FADEOUT),
            _ => {}
        }
    }

    fn input(&mut self, main: &mut MainContext) {
        if main.timer.is_on(TIMER_FADEOUT) || !main.timer.is_on(TIMER_STARTINPUT) {
            return;
        }
        let input = &mut main.input;
        let is_decided = [0, 2, 4, 6].into_iter().any(|key| input.is_pressed(key))
            || input.is_control_pressed(ControlKey::Enter);
        self.is_cancelled = input.is_control_pressed(ControlKey::Escape)
            || (input.is_start_pressed(None) && input.is_select_pressed(None));
        if is_decided || self.is_cancelled {
            main.timer.start(TIMER_FADEOUT);
        }
    }
}

use super::preview_demo::PreviewDemo;
use super::preview_fixtures::{self, Compared};
use crate::MainContext;
use crate::main_state::Screen;
use crate::play::{DemoPlay, GrooveGauge};
use crate::skin::SkinType;

const MISSES: usize = 1;
const FAILED: usize = 2;
const SCENARIOS: &[&str] = &["AUTOPLAY", "MISSES", "FAILED"];
/// 見逃し始める位置(譜面の長さに対する割合)
const MISS_FROM: f64 = 0.4;
/// MISSES で見逃す区間の終わり
const MISS_TO: f64 = 0.6;

/// プレイ画面のデモ。オートプレイで譜面を最後まで流す
///
/// シナリオ: 全部 PGREAT / 中盤でところどころ見逃す(クリア) / 中盤から見逃し続けて閉店する(ハードゲージ)
pub(super) struct PlayDemo {
    play: DemoPlay,
    scores: Compared,
    scenario: usize,
    /// 最後のノーツの時刻(us)
    last_note: f64,
}

impl PlayDemo {
    pub fn new(main: &mut MainContext, kind: SkinType) -> Option<Self> {
        let model = preview_fixtures::play_chart(kind)?;
        let scores = preview_fixtures::play(&mut main.resource, &main.player, &model);
        Some(Self {
            last_note: f64::from(model.last_note_time()) * 1000.0,
            play: DemoPlay::new(model, kind.is_battle()),
            scores,
            scenario: 0,
        })
    }
}

impl PreviewDemo for PlayDemo {
    fn screen(&mut self) -> &mut dyn Screen {
        &mut self.play.player
    }

    fn advance(&mut self, main: &mut MainContext) -> bool {
        self.play.advance(main)
    }

    fn rewind(&mut self, main: &mut MainContext) {
        let (scenario, last_note) = (self.scenario, self.last_note);
        let is_missed = |time: i64| {
            let position = time as f64 / last_note;
            match scenario {
                _ if position < MISS_FROM => false,
                // 区間の中で、16分4つに1つを見逃す
                MISSES => position <= MISS_TO && (time / 100_000) % 4 == 0,
                FAILED => true,
                _ => false,
            }
        };
        // 閉店はハードゲージで見せる。それ以外はプレイヤー設定のゲージ
        let gauge = match scenario {
            FAILED => GrooveGauge::HARD,
            _ => preview_fixtures::gauge_type(&main.player),
        };
        self.play.reset(main, gauge, is_missed);
        let Compared { best, target } = &self.scores;
        self.play.set_target_score(best, target);
    }

    fn scenarios(&self) -> &'static [&'static str] {
        SCENARIOS
    }

    fn scenario(&self) -> usize {
        self.scenario
    }

    fn set_scenario(&mut self, _main: &mut MainContext, index: usize) {
        self.scenario = index;
    }
}

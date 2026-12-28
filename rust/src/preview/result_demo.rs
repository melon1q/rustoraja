use super::preview_demo::{PreviewDemo, advance_result};
use super::preview_fixtures::{self, COURSE_SCENARIOS, RESULT_SCENARIOS};
use crate::MainContext;
use crate::main_state::Screen;
use crate::result::{CourseResult, MusicResult};

/// リザルト画面のデモ。疑似プレイの結果を見せる
pub(super) struct MusicResultDemo {
    screen: MusicResult,
    scenario: usize,
}

impl MusicResultDemo {
    pub fn new(main: &mut MainContext) -> Self {
        let mut demo = Self {
            screen: MusicResult::new(),
            scenario: 0,
        };
        demo.set_scenario(main, 0);
        demo
    }
}

impl PreviewDemo for MusicResultDemo {
    fn screen(&mut self) -> &mut dyn Screen {
        &mut self.screen
    }

    fn advance(&mut self, main: &mut MainContext) -> bool {
        let updates_on_input = main.skin.rank_time != 0;
        advance_result(main, updates_on_input)
    }

    fn scenarios(&self) -> &'static [&'static str] {
        RESULT_SCENARIOS
    }

    fn scenario(&self) -> usize {
        self.scenario
    }

    fn set_scenario(&mut self, main: &mut MainContext, index: usize) {
        self.scenario = index;
        let best = preview_fixtures::result(&mut main.resource, &main.player, index);
        self.screen.show_demo(main, best);
    }
}

/// コースリザルト画面のデモ。4曲のコースを通した疑似プレイの結果を見せる
pub(super) struct CourseResultDemo {
    screen: CourseResult,
    scenario: usize,
}

impl CourseResultDemo {
    pub fn new(main: &mut MainContext) -> Self {
        let mut demo = Self {
            screen: CourseResult::new(),
            scenario: 0,
        };
        demo.set_scenario(main, 0);
        demo
    }
}

impl PreviewDemo for CourseResultDemo {
    fn screen(&mut self) -> &mut dyn Screen {
        &mut self.screen
    }

    fn advance(&mut self, main: &mut MainContext) -> bool {
        // 本物のコースリザルトは、スコアの更新をすぐに見せる
        advance_result(main, false)
    }

    fn scenarios(&self) -> &'static [&'static str] {
        COURSE_SCENARIOS
    }

    fn scenario(&self) -> usize {
        self.scenario
    }

    fn set_scenario(&mut self, main: &mut MainContext, index: usize) {
        self.scenario = index;
        let best = preview_fixtures::course_result(&mut main.resource, &main.player, index);
        self.screen.show_demo(main, best);
    }
}

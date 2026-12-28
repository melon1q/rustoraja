use super::play_demo::PlayDemo;
use super::preview_fixtures;
use super::result_demo::{CourseResultDemo, MusicResultDemo};
use super::select_demo::SelectDemo;
use crate::MainContext;
use crate::configuration::SkinConfiguration;
use crate::decide::MusicDecide;
use crate::main_state::Screen;
use crate::skin::SkinType;
use crate::skin::skin_property::*;

/// スキンプレビューのデモ画面。スキンの値は画面で決まるので、本物の画面に固定のデータを入れて見せる。
///
/// 本物の画面の `create`・`prepare`・`render`・`input` は、保存・IR 送信・効果音・画面遷移を始めるので呼ばない
pub(super) trait PreviewDemo {
    fn screen(&mut self) -> &mut dyn Screen;

    /// 1フレーム分進める。一巡したら `true`
    fn advance(&mut self, main: &mut MainContext) -> bool;

    /// 台本を最初からにする。スキンを読み込んだ後と、タイマーを Timer=0 に戻した後に呼ぶ
    fn rewind(&mut self, _main: &mut MainContext) {}

    /// 選べるシナリオの名前。なければ空
    fn scenarios(&self) -> &'static [&'static str] {
        &[]
    }

    fn scenario(&self) -> usize {
        0
    }

    /// この後に [`rewind`](Self::rewind) を呼ぶ
    fn set_scenario(&mut self, _main: &mut MainContext, _index: usize) {}
}

/// デモ画面があるか。ない種類は、動かない画面の上で表示する
pub fn supports(kind: SkinType) -> bool {
    match kind {
        SkinType::MusicSelect | SkinType::Decide | SkinType::Result | SkinType::CourseResult => {
            true
        }
        // BATTLE は SP の譜面を左右に複製して見せる。左右に並べるモードがない 9KEYS BATTLE は動かない
        _ => kind.is_play() && (!kind.is_battle() || kind.mode() != kind.lane_mode()),
    }
}

/// 種類に合ったデモ画面を作り、表示するデータを入れる
pub(super) fn create(main: &mut MainContext, kind: SkinType) -> Box<dyn PreviewDemo> {
    main.resource.song = Some(preview_fixtures::song().into());
    match kind {
        SkinType::MusicSelect => Box::new(SelectDemo::new(main)),
        SkinType::Decide => Box::new(DecideDemo(MusicDecide::new())),
        SkinType::Result => Box::new(MusicResultDemo::new(main)),
        SkinType::CourseResult => Box::new(CourseResultDemo::new(main)),
        _ => match PlayDemo::new(main, kind).filter(|_| supports(kind)) {
            Some(demo) => Box::new(demo),
            None => Box::new(IdleDemo(SkinConfiguration::new())),
        },
    }
}

/// 決定画面。シーンの時間が過ぎたらフェードアウトする
struct DecideDemo(MusicDecide);

impl PreviewDemo for DecideDemo {
    fn screen(&mut self) -> &mut dyn Screen {
        &mut self.0
    }

    fn advance(&mut self, main: &mut MainContext) -> bool {
        advance_script(main, None)
    }
}

/// 台本のない種類の画面
struct IdleDemo(SkinConfiguration);

impl PreviewDemo for IdleDemo {
    fn screen(&mut self) -> &mut dyn Screen {
        &mut self.0
    }

    fn advance(&mut self, _main: &mut MainContext) -> bool {
        false
    }
}

/// 本物の画面と同じ順にタイマーを進める。フェードアウトが終わったら `true`
///
/// `hold`: キー入力で閉じる画面で、入力受付開始からキーを押したことにするまでの時間(ms)。
/// `None` ならシーンの時間で閉じる
pub(super) fn advance_script(main: &mut MainContext, hold: Option<i64>) -> bool {
    let (now, skin) = (main.timer.now_time(), &main.skin);
    if now > skin.input {
        main.timer.switch(TIMER_STARTINPUT, true);
    }
    if let Some(elapsed) = main.timer.elapsed(TIMER_FADEOUT) {
        return elapsed > skin.fadeout;
    }
    let close = hold.map_or(skin.scene, |hold| skin.scene.min(skin.input + hold));
    if now > close {
        main.timer.start(TIMER_FADEOUT);
    }
    false
}

/// リザルトで、入力受付開始からキーを押したことにするまで(ms)
const RESULT_PRESS: i64 = 1500;
/// リザルトで、スコア更新の表示からさらにキーを押して閉じるまで(ms)
const RESULT_HOLD: i64 = 4000;

/// リザルト画面の台本。グラフ表示を始め、スコアの更新を見せてから閉じる
///
/// `updates_on_input`: スコアの更新を見せるのに、本物の画面がキー入力を待つか
pub(super) fn advance_result(main: &mut MainContext, updates_on_input: bool) -> bool {
    main.timer.switch(TIMER_RESULTGRAPH_BEGIN, true);
    main.timer.switch(TIMER_RESULTGRAPH_END, true);
    let press = if updates_on_input { RESULT_PRESS } else { 0 };
    if !updates_on_input || main.timer.now_time() > main.skin.input + press {
        main.timer.switch(TIMER_RESULT_UPDATESCORE, true);
    }
    advance_script(main, Some(press + RESULT_HOLD))
}

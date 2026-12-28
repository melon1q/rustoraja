use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use log::error;

use super::ir_submission::IrEvent;
use super::result_key::{ResultKey, result_keys};
use super::{ReplayAutoSaveConstraint, TimingDistribution};
use crate::graphics::Color;
use crate::input::keyboard::{ControlKey, KeyboardShortcut};
use crate::ir::{RankingData, SharedRanking};
use crate::main_state::{ReplayStatus, Screen, StateMut};
use crate::message_queue::MessageScope;
use crate::player_resource::GaugeLog;
use crate::skin::property::Event;
use crate::skin::skin_property::*;
use crate::system_sound_manager::SoundType;
use crate::{MainContext, ScoreData, ScoreDataProperty};

/// タイミング分布レンジ
const TIMING_RANGE: usize = 150;
/// 保存できるリプレイの数
pub(super) const REPLAYS: usize = 4;

/// IR との通信の状態
#[derive(Default)]
pub(super) enum IrState {
    #[default]
    Offline,
    /// IR送信中
    Processing(Receiver<IrEvent>),
    /// IR処理完了
    Finished,
}

/// 曲とコースのリザルト画面に共通する状態
pub(super) struct ResultBase {
    pub property: ScoreDataProperty,
    /// 今回のスコア
    pub score: Option<ScoreData>,
    /// 旧スコアデータ
    pub old_score: ScoreData,
    /// これまでの自己ベストを読めたか。読めないまま比べると、どの条件でも「更新」になる。
    /// Whether the previous best could be read.
    pub is_best_known: bool,
    /// タイミング分布
    pub timing: TimingDistribution,
    /// 各リプレイデータ状態
    pub replays: [ReplayStatus; REPLAYS],
    pub gauge_type: usize,
    pub ir: IrState,
    pub ranking: SharedRanking,
    /// このフレームで表示する `ranking` の内容
    pub ranking_view: Arc<RankingData>,
    /// ランキング表示位置
    pub ranking_offset: usize,
}

/// 画面を閉じるときに止める音と、鳴らす音
pub(super) struct CloseSounds {
    pub stops: [SoundType; 2],
    pub close: SoundType,
}

/// このフレームで押された操作
#[derive(Debug, Default)]
pub(super) struct Pressed {
    pub ok: bool,
    pub graph_changes: usize,
    pub replay: Option<usize>,
}

impl ResultBase {
    pub fn new() -> Self {
        Self {
            property: ScoreDataProperty::new(),
            score: None,
            old_score: ScoreData::default(),
            is_best_known: true,
            timing: TimingDistribution::new(TIMING_RANGE),
            replays: [ReplayStatus::NotExist; REPLAYS],
            gauge_type: 0,
            ir: IrState::Offline,
            ranking: SharedRanking::default(),
            ranking_view: Arc::default(),
            ranking_offset: 0,
        }
    }

    /// 自己ベストを設定する。なければ空のスコア
    pub fn set_previous_best(&mut self, best: rusqlite::Result<Option<ScoreData>>) {
        self.is_best_known = best.is_ok();
        self.old_score = best
            .unwrap_or_else(|error| {
                error!("自己ベスト取得時の例外:{error}");
                None
            })
            .unwrap_or_default();
    }

    /// 保存も IR 送信もせずに、結果を表示する(スキンプレビュー用)
    pub fn show_demo(
        &mut self,
        main: &MainContext,
        score: Option<ScoreData>,
        best: ScoreData,
        target: i32,
    ) {
        let gauge = main.resource.groove_gauge.as_ref();
        self.gauge_type = gauge.map_or(0, |gauge| gauge.gauge_type());
        self.property = ScoreDataProperty::new();
        if let Some(score) = &score {
            let notes = score.notes;
            self.property
                .set_target_score(best.exscore(), None, target, None, notes, notes * 2);
            self.property.set_score(Some(score));
        }
        self.score = score;
        self.old_score = best;
        self.replays = [ReplayStatus::NotExist; REPLAYS];
        self.ir = IrState::Offline;
        self.show_ranking(SharedRanking::default());
    }

    /// 自動で保存するリプレイの番号
    pub fn auto_saved_replays(&self, main: &MainContext) -> Vec<usize> {
        // 自己ベストを読めなかったときは、良いリプレイを上書きしうるので自動保存しない
        let Some(score) = self.score.as_ref().filter(|_| self.is_best_known) else {
            return Vec::new();
        };
        let constraints = main.player.autosavereplay.iter().take(REPLAYS).enumerate();
        constraints
            .filter(|&(_, &constraint)| {
                ReplayAutoSaveConstraint::from_index(constraint)
                    .is_qualified(&self.old_score, score)
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// ランキングの表示を始める
    pub fn show_ranking(&mut self, ranking: SharedRanking) {
        self.ranking = ranking;
        self.ranking_view = self.ranking.get();
        self.ranking_offset = 0;
    }

    /// IR との通信の進み具合を反映する。ランキングを更新したら `true`
    pub fn update_ir(&mut self, main: &mut MainContext) -> bool {
        let mut is_ranked = false;
        while let IrState::Processing(events) = &self.ir {
            match events.try_recv() {
                Ok(IrEvent::Began) => main.timer.switch(TIMER_IR_CONNECT_BEGIN, true),
                Ok(IrEvent::Sent(is_successful)) => {
                    let timer = if is_successful {
                        TIMER_IR_CONNECT_SUCCESS
                    } else {
                        TIMER_IR_CONNECT_FAIL
                    };
                    main.timer.switch(timer, true);
                }
                Ok(IrEvent::Ranked) => {
                    let rank = self.ranking.get().rank;
                    self.ranking_offset = if rank > 10 { rank as usize - 5 } else { 0 };
                    is_ranked = true;
                }
                Err(TryRecvError::Empty) => break,
                // 送る側が異常終了しても、画面を閉じられるようにする。
                // The screen cannot be closed while processing.
                Err(TryRecvError::Disconnected) => self.ir = IrState::Finished,
            }
        }
        self.ranking_view = self.ranking.get();
        is_ranked
    }

    fn ranking_maximum(&self) -> usize {
        self.ranking_view.total_player().max(1)
    }

    pub fn ranking_position(&self) -> f32 {
        self.ranking_offset as f32 / self.ranking_maximum() as f32
    }

    pub fn set_ranking_position(&mut self, position: f32) {
        if (0.0..1.0).contains(&position) {
            self.ranking_offset = (self.ranking_maximum() as f32 * position) as usize;
        }
    }

    pub fn scroll_ranking(&mut self, main: &mut MainContext) {
        let movement = -main.input.vertical_scroll();
        main.input.reset_scroll();
        let offset = self.ranking_offset as i64 + i64::from(movement);
        self.ranking_offset = offset.clamp(0, self.ranking_maximum() as i64 - 1) as usize;
    }

    /// 閉じる操作。スコアの更新を見せる前なら、まず見せる
    pub fn close(&mut self, main: &mut MainContext, sounds: &CloseSounds) {
        if main.skin.rank_time != 0 && !main.timer.is_on(TIMER_RESULT_UPDATESCORE) {
            main.timer.switch(TIMER_RESULT_UPDATESCORE, true);
        } else if !matches!(self.ir, IrState::Processing(_)) {
            start_fadeout(main, sounds);
        }
    }

    /// 時間に合わせて進めるタイマー。フェードアウトが終わっていれば `true`
    pub fn update_timers(
        &mut self,
        main: &mut MainContext,
        shows_score: bool,
        sounds: &CloseSounds,
    ) -> bool {
        let time = main.timer.now_time();
        main.timer.switch(TIMER_RESULTGRAPH_BEGIN, true);
        main.timer.switch(TIMER_RESULTGRAPH_END, true);
        if shows_score {
            main.timer.switch(TIMER_RESULT_UPDATESCORE, true);
        }
        if time > main.skin.input {
            main.timer.switch(TIMER_STARTINPUT, true);
        }
        if let Some(elapsed) = main.timer.elapsed(TIMER_FADEOUT) {
            return elapsed > main.skin.fadeout;
        }
        if time > main.skin.scene {
            start_fadeout(main, sounds);
        }
        false
    }
}

fn start_fadeout(main: &mut MainContext, sounds: &CloseSounds) {
    main.timer.switch(TIMER_FADEOUT, true);
    if main.sounds.sound(sounds.close).is_some() {
        sounds.stops.iter().for_each(|sound| main.stop(*sound));
        main.play(sounds.close);
    }
}

/// 押された操作を読む
pub(super) fn take_pressed(main: &mut MainContext) -> Pressed {
    let mut pressed = Pressed::default();
    let mode = main.resource.model.as_ref().map(|model| model.mode());
    let input = &mut main.input;
    for (index, key) in mode.into_iter().flat_map(result_keys) {
        if input.is_pressed(index) && input.keys.reset_changed_time(index) {
            match key {
                ResultKey::ChangeGraph => pressed.graph_changes += 1,
                _ => pressed.ok = true,
            }
        }
    }
    pressed.ok |=
        input.take_control_press(ControlKey::Escape) || input.take_control_press(ControlKey::Enter);
    let replays = 0..REPLAYS;
    pressed.replay =
        { replays }.find(|&index| input.take_control_press(ControlKey::Num(index as u8 + 1)));
    pressed
}

/// 押されていれば、リザルト中の曲を IR のサイトで開く
pub(super) fn open_ir(screen: &mut dyn Screen, main: &mut MainContext) {
    if main.input.shortcuts.take(KeyboardShortcut::OpenIr) {
        let event = Event::from_name("open_ir").expect("イベントの名前は定数");
        event.exec(&mut StateMut { main, screen }, 0, 0);
    }
}

pub(super) fn show_not_saved(main: &MainContext) {
    main.show_message(
        "スコアを保存できませんでした (score.db が使用中の可能性があります)",
        10000,
        Color::RED,
        MessageScope::Everywhere,
    );
}

/// ゲージの種類ごとの、最後の値
pub(super) fn final_gauge(log: Option<&GaugeLog>, gauge_type: usize) -> f32 {
    let values = log.and_then(|log| log.get(gauge_type));
    values
        .and_then(|values| values.last())
        .copied()
        .unwrap_or(0.0)
}

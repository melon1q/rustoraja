use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use log::warn;

use super::ranking_data::{RankingState, RankingTarget};
use super::{IrStatus, RankingData};
use crate::{RivalDataAccessor, ScoreData};

/// 取得するスレッドと画面が共有するランキング
#[derive(Debug, Clone, Default)]
pub struct SharedRanking(Arc<Mutex<Arc<RankingData>>>);

impl SharedRanking {
    /// 現在の内容。後の更新は反映されない
    pub fn get(&self) -> Arc<RankingData> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn update(&self, update: impl FnOnce(&mut RankingData)) {
        let mut data = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        update(Arc::make_mut(&mut data));
    }

    /// IR から取得を始める。終わるまで [`RankingState::Access`] になる
    pub fn load(
        &self,
        ir: &IrStatus,
        rivals: &RivalDataAccessor,
        target: RankingTarget,
        local_score: Option<ScoreData>,
    ) {
        self.update(|ranking| ranking.state = RankingState::Access);
        let (ranking, ir) = (self.clone(), ir.clone());
        let rivals = rivals.rivals();
        thread::spawn(move || {
            // 例外で Access のまま残すと、取得を待つ側が終わらない。
            // Staying in Access would keep the waiting side waiting forever.
            let load = AssertUnwindSafe(|| {
                let result = target.fetch(&*ir.connection);
                let rivals = rivals.iter().map(|rival| rival.information.id.clone());
                let rivals: Vec<_> = rivals.collect();
                ranking.update(|ranking| {
                    ranking.finish(result, &ir.player, &rivals, local_score.as_ref());
                });
            });
            if panic::catch_unwind(load).is_err() {
                warn!("IRからのスコア取得失敗");
                ranking.update(|ranking| ranking.state = RankingState::Fail);
            }
        });
    }
}

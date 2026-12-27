//! BATTLE(KEY MODE CONVERT)で 1P/2P を分けて数えるための補助。
//!
//! BATTLE の譜面は SP 譜面を左右に複製した DP 譜面なので、ノーツ数やゲージの増減は
//! 片側(SP 譜面 1 つ分)で計算する。

use super::GaugeChart;
use crate::bms::model::{BmsModel, Mode};

/// 片側のノーツ数
///
/// - `model`: BATTLE の譜面(左右に複製した DP 譜面)
/// - `player`: 0:1P 1:2P
pub fn notes(model: &BmsModel, player: usize) -> usize {
    // 数え方は BmsModel::total_notes と同じ。レーンの割り当ては LaneProperty と同じ
    let mode = model.mode();
    let lanes = mode.key() / mode.player();
    let side = player * lanes..(player + 1) * lanes;
    let lntype = model.lntype();
    let notes = model
        .timelines
        .iter()
        .flat_map(|tl| &tl.lane_notes()[side.clone()]);
    notes
        .flatten()
        .filter(|&&note| model.notes[note].is_counted(lntype))
        .count()
}

/// 片側のゲージを作るための譜面。TOTAL は譜面のまま、ノーツ数は片側の数、モードは変換前の SP のモードにする
pub fn gauge_chart(model: &BmsModel, player: usize, source_mode: Option<Mode>) -> GaugeChart {
    GaugeChart {
        mode: source_mode.unwrap_or(model.mode()),
        total: model.total,
        notes: notes(model, player),
    }
}

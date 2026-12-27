//! スキンから参照する値と操作。番号か名前で引く

pub mod boolean;
pub mod event;
pub mod float;
pub mod integer;
pub mod string;
mod timer;

use std::rc::Rc;

pub use boolean::BooleanProperty;
pub use event::Event;
pub use timer::TimerProperty;

use crate::bms::model::Mode;
use crate::ir::RankingData;
use crate::ir::ranking_data::{RankedScore, RankingState};
use crate::main_state::{StateMut, StateRef};
use crate::{ClearType, MainStateType, PlayConfig, PlayModeConfig, PlayerConfig, ScoreData};

/// 画面から値を読む。値が無い場合は `None`
pub type Property<T> = Rc<dyn Fn(StateRef) -> Option<T>>;
pub type IntegerProperty = Property<i32>;
pub type FloatProperty = Property<f32>;
pub type StringProperty = Rc<dyn Fn(StateRef) -> String>;
/// 画面に値を書く
pub type Writer<T> = Rc<dyn Fn(&mut StateMut, T)>;

/// 番号か名前で引ける値の定義。`param` は似た値を一つの関数で読むための番号
struct Entry<T> {
    id: i32,
    name: &'static str,
    param: i32,
    get: fn(StateRef, i32) -> T,
}

impl<T: 'static> Entry<T> {
    fn property(&self) -> Rc<dyn Fn(StateRef) -> T> {
        let (get, param) = (self.get, self.param);
        Rc::new(move |state| get(state, param))
    }
}

const fn entry<T>(
    id: i32,
    name: &'static str,
    param: i32,
    get: fn(StateRef, i32) -> T,
) -> Entry<T> {
    Entry {
        id,
        name,
        param,
        get,
    }
}

/// `key1` のように、1 から始まる番号を含む名前の番号を 0 から数えたもの
fn numbered(name: &str, prefix: &str, suffix: &str, count: usize) -> Option<usize> {
    let number = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
    let number: i32 = crate::java_text::parse_int(number)?;
    let index = usize::try_from(number.checked_sub(1)?).ok()?;
    (index < count).then_some(index)
}

/// `first_id` から始まる番号
fn numbered_id(id: i32, first_id: i32, count: usize) -> Option<usize> {
    let index = usize::try_from(id.checked_sub(first_id)?).ok()?;
    (index < count).then_some(index)
}

/// 曲のモードのプレイ設定。知らないモードは 7KEYS
fn song_play_config(player: &PlayerConfig, mode: i32) -> &PlayModeConfig {
    let mode = Mode::ALL.into_iter().find(|known| known.id() == mode);
    player.play_config(mode.unwrap_or(Mode::Beat7K))
}

/// 画面が使うプレイ設定。`side` は BATTLE の 2P なら 1
fn play_config(state: StateRef<'_>, side: usize) -> Option<&PlayConfig> {
    let (main, player) = (state.main, &state.main.player);
    if let Some(select) = state.screen.select() {
        return select.play_config(player, side);
    }
    if let Some(play) = state.screen.play() {
        if let Some(parts) = play.parts() {
            return Some(&parts.lane(side).config);
        }
        return Some(&player.play_config(play.mode()?).playconfig);
    }
    let song = || Some(&song_play_config(player, state.song()?.mode).playconfig);
    if state.screen.result().is_some() {
        let replay = main.resource.replay.as_ref();
        let battle = replay.and_then(|replay| replay.config_2p.as_ref());
        return battle
            .filter(|_| side == 1)
            .or_else(|| replay?.config.as_ref())
            .or_else(song);
    }
    song().or_else(|| {
        let mode = player.mode().unwrap_or(Mode::Beat7K);
        Some(&player.play_config(mode).playconfig)
    })
}

/// ハイスピードの表示に使うプレイ設定。リプレイの設定は使わない
fn hispeed_play_config(state: StateRef<'_>) -> Option<&PlayConfig> {
    if matches!(
        state.kind(),
        MainStateType::MusicSelect | MainStateType::Play
    ) {
        return play_config(state, 0);
    }
    Some(&song_play_config(&state.main.player, state.song()?.mode).playconfig)
}

/// 比べる相手のスコア
fn rival_score(state: StateRef<'_>) -> Option<&ScoreData> {
    let resource = &state.main.resource;
    match state.kind() {
        MainStateType::Play => {
            let is_practice = resource
                .play_mode
                .is_some_and(|mode| mode.mode == crate::Mode::Practice);
            resource.target_score.as_ref().filter(|_| !is_practice)
        }
        MainStateType::Decide => resource.rival_score.as_ref(),
        MainStateType::Result | MainStateType::CourseResult => {
            let is_secondary = state
                .music_result()
                .is_some_and(|result| result.is_showing_secondary_score);
            resource.target_score.as_ref().filter(|_| !is_secondary)
        }
        _ => state.screen.rival_score_data(),
    }
}

/// 読み込みを終えたランキング
fn finished_ranking(state: StateRef<'_>) -> Option<&RankingData> {
    let (ranking, _) = state.ranking()?;
    (ranking.state == RankingState::Finish).then_some(ranking)
}

/// 表示位置から `index` 番目の順位のスコア
fn ranked_score(state: StateRef<'_>, index: usize) -> Option<&RankedScore> {
    let (ranking, offset) = state.ranking()?;
    ranking.scores().get(index + offset)
}

/// 指定した種類のクリアをした人の合計
fn clear_count(ranking: &RankingData, clears: &[ClearType]) -> i32 {
    clears.iter().map(|&clear| ranking.clear_count(clear)).sum()
}

/// クリアとみなす種類
const CLEARED: [ClearType; 9] = [
    ClearType::AssistEasy,
    ClearType::LightAssistEasy,
    ClearType::Easy,
    ClearType::Normal,
    ClearType::Hard,
    ClearType::ExHard,
    ClearType::FullCombo,
    ClearType::Perfect,
    ClearType::Max,
];
/// フルコンボとみなす種類
const FULL_COMBO: [ClearType; 3] = [ClearType::FullCombo, ClearType::Perfect, ClearType::Max];

/// IR のクリアごとの割合の番号と名前。[`ClearType`] の順
const IR_CLEAR_RATES: [(i32, &str); 11] = [
    (203, "ir_player_noplay_rate"),
    (211, "ir_player_failed_rate"),
    (205, "ir_player_assist_rate"),
    (207, "ir_player_lightassist_rate"),
    (213, "ir_player_easy_rate"),
    (215, "ir_player_normal_rate"),
    (217, "ir_player_hard_rate"),
    (209, "ir_player_exhard_rate"),
    (219, "ir_player_fullcombo_rate"),
    (223, "ir_player_perfect_rate"),
    (225, "ir_player_max_rate"),
];

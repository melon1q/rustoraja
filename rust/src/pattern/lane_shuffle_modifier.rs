use std::collections::HashSet;

use super::pattern_modifier::{player_lanes, random_seed};
use super::{AssistLevel, PatternModifier};
use crate::bms::model::{BmsModel, Mode, NoteId};
use crate::java_random::JavaRandom;

/// レーンの入れ替え方
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LaneShuffle {
    Mirror,
    /// 回転
    Rotate,
    Random,
    /// 1P と 2P の入れ替え
    Flip,
    /// 1P の譜面を 2P にも複製する
    Battle,
    /// 隣り合うレーンの入れ替え
    Cross,
    /// 無理押しが来ない RANDOM
    PlayableRandom,
}

/// レーン単位でノーツを入れ替えるオプション
#[derive(Debug, Clone)]
pub struct LaneShuffleModifier {
    shuffle: LaneShuffle,
    pub player: usize,
    /// 変更レーンにスクラッチレーンを含むか
    pub modifies_scratch: bool,
    pub(super) seed: i64,
    /// 各レーンの移動元
    sources: Vec<usize>,
}

impl LaneShuffleModifier {
    pub fn new(shuffle: LaneShuffle, player: usize, modifies_scratch: bool) -> Self {
        Self {
            shuffle,
            player,
            modifies_scratch,
            seed: random_seed(),
            sources: Vec::new(),
        }
    }

    pub fn flip() -> Self {
        Self::new(LaneShuffle::Flip, 0, true)
    }

    pub fn battle() -> Self {
        Self::new(LaneShuffle::Battle, 0, true)
    }

    /// 入れ替えの結果を表示するかどうか
    pub fn shows_pattern(&self) -> bool {
        !matches!(
            self.shuffle,
            LaneShuffle::Mirror | LaneShuffle::Flip | LaneShuffle::Battle
        )
    }

    /// 表示用の、プレイヤーのレーンの並び。スクラッチは最後になる
    pub fn pattern(&self, mode: Mode) -> Vec<i32> {
        let keys = mode.key() / mode.player();
        let start = keys * self.player;
        if !self.shows_pattern() || self.sources.len() < start + keys {
            return vec![0; keys];
        }
        let mut pattern = self.sources[start..start + keys].to_vec();
        if !self.modifies_scratch
            && let Some(&scratch) = mode.scratch_key().get(self.player)
        {
            pattern[keys - 1] = scratch;
        }
        pattern.into_iter().map(|lane| lane as i32).collect()
    }

    fn assist_level(&self) -> AssistLevel {
        match self.shuffle {
            LaneShuffle::Mirror | LaneShuffle::Rotate | LaneShuffle::Random
                if !self.modifies_scratch =>
            {
                AssistLevel::None
            }
            LaneShuffle::Flip => AssistLevel::None,
            LaneShuffle::Battle => AssistLevel::Assist,
            _ => AssistLevel::LightAssist,
        }
    }

    /// `keys` は入れ替えるレーン
    fn make_sources(&self, keys: &[usize], model: &BmsModel) -> Vec<usize> {
        let mode = model.mode();
        let mut sources: Vec<_> = (0..mode.key()).collect();
        match self.shuffle {
            LaneShuffle::Mirror => {
                for (&key, &source) in keys.iter().zip(keys.iter().rev()) {
                    sources[key] = source;
                }
            }
            LaneShuffle::Rotate => {
                let mut random = JavaRandom::new(self.seed);
                let increases = random.next_int_bounded(2) == 1;
                let start = random.next_int_bounded(keys.len() as i32 - 1) as usize;
                for (i, &key) in keys.iter().enumerate() {
                    let index = if increases {
                        start + 1 + i
                    } else {
                        start + keys.len() - i
                    };
                    sources[key] = keys[index % keys.len()];
                }
            }
            LaneShuffle::Random => {
                let mut random = JavaRandom::new(self.seed);
                let mut rest = keys.to_vec();
                for &key in keys {
                    let index = random.next_int_bounded(rest.len() as i32);
                    sources[key] = rest.remove(index as usize);
                }
            }
            LaneShuffle::Flip => {
                if mode.player() == 2 {
                    sources.rotate_left(mode.key() / 2);
                }
            }
            LaneShuffle::Battle => {
                return if mode.player() == 1 {
                    Vec::new()
                } else {
                    keys.repeat(2)
                };
            }
            LaneShuffle::Cross => {
                let last = keys.len() - 1;
                for i in (0..(keys.len() / 2).saturating_sub(1)).step_by(2) {
                    for (a, b) in [(i, i + 1), (last - i, last - i - 1)] {
                        sources[keys[a]] = keys[b];
                        sources[keys[b]] = keys[a];
                    }
                }
            }
            LaneShuffle::PlayableRandom => {
                let mut random = JavaRandom::from_entropy();
                let candidates = playable_lane_orders(model);
                // 無理押しが来ない譜面が存在しない場合は正規か鏡でランダム
                let order = if candidates.is_empty() {
                    let mut order = [0, 1, 2, 3, 4, 5, 6, 7, 8];
                    if random.next_boolean() {
                        order.reverse();
                    }
                    order
                } else {
                    candidates[random.next_int_bounded(candidates.len() as i32) as usize]
                };
                sources = vec![0; order.len()];
                for (source, lane) in order.into_iter().enumerate() {
                    sources[lane] = source;
                }
            }
        }
        sources
    }
}

impl PatternModifier for LaneShuffleModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        let assist = self.assist_level();
        let keys = player_lanes(model.mode(), self.player, self.modifies_scratch);
        if keys.is_empty() {
            return assist;
        }
        self.sources = self.make_sources(&keys, model);
        let lanes = model.mode().key();
        for index in 0..model.timelines.len() {
            let tl = &model.timelines[index];
            if !(tl.has_notes() || tl.has_hidden_notes()) {
                continue;
            }
            let notes: Vec<_> = (0..lanes)
                .map(|i| (tl.note(i), tl.hidden_note(i)))
                .collect();
            let mut is_moved = vec![false; lanes];
            for lane in 0..lanes {
                let source = self.sources.get(lane).copied().unwrap_or(lane);
                let (mut note, mut hidden) = notes[source];
                // 2回目以降は複製する
                if std::mem::replace(&mut is_moved[source], true) {
                    note = note.and_then(|note| copy_note(model, index, lane, note));
                    hidden = hidden.map(|hidden| model.notes.duplicate(hidden));
                }
                model.set_note(index, lane, note);
                model.set_hidden_note(index, lane, hidden);
            }
        }
        assist
    }
}

/// `timeline` 番目のタイムラインの `lane` に置く複製。
/// ロングノートの終点は、始点の複製のペアを使う。対応する始点が無い終点は複製しない
fn copy_note(model: &mut BmsModel, timeline: usize, lane: usize, note: NoteId) -> Option<NoteId> {
    if !model.notes[note].is_long_end() {
        return Some(model.notes.duplicate(note));
    }
    let section = model.notes[model.notes[note].pair()?].section;
    let previous = model.timelines[..timeline].iter().rev();
    let start = previous
        .into_iter()
        .find(|tl| tl.section() == section)?
        .note(lane)?;
    let start = &model.notes[start];
    start.pair().filter(|_| !start.is_long_end())
}

/// 押せない3個押し
const IMPOSSIBLE_CHORDS: [[usize; 3]; 10] = [
    [0, 3, 6],
    [0, 3, 7],
    [0, 3, 8],
    [0, 4, 7],
    [0, 4, 8],
    [0, 5, 8],
    [1, 4, 7],
    [1, 4, 8],
    [1, 5, 8],
    [2, 5, 8],
];

/// 無理押しが来ない 9KEYS のレーンの並び。各要素はレーンの移動先。正規と鏡は含まない
pub fn playable_lane_orders(model: &BmsModel) -> Vec<[usize; 9]> {
    match find_chords(model) {
        Some(chords) => search_playable_orders(&chords),
        None => Vec::new(),
    }
}

/// 3個押し以上の同時押しのビット集合。7個押し以上が存在する場合は、無理押しが来ない譜面は存在しないので `None`
fn find_chords(model: &BmsModel) -> Option<HashSet<u32>> {
    let lanes = model.mode().key();
    let mut end_times: Vec<Option<i32>> = vec![None; lanes];
    let mut held = vec![false; lanes];
    let mut chords = HashSet::new();
    for tl in model.timelines.iter().filter(|tl| tl.has_notes()) {
        for (lane, note) in tl.lane_notes().iter().enumerate() {
            let Some(note) = note
                .map(|note| &model.notes[note])
                .filter(|note| note.is_long())
            else {
                continue;
            };
            if note.is_long_end() && end_times[lane] == Some(tl.time()) {
                held[lane] = false;
                end_times[lane] = None;
            } else {
                held[lane] = true;
                if !note.is_long_end() {
                    end_times[lane] = note.pair().map(|end| model.notes[end].time());
                }
            }
        }
        let is_pressed = |lane: &usize| {
            held[*lane]
                || tl
                    .note(*lane)
                    .is_some_and(|note| model.notes[note].is_normal())
        };
        let pressed: Vec<_> = (0..lanes).filter(is_pressed).collect();
        if pressed.len() >= 7 {
            return None;
        }
        if pressed.len() >= 3 {
            chords.insert(pressed.iter().map(|lane| 1 << lane).sum());
        }
    }
    Some(chords)
}

/// Heap のアルゴリズムで全ての並びを調べる
fn search_playable_orders(chords: &HashSet<u32>) -> Vec<[usize; 9]> {
    let mut orders = Vec::new();
    let mut counters = [0; 9];
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7, 8];
    let mirror = [8, 7, 6, 5, 4, 3, 2, 1, 0];
    let mut i = 0;
    while i < order.len() {
        if counters[i] >= i {
            counters[i] = 0;
            i += 1;
            continue;
        }
        order.swap(if i % 2 == 0 { 0 } else { counters[i] }, i);
        counters[i] += 1;
        i = 0;
        let is_playable = |chord: &u32| {
            let moved: u32 = (0..order.len())
                .filter(|lane| chord >> lane & 1 == 1)
                .map(|lane| 1 << order[lane])
                .sum();
            let is_pressed = |lane: &usize| moved >> lane & 1 == 1;
            !IMPOSSIBLE_CHORDS
                .iter()
                .any(|impossible| impossible.iter().all(is_pressed))
        };
        if order != mirror && chords.iter().all(is_playable) {
            orders.push(order);
        }
    }
    orders
}

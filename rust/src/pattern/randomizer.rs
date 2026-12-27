use super::{AssistLevel, ChartOption};
use crate::bms::model::{Mode, NoteId, Notes, TimeLine};
use crate::java_hash::JavaIntMap;
use crate::java_random::JavaRandom;

/// 移動元のレーンから移動先のレーンへの対応
type LaneMap = JavaIntMap<usize>;

const SRAN_THRESHOLD: i32 = 40;
const DEFAULT_HRAN_THRESHOLD: i32 = 100;

/// TimeLine 毎にレーンを置換するクラス
#[derive(Debug, Clone)]
pub struct Randomizer {
    algorithm: Algorithm,
    /// 変更対象レーン
    lanes: Vec<usize>,
    random: JavaRandom,
    /// 押しているロングノートの移動元と移動先
    active_long_notes: LaneMap,
    /// 変更可能な移動元レーン
    changeable: Vec<usize>,
    /// 変更可能な移動先レーン
    assignable: Vec<usize>,
    assist: AssistLevel,
    /// 連打とみなす間隔(ms)
    threshold: i32,
    /// 各レーンに最後にノーツを置いた時間(ms)
    last_note_times: Vec<i32>,
}

#[derive(Debug, Clone)]
enum Algorithm {
    /// S-RANDOM、H-RANDOM
    Shuffle,
    Spiral {
        increment: usize,
        head: usize,
    },
    AllScratch {
        lanes: Vec<usize>,
        index: usize,
        /// DP の場合の、変更するプレイヤー
        double_side: Option<usize>,
    },
    /// PMS での無理押し防止 S-RANDOM。無理押しを考慮する時は、優先して使うレーン
    Playable {
        combination: Option<Vec<usize>>,
    },
    /// `threshold` 以上 `threshold2` 以下の間隔の連打ができるだけ長く発生するように配置する
    Converge {
        threshold2: i32,
        /// 各レーンの連打の長さ
        counts: Vec<i32>,
    },
}

/// 無理押しが存在しない6個押し
const PLAYABLE_COMBINATIONS: [[usize; 6]; 10] = [
    [0, 1, 2, 3, 4, 5],
    [0, 1, 2, 4, 5, 6],
    [0, 1, 2, 5, 6, 7],
    [0, 1, 2, 6, 7, 8],
    [1, 2, 3, 4, 5, 6],
    [1, 2, 3, 5, 6, 7],
    [1, 2, 3, 6, 7, 8],
    [2, 3, 4, 5, 6, 7],
    [2, 3, 4, 6, 7, 8],
    [3, 4, 5, 6, 7, 8],
];

fn remove(lanes: &mut Vec<usize>, lane: usize) {
    if let Some(index) = lanes.iter().position(|&l| l == lane) {
        lanes.remove(index);
    }
}

impl Randomizer {
    /// ノーツ単位の譜面オプションでない場合は `None`
    pub fn new(
        option: ChartOption,
        player: usize,
        mode: Mode,
        hran_threshold_bpm: i32,
        lanes: Vec<usize>,
        seed: i64,
    ) -> Option<Self> {
        let hran_threshold = match hran_threshold_bpm {
            1.. => (15000.0 / hran_threshold_bpm as f32).ceil() as i32,
            0 => 0,
            _ => DEFAULT_HRAN_THRESHOLD,
        };
        let mut random = JavaRandom::new(seed);
        let (algorithm, threshold, assist) = match option {
            ChartOption::SRandom => (Algorithm::Shuffle, SRAN_THRESHOLD, AssistLevel::None),
            ChartOption::SRandomNoThreshold => (Algorithm::Shuffle, 0, AssistLevel::None),
            ChartOption::SRandomEx => {
                (Algorithm::Shuffle, SRAN_THRESHOLD, AssistLevel::LightAssist)
            }
            ChartOption::HRandom => (Algorithm::Shuffle, hran_threshold, AssistLevel::LightAssist),
            ChartOption::Spiral => {
                let increment = match lanes.len() {
                    0 | 1 => 0,
                    len => random.next_int_bounded(len as i32 - 1) as usize + 1,
                };
                (
                    Algorithm::Spiral { increment, head: 0 },
                    0,
                    AssistLevel::LightAssist,
                )
            }
            ChartOption::AllScratch => {
                let is_double = mode.player() == 2;
                let scratches = mode.scratch_key();
                let algorithm = Algorithm::AllScratch {
                    lanes: if is_double {
                        let count = scratches.len() / 2;
                        scratches
                            .iter()
                            .skip(player * count)
                            .take(count)
                            .copied()
                            .collect()
                    } else {
                        scratches.to_vec()
                    },
                    index: 0,
                    double_side: is_double.then_some(player),
                };
                (algorithm, hran_threshold, AssistLevel::LightAssist)
            }
            ChartOption::SRandomPlayable => {
                let algorithm = Algorithm::Playable { combination: None };
                (algorithm, hran_threshold, AssistLevel::LightAssist)
            }
            ChartOption::Converge => {
                let algorithm = Algorithm::Converge {
                    threshold2: hran_threshold.wrapping_mul(2),
                    counts: vec![0; mode.key()],
                };
                (algorithm, hran_threshold, AssistLevel::LightAssist)
            }
            _ => return None,
        };
        Some(Self {
            algorithm,
            changeable: lanes.clone(),
            assignable: lanes.clone(),
            lanes,
            random,
            active_long_notes: LaneMap::default(),
            assist,
            threshold,
            last_note_times: vec![-10000; mode.key()],
        })
    }

    pub fn assist_level(&self) -> AssistLevel {
        self.assist
    }

    /// タイムラインのノーツを入れ替える
    pub fn permutate(&mut self, tl: &mut TimeLine, notes: &mut Notes) {
        let mut map = self.randomize(tl, notes);
        // LNアクティブなレーンのアサイン
        map.extend(&self.active_long_notes);

        let before: Vec<_> = (0..tl.lane_count())
            .map(|lane| (tl.note(lane), tl.hidden_note(lane)))
            .collect();
        for (from, to) in map.iter() {
            let (note, hidden) = before[from];
            if let Some(long) = note.and_then(|note| notes[note].long_note()) {
                if long.end && self.active_long_notes.contains_key(from) {
                    self.active_long_notes.remove(from);
                    self.changeable.push(from);
                    self.assignable.push(to);
                } else if !long.end {
                    self.active_long_notes.insert(from, to);
                    remove(&mut self.changeable, from);
                    remove(&mut self.assignable, to);
                }
            }
            tl.set_note(notes, to, note);
            tl.set_hidden_note(notes, to, hidden);
        }
    }

    /// 変更可能なレーンの移動先を決める
    fn randomize(&mut self, tl: &TimeLine, notes: &Notes) -> LaneMap {
        let is_playable = |note: Option<NoteId>| note.is_some_and(|note| !notes[note].is_mine());
        let has_note = |lane: usize| is_playable(tl.note(lane));
        let time = tl.time();
        let mut changeable = self.changeable.clone();
        let mut assignable = self.assignable.clone();
        // レーンを先に決めるものは、残りを後から加える
        let mut map = None;
        match &mut self.algorithm {
            Algorithm::Shuffle => {}
            Algorithm::Spiral { increment, head } => {
                // ロングノートを押している間は head を変化させない
                let cycle = self.lanes.len();
                if changeable.len() == cycle && cycle > 0 {
                    *head = (*head + *increment) % cycle;
                }
                let mut map = LaneMap::default();
                for (i, &lane) in self.lanes.iter().enumerate() {
                    if changeable.contains(&lane) {
                        map.insert(lane, self.lanes[(i + *head) % cycle]);
                    }
                }
                return map;
            }
            Algorithm::AllScratch { lanes, index, .. } => {
                // スクラッチレーンにアサインできれば先にアサインする
                let map = map.insert(LaneMap::default());
                if let Some(&scratch) = lanes.get(*index)
                    && assignable.contains(&scratch)
                    && time.wrapping_sub(self.last_note_times[scratch]) > SRAN_THRESHOLD
                    && let Some(lane) = changeable.iter().copied().find(|&lane| has_note(lane))
                {
                    map.insert(lane, scratch);
                    remove(&mut changeable, lane);
                    remove(&mut assignable, scratch);
                    *index = (*index + 1) % lanes.len();
                }
            }
            Algorithm::Playable { .. } => {
                let note_lanes: Vec<_> = self
                    .lanes
                    .iter()
                    .copied()
                    .filter(|&l| has_note(l))
                    .collect();
                let combination = self.choose_combination(time, note_lanes.len());
                let combination = match combination {
                    Combination::Prefer(lanes) => Some(lanes),
                    Combination::Force(mut lanes) => {
                        // 縦連打が発生しないことより、無理押しが発生しないことを優先する
                        let map = map.insert(LaneMap::default());
                        lanes.retain(|lane| assignable.contains(lane));
                        for lane in note_lanes {
                            if !changeable.contains(&lane) || lanes.is_empty() {
                                continue;
                            }
                            let index = self.random.next_int_bounded(lanes.len() as i32);
                            let to = lanes.remove(index as usize);
                            map.insert(lane, to);
                            remove(&mut changeable, lane);
                            remove(&mut assignable, to);
                        }
                        None
                    }
                    Combination::None => None,
                };
                self.algorithm = Algorithm::Playable { combination };
                if let Some(mut map) = map {
                    map.extend(&self.time_based_shuffle(time, has_note, changeable, assignable));
                    return map;
                }
            }
            Algorithm::Converge { threshold2, counts } => {
                // 連打とならないレーンは連打カウントをリセットする
                for &lane in &self.lanes {
                    if time.wrapping_sub(self.last_note_times[lane]) > *threshold2 {
                        counts[lane] = 0;
                    }
                }
            }
        }
        let rest = self.time_based_shuffle(time, has_note, changeable, assignable);
        let map = match map {
            Some(mut map) => {
                map.extend(&rest);
                map
            }
            None => rest,
        };
        for (from, to) in map.iter() {
            if has_note(from) {
                self.last_note_times[to] = time;
            }
        }
        map
    }

    /// `threshold` ms 以下の連打ができるだけ発生しないようにレーンを入れ替える
    fn time_based_shuffle(
        &mut self,
        time: i32,
        has_note: impl Fn(usize) -> bool,
        changeable: Vec<usize>,
        assignable: Vec<usize>,
    ) -> LaneMap {
        let mut map = LaneMap::default();
        let (note_lanes, empty_lanes): (Vec<_>, Vec<_>) =
            changeable.into_iter().partition(|&lane| has_note(lane));
        let is_primary =
            |&lane: &usize| time.wrapping_sub(self.last_note_times[lane]) > self.threshold;
        let (mut primary, mut inferior): (Vec<_>, Vec<_>) =
            assignable.into_iter().partition(is_primary);

        for lane in note_lanes {
            if primary.is_empty() {
                // 最後に置いた時間が早いレーンから順番に置いていく
                let time = |lane: &usize| self.last_note_times[*lane];
                let min = inferior.iter().map(time).min().unwrap_or_default();
                let earliest: Vec<_> = inferior
                    .iter()
                    .copied()
                    .filter(|l| time(l) == min)
                    .collect();
                let index = self.random.next_int_bounded(earliest.len() as i32);
                let to = earliest[index as usize];
                map.insert(lane, to);
                remove(&mut inferior, to);
            } else {
                // ノーツがあるレーンを縦連が発生しないレーンに配置
                let index = self.select_lane(&primary);
                map.insert(lane, primary.remove(index));
            }
        }
        // 残りをランダムに置いていく
        primary.append(&mut inferior);
        for lane in empty_lanes {
            let index = self.random.next_int_bounded(primary.len() as i32);
            map.insert(lane, primary.remove(index as usize));
        }
        map
    }

    /// ノーツを置くレーンを候補から選び、候補の中の番号を返す
    fn select_lane(&mut self, lanes: &[usize]) -> usize {
        let index_of = |lane| lanes.iter().position(|&l| l == lane).unwrap_or_default();
        let choose = |random: &mut JavaRandom, candidates: &[usize]| {
            candidates[random.next_int_bounded(candidates.len() as i32) as usize]
        };
        match &mut self.algorithm {
            // DPならスクラッチレーン寄りに、SPならランダムに
            Algorithm::AllScratch {
                double_side: Some(side),
                ..
            } => {
                let nearest = if *side == 0 {
                    lanes.iter().min()
                } else {
                    lanes.iter().max()
                };
                return index_of(*nearest.expect("a candidate"));
            }
            // 無理押しを考慮する時は、選ばれた6個押しの中から優先的に選ぶ
            Algorithm::Playable {
                combination: Some(combination),
            } => {
                let preferred: Vec<_> = lanes
                    .iter()
                    .copied()
                    .filter(|lane| combination.contains(lane))
                    .collect();
                if !preferred.is_empty() {
                    return index_of(choose(&mut self.random, &preferred));
                }
            }
            // できるだけ連打が長いレーンに優先的に配置
            Algorithm::Converge { counts, .. } => {
                let max = lanes
                    .iter()
                    .map(|&lane| counts[lane])
                    .max()
                    .unwrap_or_default();
                let longest: Vec<_> = lanes
                    .iter()
                    .copied()
                    .filter(|&lane| counts[lane] == max)
                    .collect();
                let lane = choose(&mut self.random, &longest);
                counts[lane] += 1;
                return index_of(lane);
            }
            _ => {}
        }
        self.random.next_int_bounded(lanes.len() as i32) as usize
    }

    /// 無理押しにならない6個押しを選ぶ。`note_count` はタイムラインにあるノーツの数
    fn choose_combination(&mut self, time: i32, note_count: usize) -> Combination {
        // タイムラインのノーツ(LNアクティブを含む)が2個以下or7個以上のとき無理押しを考慮しない
        let count = note_count + self.active_long_notes.len();
        if !(3..7).contains(&count) {
            return Combination::None;
        }
        // LNアクティブを含む同時押しパターンをフィルタ
        let held: Vec<_> = self.active_long_notes.iter().map(|(_, to)| to).collect();
        let candidates: Vec<Vec<usize>> = PLAYABLE_COMBINATIONS
            .into_iter()
            .filter(|combination| held.iter().all(|lane| combination.contains(lane)))
            .map(Vec::from)
            .collect();
        if candidates.is_empty() {
            // 無理押ししかありえないので通常H乱処理
            return Combination::None;
        }
        // 候補から縦連打になるレーンを除外する
        let is_repeated = |lane: &usize| {
            self.lanes.contains(lane)
                && time.wrapping_sub(self.last_note_times[*lane]) < self.threshold
        };
        let without_repeats: Vec<Vec<usize>> = candidates
            .iter()
            .map(|lanes| {
                lanes
                    .iter()
                    .copied()
                    .filter(|lane| !is_repeated(lane))
                    .collect()
            })
            .filter(|lanes: &Vec<_>| lanes.len() >= count)
            .collect();
        let has_candidate = !without_repeats.is_empty();
        let mut candidates = if has_candidate {
            without_repeats
        } else {
            candidates
        };
        let index = self.random.next_int_bounded(candidates.len() as i32);
        let chosen = candidates.swap_remove(index as usize);
        if has_candidate {
            Combination::Prefer(chosen)
        } else {
            Combination::Force(chosen)
        }
    }
}

/// 無理押しを避けるためのレーンの使い方
enum Combination {
    /// 考慮しない
    None,
    /// できるだけこの中から選ぶ
    Prefer(Vec<usize>),
    /// 縦連打になってもこの中に置く
    Force(Vec<usize>),
}

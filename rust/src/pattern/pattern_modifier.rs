use super::{
    AssistLevel, ChartOption, ChartOptionUnit, LaneShuffle, LaneShuffleModifier,
    NoteShuffleModifier, PatternModifyLog,
};
use crate::bms::model::{BmsModel, Mode, NoteId};
use crate::java_random::JavaRandom;

/// 譜面オプション
pub trait PatternModifier {
    /// 譜面を変更し、譜面変更のアシストレベルを返す
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel;
}

/// 譜面変更ログの通りに譜面オプションをかける
pub fn apply_log(model: &mut BmsModel, log: &[PatternModifyLog]) {
    for tl in &mut model.timelines {
        let Some(entry) = log.iter().find(|entry| entry.section == tl.section()) else {
            continue;
        };
        let lanes = entry.modify.as_deref().unwrap_or_default();
        let sources: Vec<_> = (0..tl.lane_count())
            .map(|lane| {
                let source = lanes
                    .get(lane)
                    .and_then(|&source| usize::try_from(source).ok());
                source
                    .filter(|&source| source < tl.lane_count())
                    .unwrap_or(lane)
            })
            .collect();
        let notes: Vec<_> = sources
            .iter()
            .map(|&source| (tl.note(source), tl.hidden_note(source)))
            .collect();
        for (lane, (note, hidden)) in notes.into_iter().enumerate() {
            tl.set_note(&mut model.notes, lane, note);
            tl.set_hidden_note(&mut model.notes, lane, hidden);
        }
    }
}

/// 譜面オプションの乱数の種
pub(super) fn random_seed() -> i64 {
    (JavaRandom::from_entropy().next_double() * f64::from(65536 * 256)) as i64
}

/// 乱数の種と、入れ替えるプレイヤーを持つ譜面オプション
#[derive(Debug, Clone)]
pub enum RandomModifier {
    /// 正規
    Identity {
        seed: i64,
    },
    Lanes(LaneShuffleModifier),
    Notes(NoteShuffleModifier),
}

impl RandomModifier {
    /// 譜面オプションに対応するものを生成する
    ///
    /// - `id`: 設定に記録されている譜面オプションの番号
    /// - `player`: 譜面オプションサイド(1P or 2P)
    /// - `hran_threshold_bpm`: H-RANDOM の連打しきい値 BPM
    pub fn new(id: i32, player: usize, mode: Mode, hran_threshold_bpm: i32) -> Self {
        Self::from_option(ChartOption::of(id, mode), player, hran_threshold_bpm)
    }

    pub fn from_option(option: ChartOption, player: usize, hran_threshold_bpm: i32) -> Self {
        let shuffle = match option {
            ChartOption::Mirror | ChartOption::MirrorEx => LaneShuffle::Mirror,
            ChartOption::Rotate | ChartOption::RotateEx => LaneShuffle::Rotate,
            ChartOption::Random | ChartOption::RandomEx => LaneShuffle::Random,
            ChartOption::Cross => LaneShuffle::Cross,
            ChartOption::RandomPlayable => LaneShuffle::PlayableRandom,
            ChartOption::Flip => return Self::Lanes(LaneShuffleModifier::flip()),
            ChartOption::Battle => return Self::Lanes(LaneShuffleModifier::battle()),
            _ if option.unit() == ChartOptionUnit::Note => {
                return Self::Notes(NoteShuffleModifier::new(option, player, hran_threshold_bpm));
            }
            _ => {
                return Self::Identity {
                    seed: random_seed(),
                };
            }
        };
        // RANDOM_PLAYABLE は 9KEYS のスクラッチのないモードだけで使われる
        let scratch = option.modifies_scratch() && option != ChartOption::RandomPlayable;
        Self::Lanes(LaneShuffleModifier::new(shuffle, player, scratch))
    }

    fn seed_mut(&mut self) -> &mut i64 {
        match self {
            Self::Identity { seed } => seed,
            Self::Lanes(modifier) => &mut modifier.seed,
            Self::Notes(modifier) => &mut modifier.seed,
        }
    }

    pub fn seed(&self) -> i64 {
        match self {
            Self::Identity { seed } => *seed,
            Self::Lanes(modifier) => modifier.seed,
            Self::Notes(modifier) => modifier.seed,
        }
    }

    /// 負の値は無視する
    pub fn set_seed(&mut self, seed: i64) {
        if seed >= 0 {
            *self.seed_mut() = seed;
        }
    }
}

impl PatternModifier for RandomModifier {
    fn modify(&mut self, model: &mut BmsModel) -> AssistLevel {
        match self {
            Self::Identity { .. } => AssistLevel::None,
            Self::Lanes(modifier) => modifier.modify(model),
            Self::Notes(modifier) => modifier.modify(model),
        }
    }
}

/// 変更対象のレーン番号
pub(super) fn player_lanes(mode: Mode, player: usize, contains_scratch: bool) -> Vec<usize> {
    if player >= mode.player() {
        return Vec::new();
    }
    let start = mode.key() * player / mode.player();
    (start..start + mode.key() / mode.player())
        .filter(|&lane| contains_scratch || !mode.is_scratch_key(lane))
        .collect()
}

/// ノーツを BGM にする。ロングノートの場合はペアも BGM にし、地雷ノートの場合は除く
pub(super) fn move_to_background(model: &mut BmsModel, timeline: usize, lane: usize) {
    let Some(note) = model.timelines[timeline].note(lane) else {
        return;
    };
    if let Some(pair) = model.notes[note].pair()
        && let Some(index) = find_timeline(model, lane, pair)
    {
        model.add_background_note(index, pair);
        model.set_note(index, lane, None);
    }
    if !model.notes[note].is_mine() {
        model.add_background_note(timeline, note);
    }
    model.set_note(timeline, lane, None);
}

fn find_timeline(model: &BmsModel, lane: usize, note: NoteId) -> Option<usize> {
    let mut timelines = model.timelines.iter();
    timelines.position(|tl| tl.note(lane) == Some(note))
}

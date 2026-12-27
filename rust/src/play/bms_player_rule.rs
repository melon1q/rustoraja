use super::{GaugeProperty, GrooveGauge, JudgeProperty, LunaticRave2NoteTimes};
use crate::bms::model::{BmsModel, JudgeRankType, LongNoteType, Mode, NoteId, TotalType};
use crate::{BmsPlayerMode, bms_player_mode};

/// プレイヤールール
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BmsPlayerRule {
    Beatoraja5,
    Beatoraja7,
    Beatoraja9,
    Beatoraja24,
    BeatorajaOther,
    LunaticRave2,
    Default,
    Pulsus,
    Raindrop,
    Bemuse,
    Angolmois,
}

/// Source values captured before the standard rule normalizes RANK and TOTAL.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartParameters {
    pub rank: i32,
    pub total: f64,
    pub note_times: LunaticRave2NoteTimes,
}

impl ChartParameters {
    pub fn new(rank: i32, total: f64) -> Self {
        Self {
            rank,
            total,
            note_times: LunaticRave2NoteTimes::default(),
        }
    }

    /// Call this before a margin is added at the start of the chart.
    pub fn from_bms(model: &BmsModel) -> Self {
        Self {
            rank: model.judge_type.bms_rank.unwrap_or(2),
            total: match model.total_type {
                TotalType::Bms => model.total,
                TotalType::Bmson => 0.0,
            },
            note_times: LunaticRave2NoteTimes::new(model),
        }
    }
}

crate::gdx_json::serde_by_name!(BmsPlayerRule);

impl BmsPlayerRule {
    pub const ALL: [Self; 11] = [
        Self::Beatoraja5,
        Self::Beatoraja7,
        Self::Beatoraja9,
        Self::Beatoraja24,
        Self::BeatorajaOther,
        Self::LunaticRave2,
        Self::Default,
        Self::Pulsus,
        Self::Raindrop,
        Self::Bemuse,
        Self::Angolmois,
    ];

    /// Java の enum 定数名
    pub const fn name(self) -> &'static str {
        match self {
            Self::Beatoraja5 => "Beatoraja_5",
            Self::Beatoraja7 => "Beatoraja_7",
            Self::Beatoraja9 => "Beatoraja_9",
            Self::Beatoraja24 => "Beatoraja_24",
            Self::BeatorajaOther => "Beatoraja_Other",
            Self::LunaticRave2 => "LunaticRave2",
            Self::Default => "Default",
            Self::Pulsus => "Pulsus",
            Self::Raindrop => "Raindrop",
            Self::Bemuse => "Bemuse",
            Self::Angolmois => "Angolmois",
        }
    }

    /// ゲージ仕様
    pub const fn gauge(self) -> GaugeProperty {
        match self {
            Self::Beatoraja5 => GaugeProperty::FiveKeys,
            Self::Beatoraja9 => GaugeProperty::Pms,
            Self::Beatoraja24 => GaugeProperty::Keyboard,
            Self::LunaticRave2 => GaugeProperty::Lr2,
            _ => GaugeProperty::SevenKeys,
        }
    }

    /// 判定仕様
    pub const fn judge(self) -> JudgeProperty {
        match self {
            Self::Beatoraja5 => JudgeProperty::FiveKeys,
            Self::Beatoraja9 => JudgeProperty::Pms,
            Self::Beatoraja24 => JudgeProperty::Keyboard,
            Self::Pulsus => JudgeProperty::Pulsus,
            Self::Raindrop => JudgeProperty::Raindrop,
            Self::Bemuse => JudgeProperty::Bemuse,
            _ => JudgeProperty::SevenKeys,
        }
    }

    /// モードの標準のルール
    pub const fn for_mode(mode: Mode) -> Self {
        match mode {
            Mode::Beat5K | Mode::Beat10K => Self::Beatoraja5,
            Mode::Beat7K | Mode::Beat14K => Self::Beatoraja7,
            Mode::Popn5K | Mode::Popn9K => Self::Beatoraja9,
            Mode::Keyboard24K | Mode::Keyboard24KDouble => Self::Beatoraja24,
        }
    }

    /// LR2 のルールで遊べる譜面とオプションなら LR2、そうでなければ標準のルールを選ぶ
    pub fn select(
        requested: Self,
        model: &BmsModel,
        original_mode: Mode,
        play_mode: BmsPlayerMode,
        course: bool,
        gauge: usize,
        chart: Option<&ChartParameters>,
    ) -> Self {
        let supported_mode = matches!(
            original_mode,
            Mode::Beat5K | Mode::Beat7K | Mode::Popn9K | Mode::Beat10K | Mode::Beat14K
        );
        let supported_gauge = matches!(
            gauge,
            GrooveGauge::NORMAL | GrooveGauge::EASY | GrooveGauge::HARD | GrooveGauge::HAZARD
        );
        let supported = requested == Self::LunaticRave2
            && original_mode == model.mode()
            && supported_mode
            && play_mode.mode == bms_player_mode::Mode::Play
            && !course
            && chart.is_some()
            && supported_gauge
            && lane_note_ids(model).all(|note| is_supported_note(model, note));
        if supported {
            Self::LunaticRave2
        } else {
            Self::for_mode(original_mode)
        }
    }

    /// 判定ランクと TOTAL を共通の形式にする
    pub fn validate(model: &mut BmsModel) {
        let ranks = Self::for_mode(model.mode())
            .judge()
            .window_rule()
            .judge_rank();
        let normal = ranks[2][1];
        // TODO ここでjudgerank変換をせず、JudgeWindow側で実施する
        model.judgerank = match (model.judgerank_type, model.judgerank) {
            (JudgeRankType::BmsRank, rank) => usize::try_from(rank)
                .ok()
                .and_then(|rank| ranks.get(rank))
                .map_or(normal, |rank| rank[1]),
            (JudgeRankType::BmsDefexRank, rank @ 1..) => rank.wrapping_mul(normal) / 100,
            (JudgeRankType::BmsDefexRank, _) => normal,
            (JudgeRankType::BmsonJudgeRank, rank @ 1..) => rank,
            (JudgeRankType::BmsonJudgeRank, _) => 100,
        };
        model.judgerank_type = JudgeRankType::BmsonJudgeRank;

        let default_total = calculate_default_total(model.mode(), model.total_notes());
        model.total = match model.total_type {
            // TOTAL未定義の場合
            _ if model.total <= 0.0 => default_total,
            TotalType::Bms => model.total,
            TotalType::Bmson if model.total > 0.0 => model.total / 100.0 * default_total,
            TotalType::Bmson => default_total,
        };
        model.total_type = TotalType::Bms;
    }
}

/// 全てのレーンにあるノーツ
pub(super) fn lane_note_ids(model: &BmsModel) -> impl Iterator<Item = NoteId> {
    let lanes = model.timelines.iter().flat_map(|tl| tl.lane_notes());
    lanes.copied().flatten()
}

fn is_supported_note(model: &BmsModel, id: NoteId) -> bool {
    let note = &model.notes[id];
    let Some(long_note) = note.long_note() else {
        return true;
    };
    let Some(pair) = long_note.pair else {
        return false;
    };
    let pair = &model.notes[pair];
    let ordered = if long_note.end {
        pair.micro_time < note.micro_time
    } else {
        note.micro_time < pair.micro_time
    };
    is_ordinary_long_note(model, long_note.note_type) && pair.pair() == Some(id) && ordered
}

/// 終点を判定しない LN か
pub(super) fn is_ordinary_long_note(model: &BmsModel, note_type: LongNoteType) -> bool {
    match note_type {
        LongNoteType::LongNote => true,
        LongNoteType::Undefined => model.lntype() == 0,
        LongNoteType::ChargeNote | LongNoteType::HellChargeNote => false,
    }
}

fn calculate_default_total(mode: Mode, total_notes: usize) -> f64 {
    let notes = total_notes as f64;
    match mode {
        Mode::Keyboard24K | Mode::Keyboard24KDouble => {
            (7.605 * (notes + 100.0) / (0.01 * notes + 6.5)).max(300.0)
        }
        _ => (7.605 * notes / (0.01 * notes + 6.5)).max(260.0),
    }
}

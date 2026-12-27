use crate::bms::model::Note;
use crate::gdx_json::serde_by_name;
use crate::play::judge_property::{JudgeWindow, NoteType};

/// 判定アルゴリズム
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum JudgeAlgorithm {
    /// コンボ最優先
    #[default]
    Combo,
    /// 判定時間差最優先
    Duration,
    /// 最下ノーツ優先
    Lowest,
    /// スコア最優先
    Score,
}

impl JudgeAlgorithm {
    pub const ALL: [Self; 4] = [Self::Combo, Self::Duration, Self::Lowest, Self::Score];

    /// 設定ファイルに保存される名前
    pub const fn name(self) -> &'static str {
        match self {
            Self::Combo => "Combo",
            Self::Duration => "Duration",
            Self::Lowest => "Lowest",
            Self::Score => "Score",
        }
    }

    /// 選択できるアルゴリズム
    pub const SELECTABLE: [Self; 3] = [Self::Combo, Self::Duration, Self::Lowest];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|algorithm| algorithm.name() == name)
    }

    /// 選択できるアルゴリズムの中での番号
    pub fn index(self) -> Option<usize> {
        Self::SELECTABLE
            .iter()
            .position(|&algorithm| algorithm == self)
    }

    /// 1つのキー操作の候補が2つあるとき、`second` を選ぶかどうか
    pub fn prefers_second(
        self,
        first: &Note,
        second: &Note,
        time: i64,
        window: &JudgeWindow,
        note_type: NoteType,
    ) -> bool {
        // 下ノーツを指定した判定以上で拾えないなら上ノーツを拾いに行く
        let reaches = |judge| {
            first.micro_time < time + window.time(note_type, judge, false)
                && second.micro_time <= time + window.time(note_type, judge, true)
        };
        second.state == 0
            && match self {
                Self::Combo => reaches(2),
                // より時間が近いノーツを拾いに行く
                Self::Duration => {
                    (first.micro_time - time).abs() > (second.micro_time - time).abs()
                }
                Self::Lowest => false,
                Self::Score => reaches(1),
            }
    }
}

serde_by_name!(JudgeAlgorithm);

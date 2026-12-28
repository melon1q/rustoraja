use crate::{ClearType, ScoreData};

/// リプレイを自動で保存する条件
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayAutoSaveConstraint {
    /// 保存しない
    Nothing,
    /// スコア更新時に保存
    ScoreUpdate,
    /// スコア同数以上時に保存
    ScoreUpdateOrEqual,
    /// ミスカウント更新時に保存
    MissCountUpdate,
    /// ミスカウント同数以下時に保存
    MissCountUpdateOrEqual,
    /// 最大コンボ数更新時に保存
    MaxComboUpdate,
    /// 最大コンボ数同数以上時に保存
    MaxComboUpdateOrEqual,
    /// クリアランプ更新時に保存
    ClearUpdate,
    /// クリアランプ同等以上時に保存
    ClearUpdateOrEqual,
    /// 何かしらの更新があれば保存
    AnyoneUpdate,
    /// 常時保存
    Always,
}

impl ReplayAutoSaveConstraint {
    pub const ALL: [Self; 11] = [
        Self::Nothing,
        Self::ScoreUpdate,
        Self::ScoreUpdateOrEqual,
        Self::MissCountUpdate,
        Self::MissCountUpdateOrEqual,
        Self::MaxComboUpdate,
        Self::MaxComboUpdateOrEqual,
        Self::ClearUpdate,
        Self::ClearUpdateOrEqual,
        Self::AnyoneUpdate,
        Self::Always,
    ];

    /// 範囲外なら [`Nothing`](Self::Nothing)
    pub fn from_index(index: i32) -> Self {
        let index = usize::try_from(index).ok();
        let constraint = index.and_then(|index| Self::ALL.get(index));
        constraint.copied().unwrap_or(Self::Nothing)
    }

    /// 保存する条件を満たしているか
    pub fn is_qualified(self, old: &ScoreData, new: &ScoreData) -> bool {
        let is_first = old.clear == ClearType::NoPlay.id();
        match self {
            Self::Nothing => false,
            Self::ScoreUpdate => new.rule_score() > old.rule_score(),
            Self::ScoreUpdateOrEqual => new.rule_score() >= old.rule_score(),
            Self::MissCountUpdate => new.minbp < old.minbp || is_first,
            Self::MissCountUpdateOrEqual => new.minbp <= old.minbp || is_first,
            Self::MaxComboUpdate => new.maxcombo > old.maxcombo,
            Self::MaxComboUpdateOrEqual => new.maxcombo >= old.maxcombo,
            Self::ClearUpdate => new.clear > old.clear,
            Self::ClearUpdateOrEqual => new.clear >= old.clear,
            Self::AnyoneUpdate => {
                new.clear > old.clear
                    || new.maxcombo > old.maxcombo
                    || new.minbp < old.minbp
                    || new.rule_score() > old.rule_score()
            }
            Self::Always => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_compare_the_old_and_new_scores() {
        let mut old = ScoreData::default();
        old.clear = 5;
        old.minbp = 10;
        old.maxcombo = 50;
        let mut new = old.clone();
        let qualified = |old: &ScoreData, new: &ScoreData| -> Vec<usize> {
            let all = ReplayAutoSaveConstraint::ALL.iter().enumerate();
            let all = all.filter(|(_, constraint)| constraint.is_qualified(old, new));
            all.map(|(i, _)| i).collect()
        };
        assert_eq!(qualified(&old, &new), [2, 4, 6, 8, 10]);
        new.minbp = 9;
        assert_eq!(qualified(&old, &new), [2, 3, 4, 6, 8, 9, 10]);
        new.minbp = 11;
        old.clear = 0;
        assert_eq!(qualified(&old, &new), [2, 3, 4, 6, 7, 8, 9, 10]);
        assert_eq!(
            ReplayAutoSaveConstraint::from_index(-1),
            ReplayAutoSaveConstraint::Nothing
        );
    }
}

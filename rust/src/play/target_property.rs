//! スコアターゲット

use crate::ScoreData;
use crate::ir::ranking_data::RankingState;
use crate::ir::{IrScoreData, RankingData};
use crate::java_text::{float_to_string, parse_float, parse_int};

const NO_DATA: &str = "NO DATA";
const NO_RIVAL: &str = "NO RIVAL";

const RANKS: [(&str, &str, f32); 10] = [
    ("RATE_A-", "RANK A-", 17.0),
    ("RATE_A", "RANK A", 18.0),
    ("RATE_A+", "RANK A+", 19.0),
    ("RATE_AA-", "RANK AA-", 20.0),
    ("RATE_AA", "RANK AA", 21.0),
    ("RATE_AA+", "RANK AA+", 22.0),
    ("RATE_AAA-", "RANK AAA-", 23.0),
    ("RATE_AAA", "RANK AAA", 24.0),
    ("RATE_AAA+", "RANK AAA+", 25.0),
    ("RATE_MAX-", "RANK MAX-", 26.0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RivalTarget {
    /// 指定した番号のライバル
    Index,
    /// ライバルの中での順位
    Rank,
    /// 自分より上のライバル
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrTarget {
    /// 自分より上のプレイヤー
    Next,
    Rank,
    /// 上位の割合(%)
    RankRate,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TargetProperty {
    /// 固定レート(%)
    Static {
        id: String,
        name: String,
        rate: f32,
    },
    /// `index`: 0から数えた番号または順位
    Rival {
        target: RivalTarget,
        index: usize,
    },
    /// 自己ベストの1つ上のランク
    NextRank,
    InternetRanking {
        target: IrTarget,
        value: usize,
    },
}

/// ライバルの名前とスコア。コースなら [`course_rival_score`] で集計する
#[derive(Debug, Clone)]
pub struct RivalScore {
    pub name: String,
    /// 未プレイなら `None`
    pub score: Option<ScoreData>,
}

/// ターゲットを決めるのに使うスコア
#[derive(Debug, Clone, Copy)]
pub struct TargetContext<'a> {
    /// 譜面またはコースの総ノート数
    pub notes: i32,
    /// 演奏中のルールのスコア。標準のルール以外で使う
    pub scoring: Option<&'a ScoreData>,
    /// 標準のルールで採点しているか
    pub is_standard: bool,
    /// 演奏中のルールでの自己ベスト
    pub best: Option<&'a ScoreData>,
    pub rivals: &'a [RivalScore],
    pub ranking: Option<&'a RankingData>,
}

fn copy_judgments(target: &mut ScoreData, source: &ScoreData, fallback_notes: i32) {
    target.early = source.early;
    target.late = source.late;
    target.notes = if source.notes > 0 {
        source.notes
    } else {
        fallback_notes
    };
    target.maxcombo = source.maxcombo;
    target.minbp = source.minbp;
    target.option = source.option;
}

fn set_points(score: &mut ScoreData, points: i32) {
    score.early[0] = points / 2;
    score.early[1] = points % 2;
}

fn ir_score(score: &IrScoreData, notes: i32) -> ScoreData {
    let mut target = ScoreData::default();
    copy_judgments(&mut target, &score.to_score_data(), notes);
    target.player = if score.player.is_empty() {
        "YOU".into()
    } else {
        score.player.clone()
    };
    target
}

fn points(maximum: i32, percent: f32) -> i32 {
    (maximum as f32 * percent / 100.0).ceil() as i32
}

/// 自己ベストの1つ上のランクのスコア
fn next_rank(maximum: i32, best: i32) -> i32 {
    let ranks = (15..27).map(|rank| (maximum.wrapping_mul(rank) as f32 / 27.0).ceil() as i32);
    ranks
        .into_iter()
        .find(|&points| best < points)
        .unwrap_or(maximum)
}

/// `RIVAL_RANK_3` のような ID の、正の番号
fn number(id: &str, prefix: &str) -> Option<usize> {
    let number = parse_int(id.strip_prefix(prefix)?)?;
    usize::try_from(number).ok().filter(|&number| number > 0)
}

impl TargetProperty {
    pub fn max() -> Self {
        Self::Static {
            id: "MAX".into(),
            name: "MAX".into(),
            rate: 100.0,
        }
    }

    /// 不明な ID なら [`Self::max`]
    pub fn from_id(id: &str) -> Self {
        Self::find(id).unwrap_or_else(Self::max)
    }

    fn find(id: &str) -> Option<Self> {
        if let Some((id, name, rate)) = RANKS.iter().find(|(rank, ..)| *rank == id) {
            return Some(Self::Static {
                id: (*id).into(),
                name: (*name).into(),
                rate: 100.0 * rate / 27.0,
            });
        }
        if let Some(rate) = id.strip_prefix("RATE_") {
            let rate = parse_float(rate).filter(|rate| (0.0..=100.0).contains(rate))?;
            let text = float_to_string(rate);
            return Some(Self::Static {
                id: format!("RATE_{text}"),
                name: format!("SCORE RATE {text}%"),
                rate,
            });
        }
        let rivals = [
            ("RIVAL_NEXT_", RivalTarget::Next),
            ("RIVAL_RANK_", RivalTarget::Rank),
            ("RIVAL_", RivalTarget::Index),
        ];
        if let Some((prefix, target)) = rivals.into_iter().find(|(it, _)| id.starts_with(it)) {
            let index = number(id, prefix)? - 1;
            return Some(Self::Rival { target, index });
        }
        if id == "RANK_NEXT" {
            return Some(Self::NextRank);
        }
        let ranks = [
            ("IR_NEXT_", IrTarget::Next),
            ("IR_RANK_", IrTarget::Rank),
            ("IR_RANKRATE_", IrTarget::RankRate),
        ];
        let (prefix, target) = ranks.into_iter().find(|(it, _)| id.starts_with(it))?;
        let value = number(id, prefix)?;
        let is_valid = target != IrTarget::RankRate || value < 100;
        is_valid.then_some(Self::InternetRanking { target, value })
    }

    pub fn id(&self) -> String {
        match self {
            Self::Static { id, .. } => id.clone(),
            Self::Rival { index, .. } => format!("RIVAL_{}", index + 1),
            Self::NextRank => "RANK_NEXT".into(),
            Self::InternetRanking { target, value } => {
                let target = match target {
                    IrTarget::Next => "NEXT",
                    IrTarget::Rank => "RANK",
                    IrTarget::RankRate => "RANKRATE",
                };
                format!("IR_{target}_{value}")
            }
        }
    }

    /// `rival_name`: ライバルの名前を番号で調べる
    pub fn name<'a>(&self, rival_name: impl FnOnce(usize) -> Option<&'a str>) -> String {
        match self {
            Self::Static { name, .. } => name.clone(),
            Self::Rival { target, index } => {
                let number = index + 1;
                match target {
                    RivalTarget::Index => match rival_name(*index) {
                        Some(name) => format!("RIVAL {name}"),
                        None => NO_RIVAL.into(),
                    },
                    RivalTarget::Rank if *index > 0 => format!("RIVAL RANK {number}"),
                    RivalTarget::Rank => "RIVAL TOP".into(),
                    RivalTarget::Next => format!("RIVAL NEXT {number}"),
                }
            }
            Self::NextRank => "NEXT RANK".into(),
            Self::InternetRanking { target, value } => match target {
                IrTarget::Next => format!("IR NEXT {value}RANK"),
                IrTarget::Rank => format!("IR RANK {value}"),
                IrTarget::RankRate => format!("IR RANK TOP {value}%"),
            },
        }
    }

    /// IR のランキングから決めるか
    pub fn uses_ranking(&self) -> bool {
        matches!(self, Self::InternetRanking { .. })
    }

    /// 譜面のターゲットのスコア。標準のルールでしか使えないターゲットなら `None`
    ///
    /// IR のランキングがまだなら、名前が `NO DATA` のスコアを返す。取得した後にもう一度呼ぶ
    pub fn score(&self, context: &TargetContext) -> Option<ScoreData> {
        let TargetContext {
            notes,
            scoring,
            best,
            ..
        } = *context;
        let mut target = ScoreData::default();
        target.player = NO_DATA.into();
        target.notes = 0;
        let maximum = scoring.map_or(notes * 2, ScoreData::rule_max_score);
        let mut assign = |points: i32, name: String| {
            target.player = name;
            target.notes = scoring.map_or(notes, |scoring| scoring.notes);
            set_points(&mut target, points);
            if let Some(scoring) = scoring.filter(|scoring| scoring.native_score >= 0) {
                target.native_score = points;
                target.native_max_score = scoring.rule_max_score();
            }
        };
        match self {
            Self::Static { name, rate, .. } => assign(points(maximum, *rate), name.clone()),
            Self::NextRank => {
                let best = best.map_or(0, ScoreData::rule_score);
                assign(next_rank(maximum, best), self.name(|_| None));
            }
            _ if !context.is_standard => return None,
            Self::Rival {
                target: kind,
                index,
            } => {
                let (name, score) = rival_score(*kind, *index, context);
                target.player = match (&name, score) {
                    (Some(name), Some(score)) => {
                        copy_judgments(&mut target, score, notes);
                        name.clone()
                    }
                    (Some(_), None) => NO_DATA.into(),
                    _ => NO_RIVAL.into(),
                };
            }
            Self::InternetRanking {
                target: kind,
                value,
            } => {
                if let Some(score) = ir_ranking_score(*kind, *value, context) {
                    target = ir_score(score, notes);
                }
            }
        }
        Some(target)
    }

    /// コースのターゲットのスコア
    pub fn course_score(&self, context: &TargetContext) -> ScoreData {
        let TargetContext { notes, best, .. } = *context;
        let course_score = |name: &str, points: i32| {
            let mut score = ScoreData::default();
            score.notes = notes;
            score.player = name.into();
            set_points(&mut score, points);
            score
        };
        match self {
            Self::Static { name, rate, .. } => {
                course_score(name, (notes as f32 * 2.0 * rate / 100.0).ceil() as i32)
            }
            Self::NextRank => {
                let best = best.map_or(0, ScoreData::exscore);
                course_score(&self.name(|_| None), next_rank(notes * 2, best))
            }
            Self::Rival { target, index } => match rival_score(*target, *index, context) {
                (Some(name), Some(score)) => {
                    let mut result = course_score(&name, 0);
                    copy_judgments(&mut result, score, notes);
                    let is_rival = !name.is_empty();
                    if is_rival {
                        // The sum of the stages has neither a combo nor a miss count
                        result.notes = notes;
                        result.maxcombo = 0;
                        result.minbp = i32::MAX;
                    }
                    result
                }
                _ => course_score(NO_DATA, 0),
            },
            Self::InternetRanking { target, value } => {
                match ir_ranking_score(*target, *value, context) {
                    Some(score) => ir_score(score, notes),
                    None => course_score(NO_DATA, 0),
                }
            }
        }
    }
}

/// ターゲットのライバルの名前とスコア。自分のスコアなら名前は空
fn rival_score<'a>(
    target: RivalTarget,
    index: usize,
    context: &TargetContext<'a>,
) -> (Option<String>, Option<&'a ScoreData>) {
    if target == RivalTarget::Index {
        let rival = context.rivals.get(index);
        let name = rival.map(|rival| rival.name.clone());
        return (name, rival.and_then(|rival| rival.score.as_ref()));
    }
    let rivals = context.rivals.iter();
    let rivals = rivals.filter_map(|rival| Some((rival.name.as_str(), rival.score.as_ref()?)));
    let mut scores: Vec<_> = rivals.chain(context.best.map(|best| ("", best))).collect();
    scores.sort_by_key(|(_, score)| std::cmp::Reverse(score.exscore()));
    let Some(last) = scores.len().checked_sub(1) else {
        return (None, None);
    };
    let rank = match target {
        RivalTarget::Next => {
            let own = scores.iter().rposition(|(name, _)| name.is_empty());
            own.unwrap_or(last).saturating_sub(index)
        }
        _ => index.min(last),
    };
    let (name, score) = scores[rank];
    (Some(name.into()), Some(score))
}

/// コースの各譜面のスコアを合計する。未プレイの譜面があれば `None`
pub fn course_rival_score(scores: &[Option<ScoreData>]) -> Option<ScoreData> {
    let mut total = ScoreData::default();
    for (i, score) in scores.iter().enumerate() {
        let score = score.as_ref()?;
        for judge in 0..6 {
            for fast in [true, false] {
                total.add_judge_count(judge, fast, score.judge_count_side(judge, fast));
            }
        }
        if i == 0 {
            total.option = score.option;
        } else if total.option != score.option {
            total.option = -1;
        }
    }
    Some(total)
}

/// ランキングの中でのターゲットの番号
pub fn target_rank(target: IrTarget, value: usize, best: i32, ranking: &RankingData) -> usize {
    let total = ranking.total_player();
    match target {
        IrTarget::Next => {
            // 全員より低いときは最下位の下にいるとみなし、そこから value 人上を狙う(ライバルの NEXT と同じ)。
            // Below everyone counts as one place under the last, as rival NEXT does: not the top player.
            let mut scores = ranking.scores().iter();
            let own = scores.position(|score| score.score.exscore() <= best);
            own.unwrap_or(total).saturating_sub(value)
        }
        IrTarget::Rank => total.min(value).saturating_sub(1),
        IrTarget::RankRate => total * value / 100,
    }
}

fn ir_ranking_score<'a>(
    target: IrTarget,
    value: usize,
    context: &TargetContext<'a>,
) -> Option<&'a IrScoreData> {
    let ranking = context.ranking?;
    if ranking.state != RankingState::Finish {
        return None;
    }
    let best = context.best.map_or(0, ScoreData::exscore);
    let rank = target_rank(target, value, best, ranking);
    Some(&ranking.scores().get(rank)?.score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::IrPlayerData;

    fn score(player: &str, exscore: i32) -> ScoreData {
        let mut score = ScoreData::default();
        set_points(&mut score, exscore);
        score.player = player.into();
        score
    }

    fn ranking(exscores: &[i32]) -> RankingData {
        let scores = exscores.iter().enumerate();
        let scores = scores.map(|(i, &points)| IrScoreData::from(&score(&format!("P{i}"), points)));
        let mut ranking = RankingData::default();
        ranking.update_score(&IrPlayerData::default(), &[], scores.collect(), None);
        ranking
    }

    /// Port of `IRNextTargetTest.java`.
    #[test]
    fn the_next_player_in_the_ranking() {
        let ranking = ranking(&[900, 700, 500, 300]);
        for (value, best, expected) in [
            (1, 600, 1),
            (2, 600, 0),
            (1, 950, 0),
            (1, 100, 3),
            (2, 0, 2),
            (9, 0, 0),
        ] {
            let rank = target_rank(IrTarget::Next, value, best, &ranking);
            assert_eq!(rank, expected, "NEXT {value} for {best}");
        }
    }

    #[test]
    fn ids() {
        for (id, expected, name) in [
            ("RATE_AAA", "RATE_AAA", "RANK AAA"),
            ("RATE_87.50", "RATE_87.5", "SCORE RATE 87.5%"),
            ("RATE_101", "MAX", "MAX"),
            ("RIVAL_1", "RIVAL_1", "RIVAL Rival"),
            ("RIVAL_2", "RIVAL_2", "NO RIVAL"),
            ("RIVAL_RANK_1", "RIVAL_1", "RIVAL TOP"),
            ("RIVAL_NEXT_2", "RIVAL_2", "RIVAL NEXT 2"),
            ("RIVAL_0", "MAX", "MAX"),
            ("RANK_NEXT", "RANK_NEXT", "NEXT RANK"),
            ("IR_NEXT_3", "IR_NEXT_3", "IR NEXT 3RANK"),
            ("IR_RANKRATE_10", "IR_RANKRATE_10", "IR RANK TOP 10%"),
            ("IR_RANKRATE_100", "MAX", "MAX"),
            ("", "MAX", "MAX"),
        ] {
            let target = TargetProperty::from_id(id);
            assert_eq!(target.id(), expected);
            let rival = |index: usize| ["Rival"].get(index).copied();
            assert_eq!(target.name(rival), name);
        }
    }

    #[test]
    fn scores() {
        let best = score("", 600);
        let rival = |name: &str, points: Option<i32>| RivalScore {
            name: name.into(),
            score: points.map(|points| score("unknown", points)),
        };
        let rivals = [
            rival("A", Some(500)),
            rival("B", Some(900)),
            rival("C", None),
        ];
        let ranking = ranking(&[900, 700, 500, 300]);
        let mut context = TargetContext {
            notes: 500,
            scoring: None,
            is_standard: true,
            best: Some(&best),
            rivals: &rivals,
            ranking: Some(&ranking),
        };
        for (id, name, exscore) in [
            ("MAX", "MAX", 1000),
            ("RATE_AAA", "RANK AAA", 889),
            ("RANK_NEXT", "NEXT RANK", 630),
            ("RIVAL_1", "A", 500),
            ("RIVAL_3", "NO DATA", 0),
            ("RIVAL_4", "NO RIVAL", 0),
            ("RIVAL_RANK_2", "", 600),
            ("RIVAL_RANK_9", "A", 500),
            ("RIVAL_NEXT_1", "", 600),
            ("RIVAL_NEXT_2", "B", 900),
            ("IR_NEXT_1", "P1", 700),
            ("IR_RANK_9", "P3", 300),
            ("IR_RANKRATE_50", "P2", 500),
        ] {
            let target = TargetProperty::from_id(id);
            let score = target.score(&context).unwrap();
            assert_eq!((&*score.player, score.exscore()), (name, exscore), "{id}");
            let course = target.course_score(&context);
            let name = if name == NO_RIVAL { NO_DATA } else { name };
            assert_eq!((&*course.player, course.exscore()), (name, exscore), "{id}");
            assert_eq!(course.notes, 500);
        }
        let mut native = score("", 0);
        native.native_score = 0;
        native.native_max_score = 3000;
        native.notes = 400;
        context.scoring = Some(&native);
        context.is_standard = false;
        let half = TargetProperty::from_id("RATE_50").score(&context).unwrap();
        assert_eq!((half.rule_score(), half.notes), (1500, 400));
        assert_eq!(TargetProperty::from_id("RIVAL_1").score(&context), None);
    }
}

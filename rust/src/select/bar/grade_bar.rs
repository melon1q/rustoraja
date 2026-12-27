use std::sync::{Arc, RwLock};

use super::{read, write};
use crate::song::SongData;
use crate::{CourseData, ScoreData, TrophyData};

/// 段位(コース)バー
#[derive(Debug)]
pub struct GradeBar {
    pub course: Arc<CourseData>,
    scores: RwLock<CourseScores>,
}

/// オプションの制約が違う段位のスコア
#[derive(Debug, Clone, Default)]
pub struct CourseScores {
    /// ミラー段位のスコア
    pub mirror: Option<Arc<ScoreData>>,
    /// ランダム段位のスコア
    pub random: Option<Arc<ScoreData>>,
}

/// すべての楽曲のファイルがあるか。楽曲がなければ false
pub(super) fn exists_all(songs: &[Option<SongData>]) -> bool {
    let exists = |song: &Option<SongData>| song.as_ref().is_some_and(|song| song.path().is_some());
    !songs.is_empty() && songs.iter().all(exists)
}

fn is_qualified(score: &ScoreData, trophy: &TrophyData) -> bool {
    let notes = f64::from(score.notes);
    score.notes != 0
        && f64::from(trophy.missrate) >= f64::from(score.minbp) * 100.0 / notes
        && f64::from(trophy.scorerate) <= f64::from(score.exscore()) * 100.0 / (notes * 2.0)
}

impl GradeBar {
    pub fn new(course: impl Into<Arc<CourseData>>) -> Self {
        Self {
            course: course.into(),
            scores: RwLock::default(),
        }
    }

    pub fn songs(&self) -> &[Option<SongData>] {
        &self.course.songs
    }

    pub fn exists_all_songs(&self) -> bool {
        exists_all(&self.course.songs)
    }

    pub fn scores(&self) -> CourseScores {
        read(&self.scores).clone()
    }

    pub fn set_mirror_score(&self, score: Option<ScoreData>) {
        write(&self.scores).mirror = score.map(Arc::new);
    }

    pub fn set_random_score(&self, score: Option<ScoreData>) {
        write(&self.scores).random = score.map(Arc::new);
    }

    /// 達成したトロフィーのうち、最も難しいもの
    pub fn trophy(&self, score: Option<&ScoreData>) -> Option<&TrophyData> {
        let CourseScores { mirror, random } = self.scores();
        let scores = [score, mirror.as_deref(), random.as_deref()];
        let mut trophies = self.course.trophy.iter().rev().flatten();
        trophies.find(|trophy| {
            let mut scores = scores.iter().flatten();
            scores.any(|score| is_qualified(score, trophy))
        })
    }

    pub(super) fn lamp(&self, score: Option<&ScoreData>) -> i32 {
        let CourseScores { mirror, random } = self.scores();
        let scores = [score, mirror.as_deref(), random.as_deref()];
        let lamps = scores.iter().flatten().map(|score| score.clear);
        lamps.fold(0, i32::max)
    }
}

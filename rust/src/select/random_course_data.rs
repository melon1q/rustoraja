use chrono::Local;
use serde::{Deserialize, Serialize};

use super::RandomStageData;
use crate::course_data::TrophyData;
use crate::gdx_json::serde_by_name;
use crate::java_random::JavaRandom;
use crate::song::SongData;
use crate::{CourseData, CourseDataConstraint};

/// SQL問い合わせ結果から曲を抽選するコースのデータ
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RandomCourseData {
    /// コース名
    pub name: Option<String>,
    /// ステージ情報
    #[serde(rename = "stage")]
    pub stages: Vec<RandomStageData>,
    /// コースの制約
    pub constraint: Vec<CourseDataConstraint>,
    /// ランダムコースの制約
    pub rconstraint: Vec<RandomCourseDataConstraint>,
    /// トロフィー条件
    pub trophy: Vec<Option<TrophyData>>,
    /// 各ステージの抽選結果の楽曲。まだ抽選していないか、候補がないステージは `None`
    #[serde(rename = "songDatas")]
    pub songs: Vec<Option<SongData>>,
}

/// ランダムコースの制約
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RandomCourseDataConstraint {
    /// 曲の重複なし
    Distinct,
}

serde_by_name!(RandomCourseDataConstraint);

impl RandomCourseDataConstraint {
    pub const ALL: [Self; 1] = [Self::Distinct];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Distinct => "DISTINCT",
        }
    }
}

impl RandomCourseData {
    /// 抽選した楽曲のコース
    pub fn create_course_data(&self) -> CourseData {
        let name = self.name.as_deref().unwrap_or("null");
        CourseData {
            name: format!("{name} {}", Local::now().format("%Y%m%d_%H%M%S")),
            songs: self.songs.clone(),
            constraint: self.constraint.clone(),
            trophy: self.trophy.clone(),
            release: false,
        }
    }

    /// 各ステージの曲を抽選する。SQL のないステージは、前のステージと同じ候補から選ぶ
    ///
    /// `query`: SQL の条件に合う楽曲
    pub fn draw_songs(
        &mut self,
        random: &mut JavaRandom,
        mut query: impl FnMut(&str) -> Vec<SongData>,
    ) {
        let distinct = self
            .rconstraint
            .contains(&RandomCourseDataConstraint::Distinct);
        let mut songs: Vec<Option<SongData>> = Vec::with_capacity(self.stages.len());
        let mut candidates = Vec::new();
        for (i, stage) in self.stages.iter().enumerate() {
            match stage.sql.as_deref().filter(|sql| !sql.is_empty()) {
                Some(sql) => candidates = query(sql),
                None if i == 0 => candidates = query("1"),
                None => {}
            }
            songs.push(draw(random, &candidates, &songs, distinct).cloned());
        }
        self.songs = songs;
    }
}

/// 曲を抽選し、以前のステージと曲が重複したら再抽選する。再抽選できなくなったら重複を許容する
fn draw<'a>(
    random: &mut JavaRandom,
    candidates: &'a [SongData],
    previous: &[Option<SongData>],
    distinct: bool,
) -> Option<&'a SongData> {
    if candidates.is_empty() {
        return None;
    }
    let mut rest: Vec<_> = candidates.iter().collect();
    while distinct && !rest.is_empty() {
        let index = random.next_int_bounded(rest.len() as i32) as usize;
        let song = rest[index];
        // 候補のなかったステージより後ろは調べない
        let mut previous = previous.iter().map_while(Option::as_ref);
        if !previous.any(|other| other.sha256() == song.sha256()) {
            return Some(song);
        }
        rest.remove(index);
    }
    Some(&candidates[random.next_int_bounded(candidates.len() as i32) as usize])
}

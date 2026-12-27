use std::time::{SystemTime, UNIX_EPOCH};

use log::{debug, warn};

use super::{IrChartData, IrConnection, IrCourseData, IrPlayerData, IrResult, IrScoreData};
use crate::{ClearType, CourseData, ScoreData, song::SongData};

/// IRのランキングデータ
#[derive(Debug, Clone, Default)]
pub struct RankingData {
    /// 選択されている楽曲の現在のIR順位
    pub rank: i32,
    /// 選択されている楽曲の以前のIR順位
    pub previous_rank: i32,
    /// 選択されている楽曲のローカルスコアでの想定IR順位
    pub local_rank: i32,
    /// 各クリアランプ総数
    lamps: [i32; ClearType::ALL.len()],
    /// 全スコアデータ
    scores: Option<Vec<RankedScore>>,
    /// IRアクセス状態
    pub state: RankingState,
    /// 最終更新時間(ms)
    pub last_update_time: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RankedScore {
    pub score: IrScoreData,
    /// 順位。同じスコアなら同じ順位
    pub ranking: i32,
    pub player_type: PlayerType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerType {
    None,
    You,
    Rival,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RankingState {
    #[default]
    None,
    Access,
    Finish,
    Fail,
}

/// ランキングを取得する対象
#[derive(Debug, Clone)]
pub enum RankingTarget {
    Song(Box<IrChartData>),
    Course(Box<IrCourseData>),
}

impl RankingTarget {
    pub fn song(song: &SongData) -> Self {
        Self::Song(Box::new(IrChartData::new(song)))
    }

    pub fn course(course: &CourseData, ln_mode: i32) -> Self {
        Self::Course(Box::new(IrCourseData::new(course, ln_mode)))
    }

    /// IR からスコアを取得する。通信するので、描画とは別のスレッドで呼ぶ
    pub fn fetch(&self, connection: &dyn IrConnection) -> IrResult<Vec<IrScoreData>> {
        match self {
            Self::Song(chart) => connection.play_data(None, Some(chart)),
            Self::Course(course) => connection.course_play_data(None, course),
        }
    }
}

fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_millis() as i64)
}

impl RankingData {
    /// 取得の結果を反映する。取得を始めるときは `state` を [`RankingState::Access`] にしておく
    pub fn finish(
        &mut self,
        result: IrResult<Vec<IrScoreData>>,
        player: &IrPlayerData,
        rivals: &[Option<String>],
        local_score: Option<&ScoreData>,
    ) {
        match result {
            Ok(scores) => {
                self.update_score(player, rivals, scores, local_score);
                debug!("IRからのスコア取得成功");
            }
            Err(error) => {
                warn!("IRからのスコア取得失敗 : {error}");
                self.state = RankingState::Fail;
                self.last_update_time = now();
            }
        }
    }

    /// `rivals`: ライバルの ID
    pub fn update_score(
        &mut self,
        player: &IrPlayerData,
        rivals: &[Option<String>],
        mut scores: Vec<IrScoreData>,
        local_score: Option<&ScoreData>,
    ) {
        let first_update = self.scores.is_none();
        scores.sort_by_key(|score| std::cmp::Reverse(score.exscore()));
        if !first_update {
            self.previous_rank = self.rank;
        }
        self.lamps = [0; ClearType::ALL.len()];
        self.rank = 0;
        self.local_rank = 0;
        let mut ranked: Vec<RankedScore> = Vec::with_capacity(scores.len());
        for (i, score) in scores.into_iter().enumerate() {
            let exscore = score.exscore();
            let ranking = match ranked.last() {
                Some(last) if last.score.exscore() == exscore => last.ranking,
                _ => i as i32 + 1,
            };
            let id = Some(score.id.as_str());
            let is_rival = rivals.iter().any(|rival| rival.as_deref() == id);
            let mut player_type = if is_rival {
                PlayerType::Rival
            } else {
                PlayerType::None
            };
            // TODO 名前が空白のスコアを自分のものとするのは旧方式のため後で削除
            if player.id.as_deref() == id || (self.rank == 0 && score.player.is_empty()) {
                self.rank = ranking;
                player_type = PlayerType::You;
            }
            if self.local_rank == 0 && local_score.is_some_and(|local| exscore <= local.exscore()) {
                self.local_rank = ranking;
            }
            self.lamps[score.clear.id() as usize] += 1;
            ranked.push(RankedScore {
                score,
                ranking,
                player_type,
            });
        }
        self.scores = Some(ranked);
        if first_update && self.local_rank != 0 {
            self.previous_rank = self.rank.max(self.local_rank);
        }
        self.state = RankingState::Finish;
        self.last_update_time = now();
    }

    /// IR上の総プレイ人数
    pub fn total_player(&self) -> usize {
        self.scores().len()
    }

    /// スコアの高い順
    pub fn scores(&self) -> &[RankedScore] {
        self.scores.as_deref().unwrap_or_default()
    }

    pub fn clear_count(&self, clear: ClearType) -> i32 {
        self.lamps[clear.id() as usize]
    }
}

use crate::bms::model::Mode;
use crate::{ClearType, ScoreData};

/// ランクの段階の数。3 段階で 1 つの DJ LEVEL になる
const RANKS: usize = 27;

/// スコアデータから、スキンに表示する各数値を算出する
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScoreDataProperty {
    /// 現在の値
    now: Now,
    /// 自己ベスト
    best: Target,
    best_rank: [bool; RANKS],
    /// ライバルまたはターゲット
    rival: Target,
    /// 保存記録
    records: Option<ChartRecords>,
    previous_notes: usize,
    maximum_score: i32,
    /// BATTLE: ライバル(ターゲット)の値として 2P の現在のスコアを出している
    live_rival: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Now {
    maximum: i32,
    progress_maximum: f64,
    point: i32,
    score: i32,
    /// 最終的なスコアに対する割合
    rate: f32,
    /// 今までのノーツのスコアに対する割合
    now_rate: f32,
    rank: [bool; RANKS],
    now_rank: [bool; RANKS],
    next_rank: i32,
}

/// 比較するスコア
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Target {
    /// 最終的なスコア
    pub score: i32,
    pub rate: f32,
    /// 今のノーツまでのスコア
    pub now_score: i32,
    pub now_rate: f32,
    /// ノーツごとの判定。使えるゴーストがなければ、スコアを進み具合で割り振る
    ghost: Option<Vec<i32>>,
}

/// 譜面の保存記録。未記録の値は有効な 0 と区別する
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartRecords {
    pub clear: ClearType,
    pub min_bp: Option<i32>,
    pub max_combo: Option<i32>,
    pub play_count: i32,
    pub clear_count: i32,
}

/// 割合(0-1)の、パーセントの整数部分と小数点以下 2 桁
pub fn percent(rate: f32) -> (i32, i32) {
    ((rate * 100.0) as i32, (rate * 10000.0) as i32 % 100)
}

fn rate(score: i32, maximum: i32) -> f32 {
    if maximum == 0 {
        0.0
    } else {
        score as f32 / maximum as f32
    }
}

/// 各ランクに届いているかどうか
fn ranks(rate: f32) -> [bool; RANKS] {
    std::array::from_fn(|i| rate >= i as f32 / RANKS as f32)
}

impl Target {
    fn new(score: i32, ghost: Option<&[i32]>, notes: usize, maximum: i32) -> Self {
        // ゴーストとノーツ数が異なる場合（ランダム分岐でノーツ数が変わった場合）はゴーストを再生しない
        let is_usable = |ghost: &&[i32]| ghost.len() == notes && maximum as usize == notes * 2;
        Self {
            score,
            rate: rate(score, maximum),
            ghost: ghost.filter(is_usable).map(Into::into),
            ..Self::default()
        }
    }

    fn set_score(&mut self, score: i32, maximum: i32) {
        self.score = score;
        self.rate = rate(score, maximum);
    }

    fn advance(&mut self, previous_notes: usize, notes: usize, now: &Now) {
        match &self.ghost {
            Some(ghost) => {
                let passed = ghost.iter().take(notes).skip(previous_notes);
                self.now_score += passed.map(|&judge| (2 - judge).clamp(0, 2)).sum::<i32>();
            }
            None if now.maximum == 0 => self.now_score = 0,
            None => {
                let score = f64::from(self.score) * now.progress_maximum;
                self.now_score = (score / f64::from(now.maximum)) as i32;
            }
        }
        self.now_rate = rate(self.now_score, now.maximum);
    }
}

impl ScoreDataProperty {
    pub fn new() -> Self {
        Self::default()
    }

    /// 算出した数値を消す。ターゲットのスコアの最大値は、次に設定するまで残る
    pub fn clear(&mut self) {
        *self = Self {
            maximum_score: self.maximum_score,
            ..Self::default()
        };
    }

    /// 結果のスコアを、最後まで進んだものとして設定する
    pub fn set_score(&mut self, score: Option<&ScoreData>) {
        let notes = score.map_or(0, |score| score.notes);
        self.update(score, notes as usize);
    }

    /// 選曲中のスコアとライバルのスコアを設定する
    pub fn set_scores(&mut self, score: Option<&ScoreData>, rival: Option<&ScoreData>) {
        let exscore = |score: Option<&ScoreData>| score.map_or(0, ScoreData::exscore);
        let notes = score.map_or(0, |score| score.notes);
        self.set_target_score(exscore(score), None, exscore(rival), None, notes, notes * 2);
        self.set_score(score);
        self.rival.score = rival.map_or(0, ScoreData::rule_score);
        self.rival.rate = rate(self.rival.score, rival.map_or(0, ScoreData::rule_max_score));
    }

    /// `notes` ノーツまで進んだスコアを設定する
    pub fn update(&mut self, score: Option<&ScoreData>, notes: usize) {
        let now = match score {
            Some(score) => {
                let maximum = score.rule_max_score();
                Now {
                    maximum,
                    progress_maximum: score.rule_progress_maximum(notes as i32),
                    point: point(score),
                    score: score.rule_score(),
                    ..Now::default()
                }
            }
            None => Now::default(),
        };
        let exscore = now.score;
        let final_rate = match now.maximum {
            0 => 1.0,
            maximum => rate(exscore, maximum),
        };
        let now_rate = if now.progress_maximum == 0.0 {
            1.0
        } else {
            (f64::from(exscore) / now.progress_maximum) as f32
        };
        let has_notes = score.is_some_and(|score| score.notes != 0);
        let ranks = |rate| {
            if has_notes {
                ranks(rate)
            } else {
                [false; RANKS]
            }
        };
        let rank = ranks(final_rate);
        let next_rank = (0..RANKS).step_by(3).find(|&i| !rank[i]);
        let next_rank = match next_rank {
            Some(i) => {
                let missing = i as f64 / RANKS as f64 - f64::from(final_rate);
                (missing * now.progress_maximum).ceil() as i32
            }
            None => now.progress_maximum as i32 - exscore,
        };
        self.now = Now {
            rate: final_rate,
            now_rate,
            rank,
            now_rank: ranks(now_rate),
            next_rank,
            ..now
        };
        self.best.advance(self.previous_notes, notes, &self.now);
        self.advance_rival(notes);
        self.previous_notes = notes;
    }

    fn advance_rival(&mut self, notes: usize) {
        if !self.live_rival {
            self.rival.advance(self.previous_notes, notes, &self.now);
        }
    }

    /// プレイ中にターゲットのスコアだけを変える
    pub fn update_target_score(&mut self, score: i32) {
        if !self.live_rival {
            self.rival.set_score(score, self.maximum_score);
            self.advance_rival(self.previous_notes);
        }
    }

    /// BATTLE: 2P の現在のスコアを、ライバル(ターゲット)のスコアとして出す。
    /// LR2 の BATTLE スキンはライバル(ターゲット)の値の欄に 2P の値を表示する。
    /// 以後、ライバルの値はゴーストや進み具合から推定せず、この値をそのまま使う
    /// ([`set_target_score`](Self::set_target_score) で解除)
    pub fn update_live_rival_score(&mut self, score: i32) {
        self.live_rival = true;
        self.rival.set_score(score, self.maximum_score);
        self.rival.now_score = self.rival.score;
        self.rival.now_rate = self.rival.rate;
    }

    /// 比較するスコアを設定する。ゴーストは各ノーツの判定
    pub fn set_target_score(
        &mut self,
        best_score: i32,
        best_ghost: Option<&[i32]>,
        rival_score: i32,
        rival_ghost: Option<&[i32]>,
        notes: i32,
        maximum_score: i32,
    ) {
        self.live_rival = false;
        self.maximum_score = maximum_score;
        // 今のノーツまでのスコアは、次に update するまで変えない
        for (target, score, ghost) in [
            (&mut self.best, best_score, best_ghost),
            (&mut self.rival, rival_score, rival_ghost),
        ] {
            *target = Target {
                now_score: target.now_score,
                now_rate: target.now_rate,
                ..Target::new(score, ghost, notes as usize, maximum_score)
            };
        }
        self.best_rank = ranks(self.best.rate);
    }

    /// SCORE の点数
    pub fn point(&self) -> i32 {
        self.now.point
    }

    pub fn exscore(&self) -> i32 {
        self.now.score
    }

    /// 最終的なスコアに対する割合
    pub fn rate(&self) -> f32 {
        self.now.rate
    }

    /// 今までのノーツのスコアに対する割合
    pub fn now_rate(&self) -> f32 {
        self.now.now_rate
    }

    /// 次の DJ LEVEL までのスコア
    pub fn next_rank(&self) -> i32 {
        self.now.next_rank
    }

    /// 最終的なランクが段階 `index` (0-26)に届いているか
    pub fn qualifies_rank(&self, index: usize) -> bool {
        self.now.rank[index]
    }

    pub fn qualifies_now_rank(&self, index: usize) -> bool {
        self.now.now_rank[index]
    }

    pub fn qualifies_best_rank(&self, index: usize) -> bool {
        self.best_rank[index]
    }

    pub fn best(&self) -> &Target {
        &self.best
    }

    pub fn rival(&self) -> &Target {
        &self.rival
    }

    /// 保存記録。読み込み前なら `None`
    pub fn records(&self) -> Option<&ChartRecords> {
        self.records.as_ref()
    }

    /// スキンの読み込み前に、前の譜面の保存記録だけを消す
    pub fn clear_chart_records(&mut self) {
        self.records = None;
    }

    /// 練習時の比較スコアは 0 になるため、保存記録は [`set_target_score`](Self::set_target_score) とは別に設定する
    pub fn set_chart_records(&mut self, saved: Option<&ScoreData>) {
        self.records = Some(ChartRecords {
            clear: saved.map_or(ClearType::NoPlay, |saved| ClearType::from_id(saved.clear)),
            min_bp: saved.map(|saved| saved.minbp).filter(|&bp| bp != i32::MAX),
            max_combo: saved.map(|saved| saved.maxcombo),
            play_count: saved.map_or(0, |saved| saved.playcount),
            clear_count: saved.map_or(0, |saved| saved.clearcount),
        });
    }
}

/// スコアの点数(SCORE)。プレイモードごとの配点で計算し、独自の点数を持つ判定方式では EX SCORE を返す
pub fn point(score: &ScoreData) -> i32 {
    if score.native_score >= 0 {
        return score.rule_score();
    }
    let notes = i64::from(score.notes);
    if notes <= 0 {
        return 0;
    }
    let counts: [i64; 3] = std::array::from_fn(|judge| score.judge_count(judge).into());
    let points = |values: [i64; 3]| {
        let total: i64 = counts.iter().zip(values).map(|(count, v)| count * v).sum();
        (total / notes) as i32
    };
    match score.playmode() {
        Mode::Beat5K | Mode::Beat10K => points([100_000, 100_000, 50_000]),
        Mode::Beat7K | Mode::Beat14K => {
            let combo = 50_000 * i64::from(score.maxcombo) / notes;
            points([150_000, 100_000, 20_000]) + combo as i32
        }
        Mode::Popn5K | Mode::Popn9K => points([100_000, 70_000, 40_000]),
        Mode::Keyboard24K | Mode::Keyboard24KDouble => points([1_000_000, 700_000, 400_000]),
    }
}

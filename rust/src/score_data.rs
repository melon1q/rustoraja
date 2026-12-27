use std::fmt;
use std::io::Read;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE;

use crate::bms::model::Mode;
use crate::input::InputDeviceType;
use crate::play::{BmsPlayerRule, JudgeAlgorithm};
use crate::replay_data::{decode_base64_gzip, gzip};
use crate::{ClearType, Validatable};

/// スコアデータ
// TODO 各OPでのクリア、各DPオプションでのクリア、増加型/減少型プレイゲージでの最大クリア
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreData {
    /// 譜面のハッシュ値
    pub sha256: String,
    pub id: String,
    /// プレイヤー名。自身のスコアの場合は空白
    pub player: String,
    pub mode: i32,
    pub clear: i32,
    /// スコア最終取得日時(unixtime, 秒単位)
    pub date: i64,
    /// Real performance duration in milliseconds, excluding ending margin/animations; `None` if unknown.
    pub playtime: Option<i64>,
    /// 総プレイ回数
    pub playcount: i32,
    /// 総クリア回数
    pub clearcount: i32,
    /// FAST の PG, GR, GD, BD, PR, MS のノート数
    pub early: [i32; 6],
    /// SLOW の PG, GR, GD, BD, PR, MS のノート数
    pub late: [i32; 6],
    pub maxcombo: i32,
    pub notes: i32,
    /// ルール独自のスコア。無ければ負の値
    pub native_score: i32,
    pub native_max_score: i32,
    /// 各ノートまでのルールの最大スコア
    pub rule_progress_maxima: Option<Vec<i32>>,
    pub passnotes: i32,
    pub minbp: i32,
    pub avgjudge: i64,
    pub total_duration: i64,
    /// 各譜面オプションのクリア履歴
    pub trophy: String,
    /// ベストスコアのゴースト
    pub ghost: Option<String>,
    /// 更新時のRANDOM配列
    pub random: i32,
    /// 更新時のオプション
    pub option: i32,
    /// オプションのRandom Seed
    pub seed: i64,
    /// アシストオプション
    pub assist: i32,
    /// プレイゲージ
    pub gauge: i32,
    /// 入力デバイス
    pub device_type: Option<InputDeviceType>,
    pub state: i32,
    pub scorehash: String,
    /// プレイモード
    playmode: Mode,
    pub judge_algorithm: Option<JudgeAlgorithm>,
    pub rule: Option<BmsPlayerRule>,
    pub skin: Option<String>,
    pub replay_file: Option<String>,
}

impl Default for ScoreData {
    fn default() -> Self {
        Self::new(Mode::Beat7K)
    }
}

impl ScoreData {
    pub fn new(playmode: Mode) -> Self {
        Self {
            sha256: String::new(),
            id: String::new(),
            player: "unknown".into(),
            mode: 0,
            clear: 0,
            date: 0,
            playtime: None,
            playcount: 0,
            clearcount: 0,
            early: [0; 6],
            late: [0; 6],
            maxcombo: 0,
            notes: 0,
            native_score: -1,
            native_max_score: -1,
            rule_progress_maxima: None,
            passnotes: 0,
            minbp: i32::MAX,
            avgjudge: i64::MAX,
            total_duration: 0,
            trophy: String::new(),
            ghost: Some(String::new()),
            random: 0,
            option: 0,
            seed: -1,
            assist: 0,
            gauge: 0,
            device_type: None,
            state: 0,
            scorehash: String::new(),
            playmode,
            judge_algorithm: None,
            rule: None,
            skin: None,
            replay_file: None,
        }
    }

    /// まだ記録のない譜面のスコア
    pub(crate) fn unplayed(sha256: &str, mode: i32) -> Self {
        Self {
            sha256: sha256.into(),
            mode,
            ..Self::default()
        }
    }

    pub fn playmode(&self) -> Mode {
        self.playmode
    }

    pub fn exscore(&self) -> i32 {
        (self.early[0] + self.late[0]) * 2 + self.early[1] + self.late[1]
    }

    pub fn rule_score(&self) -> i32 {
        if self.native_score >= 0 {
            self.native_score
        } else {
            self.exscore()
        }
    }

    pub fn rule_max_score(&self) -> i32 {
        if self.native_max_score >= 0 {
            self.native_max_score
        } else {
            self.notes * 2
        }
    }

    /// `passed` ノート目までの最大スコア
    pub fn rule_progress_maximum(&self, passed: i32) -> f64 {
        match self.rule_progress_maxima.as_deref() {
            Some(maxima) if !maxima.is_empty() => {
                let passed = usize::try_from(passed).unwrap_or(0);
                maxima[passed.min(maxima.len() - 1)].into()
            }
            _ if self.notes > 0 => {
                f64::from(self.rule_max_score()) * f64::from(passed) / f64::from(self.notes)
            }
            _ => 0.0,
        }
    }

    /// Adds one course stage; an unknown duration makes the aggregate unknown.
    pub fn add_playtime(&mut self, stage: Option<i64>) {
        self.playtime = self
            .playtime
            .zip(stage)
            .and_then(|(total, stage)| total.checked_add(stage));
    }

    /// 指定の判定のカウント数。0:PG, 1:GR, 2:GD, 3:BD, 4:PR, 5:MS
    pub fn judge_count(&self, judge: usize) -> i32 {
        self.judge_count_side(judge, true) + self.judge_count_side(judge, false)
    }

    /// 指定の判定のカウント数。`fast` は FAST か SLOW か
    pub fn judge_count_side(&self, judge: usize, fast: bool) -> i32 {
        let counts = if fast { &self.early } else { &self.late };
        counts.get(judge).copied().unwrap_or(0)
    }

    pub fn add_judge_count(&mut self, judge: usize, fast: bool, count: i32) {
        let counts = if fast {
            &mut self.early
        } else {
            &mut self.late
        };
        if let Some(total) = counts.get_mut(judge) {
            *total += count;
        }
    }

    /// ゴースト。各ノートの判定
    pub fn decode_ghost(&self) -> Option<Vec<i32>> {
        let mut gzip = decode_base64_gzip(self.ghost.as_deref()?).ok()?;
        // gzip として読めるかどうかを、ノートが無くても調べる
        let mut judges = Vec::new();
        let limit = u64::try_from(self.notes).unwrap_or(0);
        if limit == 0 {
            let _ = gzip.read(&mut [0]).ok()?;
        }
        gzip.take(limit).read_to_end(&mut judges).ok()?;
        let mut ghost: Vec<_> = judges.into_iter().map(i32::from).collect();
        ghost.resize(limit as usize, 4);
        Some(ghost)
    }

    pub fn encode_ghost(&mut self, judges: &[i32]) {
        let data: Vec<_> = judges.iter().map(|&judge| judge as u8).collect();
        self.ghost = (!data.is_empty()).then(|| BASE64_URL_SAFE.encode(gzip(&data)));
    }

    /// 指定したスコアデータを元に更新する。`update_score` が `false` の場合はクリアのみ更新対象にする。
    /// 更新された場合は `true`
    pub fn update(&mut self, new: &Self, update_score: bool) -> bool {
        let mut updated = false;
        if self.clear < new.clear {
            self.clear = new.clear;
            updated = true;
        }
        if update_score {
            let is_better = self.notes <= 0
                || self.rule_score() < new.rule_score()
                || self.native_score < 0 && new.native_score >= 0;
            if is_better {
                self.notes = new.notes;
                self.native_score = new.native_score;
                self.native_max_score = new.native_max_score;
                self.early = new.early;
                self.late = new.late;
                self.ghost.clone_from(&new.ghost);
                updated = true;
            }
            if self.avgjudge > new.avgjudge {
                self.avgjudge = new.avgjudge;
                updated = true;
            }
            if self.minbp > new.minbp {
                self.minbp = new.minbp;
                updated = true;
            }
            if self.maxcombo < new.maxcombo {
                self.maxcombo = new.maxcombo;
                updated = true;
            }
        }
        if updated {
            self.option = new.option;
            self.seed = new.seed;
        }
        updated
    }
}

impl Validatable for ScoreData {
    fn validate(&mut self) -> bool {
        self.playtime.is_none_or(|playtime| playtime >= 0)
            && self.mode >= 0
            && (0..=ClearType::Max.id()).contains(&self.clear)
            && self.early.iter().chain(&self.late).all(|&count| count >= 0)
            && self.clearcount >= 0
            && self.playcount >= self.clearcount
            && self.maxcombo >= 0
            && self.notes > 0
            && (0..=self.notes).contains(&self.passnotes)
            && self.minbp >= 0
            && self.avgjudge >= 0
            && self.random >= 0
            && self.option >= 0
            && self.assist >= 0
            && self.gauge >= 0
    }
}

impl fmt::Display for ScoreData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{{\"Date\": {}, \"Playcount\": {}, \"Clear\": {}, ",
            self.date, self.playcount, self.clear
        )?;
        for (i, judge) in ["pg", "gr", "gd", "bd", "pr", "ms"].iter().enumerate() {
            write!(
                f,
                "\"E{judge}\": {}, \"L{judge}\": {}, ",
                self.early[i], self.late[i]
            )?;
        }
        write!(
            f,
            "\"Combo\": {}, \"Mode\": {}, \"Notes\": {}, \"Clearcount\": {}, \"Minbp\": {}, \
             \"Avgjudge\": {}, \"Trophy\": \"{}\", \"Option\": {}, \"State\": {}, \"Sha256\": \"{}\", \
             \"Exscore\": {}, \"Random\": {}, \"Scorehash\": \"{}\", \"Assist\": {}, \"Gauge\": {}, \
             \"DeviceType\": \"{}\", \"Playmode\": \"{}\", \"Ghost\": \"{}\", \"Passnotes\": {}}}",
            self.maxcombo,
            self.mode,
            self.notes,
            self.clearcount,
            self.minbp,
            self.avgjudge,
            self.trophy,
            self.option,
            self.state,
            self.sha256,
            self.exscore(),
            self.random,
            self.scorehash,
            self.assist,
            self.gauge,
            self.device_type.map_or("null", InputDeviceType::name),
            self.playmode.name(),
            self.ghost.as_deref().unwrap_or("null"),
            self.passnotes
        )
    }
}

/// 達成したオプション
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SongTrophy {
    Easy,
    Groove,
    Hard,
    ExHard,
    Normal,
    Mirror,
    Random,
    RRandom,
    SRandom,
    HRandom,
    Spiral,
    AllScr,
    ExRandom,
    ExSRandom,
    Battle,
    BattleAssist,
}

impl SongTrophy {
    pub const ALL: [Self; 16] = [
        Self::Easy,
        Self::Groove,
        Self::Hard,
        Self::ExHard,
        Self::Normal,
        Self::Mirror,
        Self::Random,
        Self::RRandom,
        Self::SRandom,
        Self::HRandom,
        Self::Spiral,
        Self::AllScr,
        Self::ExRandom,
        Self::ExSRandom,
        Self::Battle,
        Self::BattleAssist,
    ];

    pub const fn character(self) -> char {
        match self {
            Self::Easy => 'g',
            Self::Groove => 'G',
            Self::Hard => 'h',
            Self::ExHard => 'H',
            Self::Normal => 'n',
            Self::Mirror => 'm',
            Self::Random => 'r',
            Self::RRandom => 'o',
            Self::SRandom => 's',
            Self::HRandom => 'p',
            Self::Spiral => 'P',
            Self::AllScr => 'a',
            Self::ExRandom => 'R',
            Self::ExSRandom => 'S',
            Self::Battle => 'B',
            Self::BattleAssist => 'b',
        }
    }

    pub fn from_character(character: char) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|trophy| trophy.character() == character)
    }
}

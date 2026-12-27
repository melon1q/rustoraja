use crate::Validatable;

/// プレイヤーデータ
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerData {
    /// プレイヤーデータ取得日時(unixtime, 1日刻み)
    pub date: i64,
    /// 総プレイ回数
    pub playcount: i64,
    /// 総クリア回数
    pub clear: i64,
    /// 総 PGREAT ノート数(FAST)
    pub epg: i64,
    /// 総 PGREAT ノート数(SLOW)
    pub lpg: i64,
    /// 総 GREAT ノート数(FAST)
    pub egr: i64,
    /// 総 GREAT ノート数(SLOW)
    pub lgr: i64,
    /// 総 GOOD ノート数(FAST)
    pub egd: i64,
    /// 総 GOOD ノート数(SLOW)
    pub lgd: i64,
    /// 総 BAD ノート数(FAST)
    pub ebd: i64,
    /// 総 BAD ノート数(SLOW)
    pub lbd: i64,
    /// 総 POOR ノート数(FAST)
    pub epr: i64,
    /// 総 POOR ノート数(SLOW)
    pub lpr: i64,
    /// 総 MISS ノート数(FAST)
    pub ems: i64,
    /// 総 MISS ノート数(SLOW)
    pub lms: i64,
    /// 総プレイ時間
    pub playtime: i64,
    pub maxcombo: i64,
}

impl PlayerData {
    /// 指定の判定のカウント数(FAST と SLOW の合計)を返す
    pub fn total_judge_count(&self, judge: i32) -> i64 {
        self.judge_count(judge, true)
            .wrapping_add(self.judge_count(judge, false))
    }

    /// 指定の判定のカウント数を返す
    ///
    /// `judge` は 0:PG, 1:GR, 2:GD, 3:BD, 4:PR, 5:MS。それ以外は 0 になる
    pub fn judge_count(&self, judge: i32, fast: bool) -> i64 {
        let (early, late) = match judge {
            0 => (self.epg, self.lpg),
            1 => (self.egr, self.lgr),
            2 => (self.egd, self.lgd),
            3 => (self.ebd, self.lbd),
            4 => (self.epr, self.lpr),
            5 => (self.ems, self.lms),
            _ => (0, 0),
        };
        if fast { early } else { late }
    }
}

impl Validatable for PlayerData {
    fn validate(&mut self) -> bool {
        let judges_valid = (0..6)
            .all(|judge| self.judge_count(judge, true) >= 0 && self.judge_count(judge, false) >= 0);
        judges_valid
            && self.clear >= 0
            && self.playcount >= self.clear
            && self.maxcombo >= 0
            && self.playtime >= 0
            && self.date > 0
    }
}

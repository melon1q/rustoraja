//! 判定の設定値

/// 判定幅。PG, GR, GD, BD, MS の順で `[LATE 下限, EARLY 上限]` を並べる(us)
pub type Windows = [[i64; 2]];

const DEFAULT_COMBO: [bool; 6] = [true, true, true, false, false, false];
const DEFAULT_VANISH: [bool; 6] = [true, true, true, true, true, false];

/// 判定の設定値
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JudgeProperty {
    FiveKeys,
    SevenKeys,
    Pms,
    Keyboard,
    /// raindrop's default BMS/BMSON timing windows at a 100% judge rank.
    Raindrop,
    /// Pulsus's default LR2 NORMAL-compatible timing windows.
    Pulsus,
    /// Bemuse's normal timegates for level 6 and above.
    Bemuse,
}

impl JudgeProperty {
    pub const ALL: [Self; 7] = [
        Self::FiveKeys,
        Self::SevenKeys,
        Self::Pms,
        Self::Keyboard,
        Self::Raindrop,
        Self::Pulsus,
        Self::Bemuse,
    ];

    /// JUDGERANK 100% での判定幅
    fn base_windows(self, note_type: NoteType) -> &'static Windows {
        const RAINDROP: &Windows = &[
            [-22000, 22000],
            [-55000, 55000],
            [-137500, 137500],
            [-250000, 250000],
            [-250000, 625000],
        ];
        const PULSUS: &Windows = &[
            [-18000, 18000],
            [-40000, 40000],
            [-100000, 100000],
            [-200000, 200000],
            [-200000, 1000000],
        ];
        match (self, note_type) {
            (Self::FiveKeys, NoteType::Note) => &[
                [-20000, 20000],
                [-50000, 50000],
                [-100000, 100000],
                [-150000, 150000],
                [-150000, 500000],
            ],
            (Self::FiveKeys, NoteType::Scratch) => &[
                [-30000, 30000],
                [-60000, 60000],
                [-110000, 110000],
                [-160000, 160000],
                [-160000, 500000],
            ],
            (Self::FiveKeys, NoteType::LongNoteEnd) => &[
                [-120000, 120000],
                [-150000, 150000],
                [-200000, 200000],
                [-250000, 250000],
            ],
            (Self::FiveKeys, NoteType::LongScratchEnd) => &[
                [-130000, 130000],
                [-160000, 160000],
                [-110000, 110000],
                [-260000, 260000],
            ],
            (Self::SevenKeys, NoteType::Note) => &[
                [-20000, 20000],
                [-60000, 60000],
                [-150000, 150000],
                [-280000, 220000],
                [-150000, 500000],
            ],
            (Self::SevenKeys, NoteType::Scratch) => &[
                [-30000, 30000],
                [-70000, 70000],
                [-160000, 160000],
                [-290000, 230000],
                [-160000, 500000],
            ],
            (Self::SevenKeys, NoteType::LongNoteEnd) => &[
                [-120000, 120000],
                [-160000, 160000],
                [-200000, 200000],
                [-280000, 220000],
            ],
            (Self::SevenKeys, NoteType::LongScratchEnd) => &[
                [-130000, 130000],
                [-170000, 170000],
                [-210000, 210000],
                [-290000, 230000],
            ],
            (Self::Pms, NoteType::Note) => &[
                [-20000, 20000],
                [-50000, 50000],
                [-117000, 117000],
                [-183000, 183000],
                [-175000, 500000],
            ],
            (Self::Pms, NoteType::LongNoteEnd) => &[
                [-120000, 120000],
                [-150000, 150000],
                [-217000, 217000],
                [-283000, 283000],
            ],
            (Self::Keyboard, NoteType::Note) => &[
                [-30000, 30000],
                [-90000, 90000],
                [-200000, 200000],
                [-320000, 240000],
                [-200000, 650000],
            ],
            (Self::Keyboard, NoteType::LongNoteEnd) => &[
                [-160000, 25000],
                [-200000, 75000],
                [-260000, 140000],
                [-320000, 240000],
            ],
            (Self::Pms | Self::Keyboard, NoteType::Scratch | NoteType::LongScratchEnd) => &[],
            (Self::Raindrop, _) => RAINDROP,
            (Self::Pulsus, _) => PULSUS,
            (Self::Bemuse, NoteType::Note | NoteType::Scratch) => &[
                [-20000, 20000],
                [-50000, 50000],
                [-100000, 100000],
                [-200000, 200000],
            ],
            (Self::Bemuse, NoteType::LongNoteEnd | NoteType::LongScratchEnd) => &[
                [-40000, 40000],
                [-100000, 100000],
                [-200000, 200000],
                [-200000, 200000],
            ],
        }
    }

    pub fn long_note_margin(self) -> i64 {
        if self == Self::Pms { 200000 } else { 0 }
    }

    pub fn long_scratch_margin(self) -> i64 {
        0
    }

    /// 各判定毎のコンボ継続
    pub fn combo(self) -> [bool; 6] {
        match self {
            Self::SevenKeys | Self::Keyboard => [true, true, true, false, false, true],
            _ => DEFAULT_COMBO,
        }
    }

    /// MISS の発生回数
    pub fn miss(self) -> MissCondition {
        match self {
            Self::Pms => MissCondition::One,
            _ => MissCondition::Always,
        }
    }

    /// 各判定毎のノートの判定を消失するかどうか。PG, GR, GD, BD, PR, MS の順
    pub fn judge_vanish(self) -> [bool; 6] {
        match self {
            Self::Pms => [true, true, true, false, true, false],
            _ => DEFAULT_VANISH,
        }
    }

    pub fn window_rule(self) -> JudgeWindowRule {
        match self {
            Self::Pms => JudgeWindowRule::Pms,
            _ => JudgeWindowRule::Normal,
        }
    }

    /// 判定幅。`judge_window_rate` は PG, GR, GD の幅の倍率(%)
    pub fn judge_window(
        self,
        note_type: NoteType,
        judge_rank: JudgeRank,
        judge_window_rate: [i32; 3],
    ) -> Vec<[i64; 2]> {
        let base = self.base_windows(note_type);
        self.window_rule()
            .create(base, judge_rank, judge_window_rate)
    }

    /// 判定幅(ms、0 方向に切り捨て)
    pub fn judge_window_millis(
        self,
        note_type: NoteType,
        judge_rank: JudgeRank,
        judge_window_rate: [i32; 3],
    ) -> Vec<[i32; 2]> {
        self.judge_window(note_type, judge_rank, judge_window_rate)
            .into_iter()
            .map(|window| window.map(|time| (time / 1000) as i32))
            .collect()
    }
}

/// JUDGERANK の倍率(%)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgeRank {
    /// 固定でない判定すべてに同じ倍率
    Uniform(i32),
    /// PG, GR, GD, BD, MS それぞれの倍率
    PerJudge([i32; 5]),
}

/// ノートの種類ごとの判定幅
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeWindow {
    /// [`NoteType`] の順
    windows: [Vec<[i64; 2]>; 4],
}

impl JudgeWindow {
    pub fn new(
        property: JudgeProperty,
        judge_rank: JudgeRank,
        judge_window_rate: [i32; 3],
    ) -> Self {
        Self {
            windows: NoteType::ALL
                .map(|note_type| property.judge_window(note_type, judge_rank, judge_window_rate)),
        }
    }

    /// 判定 `judge` の境界。判定幅が無い場合は 0
    pub fn time(&self, note_type: NoteType, judge: usize, early: bool) -> i64 {
        self.windows(note_type)
            .get(judge)
            .map_or(0, |window| window[usize::from(early)])
    }

    /// `diff_time` が入る最初の判定。どれにも入らない場合は判定幅の数
    pub fn judge(&self, note_type: NoteType, diff_time: i64) -> usize {
        let windows = self.windows(note_type);
        windows
            .iter()
            .position(|&[late, early]| (late..=early).contains(&diff_time))
            .unwrap_or(windows.len())
    }

    pub fn has_window(&self, note_type: NoteType, judge: usize) -> bool {
        judge < self.windows(note_type).len()
    }

    fn windows(&self, note_type: NoteType) -> &Windows {
        &self.windows[note_type as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MissCondition {
    One,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteType {
    Note,
    LongNoteEnd,
    Scratch,
    LongScratchEnd,
}

impl NoteType {
    pub const ALL: [Self; 4] = [
        Self::Note,
        Self::LongNoteEnd,
        Self::Scratch,
        Self::LongScratchEnd,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JudgeWindowRule {
    Normal,
    Pms,
}

impl JudgeWindowRule {
    /// JUDGERANK の倍率(VERYHARD, HARD, NORMAL, EASY, VERYEASY)
    pub fn judge_rank(self) -> [[i32; 5]; 5] {
        match self {
            Self::Normal => [
                [25, 25, 25, 25, 100],
                [50, 50, 50, 50, 100],
                [75, 75, 75, 75, 100],
                [100, 100, 100, 100, 100],
                [125, 125, 125, 125, 100],
            ],
            Self::Pms => [
                [100, 33, 33, 100, 100],
                [100, 50, 50, 100, 100],
                [100, 70, 70, 100, 100],
                [100, 100, 100, 100, 100],
                [100, 133, 133, 100, 100],
            ],
        }
    }

    /// 各判定幅を JUDGERANK によらず固定にするかどうか(PG, GR, GD, BD, MS の順)
    pub fn fix_judge(self) -> [bool; 5] {
        match self {
            Self::Normal => [false, false, false, false, true],
            Self::Pms => [true, false, false, true, true],
        }
    }

    /// `base` は空か、BD まで(4 つ以上)の判定幅を持つこと
    fn create(self, base: &Windows, judge_rank: JudgeRank, window_rate: [i32; 3]) -> Vec<[i64; 2]> {
        let fixed = self.fix_judge();
        let rank = |judge: usize| match judge_rank {
            _ if fixed[judge] => 100,
            JudgeRank::Uniform(rank) => i64::from(rank),
            JudgeRank::PerJudge(ranks) => i64::from(ranks[judge]),
        };
        let mut windows = base.to_vec();
        for (judge, window) in windows.iter_mut().enumerate() {
            *window = window.map(|time| time * rank(judge) / 100);
        }

        // 固定の判定幅の間に収める
        let wider = |a: i64, b: i64| a.abs() > b.abs();
        let mut fixed_min = None;
        for judge in 0..windows.len().min(4) {
            if fixed[judge] {
                fixed_min = Some(judge);
                continue;
            }
            let fixed_max = (judge + 1..4).find(|&next| fixed[next]);
            for side in 0..2 {
                if let Some(min) = fixed_min.map(|min| windows[min][side])
                    && wider(min, windows[judge][side])
                {
                    windows[judge][side] = min;
                }
                if let Some(max) = fixed_max.map(|max| windows[max][side])
                    && wider(windows[judge][side], max)
                {
                    windows[judge][side] = max;
                }
            }
        }

        // window_rate による補正。BD より広く、1 つ上の判定より狭くはしない
        for judge in 0..windows.len().min(3) {
            for side in 0..2 {
                let mut time = windows[judge][side] * i64::from(window_rate[judge]) / 100;
                if wider(time, windows[3][side]) {
                    time = windows[3][side];
                }
                if judge > 0 && wider(windows[judge - 1][side], time) {
                    time = windows[judge - 1][side];
                }
                windows[judge][side] = time;
            }
        }
        windows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: [i32; 3] = [100; 3];

    #[test]
    fn judges_by_the_first_matching_window() {
        let window = JudgeWindow::new(JudgeProperty::SevenKeys, JudgeRank::Uniform(100), FULL);
        for (time, judge) in [
            (0, 0),
            (-20000, 0),
            (20001, 1),
            (220000, 3),
            (220001, 4),
            (-280001, 5),
        ] {
            assert_eq!(window.judge(NoteType::Note, time), judge, "{time}");
        }
        assert_eq!(window.time(NoteType::Note, 4, true), 500000);
        assert_eq!(window.time(NoteType::Note, 5, true), 0);
        assert!(
            window.has_window(NoteType::Note, 4) && !window.has_window(NoteType::LongNoteEnd, 4)
        );
    }

    #[test]
    fn missing_windows_are_empty() {
        let window = JudgeWindow::new(JudgeProperty::Pms, JudgeRank::Uniform(100), FULL);
        assert_eq!(window.judge(NoteType::Scratch, 0), 0);
        assert!(!window.has_window(NoteType::Scratch, 0));
    }

    #[test]
    fn fixed_windows_bound_the_scaled_ones() {
        let rank = JudgeRank::Uniform(10);
        let windows = JudgeProperty::Pms.judge_window(NoteType::Note, rank, FULL);
        assert_eq!(windows[..2], [[-20000, 20000], [-20000, 20000]]);
    }
}

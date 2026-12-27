use super::{ChartParameters, GrooveGauge};

const BAD_MS: i64 = 200;
const EMPTY_POOR_MS: i64 = 1_000;
const HIT_WINDOWS_MS: [[i64; 3]; 4] = [[8, 24, 40], [15, 30, 60], [18, 40, 100], [21, 60, 120]];
const DAMAGE_BREAKS: [i32; 8] = [20, 30, 45, 60, 125, 250, 500, 1_000];
const DAMAGE_AT_START: [i32; 7] = [10, 7, 6, 5, 4, 3, 2];
const DAMAGE_DROP: [i32; 7] = [2, 1, 1, 1, 1, 1, 1];

/// Timing and single-song gauge parameters for the experimental LunaticRave2 rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LunaticRave2Rules {
    hit_windows: [i64; 3],
    total: i32,
}

impl LunaticRave2Rules {
    pub fn new(chart: &ChartParameters, notes: usize) -> Self {
        let rank = usize::try_from(chart.rank).ok();
        let hit_windows = rank.and_then(|rank| HIT_WINDOWS_MS.get(rank));
        Self {
            hit_windows: *hit_windows.unwrap_or(&HIT_WINDOWS_MS[2]),
            total: if chart.total >= 1.0 {
                chart.total as i32
            } else {
                default_total(notes)
            },
        }
    }

    pub fn is_late(&self, time_ms: i64, note_us: i64, long_note_head: bool) -> bool {
        time_ms * 1_000 - note_us > self.late_window_ms(long_note_head) * 1_000
    }

    fn late_window_ms(&self, long_note_head: bool) -> i64 {
        if long_note_head {
            self.hit_windows[2]
        } else {
            BAD_MS
        }
    }

    /// PG, GR, GD, BD, 空POOR の幅(ms)。負の値は遅い側
    pub fn judge_area(&self) -> [[i32; 2]; 5] {
        let [pg, gr, gd] = self.hit_windows.map(|window| window as i32);
        let bad = BAD_MS as i32;
        [
            [-pg, pg],
            [-gr, gr],
            [-gd, gd],
            [-bad, bad],
            [-bad, EMPTY_POOR_MS as i32],
        ]
    }

    pub fn miss_at_ms(&self, note_us: i64, long_note_head: bool) -> i64 {
        note_us / 1_000 + self.late_window_ms(long_note_head) + 1
    }

    /// 判定。どれにも入らなければ `None`
    pub fn judge(&self, early_ms: i64) -> Option<usize> {
        let gap = early_ms.abs();
        let hit = self.hit_windows.iter().position(|&window| gap <= window);
        match hit {
            None if gap <= BAD_MS => Some(3),
            None if early_ms < EMPTY_POOR_MS => Some(5),
            hit => hit,
        }
    }

    pub fn can_chain_bad(early_ms: i64) -> bool {
        early_ms.abs() <= BAD_MS
    }

    pub fn is_early_long_note_release(&self, end_ms: i64, release_ms: i64) -> bool {
        end_ms - release_ms > self.hit_windows[2]
    }

    pub fn is_mine_press(&self, time_ms: i64, note_us: i64) -> bool {
        note_us - time_ms * 1_000 < self.hit_windows[1] * 1_000
    }

    /// 判定ごとのゲージの変化量。LR2 にないゲージなら `None`
    pub fn gauge_changes(&self, gauge_type: usize, notes: usize) -> Option<[f64; 6]> {
        let recovery = f64::from(self.total) / notes.max(1) as f64;
        Some(match gauge_type {
            GrooveGauge::NORMAL => [recovery, recovery, recovery / 2.0, -4.0, -6.0, -2.0],
            GrooveGauge::EASY => [
                recovery * 1.2,
                recovery * 1.2,
                recovery / 2.0 * 1.2,
                -3.2,
                -4.800000000000001,
                -1.6,
            ],
            GrooveGauge::HARD => {
                let total_damage = 100.0 / f64::from(((self.total - 80) / 16).max(1));
                let damage = (note_damage(notes) * 10.0).max(total_damage) / 10.0;
                [0.1, 0.1, 0.05, -6.0 * damage, -10.0 * damage, -2.0 * damage]
            }
            GrooveGauge::HAZARD => [0.0, 0.0, 0.0, -100.0, -100.0, 0.0],
            _ => return None,
        })
    }
}

/// LR2 keeps TOTAL as an integer, including the value it derives when the chart has none.
fn default_total(notes: usize) -> i32 {
    let count = notes as f64;
    let base = match notes {
        ..400 => count / 5.0 + 200.0,
        400..600 => (count - 400.0) / 2.5 + 280.0,
        _ => (count - 600.0) / 5.0 + 360.0,
    };
    (base * 0.8) as i32
}

fn note_damage(notes: usize) -> f64 {
    let notes = i32::try_from(notes).unwrap_or(i32::MAX);
    if notes < DAMAGE_BREAKS[0] {
        return 10.0;
    }
    let step = DAMAGE_BREAKS[1..].iter().position(|&end| notes < end);
    step.map_or(1.0, |i| {
        let length = f64::from(DAMAGE_BREAKS[i + 1] - DAMAGE_BREAKS[i]);
        let drop = f64::from(DAMAGE_DROP[i] * (notes - DAMAGE_BREAKS[i]));
        f64::from(DAMAGE_AT_START[i]) - drop / length
    })
}

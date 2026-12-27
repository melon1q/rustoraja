/// Pulsus's default BMS timing tables for presses and releases, expressed in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PulsusNoteRules {
    pub perfect_great_us: i32,
    pub great_us: i32,
    pub good_us: i32,
}

const RANKS: [PulsusNoteRules; 4] = [
    PulsusNoteRules::new(8_000, 24_000, 40_000),
    PulsusNoteRules::new(15_000, 30_000, 60_000),
    PulsusNoteRules::new(18_000, 40_000, 100_000),
    PulsusNoteRules::new(21_000, 60_000, 120_000),
];

impl PulsusNoteRules {
    pub const LATE_LIMIT_US: i64 = 200_000;
    pub const EARLY_LIMIT_US: i64 = 1_000_000;

    const fn new(perfect_great_us: i32, great_us: i32, good_us: i32) -> Self {
        Self {
            perfect_great_us,
            great_us,
            good_us,
        }
    }

    /// Missing or unknown ranks use rank 2.
    pub fn for_rank(rank: Option<i32>) -> Self {
        rank.and_then(|rank| usize::try_from(rank).ok())
            .and_then(|rank| RANKS.get(rank).copied())
            .unwrap_or(RANKS[2])
    }

    /// The judge index, from 0 (perfect great) to 5 (outside every window; 4 for releases).
    pub fn judge(&self, note_minus_input_us: i64, release: bool) -> i32 {
        let distance = note_minus_input_us.wrapping_abs();
        if distance <= self.perfect_great_us.into() {
            0
        } else if distance <= self.great_us.into() {
            1
        } else if distance <= self.good_us.into() {
            2
        } else if distance <= Self::LATE_LIMIT_US {
            3
        } else if release {
            4
        } else {
            5
        }
    }
}

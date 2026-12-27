//! Shared trophy semantics for canonical and rule-specific attempts.

use std::collections::BTreeSet;

use crate::{ClearType, ScoreData, SongTrophy};

/// The trophies one play earns, in declaration order
pub fn for_attempt(score: &ScoreData) -> BTreeSet<SongTrophy> {
    const OPTIONS: [SongTrophy; 10] = [
        SongTrophy::Normal,
        SongTrophy::Mirror,
        SongTrophy::Random,
        SongTrophy::RRandom,
        SongTrophy::SRandom,
        SongTrophy::Spiral,
        SongTrophy::HRandom,
        SongTrophy::AllScr,
        SongTrophy::ExRandom,
        SongTrophy::ExSRandom,
    ];
    let mut trophies = BTreeSet::new();
    if score.clear < ClearType::Easy as i32 {
        return trophies;
    }
    if score.gauge != -1 {
        if score.clear >= ClearType::Hard as i32 {
            trophies.insert(SongTrophy::Hard);
            if score.clear == ClearType::ExHard as i32 {
                trophies.insert(SongTrophy::ExHard);
            }
        } else {
            trophies.insert(SongTrophy::Easy);
            if score.clear >= ClearType::Normal as i32 {
                trophies.insert(SongTrophy::Groove);
            }
        }
    }
    let option = (score.option % 10).max(score.option / 10 % 10);
    let option = usize::try_from(option)
        .ok()
        .and_then(|option| OPTIONS.get(option));
    trophies.extend(option);
    trophies
}

/// `previous` plus the newly earned trophies, as their characters in declaration order
pub fn merge(previous: &str, added: &BTreeSet<SongTrophy>) -> String {
    let previous: BTreeSet<_> = previous
        .chars()
        .filter_map(SongTrophy::from_character)
        .collect();
    previous
        .union(added)
        .map(|trophy| trophy.character())
        .collect()
}

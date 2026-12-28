use crate::bms::model::Mode;

/// リザルト画面でのキーの働き
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultKey {
    Ok,
    ReplayDifferent,
    ReplaySame,
    ChangeGraph,
}

use ResultKey::{ChangeGraph, Ok, ReplayDifferent, ReplaySame};

type Assignment = &'static [Option<ResultKey>];

const BEAT: [Option<ResultKey>; 9] = [
    Some(Ok),
    Some(Ok),
    Some(Ok),
    Some(Ok),
    Some(ReplayDifferent),
    Some(ChangeGraph),
    Some(ReplaySame),
    None,
    None,
];

const POPN: [Option<ResultKey>; 9] = {
    let mut keys = BEAT;
    keys[7] = Some(Ok);
    keys[8] = Some(Ok);
    keys
};

const KEYBOARD: [Option<ResultKey>; 26] = {
    let mut keys = [Some(Ok); 26];
    let mut octave = 0;
    while octave < 24 {
        keys[octave + 1] = Some(ReplayDifferent);
        keys[octave + 2] = Some(ChangeGraph);
        keys[octave + 3] = Some(ReplaySame);
        octave += 12;
    }
    keys[24] = None;
    keys[25] = None;
    keys
};

/// 1 人分の割り当てと、人数
fn assignment(mode: Mode) -> (Assignment, usize) {
    match mode {
        Mode::Beat10K | Mode::Beat14K => (&BEAT, 2),
        Mode::Popn9K => (&POPN, 1),
        Mode::Keyboard24K => (&KEYBOARD, 1),
        Mode::Keyboard24KDouble => (&KEYBOARD, 2),
        _ => (&BEAT, 1),
    }
}

/// キーの番号と働き。働きのないキーは含まない
pub fn result_keys(mode: Mode) -> impl Iterator<Item = (usize, ResultKey)> {
    let (keys, players) = assignment(mode);
    let keys = std::iter::repeat_n(keys, players).flatten().enumerate();
    keys.filter_map(|(index, key)| Some((index, (*key)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_modes_repeat_the_keys_of_one_side() {
        let keys: Vec<_> = result_keys(Mode::Beat14K).collect();
        assert_eq!(keys.len(), 14);
        assert_eq!(keys[4], (4, ReplayDifferent));
        assert_eq!(keys[11], (13, ReplayDifferent));
        let count = |mode, key| result_keys(mode).filter(|(_, k)| *k == key).count();
        assert_eq!(count(Mode::Keyboard24K, ChangeGraph), 2);
        assert_eq!(count(Mode::Keyboard24KDouble, Ok), 36);
        assert_eq!(count(Mode::Popn5K, Ok), 4);
        assert_eq!(count(Mode::Popn9K, Ok), 6);
    }
}

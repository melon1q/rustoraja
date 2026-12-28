use MusicSelectKey::*;

use crate::input::GameInput;

/// 選曲画面で鍵盤に割り当てる操作
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MusicSelectKey {
    Play,
    Auto,
    Replay,
    Up,
    Down,
    FolderOpen,
    FolderClose,
    Practice,
    Option1Up,
    Option1Down,
    GaugeUp,
    GaugeDown,
    OptionDpUp,
    OptionDpDown,
    HsFixUp,
    HsFixDown,
    Option2Up,
    Option2Down,
    TargetUp,
    TargetDown,
    JudgeArea,
    NoMine,
    BpmGuide,
    LegacyNote,
    Constant,
    JudgeWindowUp,
    JudgeWindowDown,
    MarkNote,
    BgaUp,
    BgaDown,
    GaugeAutoShiftUp,
    GaugeAutoShiftDown,
    DurationUp,
    DurationDown,
    NotesDisplayTimingUp,
    NotesDisplayTimingDown,
    NotesDisplayTimingAutoAdjust,
    NextReplay,
}

/// 選曲画面の鍵盤の割り当て。鍵盤ごとの操作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicSelectKeyProperty {
    Beat7K,
    Popn9K,
    Beat14K,
}

type Assignment = &'static [&'static [MusicSelectKey]];

const BEAT: Assignment = &[
    &[Play, FolderOpen, Option1Down, JudgeWindowUp, BgaDown],
    &[FolderClose, Option1Up, Constant, GaugeAutoShiftDown],
    &[
        Practice,
        FolderOpen,
        GaugeDown,
        JudgeArea,
        NotesDisplayTimingAutoAdjust,
    ],
    &[FolderClose, OptionDpDown, LegacyNote, DurationDown],
    &[
        FolderOpen,
        Auto,
        HsFixDown,
        MarkNote,
        NotesDisplayTimingDown,
    ],
    &[NextReplay, Option2Up, BpmGuide, DurationUp],
    &[
        FolderOpen,
        Replay,
        Option2Down,
        NoMine,
        NotesDisplayTimingUp,
    ],
    &[Up, TargetUp],
    &[Down, TargetDown],
];

const POPN: Assignment = &[
    &[Auto, Option1Down, JudgeWindowUp, BgaDown],
    &[Option1Up, Constant, GaugeAutoShiftDown],
    &[
        FolderClose,
        GaugeDown,
        JudgeArea,
        NotesDisplayTimingAutoAdjust,
    ],
    &[Down, OptionDpDown, LegacyNote, DurationDown],
    &[
        Play,
        FolderOpen,
        HsFixDown,
        MarkNote,
        NotesDisplayTimingDown,
    ],
    &[Up, Option2Up, BpmGuide, DurationUp],
    &[
        Practice,
        FolderOpen,
        Option2Down,
        NoMine,
        NotesDisplayTimingUp,
    ],
    &[TargetUp, NextReplay],
    &[Replay, TargetDown],
];

impl MusicSelectKeyProperty {
    pub const ALL: [Self; 3] = [Self::Beat7K, Self::Popn9K, Self::Beat14K];

    /// `code` を割り当てた鍵盤
    fn keys(self, code: MusicSelectKey) -> impl Iterator<Item = usize> {
        let (assignment, sides) = match self {
            Self::Beat7K => (BEAT, 1),
            Self::Popn9K => (POPN, 1),
            Self::Beat14K => (BEAT, 2),
        };
        (0..assignment.len() * sides)
            .filter(move |key| assignment[key % assignment.len()].contains(&code))
    }

    /// 前回からアナログ入力が動いた量
    pub fn take_analog_change(self, input: &mut GameInput, code: MusicSelectKey, now: i64) -> i32 {
        let mut change = 0;
        for key in self.keys(code) {
            if input.is_analog(key) {
                change += input.take_analog_diff(key, 200, now);
            }
        }
        change
    }

    /// アナログ入力ではない鍵盤が押されているか
    pub fn is_non_analog_pressed(self, input: &GameInput, code: MusicSelectKey) -> bool {
        let mut keys = self.keys(code);
        keys.any(|key| input.is_pressed(key) && !input.is_analog(key))
    }

    pub fn is_pressed(self, input: &GameInput, code: MusicSelectKey) -> bool {
        self.keys(code).any(|key| input.is_pressed(key))
    }

    /// 前に呼んだときより後に押されたか
    pub fn take_press(self, input: &mut GameInput, code: MusicSelectKey) -> bool {
        let key = self.keys(code).find(|&key| input.is_pressed(key));
        key.is_some_and(|key| input.keys.reset_changed_time(key))
    }
}

use super::{Layer, NoteId, Notes};

/// タイムライン。同じ時間に配置されているノートとイベント
#[derive(Debug, Clone, PartialEq)]
pub struct TimeLine {
    /// タイムラインの時間(us)
    micro_time: i64,
    /// タイムラインの小節
    section: f64,
    /// 各レーンのノート
    notes: Vec<Option<NoteId>>,
    /// 各レーンの不可視ノート
    hidden_notes: Vec<Option<NoteId>>,
    background_notes: Vec<NoteId>,
    /// 小節線の有無
    pub section_line: bool,
    /// タイムライン上からの BPM 変化
    pub bpm: f64,
    /// ストップ時間(us)
    pub micro_stop: i64,
    /// スクロールスピード
    pub scroll: f64,
    /// ノートの間隔
    pub speed: f64,
    speed_object: bool,
    /// 表示する BGA の番号。ない場合は -1
    pub bga: i32,
    /// 表示するレイヤーの番号。ない場合は -1
    pub layer: i32,
    /// POOR レイヤーなどのイベントレイヤー
    pub event_layer: Vec<Layer>,
}

impl TimeLine {
    pub fn new(section: f64, micro_time: i64, lanes: usize) -> Self {
        Self {
            micro_time,
            section,
            notes: vec![None; lanes],
            hidden_notes: vec![None; lanes],
            background_notes: Vec::new(),
            section_line: false,
            bpm: 0.0,
            micro_stop: 0,
            scroll: 1.0,
            speed: 1.0,
            speed_object: false,
            bga: -1,
            layer: -1,
            event_layer: Vec::new(),
        }
    }

    pub fn time(&self) -> i32 {
        self.milli_time() as i32
    }

    pub fn milli_time(&self) -> i64 {
        self.micro_time / 1000
    }

    pub fn micro_time(&self) -> i64 {
        self.micro_time
    }

    fn all_notes(&self) -> impl Iterator<Item = NoteId> {
        self.notes
            .iter()
            .chain(&self.hidden_notes)
            .flatten()
            .chain(&self.background_notes)
            .copied()
    }

    /// タイムラインとそのノートの時間を変更する
    pub fn set_micro_time(&mut self, notes: &mut Notes, micro_time: i64) {
        self.micro_time = micro_time;
        for note in self.all_notes() {
            notes[note].micro_time = micro_time;
        }
    }

    pub fn section(&self) -> f64 {
        self.section
    }

    /// タイムラインとそのノートの小節を変更する
    pub fn set_section(&mut self, notes: &mut Notes, section: f64) {
        self.section = section;
        for note in self.all_notes() {
            notes[note].section = section;
        }
    }

    pub fn lane_count(&self) -> usize {
        self.notes.len()
    }

    pub(super) fn set_lane_count(&mut self, lanes: usize) {
        self.notes.resize(lanes, None);
        self.hidden_notes.resize(lanes, None);
    }

    /// 総ノート数。`lntype` は種類が未指定のロングノートの種類
    pub fn total_notes(&self, notes: &Notes, lntype: i32) -> usize {
        self.notes
            .iter()
            .flatten()
            .filter(|&&id| notes[id].is_normal() || notes[id].is_counted_long_note(lntype))
            .count()
    }

    /// タイムライン上にノートがあるかどうか
    pub fn has_notes(&self) -> bool {
        self.notes.iter().any(Option::is_some)
    }

    pub fn note(&self, lane: usize) -> Option<NoteId> {
        self.notes[lane]
    }

    /// 各レーンのノート
    pub fn lane_notes(&self) -> &[Option<NoteId>] {
        &self.notes
    }

    fn place(&self, notes: &mut Notes, note: NoteId) {
        notes[note].section = self.section;
        notes[note].micro_time = self.micro_time;
    }

    pub fn set_note(&mut self, notes: &mut Notes, lane: usize, note: Option<NoteId>) {
        self.notes[lane] = note;
        if let Some(note) = note {
            self.place(notes, note);
        }
    }

    pub fn has_hidden_notes(&self) -> bool {
        self.hidden_notes.iter().any(Option::is_some)
    }

    pub fn hidden_note(&self, lane: usize) -> Option<NoteId> {
        self.hidden_notes[lane]
    }

    pub fn set_hidden_note(&mut self, notes: &mut Notes, lane: usize, note: Option<NoteId>) {
        self.hidden_notes[lane] = note;
        if let Some(note) = note {
            self.place(notes, note);
        }
    }

    pub fn background_notes(&self) -> &[NoteId] {
        &self.background_notes
    }

    pub fn add_background_note(&mut self, notes: &mut Notes, note: NoteId) {
        self.place(notes, note);
        self.background_notes.push(note);
    }

    pub fn remove_background_note(&mut self, note: NoteId) {
        if let Some(index) = self.background_notes.iter().position(|&n| n == note) {
            self.background_notes.remove(index);
        }
    }

    pub fn stop(&self) -> i32 {
        self.milli_stop() as i32
    }

    pub fn milli_stop(&self) -> i64 {
        self.micro_stop / 1000
    }

    /// SPEED がこのタイムラインで定義されているかどうか
    pub fn has_speed_object(&self) -> bool {
        self.speed_object
    }

    pub fn set_speed_object(&mut self, speed: f64) {
        self.speed = speed;
        self.speed_object = true;
    }
}

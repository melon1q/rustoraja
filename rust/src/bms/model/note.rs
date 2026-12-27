use std::ops::{Index, IndexMut};

/// [`Notes`] 内のノートの番号
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoteId(u32);

/// ノート
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub kind: NoteKind,
    /// ノートが配置されている小節
    pub section: f64,
    /// ノートが配置されている時間(us)
    pub micro_time: i64,
    /// アサインされている音源の番号。ない場合は負の値
    pub wav: i32,
    /// 音源の開始時間(us)
    pub micro_start_time: i64,
    /// 音源を鳴らす長さ(us)。0 の場合は最後まで鳴らす
    pub micro_duration: i64,
    /// ノートの状態
    pub state: i32,
    /// ノートの演奏時間(us)
    pub micro_play_time: i64,
    /// 同時演奏されるノート
    pub layered_notes: Vec<NoteId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteKind {
    /// 通常ノート
    Normal,
    /// ロングノート
    Long(LongNote),
    /// 地雷ノート
    Mine { damage: f64 },
}

/// ロングノートの始点または終点
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LongNote {
    /// ロングノート終端かどうか
    pub end: bool,
    /// ペアになっているロングノート
    pub pair: Option<NoteId>,
    /// ロングノートの種類
    pub note_type: LongNoteType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LongNoteType {
    /// 未指定
    #[default]
    Undefined,
    LongNote,
    ChargeNote,
    HellChargeNote,
}

impl LongNoteType {
    pub const ALL: [Self; 4] = [
        Self::Undefined,
        Self::LongNote,
        Self::ChargeNote,
        Self::HellChargeNote,
    ];

    pub fn of(value: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(value).ok()?).copied()
    }
}

impl Note {
    fn new(kind: NoteKind, wav: i32, micro_start_time: i64, micro_duration: i64) -> Self {
        Self {
            kind,
            section: 0.0,
            micro_time: 0,
            wav,
            micro_start_time,
            micro_duration,
            state: 0,
            micro_play_time: 0,
            layered_notes: Vec::new(),
        }
    }

    pub fn normal(wav: i32) -> Self {
        Self::normal_with_range(wav, 0, 0)
    }

    pub fn normal_with_range(wav: i32, micro_start_time: i64, micro_duration: i64) -> Self {
        Self::new(NoteKind::Normal, wav, micro_start_time, micro_duration)
    }

    pub fn long(wav: i32) -> Self {
        Self::long_with_range(wav, 0, 0)
    }

    pub fn long_with_range(wav: i32, micro_start_time: i64, micro_duration: i64) -> Self {
        let kind = NoteKind::Long(LongNote::default());
        Self::new(kind, wav, micro_start_time, micro_duration)
    }

    pub fn mine(wav: i32, damage: f64) -> Self {
        Self::new(NoteKind::Mine { damage }, wav, 0, 0)
    }

    pub fn is_normal(&self) -> bool {
        matches!(self.kind, NoteKind::Normal)
    }

    pub fn is_long(&self) -> bool {
        matches!(self.kind, NoteKind::Long(_))
    }

    pub fn is_mine(&self) -> bool {
        matches!(self.kind, NoteKind::Mine { .. })
    }

    /// 地雷ノートなら、踏んだ時のダメージ
    pub fn mine_damage(&self) -> Option<f64> {
        match self.kind {
            NoteKind::Mine { damage } => Some(damage),
            _ => None,
        }
    }

    pub fn long_note(&self) -> Option<&LongNote> {
        match &self.kind {
            NoteKind::Long(long) => Some(long),
            _ => None,
        }
    }

    pub fn long_note_mut(&mut self) -> Option<&mut LongNote> {
        match &mut self.kind {
            NoteKind::Long(long) => Some(long),
            _ => None,
        }
    }

    /// ロングノートの場合はペアになっているノート
    pub fn pair(&self) -> Option<NoteId> {
        self.long_note()?.pair
    }

    /// ロングノート終端かどうか
    pub fn is_long_end(&self) -> bool {
        self.long_note().is_some_and(|long| long.end)
    }

    /// 総ノート数に含まれるかどうか。`lntype` は種類が未指定のロングノートの種類
    pub fn is_counted(&self, lntype: i32) -> bool {
        self.is_normal() || self.is_counted_long_note(lntype)
    }

    /// ロングノートを未指定の場合の種類 `lntype` で数えた時、このノートがノート数に含まれるかどうか
    pub(super) fn is_counted_long_note(&self, lntype: i32) -> bool {
        self.long_note().is_some_and(|long| {
            !long.end
                || match long.note_type {
                    LongNoteType::Undefined => lntype != 0,
                    LongNoteType::LongNote => false,
                    LongNoteType::ChargeNote | LongNoteType::HellChargeNote => true,
                }
        })
    }

    pub fn time(&self) -> i32 {
        self.milli_time() as i32
    }

    pub fn milli_time(&self) -> i64 {
        self.micro_time / 1000
    }

    pub fn milli_start_time(&self) -> i64 {
        self.micro_start_time / 1000
    }

    pub fn milli_duration(&self) -> i64 {
        self.micro_duration / 1000
    }

    pub fn play_time(&self) -> i32 {
        self.milli_play_time() as i32
    }

    pub fn milli_play_time(&self) -> i64 {
        self.micro_play_time / 1000
    }

    /// 演奏時間を ms で設定する
    pub fn set_play_time(&mut self, millis: i32) {
        self.micro_play_time = millis.wrapping_mul(1000).into();
    }
}

/// 譜面に含まれるすべてのノート。Java の `Note` の参照は [`NoteId`] に対応する
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notes(Vec<Note>);

impl Notes {
    /// ノートを追加する。譜面に配置するには [`TimeLine`](super::TimeLine) に設定する
    pub fn add(&mut self, note: Note) -> NoteId {
        self.0.push(note);
        NoteId((self.0.len() - 1) as u32)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Note> {
        self.0.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Note> {
        self.0.iter_mut()
    }

    /// 2つのロングノートをペアにする。小節が後のものが終端になる
    ///
    /// # Panics
    /// どちらかがロングノートでない場合
    pub fn set_pair(&mut self, note: NoteId, pair: NoteId) {
        let pair_is_end = self[pair].section > self[note].section;
        let long = |notes: &Self, id: NoteId| *notes[id].long_note().expect("a long note");
        let (own_type, pair_type) = (long(self, note).note_type, long(self, pair).note_type);
        let note_type = match own_type {
            LongNoteType::Undefined => pair_type,
            own_type => own_type,
        };
        self[note].kind = NoteKind::Long(LongNote {
            end: !pair_is_end,
            pair: Some(pair),
            note_type,
        });
        self[pair].kind = NoteKind::Long(LongNote {
            end: pair_is_end,
            pair: Some(note),
            note_type,
        });
    }

    /// `layered` を `note` と同時に演奏されるノートに追加する
    pub fn add_layered_note(&mut self, note: NoteId, layered: NoteId) {
        let (section, micro_time) = (self[note].section, self[note].micro_time);
        self[layered].section = section;
        self[layered].micro_time = micro_time;
        self[note].layered_notes.push(layered);
    }

    /// ノートを複製する。ロングノートの場合はペアも複製する
    pub fn duplicate(&mut self, note: NoteId) -> NoteId {
        let copy = self.add(self[note].clone());
        if let Some(pair) = self[note].pair() {
            let pair = self.add(self[pair].clone());
            self.set_pair(copy, pair);
        }
        copy
    }
}

impl Index<NoteId> for Notes {
    type Output = Note;

    fn index(&self, id: NoteId) -> &Note {
        &self.0[id.0 as usize]
    }
}

impl IndexMut<NoteId> for Notes {
    fn index_mut(&mut self, id: NoteId) -> &mut Note {
        &mut self.0[id.0 as usize]
    }
}

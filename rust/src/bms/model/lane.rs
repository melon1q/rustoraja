use super::{BmsModel, NoteId};

/// レーンのノートを時間順に取り出すためのカーソル
#[derive(Debug, Clone)]
pub struct Lane {
    notes: Cursor,
    hiddens: Cursor,
}

#[derive(Debug, Clone, Default)]
struct Cursor {
    /// ノートとその時間(ms)
    notes: Vec<(NoteId, i32)>,
    base: usize,
    seek: usize,
}

impl Cursor {
    fn next(&mut self) -> Option<NoteId> {
        let &(note, _) = self.notes.get(self.seek)?;
        self.seek += 1;
        Some(note)
    }

    fn mark(&mut self, time: i32) {
        while self.notes.get(self.base + 1).is_some_and(|n| n.1 < time) {
            self.base += 1;
        }
        while self.base > 0 && self.notes[self.base].1 > time {
            self.base -= 1;
        }
        self.seek = self.base;
    }
}

impl Lane {
    pub fn new(model: &BmsModel, lane: usize) -> Self {
        let cursor = |note: &dyn Fn(usize) -> Option<NoteId>| Cursor {
            notes: (0..model.timelines.len())
                .filter_map(note)
                .map(|id| (id, model.notes[id].time()))
                .collect(),
            ..Cursor::default()
        };
        Self {
            notes: cursor(&|index| model.timelines[index].note(lane)),
            hiddens: cursor(&|index| model.timelines[index].hidden_note(lane)),
        }
    }

    pub fn notes(&self) -> impl ExactSizeIterator<Item = NoteId> {
        self.notes.notes.iter().map(|&(note, _)| note)
    }

    /// 時間順で `index` 番目のノート
    pub fn note(&self, index: usize) -> Option<NoteId> {
        self.notes.notes.get(index).map(|&(note, _)| note)
    }

    pub fn hiddens(&self) -> impl ExactSizeIterator<Item = NoteId> {
        self.hiddens.notes.iter().map(|&(note, _)| note)
    }

    /// 次のノート
    pub fn next_note(&mut self) -> Option<NoteId> {
        self.notes.next()
    }

    /// 次の不可視ノート
    pub fn next_hidden(&mut self) -> Option<NoteId> {
        self.hiddens.next()
    }

    /// 最後に [`mark`](Self::mark) した位置に戻る
    pub fn reset(&mut self) {
        self.notes.seek = self.notes.base;
        self.hiddens.seek = self.hiddens.base;
    }

    /// `time` (ms) の直前のノートに移動する
    pub fn mark(&mut self, time: i32) {
        self.notes.mark(time);
        self.hiddens.mark(time);
    }
}

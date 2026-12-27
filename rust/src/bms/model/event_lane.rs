use super::BmsModel;

/// 小節線、BPM 変化、ストップを時間順に取り出すためのカーソル。値はタイムラインの番号
#[derive(Debug, Clone)]
pub struct EventLane {
    sections: Cursor,
    bpms: Cursor,
    stops: Cursor,
}

#[derive(Debug, Clone, Default)]
struct Cursor {
    /// タイムラインの番号とその時間(ms)
    timelines: Vec<(usize, i32)>,
    base: usize,
    seek: usize,
}

impl Cursor {
    fn next(&mut self) -> Option<usize> {
        let &(timeline, _) = self.timelines.get(self.seek)?;
        self.seek += 1;
        Some(timeline)
    }

    fn mark(&mut self, time: i32) {
        while self
            .timelines
            .get(self.base + 1)
            .is_some_and(|t| t.1 > time)
        {
            self.base += 1;
        }
        while self.base > 0 && self.timelines[self.base].1 < time {
            self.base -= 1;
        }
        self.seek = self.base;
    }

    fn indices(&self) -> impl ExactSizeIterator<Item = usize> {
        self.timelines.iter().map(|&(index, _)| index)
    }
}

impl EventLane {
    pub fn new(model: &BmsModel) -> Self {
        let cursor = |is_event: &dyn Fn(usize) -> bool| Cursor {
            timelines: (0..model.timelines.len())
                .filter(|&index| is_event(index))
                .map(|index| (index, model.timelines[index].time()))
                .collect(),
            ..Cursor::default()
        };
        Self {
            sections: cursor(&|index| model.timelines[index].section_line),
            bpms: cursor(&|index| {
                let previous = index
                    .checked_sub(1)
                    .map_or(model.bpm, |previous| model.timelines[previous].bpm);
                model.timelines[index].bpm != previous
            }),
            stops: cursor(&|index| model.timelines[index].stop() != 0),
        }
    }

    pub fn sections(&self) -> impl ExactSizeIterator<Item = usize> {
        self.sections.indices()
    }

    pub fn bpm_changes(&self) -> impl ExactSizeIterator<Item = usize> {
        self.bpms.indices()
    }

    pub fn stops(&self) -> impl ExactSizeIterator<Item = usize> {
        self.stops.indices()
    }

    pub fn next_section(&mut self) -> Option<usize> {
        self.sections.next()
    }

    pub fn next_bpm(&mut self) -> Option<usize> {
        self.bpms.next()
    }

    pub fn next_stop(&mut self) -> Option<usize> {
        self.stops.next()
    }

    /// 最後に [`mark`](Self::mark) した位置に戻る
    pub fn reset(&mut self) {
        for cursor in [&mut self.sections, &mut self.bpms, &mut self.stops] {
            cursor.seek = cursor.base;
        }
    }

    /// カーソルの開始位置を `time` (ms) で決める
    pub fn mark(&mut self, time: i32) {
        for cursor in [&mut self.sections, &mut self.bpms, &mut self.stops] {
            cursor.mark(time);
        }
    }
}

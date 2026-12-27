use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::{error::Error, fmt};

/// Length of one frame of the engine.
pub const FRAME_US: i64 = 1_000;

/// Object kinds on the note lanes, in the order they are judged at equal positions.
pub const END: i32 = 0;
pub const HEAD: i32 = 1;
pub const NOTE: i32 = 2;
pub const HIDDEN: i32 = 3;
pub const MINE: i32 = 4;

/// Channels past the note lanes. On `BPM` the value is the new BPM. On `STOP` it is a number of
/// measures, or of milliseconds when the kind is 1.
pub const BGM: usize = 72;
pub const BGA: usize = 73;
pub const BPM: usize = 74;
pub const STOP: usize = 75;

const LANES: usize = 8;
const SCRATCH: usize = LANES - 1;
const KEYS: usize = 9;
const LANE_TIME_LIMIT_MS: f64 = 144.0;
const MAX_GAUGE: i32 = 512;

#[derive(Debug, Clone, PartialEq)]
pub struct ChartObject {
    /// In measures, whatever their lengths
    pub position: f64,
    /// 0-7 for notes, or one of the channels
    pub lane: usize,
    pub kind: i32,
    pub value: f64,
    /// Index in the slice given to [`AngolmoisEngine::new`], to find the note behind the object.
    /// (The Java object holds the `Note` itself.)
    pub source: usize,
    consumed: bool,
}

impl ChartObject {
    pub fn new(position: f64, lane: usize, kind: i32, value: f64) -> Self {
        Self {
            position,
            lane,
            kind,
            value,
            source: 0,
            consumed: false,
        }
    }

    fn is_note(&self) -> bool {
        self.lane < BGM
    }

    fn is_scoring(&self) -> bool {
        self.is_note() && matches!(self.kind, HEAD | NOTE)
    }
}

/// Receives what happens during [`AngolmoisEngine::advance`]. `()` ignores everything.
pub trait Listener {
    fn judge(&mut self, _judgement: Judgement) {}
    fn release(&mut self, _object: &ChartObject) {}
    fn sound(&mut self, _object: &ChartObject) {}
}

impl Listener for () {}

#[derive(Debug, Clone, Copy)]
pub struct Judgement<'a> {
    pub object: &'a ChartObject,
    /// From 0 (miss) to 4 (cool)
    pub grade: usize,
    /// Distance to the object, scaled by the judge rank. Positive is early.
    pub signed_ms: f64,
    pub frame_us: i64,
    pub vanish: bool,
    /// Score including this judgement
    pub score: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AngolmoisError {
    /// The input belongs to a frame that has already been processed.
    LateInput,
    /// A long note head without an end was released.
    UnpairedLongNote,
}

impl fmt::Display for AngolmoisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LateInput => "Late Angolmois input",
            Self::UnpairedLongNote => "Unpaired Angolmois LN",
        })
    }
}

impl Error for AngolmoisError {}

/// Ordered by frame, then by arrival.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Input {
    frame_us: i64,
    order: u64,
    key: usize,
    down: bool,
}

/// C Angolmois 2.0 alpha 3 (625f843), with SDL polls replaced by fixed 1 ms frames.
pub struct AngolmoisEngine {
    objects: Vec<ChartObject>,
    lengths: Vec<f64>,
    /// Scales distances by the judge rank
    factor: f64,
    notes: i32,
    progress_maxima: Vec<i32>,
    origin_delay_us: i64,

    pending: BinaryHeap<Reverse<Input>>,
    input_order: u64,
    keys: [bool; KEYS],
    /// Number of keys held on each lane
    held: [i32; LANES],
    /// The object after the head of the long note being held
    through: [Option<usize>; LANES],

    /// The first object that has not crossed the judge line
    current: usize,
    /// The first object that can still be judged
    check: usize,
    start_ms: i32,
    stop_ms: i32,
    bpm: f64,
    base: f64,
    base_length: f64,
    line: f64,

    next_frame_us: i64,
    processed_us: i64,
    counts: [i32; 12],
    score: i32,
    gauge: i32,
    combo: i32,
    max_combo: i32,
    passed: i32,
    failed: bool,
}

impl AngolmoisEngine {
    pub const JUDGE_AREA: [i32; 10] = [-14, 14, -47, 47, -83, 83, -143, 143, -143, 143];

    pub fn new(
        source: &[ChartObject],
        initial_bpm: f64,
        measure_lengths: &[f64],
        rank: i32,
    ) -> Self {
        let mut objects: Vec<_> = source
            .iter()
            .enumerate()
            .map(|(source, object)| ChartObject {
                source,
                ..ChartObject::new(object.position, object.lane, object.kind, object.value)
            })
            .collect();
        objects.sort_by(|a, b| {
            let position = a.position.total_cmp(&b.position);
            position.then(a.kind.cmp(&b.kind))
        });
        let notes = objects.iter().filter(|o| o.is_scoring()).count() as i32;
        let mut progress_maxima = vec![0];
        let mut maximum = 0;
        for i in 0..notes {
            maximum += (300.0 * (1.0 + f64::from(i) / f64::from(notes))) as i32;
            progress_maxima.push(maximum);
        }
        // C inserts a leading measure only when a scoring note occurs before measure 1.
        let leading_measure = objects.iter().any(|o| o.is_scoring() && o.position < 1.0);
        let base = if leading_measure { -1.0 } else { 0.0 };
        let origin_delay_us = if leading_measure {
            (240_000_000.0 / initial_bpm) as i64
        } else {
            0
        };
        let mut engine = Self {
            objects,
            lengths: measure_lengths.to_vec(),
            factor: 1.5 - f64::from(rank.min(5)) * 0.25,
            notes,
            progress_maxima,
            origin_delay_us,
            pending: BinaryHeap::new(),
            input_order: 0,
            keys: [false; KEYS],
            held: [0; LANES],
            through: [None; LANES],
            current: 0,
            check: 0,
            start_ms: 0,
            stop_ms: 0,
            bpm: initial_bpm,
            base,
            base_length: 1.0,
            line: 0.0,
            next_frame_us: 0,
            processed_us: 0,
            counts: [0; 12],
            score: 0,
            gauge: 256,
            combo: 0,
            max_combo: 0,
            passed: 0,
            failed: false,
        };
        engine.base_length = engine.length(base);
        engine
    }

    /// Queues an input. Keys past the scratch keys are ignored.
    pub fn offer(&mut self, key: usize, down: bool, us: i64) -> Result<(), AngolmoisError> {
        if key >= KEYS {
            return Ok(());
        }
        let frame_us = ((us + FRAME_US - 1) / FRAME_US * FRAME_US).max(0);
        let order = self.input_order;
        self.input_order += 1;
        if frame_us < self.next_frame_us {
            return Err(AngolmoisError::LateInput);
        }
        self.pending.push(Reverse(Input {
            frame_us,
            order,
            key,
            down,
        }));
        Ok(())
    }

    /// Runs the frames before `now_us`.
    ///
    /// The caller supplies a complete input prefix strictly before `now_us`. Frame N remains open
    /// until `now_us > N` so equal-time events in another batch are included.
    pub fn advance(
        &mut self,
        now_us: i64,
        listener: &mut dyn Listener,
    ) -> Result<(), AngolmoisError> {
        while !self.failed && self.next_frame_us < now_us {
            self.frame((self.next_frame_us / FRAME_US) as i32, listener)?;
            self.processed_us = self.next_frame_us;
            self.next_frame_us += FRAME_US;
        }
        Ok(())
    }

    /// Whether every note has been judged and no long note is held.
    pub fn is_settled(&self) -> bool {
        self.passed == self.notes && self.through.iter().all(Option::is_none)
    }

    /// Sorted by position
    pub fn objects(&self) -> &[ChartObject] {
        &self.objects
    }

    /// Number of scoring notes
    pub fn notes(&self) -> i32 {
        self.notes
    }

    pub fn max_score(&self) -> i32 {
        self.progress_maxima[self.progress_maxima.len() - 1]
    }

    /// The highest score after each number of notes, from 0
    pub fn progress_maxima(&self) -> &[i32] {
        &self.progress_maxima
    }

    /// How much later than its position in the chart the first measure starts
    pub fn origin_delay_us(&self) -> i64 {
        self.origin_delay_us
    }

    /// Time of the last frame that was run
    pub fn processed_us(&self) -> i64 {
        self.processed_us
    }

    pub fn next_frame_us(&self) -> i64 {
        self.next_frame_us
    }

    /// Early and late counts of each grade, from the best to the worst. The last pair is unused.
    pub fn counts(&self) -> &[i32; 12] {
        &self.counts
    }

    pub fn score(&self) -> i32 {
        self.score
    }

    /// Up to 512. It can be negative.
    pub fn gauge(&self) -> i32 {
        self.gauge
    }

    pub fn combo(&self) -> i32 {
        self.combo
    }

    pub fn max_combo(&self) -> i32 {
        self.max_combo
    }

    /// Number of scoring notes that have been judged
    pub fn passed(&self) -> i32 {
        self.passed
    }

    /// Whether an instant death mine has ended the play
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    /// Length of the measure at a position
    fn length(&self, position: f64) -> f64 {
        if position < 0.0 || position >= self.lengths.len() as f64 {
            1.0
        } else {
            self.lengths[position as usize]
        }
    }

    fn milliseconds(&self, measures: f64) -> f64 {
        measures * 240_000.0 / self.bpm
    }

    /// Moves the origin of the clock to a position without changing the time that has passed.
    fn rebase(&mut self, position: f64) {
        let elapsed = (self.milliseconds(position - self.base) * self.base_length) as i32;
        self.start_ms = self.start_ms.wrapping_add(elapsed);
        self.base = position;
    }

    fn frame(&mut self, now: i32, listener: &mut dyn Listener) -> Result<(), AngolmoisError> {
        self.line = self.position_at(now);
        let measure = if self.line < 0.0 {
            -1 - -self.line as i32
        } else {
            self.line as i32
        };
        let length = self.length(f64::from(measure));
        if self.base_length != length {
            self.rebase(f64::from(measure));
            self.base_length = length;
        }
        let previous = self.current;
        self.cross_line(now);
        self.judge_missed(listener);
        while let Some(&Reverse(input)) = self.pending.peek()
            && input.frame_us <= self.next_frame_us
        {
            self.pending.pop();
            self.input(input, listener)?;
        }
        self.hit_mines(previous, listener);
        if !self.failed {
            self.gauge = self.gauge.min(MAX_GAUGE);
        }
        Ok(())
    }

    fn position_at(&mut self, now: i32) -> f64 {
        if now < self.stop_ms {
            return self.base;
        }
        if self.stop_ms != 0 {
            self.start_ms = self.stop_ms;
            self.stop_ms = 0;
        }
        let elapsed = f64::from(now.wrapping_sub(self.start_ms));
        self.base + elapsed * self.bpm / 240_000.0 / self.base_length
    }

    /// Passes the objects before the judge line and applies the BPM changes and stops among them.
    fn cross_line(&mut self, now: i32) {
        while let Some(object) = self.objects.get(self.current)
            && object.position < self.line
        {
            let (position, kind, value) = (object.position, object.kind, object.value);
            match object.lane {
                BPM => {
                    self.rebase(position);
                    self.bpm = value;
                }
                STOP => {
                    let duration = if kind == 1 {
                        value
                    } else {
                        self.milliseconds(value)
                    };
                    self.stop_ms = self.stop_ms.max(now).wrapping_add(duration as i32);
                    self.base = position;
                }
                _ => {}
            }
            self.current += 1;
        }
    }

    /// Misses the notes that are too far behind the judge line.
    fn judge_missed(&mut self, listener: &mut dyn Listener) {
        while self.check < self.current {
            let index = self.check;
            let object = &self.objects[index];
            let (lane, kind) = (object.lane, object.kind);
            let gap = self.milliseconds(self.line - object.position)
                * self.length(object.position)
                * self.factor;
            if gap < LANE_TIME_LIMIT_MS {
                break;
            }
            self.check += 1;
            let is_end = kind == END;
            if !object.is_note()
                || object.consumed
                || kind >= HIDDEN
                || (is_end && self.through[lane].is_none())
            {
                continue;
            }
            self.grade(0, 0, 0, false);
            self.notify(listener, index, 0, -gap, !is_end);
            if !is_end {
                self.passed += 1;
            }
            self.through[lane] = None;
        }
    }

    /// Applies the mines that crossed the judge line in this frame on held lanes.
    fn hit_mines(&mut self, previous: usize, listener: &mut dyn Listener) {
        for index in previous..self.current {
            let object = &self.objects[index];
            let (lane, value) = (object.lane, object.value);
            if !object.is_note() || object.kind != MINE || self.held[lane] == 0 {
                continue;
            }
            self.through[lane] = None;
            if value < 0.0 {
                self.gauge = 0;
                self.failed = true;
                return;
            }
            self.grade(0, 0, value as i32, false);
            self.notify(listener, index, 0, -1.0, false);
        }
    }

    fn input(&mut self, input: Input, listener: &mut dyn Listener) -> Result<(), AngolmoisError> {
        if self.keys[input.key] == input.down {
            return Ok(());
        }
        self.keys[input.key] = input.down;
        // SDL's keyboard mappings count multiple physical keys per lane. Both scratch keys share a lane.
        let lane = input.key.min(SCRATCH);
        if input.down {
            self.held[lane] += 1;
            if self.held[lane] == 1 {
                self.press(lane, listener);
            }
        } else {
            self.held[lane] -= 1;
            if self.held[lane] == 0
                && let Some(after_head) = self.through[lane].take()
            {
                self.release(lane, after_head, listener)?;
            }
        }
        Ok(())
    }

    /// Releases the long note whose head is just before `after_head`.
    fn release(
        &mut self,
        lane: usize,
        after_head: usize,
        listener: &mut dyn Listener,
    ) -> Result<(), AngolmoisError> {
        let end = self.objects[after_head..]
            .iter()
            .position(|o| o.lane == lane && o.kind == END)
            .map(|index| after_head + index)
            .ok_or(AngolmoisError::UnpairedLongNote)?;
        let gap = self.scaled_distance(end);
        if gap.abs() < LANE_TIME_LIMIT_MS {
            self.objects[end].consumed = true;
        } else {
            self.grade(0, 0, 0, gap >= 0.0);
            self.notify(listener, end, 0, gap, false);
        }
        listener.release(&self.objects[end]);
        Ok(())
    }

    fn press(&mut self, lane: usize, listener: &mut dyn Listener) {
        if let Some(nearest) = self.nearest(lane, HIDDEN) {
            listener.sound(&self.objects[nearest]);
        }
        let Some(index) = self.nearest(lane, NOTE) else {
            return;
        };
        let object = &self.objects[index];
        let kind = object.kind;
        if index < self.check || object.consumed || kind == END {
            return;
        }
        let signed = self.scaled_distance(index);
        let gap = signed.abs();
        if gap >= LANE_TIME_LIMIT_MS {
            return;
        }
        if kind == HEAD {
            self.through[lane] = Some(index + 1);
        }
        self.objects[index].consumed = true;
        self.passed += 1;
        let grade = 1 + [14.4, 48.0, 84.0]
            .iter()
            .filter(|&&limit| gap < limit)
            .count();
        let points = ((1.0 - gap / LANE_TIME_LIMIT_MS) * 300.0) as i32;
        self.grade(grade, points, 0, signed >= 0.0);
        self.notify(listener, index, grade, signed, true);
    }

    /// The object of the lane nearest to the judge line, among the kinds up to `last_kind`.
    fn nearest(&self, lane: usize, last_kind: i32) -> Option<usize> {
        let matches = |o: &ChartObject| o.lane == lane && o.kind <= last_kind;
        let (behind, ahead) = self.objects.split_at(self.current);
        let past = behind.iter().rposition(matches);
        let Some(future) = ahead.iter().position(matches).map(|i| self.current + i) else {
            return past;
        };
        let past_distance = past.map_or(f64::MAX, |past| self.line - self.objects[past].position);
        if past_distance > self.objects[future].position - self.line {
            Some(future)
        } else {
            past
        }
    }

    /// Distance from the judge line in milliseconds, scaled by the judge rank
    fn scaled_distance(&self, index: usize) -> f64 {
        self.milliseconds(self.objects[index].position - self.line)
            * self.length(self.line)
            * self.factor
    }

    fn grade(&mut self, grade: usize, points: i32, damage: i32, early: bool) {
        self.counts[(4 - grade) * 2 + usize::from(!early)] += 1;
        // Without scoring notes only mines get here, and they give no points.
        self.score += points + points * self.combo / self.notes.max(1);
        match grade {
            0 => {
                self.combo = 0;
                self.gauge -= if damage != 0 { damage } else { 30 };
            }
            1 => {
                self.combo = 0;
                self.gauge -= 15;
            }
            2 => {}
            _ => {
                self.combo += 1;
                self.gauge += if grade < 4 { 2 } else { 3 } + self.combo.min(100) / 50;
            }
        }
        self.max_combo = self.max_combo.max(self.combo);
    }

    fn notify(
        &self,
        listener: &mut dyn Listener,
        index: usize,
        grade: usize,
        signed_ms: f64,
        vanish: bool,
    ) {
        listener.judge(Judgement {
            object: &self.objects[index],
            grade,
            signed_ms,
            frame_us: self.next_frame_us,
            vanish,
            score: self.score,
        });
    }
}

/// The parts of `AngolmoisComparisonTest.java` that only need the engine. The comparison with the
/// C code is in `tests/angolmois_reference.rs`.
#[cfg(test)]
mod tests {
    use super::*;

    fn note(position: f64, lane: usize) -> ChartObject {
        ChartObject::new(position, lane, NOTE, 0.0)
    }

    #[test]
    fn callback_cadence_does_not_change_the_result() {
        let objects = [
            note(1.0, 0),
            note(1.125, 1),
            ChartObject::new(1.2, STOP, 0, 0.125),
            note(1.5, 2),
        ];
        let edges = [
            (2_000_000, 0, true),
            (2_000_001, 0, false),
            (2_249_001, 1, true),
            (2_249_999, 1, false),
            (3_200_000, 2, true),
        ];
        let end = 4_000_001;
        let run = |callback: i64| {
            let mut engine = AngolmoisEngine::new(&objects, 120.0, &[1.0, 1.0], 2);
            let mut edges = edges.iter().peekable();
            let mut now = callback;
            while now < end {
                while let Some(&(us, key, down)) = edges.next_if(|edge| edge.0 <= now) {
                    engine.offer(key, down, us).unwrap();
                }
                engine.advance(now, &mut ()).unwrap();
                now += callback;
            }
            for &(us, key, down) in edges {
                engine.offer(key, down, us).unwrap();
            }
            engine.advance(end, &mut ()).unwrap();
            (engine.score, engine.gauge, engine.counts)
        };
        let expected = run(end);
        assert!(expected.0 > 0);
        for callback in [1, 999, 1000, 17_003, 500_000] {
            assert_eq!(run(callback), expected, "{callback}");
        }
    }

    #[test]
    fn rejects_input_for_a_processed_frame() {
        let mut engine = AngolmoisEngine::new(&[note(1.0, 0)], 120.0, &[], 2);
        engine.advance(5_001, &mut ()).unwrap();
        assert_eq!(engine.offer(0, true, 5_000), Err(AngolmoisError::LateInput));
        assert_eq!(engine.offer(0, true, 5_001), Ok(()));
    }

    #[test]
    fn unpaired_long_note_is_an_error() {
        let head = ChartObject::new(1.0, 0, HEAD, 0.0);
        let mut engine = AngolmoisEngine::new(&[head], 120.0, &[], 2);
        engine.offer(0, true, 2_000_000).unwrap();
        engine.offer(0, false, 2_100_000).unwrap();
        let result = engine.advance(3_000_000, &mut ());
        assert_eq!(result, Err(AngolmoisError::UnpairedLongNote));
    }

    #[test]
    fn chart_with_only_mines_can_be_hit() {
        let mine = ChartObject::new(1.0, 0, MINE, 30.0);
        let mut engine = AngolmoisEngine::new(&[mine], 120.0, &[], 2);
        engine.offer(0, true, 0).unwrap();
        engine.advance(3_000_000, &mut ()).unwrap();
        assert_eq!((engine.score(), engine.gauge()), (0, 226));
        assert!(engine.is_settled());
    }
}

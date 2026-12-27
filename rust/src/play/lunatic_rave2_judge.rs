//! The experimental LunaticRave2 judgment engine for eligible single-song play.
//!
//! It advances in chart milliseconds as LR2 polls: each millisecond visits the lanes in a fixed order,
//! and a lane settles at most one note per visit. Milliseconds in which nothing is due are skipped.

use super::LunaticRave2Rules;
use super::judge_manager::{
    JudgeContext, JudgeCore, JudgeSettings, Judged, PlayEnd, unqueued_keys,
};
use crate::PlayerConfig;
use crate::bms::model::{BmsModel, NoteId};
use crate::input::{KeyEvent, KeyStates};

#[derive(Debug, Clone)]
struct Lr2Lane {
    notes: Vec<NoteId>,
    /// Times of the notes as LR2 judges them, by index.
    note_times: Vec<i64>,
    /// Index of the note to judge next
    next: usize,
    /// Time of the end of the long note being held
    processing_end_us: i64,
    /// Bits of the keys held: 1 for the first key of the lane, 2 for the other
    held: u8,
    last_sound: Option<NoteId>,
}

#[derive(Debug, Clone)]
pub(super) struct LunaticRave2Judge {
    lanes: Vec<Lr2Lane>,
    /// Lanes in the order LR2 visits them
    poll_order: Vec<usize>,
    rules: LunaticRave2Rules,
    processed_ms: i64,
    failed: bool,
    /// Only latch a terminal failure when auto shift cannot keep the song running.
    stops_on_failure: bool,
}

/// An input and the millisecond in which it is judged
#[derive(Debug, Clone, Copy)]
struct TickEvent {
    tick: i64,
    event: KeyEvent,
    queued: bool,
}

impl Lr2Lane {
    /// Skips to the next note that can be pressed
    fn advance(&mut self, model: &BmsModel) {
        self.next += 1;
        while let Some(&id) = self.notes.get(self.next)
            && model.notes[id].is_long_end()
        {
            self.next += 1;
        }
    }

    fn next_note(&self) -> Option<(NoteId, i64)> {
        Some((*self.notes.get(self.next)?, self.note_times[self.next]))
    }
}

impl LunaticRave2Judge {
    pub fn new(core: &JudgeCore, settings: &JudgeSettings) -> Self {
        let chart = settings.chart.cloned();
        let chart = chart.unwrap_or_else(|| super::ChartParameters::from_bms(settings.model));
        let margin_us = settings.margin_time * 1000;
        let lanes = core.lanes.iter().map(|lane| {
            let notes: Vec<_> = lane.notes.notes().collect();
            let times = notes.iter().map(|&id| {
                let time = settings.model.notes[id].micro_time;
                chart.note_times.get(time, margin_us)
            });
            Lr2Lane {
                note_times: times.collect(),
                notes,
                next: 0,
                processing_end_us: 0,
                held: 0,
                last_sound: None,
            }
        });
        let mut poll_order: Vec<_> = (0..core.lanes.len()).collect();
        poll_order.sort_by_key(|&lane| core.lanes[lane].player * 10 + core.lanes[lane].offset);
        let auto_shift = settings.scoring_config.gauge_auto_shift;
        Self {
            lanes: lanes.collect(),
            poll_order,
            rules: LunaticRave2Rules::new(&chart, settings.model.total_notes()),
            processed_ms: -1,
            failed: false,
            stops_on_failure: auto_shift == PlayerConfig::GAUGEAUTOSHIFT_NONE,
        }
    }

    pub fn judge_area(&self) -> [[i32; 2]; 5] {
        self.rules.judge_area()
    }

    pub fn processed_through(&self, time: i64) -> i64 {
        if self.failed {
            self.processed_ms * 1000
        } else {
            time
        }
    }

    pub fn play_end(&self, play_ms: i64, end_ms: i64) -> PlayEnd {
        if self.failed {
            PlayEnd::Failed
        } else if play_ms > end_ms && self.processed_ms > end_ms {
            PlayEnd::Finished
        } else {
            PlayEnd::Playing
        }
    }

    pub fn process_input(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        input: &mut KeyStates,
    ) {
        let unqueued: Vec<_> = unqueued_keys(core, input).collect();
        self.process_batch(core, context, time, events, &unqueued, Some(input));
    }

    pub fn process_captured_input(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        legacy: &[KeyEvent],
    ) {
        self.process_batch(core, context, time, events, legacy, None);
    }

    fn process_batch(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        queued: &[KeyEvent],
        legacy: &[KeyEvent],
        mut input: Option<&mut KeyStates>,
    ) {
        if self.failed {
            return;
        }
        let now_ms = time / 1000;
        let queued = queued.iter().map(|event| (event, true));
        let legacy = legacy.iter().map(|event| (event, false));
        let mut events: Vec<_> = queued
            .chain(legacy)
            .filter(|(event, _)| core.lane_of(event.key).is_some())
            .map(|(&event, queued)| TickEvent {
                tick: now_ms.min(event.time / 1000),
                event,
                queued,
            })
            .collect();
        // Stable, to retain the FIFO order within each lane.
        events.sort_by_key(|event| event.tick);
        for group in events.chunk_by(|a, b| a.tick == b.tick) {
            let tick = group[0].tick;
            self.advance_through(core, context, tick - 1);
            if self.failed {
                return;
            }
            for i in 0..self.poll_order.len() {
                let lane = self.poll_order[i];
                let mut visited = false;
                for &TickEvent { event, queued, .. } in group {
                    if core.key_to_lane[event.key] != lane {
                        continue;
                    }
                    if let Some(input) = input.as_mut().filter(|_| queued) {
                        input.queue_mut().apply(event.key, event.pressed);
                    }
                    // A press, or the release of a held LN, uses up this visit to the lane.
                    let state = &core.lanes[lane];
                    let is_held = state.processing.is_some() && state.scratch.is_none();
                    visited |= event.pressed || is_held;
                    let judged = KeyEvent {
                        time: tick * 1000,
                        ..event
                    };
                    core.begin_key(judged);
                    self.process_event(core, context, lane, judged);
                    core.end_key(judged);
                    if let Some(input) = &mut input {
                        input.clear_queued_time(event);
                    }
                }
                if !visited {
                    self.settle_lane(core, context, lane, tick);
                }
            }
            self.complete_tick(context, tick);
        }
        self.advance_through(core, context, now_ms);
    }

    fn advance_through(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        through_ms: i64,
    ) {
        while !self.failed && self.processed_ms < through_ms {
            let next_due = (0..self.lanes.len())
                .filter_map(|lane| self.next_due(core, context.model, lane))
                .min();
            // Notes left over from an earlier visit are settled one millisecond at a time.
            let next_ms = next_due.unwrap_or(i64::MAX).max(self.processed_ms + 1);
            if next_ms > through_ms {
                self.processed_ms = through_ms;
                return;
            }
            for i in 0..self.poll_order.len() {
                self.settle_lane(core, context, self.poll_order[i], next_ms);
            }
            self.complete_tick(context, next_ms);
        }
    }

    /// The first millisecond in which something happens on the lane without another input
    fn next_due(&self, core: &JudgeCore, model: &BmsModel, lane: usize) -> Option<i64> {
        let state = &core.lanes[lane];
        let lane = &self.lanes[lane];
        if state.processing.is_some() {
            return Some(state.release_time.unwrap_or(lane.processing_end_us) / 1000 + 1);
        }
        let (id, note_us) = lane.next_note()?;
        let note = &model.notes[id];
        Some(if note.is_mine() {
            note_us / 1000 + 1
        } else {
            self.rules.miss_at_ms(note_us, note.is_long())
        })
    }

    fn complete_tick(&mut self, context: &JudgeContext, tick: i64) {
        self.failed = self.stops_on_failure && context.gauges[0].is_failed();
        self.processed_ms = self.processed_ms.max(tick);
    }

    fn process_event(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        event: KeyEvent,
    ) {
        let state = &mut core.lanes[lane];
        let direction = if event.key == state.keys[0] { 1 } else { 2 };
        let held = &mut self.lanes[lane].held;
        let was_held = *held & direction != 0;
        if event.pressed {
            *held |= direction;
        } else {
            *held &= !direction;
        }
        let is_released = was_held && *held == 0;
        let is_scratch = state.scratch.is_some();
        if is_scratch {
            // Both scratch directions feed one lane. Resolve a same-timestamp handoff before releasing the LN.
            if let Some(release_time) = state.release_time
                && release_time != event.time
            {
                self.release_long_note(core, context, lane, release_time / 1000, event.time);
            }
            let state = &mut core.lanes[lane];
            if event.pressed {
                state.release_time = None;
            } else if is_released && state.processing.is_some() {
                state.release_time = Some(event.time);
            }
        }
        let input_ms = event.time / 1000;
        if event.pressed {
            let was_processing = core.lanes[lane].processing.is_some();
            if was_processing && input_ms > self.lanes[lane].processing_end_us / 1000 {
                self.finish_long_note(core, context, lane, event.time, false);
            }
            if core.lanes[lane].processing.is_none()
                && (!was_processing || self.lanes[lane].next_note().is_some())
            {
                self.press(core, context, lane, input_ms, event.time);
            }
            context.output.lane_pressed(lane);
        } else if !is_scratch && core.lanes[lane].processing.is_some() {
            self.release_long_note(core, context, lane, input_ms, event.time);
        }
    }

    fn press(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        input_ms: i64,
        now_us: i64,
    ) {
        // After a BAD, LR2 judges the next note as a single note even when it is an LN.
        let mut chained = false;
        loop {
            let state = &mut self.lanes[lane];
            let Some((id, note_us)) = state.next_note() else {
                if !chained {
                    self.play_last_sound(context, lane);
                }
                return;
            };
            let early_ms = note_us / 1000 - input_ms;
            if chained && !LunaticRave2Rules::can_chain_bad(early_ms) {
                return;
            }
            let note = &context.model.notes[id];
            if note.is_mine() {
                if self.rules.is_mine_press(input_ms, note_us) {
                    self.hit_mine(core, context, lane, id);
                }
                return;
            }
            let long_note_end = note.pair().filter(|_| !chained);
            let is_long_note_head = !chained && note.is_long();
            if self.rules.is_late(input_ms, note_us, is_long_note_head) {
                state.advance(context.model);
                state.last_sound = Some(id);
                let judged = judged(now_us, 4, note_us - input_ms * 1000, true);
                core.judge(context, lane, id, judged);
                return;
            }
            let Some(judge) = self.rules.judge(early_ms) else {
                self.play_last_sound(context, lane);
                return;
            };
            let consumed = judge < 4;
            state.last_sound = Some(id);
            context.output.play_note(id);
            if let Some(end) = long_note_end.filter(|_| consumed) {
                let end_index = state.notes.iter().position(|&note| note == end);
                state.processing_end_us = end_index.map_or(note_us, |end| state.note_times[end]);
                let state = &mut core.lanes[lane];
                state.processing = Some(end);
                state.start_judge = judge;
                state.start_duration = early_ms * 1000;
                let hold_timer = state.hold_timer;
                core.set_laser(lane, 8);
                context.start_timer(hold_timer);
                return;
            }
            if consumed {
                state.advance(context.model);
            }
            let judged = judged(now_us, judge, early_ms * 1000, consumed);
            core.judge(context, lane, id, judged);
            if judge != 3 {
                return;
            }
            chained = true;
        }
    }

    fn play_last_sound(&self, context: &mut JudgeContext, lane: usize) {
        if let Some(note) = self.lanes[lane].last_sound {
            context.output.play_note(note);
        }
    }

    fn release_long_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        release_ms: i64,
        now_us: i64,
    ) {
        let end_ms = self.lanes[lane].processing_end_us / 1000;
        let is_early = self.rules.is_early_long_note_release(end_ms, release_ms);
        self.finish_long_note(core, context, lane, now_us, is_early);
    }

    fn finish_long_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        now_us: i64,
        early_release: bool,
    ) {
        let state = &mut core.lanes[lane];
        let end = state.processing.take();
        state.release_time = None;
        context.stop_timer(state.hold_timer);
        self.lanes[lane].advance(context.model);
        let Some(head) = end.and_then(|end| context.model.notes[end].pair()) else {
            return;
        };
        if early_release {
            context.output.stop_note(head);
        }
        let judge = if early_release { 3 } else { state.start_judge };
        let judged = judged(now_us, judge, state.start_duration, true);
        core.judge(context, lane, head, judged);
    }

    fn hit_mine(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        mine: NoteId,
    ) {
        self.lanes[lane].advance(context.model);
        let note = &mut context.model.notes[mine];
        note.state = 1;
        // One POOR without consuming a scorable note, breaking combo, or applying the empty-POOR gauge delta.
        core.score_mut().add_judge_count(5, true, 1);
        context.gauges[0].apply_mine(note.mine_damage().unwrap_or(0.0));
        context.output.play_note(mine);
    }

    /// Visits a lane without a new press: ends a held LN, or settles the first note if it is due.
    fn settle_lane(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        now_ms: i64,
    ) {
        let now_us = now_ms * 1000;
        let state = &core.lanes[lane];
        if state.processing.is_some() {
            if let Some(release_time) = state.release_time {
                self.release_long_note(core, context, lane, release_time / 1000, now_us);
            } else if now_ms > self.lanes[lane].processing_end_us / 1000 {
                self.finish_long_note(core, context, lane, now_us, false);
            }
            return;
        }
        let state = &mut self.lanes[lane];
        let Some((id, note_us)) = state.next_note() else {
            return;
        };
        let note = &context.model.notes[id];
        if note.is_mine() {
            if now_us <= note_us {
                return;
            }
            if state.held != 0 {
                self.hit_mine(core, context, lane, id);
            } else {
                state.advance(context.model);
            }
        } else if self.rules.is_late(now_ms, note_us, note.is_long()) {
            state.advance(context.model);
            state.last_sound = Some(id);
            let judged = judged(now_us, 4, note_us - now_us, true);
            core.judge(context, lane, id, judged);
        }
    }
}

fn judged(time: i64, judge: usize, fast: i64, vanish: bool) -> Judged {
    Judged {
        time,
        judge,
        fast,
        vanish,
        guide_sound: true,
    }
}

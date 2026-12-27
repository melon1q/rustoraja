use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

const BUTTONS: usize = 32;
const DEFAULT_CAPACITY: usize = 128;

/// A change of one button
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub button: usize,
    pub pressed: bool,
}

/// Result of [`ControllerEventQueue::poll_ready`]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    Empty,
    /// An edge waits for the end of the duration window.
    Deferred,
    /// The button is now pressed (`true`) or released.
    Changed(bool),
}

/// Per-button FIFOs after physical-button/first-POV OR; axes remain snapshots.
///
/// Durations are in milliseconds, times in microseconds.
#[derive(Debug)]
pub struct ControllerEventQueue {
    capacity: usize,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    active: bool,
    overflow: bool,
    sequence: u64,
    buttons: [Button; BUTTONS],
}

#[derive(Debug, Default)]
struct Button {
    /// Whether each event is a press, and its order among all buttons
    events: VecDeque<(bool, u64)>,
    /// The state after the last event
    enqueued: bool,
}

impl Button {
    /// Drops the events before the first one that differs from the accepted state.
    fn next_change(&mut self, current: bool) -> Option<(bool, u64)> {
        while self
            .events
            .pop_front_if(|&mut (down, _)| down == current)
            .is_some()
        {}
        self.events.front().copied()
    }

    /// Keeps only the latest edge, and drops it too when it returns to the accepted state.
    fn collapse(&mut self, current: bool) {
        self.events.drain(..self.events.len().saturating_sub(1));
        self.next_change(current);
    }
}

impl State {
    fn is_open(&self) -> bool {
        self.active && !self.overflow
    }

    fn next_sequence(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }
}

impl Default for ControllerEventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl ControllerEventQueue {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    /// `capacity` is per button.
    ///
    /// # Panics
    ///
    /// If `capacity` is zero.
    pub fn with_capacity(capacity: usize) -> Self {
        assert!(capacity > 0, "capacity");
        Self {
            capacity,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the pending events and starts from the given button states. An overflow remains.
    pub fn reset(&self, active: bool, snapshot: &[bool; BUTTONS]) {
        let mut state = self.lock();
        state.active = active;
        for (index, &down) in snapshot.iter().enumerate() {
            let sequence = state.next_sequence();
            let button = &mut state.buttons[index];
            button.enqueued = down;
            button.events.clear();
            if active {
                button.events.push_back((down, sequence));
            }
        }
    }

    pub fn offer(&self, button: usize, down: bool) {
        let mut state = self.lock();
        if !state.is_open() || button >= BUTTONS || state.buttons[button].enqueued == down {
            return;
        }
        if state.buttons[button].events.len() == self.capacity {
            state.overflow = true;
            return;
        }
        let sequence = state.next_sequence();
        let button = &mut state.buttons[button];
        button.events.push_back((down, sequence));
        button.enqueued = down;
    }

    /// Takes the next change of one button.
    ///
    /// Edges inside the duration window cancel each other; only the net state survives, applied once
    /// the window ends (chatter filter).
    pub fn poll_ready(
        &self,
        button: usize,
        current: bool,
        now: i64,
        last_time: i64,
        duration: i32,
    ) -> Poll {
        let mut state = self.lock();
        if !state.is_open() {
            return Poll::Empty;
        }
        let button = &mut state.buttons[button];
        let Some((down, _)) = button.next_change(current) else {
            return Poll::Empty;
        };
        if in_window(now, last_time, duration) {
            button.collapse(current);
            return if button.events.is_empty() {
                Poll::Empty
            } else {
                Poll::Deferred
            };
        }
        button.events.pop_front();
        Poll::Changed(down)
    }

    /// Takes the earliest eligible event across buttons. A deferred button never blocks another button.
    pub fn poll_next(
        &self,
        current: &[bool; BUTTONS],
        last_time: &[i64; BUTTONS],
        now: i64,
        duration: i32,
    ) -> Option<Edge> {
        let mut state = self.lock();
        if !state.is_open() {
            return None;
        }
        let mut first: Option<(u64, Edge)> = None;
        for (index, button) in state.buttons.iter_mut().enumerate() {
            let Some((pressed, sequence)) = button.next_change(current[index]) else {
                continue;
            };
            if in_window(now, last_time[index], duration) {
                button.collapse(current[index]);
            } else if first.is_none_or(|(earliest, _)| sequence < earliest) {
                let edge = Edge {
                    button: index,
                    pressed,
                };
                first = Some((sequence, edge));
            }
        }
        let (_, edge) = first?;
        state.buttons[edge.button].events.pop_front();
        Some(edge)
    }

    /// Number of buttons whose next event waits for the end of the duration window
    pub fn deferred_count(
        &self,
        current: &[bool; BUTTONS],
        last_time: &[i64; BUTTONS],
        now: i64,
        duration: i32,
    ) -> usize {
        let state = self.lock();
        if !state.is_open() {
            return 0;
        }
        let buttons = state.buttons.iter().zip(current).zip(last_time);
        buttons
            .filter(|((button, current), last_time)| {
                button
                    .events
                    .front()
                    .is_some_and(|(down, _)| down != *current)
                    && in_window(now, **last_time, duration)
            })
            .count()
    }

    pub fn is_overflowed(&self) -> bool {
        self.lock().overflow
    }
}

fn in_window(now: i64, last_time: i64, duration: i32) -> bool {
    now < last_time.wrapping_add(i64::from(duration) * 1000)
}

/// The parts of `ControllerEventQueueTest.java` that only need the queue
#[cfg(test)]
mod tests {
    use super::*;

    const NEVER: [i64; BUTTONS] = [i64::MIN; BUTTONS];
    const RELEASED: [bool; BUTTONS] = [false; BUTTONS];

    fn edge(button: usize, pressed: bool) -> Option<Edge> {
        Some(Edge { button, pressed })
    }

    #[test]
    fn fifo_and_duration() {
        let q = ControllerEventQueue::with_capacity(8);
        let (mut states, mut times) = (RELEASED, NEVER);
        q.reset(true, &states);
        let events = [(1, true), (0, true), (1, false), (0, false)];
        for (button, pressed) in events {
            q.offer(button, pressed);
        }
        for (button, pressed) in events {
            assert_eq!(q.poll_next(&states, &times, 1000, 0), edge(button, pressed));
            states[button] = pressed;
            times[button] = 1000;
        }
        assert_eq!(q.poll_next(&states, &times, 1000, 0), None);
        q.offer(0, true);
        q.offer(1, true);
        times[1] = i64::MIN;
        let next = q.poll_next(&states, &times, 2000, 10);
        assert_eq!(
            next,
            edge(1, true),
            "a deferred key does not block another key"
        );
        states[1] = true;
        times[1] = 2000;
        assert_eq!(q.deferred_count(&states, &times, 2000, 10), 1);
        assert_eq!(q.poll_next(&states, &times, 11000, 10), edge(0, true));
    }

    #[test]
    fn duration_cancels_chatter() {
        let q = ControllerEventQueue::with_capacity(16);
        let (mut states, mut times) = (RELEASED, NEVER);
        q.reset(true, &states);
        q.offer(0, true);
        assert_eq!(q.poll_next(&states, &times, 1_000_000, 100), edge(0, true));
        states[0] = true;
        times[0] = 1_000_000;
        // Mash inside the 100 ms window and end released: only the net release may survive.
        for i in 0..5 {
            q.offer(0, i % 2 != 0);
        }
        assert_eq!(q.poll_next(&states, &times, 1_050_000, 100), None);
        assert_eq!(q.deferred_count(&states, &times, 1_050_000, 100), 1);
        assert_eq!(q.poll_next(&states, &times, 1_100_000, 100), edge(0, false));
        states[0] = false;
        times[0] = 1_100_000;
        let replayed = q.poll_next(&states, &times, 1_300_000, 100);
        assert_eq!(replayed, None, "mashed edges are not replayed later");
        // An even number of edges inside the window cancels out completely.
        q.offer(0, true);
        q.offer(0, false);
        assert_eq!(
            q.poll_ready(0, false, 1_150_000, 1_100_000, 100),
            Poll::Empty
        );
        assert_eq!(q.poll_next(&states, &times, 1_300_000, 100), None);
        // Another button is not affected by a deferred one.
        q.offer(0, true);
        q.offer(1, true);
        times[0] = 1_300_000;
        assert_eq!(q.poll_next(&states, &times, 1_310_000, 100), edge(1, true));
    }

    #[test]
    fn overflow_and_reset() {
        let q = ControllerEventQueue::with_capacity(2);
        let poll = || q.poll_next(&RELEASED, &NEVER, 0, 0);
        q.reset(false, &RELEASED);
        q.offer(0, true);
        assert_eq!(poll(), None, "disabled capture is inert");
        q.reset(true, &RELEASED);
        q.offer(0, true);
        q.reset(true, &RELEASED);
        assert_eq!(poll(), None, "a reset drops pending old edges");
        q.offer(0, true);
        q.offer(0, false);
        q.offer(0, true);
        assert!(q.is_overflowed());
        assert_eq!(poll(), None, "overflow fails closed");
        q.reset(true, &RELEASED);
        assert!(
            q.is_overflowed(),
            "a reset cannot recover a corrupted stream"
        );
    }
}

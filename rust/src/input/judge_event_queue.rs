use std::collections::VecDeque;

/// One change of a game key
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: usize,
    pub pressed: bool,
    /// Time in microseconds
    pub time: i64,
}

/// Bounded logical stream shared by keyboard, controller and recorded replay edges.
#[derive(Debug, Clone)]
pub struct JudgeEventQueue {
    capacity: usize,
    events: VecDeque<KeyEvent>,
    enabled: [bool; Self::KEYS],
    /// Key states as of the last event that was judged
    held: [bool; Self::KEYS],
    active: bool,
    overflow: bool,
}

impl Default for JudgeEventQueue {
    fn default() -> Self {
        Self::new(Self::CAPACITY)
    }
}

impl JudgeEventQueue {
    pub const KEYS: usize = 256;
    const CAPACITY: usize = 8192;

    /// # Panics
    ///
    /// Panics if `capacity` is 0.
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "capacity");
        Self {
            capacity,
            events: VecDeque::new(),
            enabled: [false; Self::KEYS],
            held: [false; Self::KEYS],
            active: false,
            overflow: false,
        }
    }

    /// Starts queueing the keys in `assignments`. `initial` holds the current key states.
    pub fn begin(&mut self, assignments: impl IntoIterator<Item = usize>, initial: &[bool]) {
        self.enabled = [false; Self::KEYS];
        for key in assignments {
            if let Some(enabled) = self.enabled.get_mut(key) {
                *enabled = true;
            }
        }
        self.synchronize_held(initial);
        self.overflow = false;
        self.active = true;
    }

    /// Whether events of the key go through the queue
    pub fn is_queued(&self, key: usize) -> bool {
        self.active && self.enabled.get(key) == Some(&true)
    }

    /// Adds a newly attached controller without discarding pending events or resetting held keys.
    pub fn include(&mut self, assignments: impl IntoIterator<Item = usize>, initial: &[bool]) {
        if !self.active {
            return;
        }
        for key in assignments {
            if !std::mem::replace(&mut self.enabled[key], true) {
                self.held[key] = initial[key];
            }
        }
    }

    /// Events are lost from the first one that does not fit.
    pub fn offer(&mut self, event: KeyEvent) {
        if !self.is_queued(event.key) || self.overflow {
            return;
        }
        if self.events.len() == self.capacity {
            self.overflow = true;
        } else {
            self.events.push_back(event);
        }
    }

    /// Number of events that can be drained
    pub fn available(&self) -> usize {
        if self.active { self.events.len() } else { 0 }
    }

    /// Replaces the contents of `batch` with the pending events. Nothing is taken after an overflow.
    pub fn drain(&mut self, batch: &mut Vec<KeyEvent>) {
        batch.clear();
        if self.active && !self.overflow {
            batch.extend(self.events.drain(..));
        }
    }

    /// Changes the held state when an event is judged
    pub fn apply(&mut self, key: usize, pressed: bool) {
        self.held[key] = pressed;
    }

    pub fn held(&self, key: usize) -> bool {
        self.held.get(key) == Some(&true)
    }

    pub fn is_overflowed(&self) -> bool {
        self.overflow
    }

    pub fn configured_keys(&self) -> impl Iterator<Item = usize> {
        (0..Self::KEYS).filter(|&key| self.enabled[key])
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.held = [false; Self::KEYS];
    }

    pub fn synchronize_held(&mut self, current: &[bool]) {
        self.clear();
        for (held, &current) in self.held.iter_mut().zip(current) {
            *held = current;
        }
    }

    pub fn end(&mut self) {
        self.active = false;
        self.clear();
    }
}

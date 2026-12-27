use std::sync::{Mutex, MutexGuard, PoisonError};

const CAPACITY: usize = 4096;

/// Bounded FIFO of sampled X/Y position differences, not cursor callbacks.
#[derive(Debug)]
pub struct MouseMotionQueue(Mutex<Queue>);

#[derive(Debug)]
struct Queue {
    /// Fixed-size ring buffer of `(dx, dy)`.
    motions: Box<[(i32, i32)]>,
    head: usize,
    size: usize,
    generation: u64,
    overflow: bool,
}

/// A finite prefix of the queue, reusable between polls.
#[derive(Debug, Clone)]
pub struct Batch {
    dx: Box<[i32]>,
    dy: Box<[i32]>,
    size: usize,
    generation: u64,
}

impl MouseMotionQueue {
    pub const CAPACITY: usize = CAPACITY;

    pub fn new() -> Self {
        Self::with_capacity(CAPACITY)
    }

    /// # Panics
    ///
    /// If `capacity` is zero.
    pub fn with_capacity(capacity: usize) -> Self {
        assert!(capacity > 0, "capacity");
        Self(Mutex::new(Queue {
            motions: vec![(0, 0); capacity].into(),
            head: 0,
            size: 0,
            generation: 0,
            overflow: false,
        }))
    }

    /// Ignores empty movement. Adding to a full queue permanently marks it as overflowed.
    pub fn add(&self, x: i32, y: i32) {
        let mut queue = self.lock();
        if queue.overflow || (x == 0 && y == 0) {
            return;
        }
        let capacity = queue.motions.len();
        if queue.size == capacity {
            queue.overflow = true;
            return;
        }
        let slot = (queue.head + queue.size) % capacity;
        queue.motions[slot] = (x, y);
        queue.size += 1;
    }

    /// Freeze a finite prefix; no producer lock is held during scratch conversion.
    pub fn drain(&self, batch: &mut Batch) {
        let mut queue = self.lock();
        batch.generation = queue.generation;
        batch.size = if queue.overflow {
            0
        } else {
            queue.size.min(CAPACITY)
        };
        for i in 0..batch.size {
            (batch.dx[i], batch.dy[i]) = queue.motions[queue.head];
            queue.head = (queue.head + 1) % queue.motions.len();
            queue.size -= 1;
        }
    }

    /// Legacy aggregate probe. Gameplay uses [`MouseMotionQueue::drain`], never this summing method.
    ///
    /// Java packs the two sums into one `long`; here they are returned as `(x, y)`.
    pub fn drain_sum(&self) -> (i32, i32) {
        let mut queue = self.lock();
        let mut sum = (0i32, 0i32);
        if !queue.overflow {
            for i in 0..queue.size {
                let (dx, dy) = queue.motions[(queue.head + i) % queue.motions.len()];
                sum = (sum.0.wrapping_add(dx), sum.1.wrapping_add(dy));
            }
        }
        queue.head = 0;
        queue.size = 0;
        sum
    }

    /// Discards pending movement and invalidates drained batches. Does not repair an overflow.
    pub fn clear(&self) {
        let mut queue = self.lock();
        queue.head = 0;
        queue.size = 0;
        queue.generation = queue.generation.wrapping_add(1);
    }

    pub fn is_current(&self, batch: &Batch) -> bool {
        let queue = self.lock();
        !queue.overflow && batch.generation == queue.generation
    }

    pub fn is_overflowed(&self) -> bool {
        self.lock().overflow
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for MouseMotionQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl Batch {
    pub fn new() -> Self {
        Self {
            dx: vec![0; CAPACITY].into(),
            dy: vec![0; CAPACITY].into(),
            size: 0,
            generation: 0,
        }
    }

    pub fn dx(&self) -> &[i32] {
        &self.dx[..self.size]
    }

    pub fn dy(&self) -> &[i32] {
        &self.dy[..self.size]
    }
}

impl Default for Batch {
    fn default() -> Self {
        Self::new()
    }
}

/// Port of the queue-only parts of `MouseMotionQueueTest.java`.
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn keeps_order_and_fails_closed() {
        let queue = MouseMotionQueue::with_capacity(3);
        let mut batch = Batch::new();
        queue.add(0, 0);
        queue.add(10, 7);
        queue.add(-10, -7);
        queue.drain(&mut batch);
        assert_eq!((batch.dx(), batch.dy()), (&[10, -10][..], &[7, -7][..]));
        assert!(queue.is_current(&batch));
        queue.add(3, 4);
        assert_eq!(
            batch.dx(),
            [10, -10],
            "frozen batch unaffected by new movement"
        );
        queue.clear();
        assert!(
            !queue.is_current(&batch),
            "reset invalidates detached batches"
        );
        queue.drain(&mut batch);
        assert!(batch.dx().is_empty(), "no stale motion after clear");
        for _ in 0..4 {
            queue.add(1, 1);
        }
        queue.drain(&mut batch);
        assert!(queue.is_overflowed() && batch.dx().is_empty() && !queue.is_current(&batch));
        queue.clear();
        assert!(queue.is_overflowed(), "reset cannot repair an overflow");
    }

    #[test]
    fn delivers_every_record_once_across_threads() {
        let queue = MouseMotionQueue::new();
        std::thread::scope(|scope| {
            scope.spawn(|| (1..=2000).for_each(|i| queue.add(i, -i)));
            let mut batch = Batch::new();
            let mut next = 1;
            let deadline = Instant::now() + Duration::from_secs(10);
            while next <= 2000 && Instant::now() < deadline {
                queue.drain(&mut batch);
                for (&dx, &dy) in batch.dx().iter().zip(batch.dy()) {
                    assert_eq!((dx, dy), (next, -next));
                    next += 1;
                }
                if batch.dx().is_empty() {
                    std::thread::yield_now();
                }
            }
            assert_eq!(next, 2001);
        });
    }
}

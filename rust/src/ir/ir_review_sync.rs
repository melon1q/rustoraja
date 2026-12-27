use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use log::{info, warn};

use super::{IrConnection, IrError, IrReview, IrStatus};
use crate::IrConfig;

const MAX_PENDING: usize = 128;

/// Serial, best-effort upload of locally committed review levels. Never replays a request.
pub struct IrReviewSync(Arc<Shared>);

struct Shared {
    connection: Arc<dyn IrConnection>,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    /// 譜面と LN モードごとに最新の1件
    pending: Vec<IrReview>,
    draining: bool,
    closed: bool,
    unsupported: bool,
}

impl IrReviewSync {
    /// Matches the configured Primary, not the first successful login.
    pub fn for_primary(configured: &[IrConfig], logged_in: &[IrStatus]) -> Option<Self> {
        if !configured.first()?.sync_review_level {
            return None;
        }
        let primary = logged_in.iter().find(|status| status.slot == 0)?;
        Some(Self::new(primary.connection.clone()))
    }

    fn new(connection: Arc<dyn IrConnection>) -> Self {
        Self(Arc::new(Shared {
            connection,
            queue: Mutex::default(),
        }))
    }

    pub fn offer_level(&self, sha256: &str, level: f64, ln_mode: i32) {
        let mut queue = self.0.queue();
        if queue.closed || queue.unsupported {
            return;
        }
        let review = match IrReview::new(sha256, Some(level), None, None, Some(ln_mode)) {
            Ok(review) => review,
            Err(error) => {
                warn!("IR review level not queued: {error}");
                return;
            }
        };
        let same = |other: &&mut IrReview| {
            other.sha256() == review.sha256() && other.ln_mode() == review.ln_mode()
        };
        if let Some(waiting) = queue.pending.iter_mut().find(same) {
            *waiting = review;
        } else if queue.pending.len() >= MAX_PENDING {
            warn!("IR review queue is full; review remains saved locally");
            return;
        } else {
            queue.pending.push(review);
        }
        if !queue.draining {
            queue.draining = true;
            let shared = self.0.clone();
            thread::spawn(move || shared.drain());
        }
    }

    pub fn close(&self) {
        let mut queue = self.0.queue();
        queue.closed = true;
        queue.pending.clear();
    }
}

impl Drop for IrReviewSync {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn drain(&self) {
        loop {
            let review = {
                let mut queue = self.queue();
                if queue.closed || queue.pending.is_empty() {
                    queue.draining = false;
                    return;
                }
                queue.pending.remove(0)
            };
            match self.connection.set_review(&review) {
                Ok(_) => {}
                Err(IrError::Unsupported(_)) => {
                    let mut queue = self.queue();
                    queue.unsupported = true;
                    queue.pending.clear();
                    queue.draining = false;
                    info!("Primary IR does not support review updates; reviews remain local");
                    return;
                }
                Err(error) => {
                    let reason = match error {
                        IrError::OutcomeUnknown(_) => "result unknown; not retrying",
                        _ => "request failed",
                    };
                    warn!("IR review sync: {reason}; review remains saved locally");
                }
            }
        }
    }
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::SongDatabaseAccessor;

const BATCH_SIZE: i32 = 20;
const PAUSE: Duration = Duration::from_millis(1000);

/// Charts checked so far, out of those unchecked when the work started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackfillProgress {
    pub processed: usize,
    pub total: usize,
}

type Notifier = Box<dyn Fn(&str) + Send>;

/// Checks, in the background, the resources of charts registered before the
/// check existed. Works in small batches and waits while `paused` is true
/// (during play or a song database update), so an existing library is filled in
/// without making one update or one screen slow.
pub struct ResourceBackfill {
    shared: Arc<Shared>,
    worker: JoinHandle<()>,
}

struct Shared {
    database: Arc<dyn SongDatabaseAccessor>,
    paused: Box<dyn Fn() -> bool + Send + Sync>,
    is_stopped: AtomicBool,
    progress: Mutex<Option<BackfillProgress>>,
}

impl ResourceBackfill {
    /// `notifier` receives a short user-facing summary when work was done
    pub fn start(
        database: Arc<dyn SongDatabaseAccessor>,
        paused: impl Fn() -> bool + Send + Sync + 'static,
        notifier: Option<Notifier>,
    ) -> Self {
        let shared = Arc::new(Shared {
            database,
            paused: Box::new(paused),
            is_stopped: AtomicBool::new(false),
            progress: Mutex::new(None),
        });
        let worker = shared.clone();
        Self {
            shared,
            worker: thread::spawn(move || worker.run(notifier)),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }

    pub fn shutdown(&self) {
        self.shared.is_stopped.store(true, Ordering::Relaxed);
        self.worker.thread().unpark();
    }

    /// `None` until there is something to check, and once the work has ended.
    pub fn progress(&self) -> Option<BackfillProgress> {
        let progress = self.shared.progress.lock();
        progress
            .unwrap_or_else(PoisonError::into_inner)
            .filter(|_| !self.worker.is_finished())
    }

    /// Waits until the work has ended
    pub fn join(self) {
        // the worker reports its own failures
        let _ = self.worker.join();
    }
}

impl Shared {
    fn is_stopped(&self) -> bool {
        self.is_stopped.load(Ordering::Relaxed)
    }

    fn set_progress(&self, processed: usize, total: usize) {
        let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        *progress = Some(BackfillProgress { processed, total });
    }

    fn run(&self, notifier: Option<Notifier>) {
        let start = Instant::now();
        let mut processed = 0;
        let mut unchecked = None;
        while !self.is_stopped() {
            while (self.paused)() {
                if self.is_stopped() {
                    return;
                }
                thread::park_timeout(PAUSE);
            }
            let unchecked = *unchecked.get_or_insert_with(|| {
                let count = self.database.count_unchecked_resource_songs();
                let count = usize::try_from(count).unwrap_or(0);
                if count > 0 {
                    self.set_progress(0, count);
                    log::info!("リソースチェック(既存譜面)開始 : 未チェック {count} 件");
                }
                count
            });
            let held = || !self.is_stopped() && (self.paused)();
            let done = self.database.check_unchecked_resources(BATCH_SIZE, &held);
            if done == 0 {
                break;
            }
            processed += done;
            // A song update may have added charts since the count.
            self.set_progress(processed, processed.max(unchecked));
            if processed % 1000 < BATCH_SIZE as usize {
                log::info!("リソースチェック(既存譜面) : {processed} 件完了");
            }
            // Leave the CPU to rendering between batches.
            thread::sleep(Duration::from_millis(10));
        }
        if processed > 0 && !self.is_stopped() {
            let missing = self.database.count_missing_resource_songs();
            let time = start.elapsed().as_millis();
            log::info!(
                "リソースチェック(既存譜面)完了 : {processed} 件 / {time} ms / リソース不足の譜面 {missing} 件"
            );
            if let Some(notifier) = notifier {
                notifier(&format!(
                    "リソースチェック完了 : {processed} 譜面 (不足 {missing})"
                ));
            }
        }
    }
}

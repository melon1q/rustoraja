use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use super::SongUpdateTask;

type Finished = dyn Fn(&SongUpdateTask, bool) + Send + Sync;

/// 更新1件の実行。完了したら true。 / Runs one update; true when completed.
type Updater = Box<dyn FnOnce(&SongUpdateTask) -> bool + Send>;

#[derive(Default)]
struct State {
    waiting: VecDeque<(Arc<SongUpdateTask>, Updater)>,
    current: Option<Arc<SongUpdateTask>>,
    is_running: bool,
}

struct Shared {
    finished: Box<Finished>,
    state: Mutex<State>,
    idle: Condvar,
}

/// 楽曲データベースの更新を、裏で1件ずつ順に行う。更新中の依頼は取り消さずに待たせる。
///
/// Runs song database updates one at a time in the background. Requests made during an update wait for their turn.
pub struct SongUpdateQueue {
    shared: Arc<Shared>,
}

impl SongUpdateQueue {
    /// `finished`: 1件終わるたびに更新スレッドで呼ぶ。引数は依頼と、完了したかどうか / called on the worker after each update
    pub fn new(finished: impl Fn(&SongUpdateTask, bool) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                finished: Box::new(finished),
                state: Mutex::default(),
                idle: Condvar::new(),
            }),
        }
    }

    /// 同じ内容の依頼が既に待っていて、何もしなかったら false / false when an equal request was already waiting
    pub fn request(
        &self,
        task: Arc<SongUpdateTask>,
        updater: impl FnOnce(&SongUpdateTask) -> bool + Send + 'static,
    ) -> bool {
        let mut state = self.shared.state();
        let is_equal = |other: &SongUpdateTask| {
            other.path() == task.path() && other.is_rebuild() == task.is_rebuild()
        };
        if state.waiting.iter().any(|(other, _)| is_equal(other)) {
            return false;
        }
        state.waiting.push_back((task, Box::new(updater)));
        if !state.is_running {
            let shared = self.shared.clone();
            let worker = thread::Builder::new().name("song database update".into());
            match worker.spawn(move || shared.run()) {
                Ok(_) => state.is_running = true,
                // 次の依頼のときに、もう一度始める
                Err(error) => log::error!("song.dbの更新を開始できません : {error}"),
            }
        }
        true
    }

    /// 実行中の更新 / The running update
    pub fn current(&self) -> Option<Arc<SongUpdateTask>> {
        self.shared.state().current.clone()
    }

    pub fn is_busy(&self) -> bool {
        self.shared.state().is_running
    }

    /// 実行中の更新を中断し、待っている依頼を捨てる。終わっていない更新を返す。
    ///
    /// Cancels the running update and drops waiting ones. Returns the updates that were not finished.
    pub fn cancel_all(&self) -> Vec<Arc<SongUpdateTask>> {
        let mut state = self.shared.state();
        let current = state.current.clone();
        if let Some(current) = &current {
            current.cancel();
        }
        let waiting = state.waiting.drain(..).map(|(task, _)| task);
        current.into_iter().chain(waiting).collect()
    }

    /// 時間内にすべて終わったら true / true when idle within the time
    pub fn await_idle(&self, timeout: Duration) -> bool {
        let state = self.shared.state();
        let wait = |state: &mut State| state.is_running;
        let waited = self.shared.idle.wait_timeout_while(state, timeout, wait);
        !waited.unwrap_or_else(PoisonError::into_inner).0.is_running
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(&self) -> Option<(Arc<SongUpdateTask>, Updater)> {
        let mut state = self.state();
        let next = state.waiting.pop_front();
        state.current = next.as_ref().map(|(task, _)| task.clone());
        if next.is_none() {
            state.is_running = false;
            self.idle.notify_all();
        }
        next
    }

    fn run(&self) {
        while let Some((task, updater)) = self.next() {
            // 1件の失敗で、待っている依頼を止めない
            let completed = catch_unwind(AssertUnwindSafe(|| updater(&task)));
            let completed = completed.unwrap_or_else(|_| {
                log::error!("song.db更新中の予期しない例外");
                false
            });
            let finished = || (self.finished)(&task, completed);
            if catch_unwind(AssertUnwindSafe(finished)).is_err() {
                log::warn!("song.db更新後の処理の例外");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn runs_requests_in_order() {
        let finished = Arc::new(Mutex::new(Vec::new()));
        let log = finished.clone();
        let queue = SongUpdateQueue::new(move |task, completed| {
            let entry = format!("{}:{completed}", task.path().unwrap());
            log.lock().unwrap().push(entry);
        });
        let task = |path: &str| {
            let roots = vec!["root".into()];
            Arc::new(SongUpdateTask::new(Some(path.into()), roots, None, || {
                false
            }))
        };
        let long = Duration::from_secs(10);
        assert!(!queue.is_busy() && queue.await_idle(Duration::ZERO));
        let (started, wait_started) = channel();
        let (release, wait_release) = channel();
        queue.request(task("a"), move |_| {
            started.send(()).unwrap();
            wait_release.recv_timeout(long).is_ok()
        });
        wait_started.recv().unwrap();
        assert!(queue.request(task("b"), |_| panic!("expected by this test")));
        assert!(!queue.request(task("b"), |_| true));
        // the running folder may be requested again
        assert!(queue.request(task("a"), |_| true));
        assert_eq!(queue.current().unwrap().path(), Some("a"));
        assert!(queue.is_busy() && !queue.await_idle(Duration::from_millis(20)));
        release.send(()).unwrap();
        assert!(queue.await_idle(long));
        assert_eq!(*finished.lock().unwrap(), ["a:true", "b:false", "a:true"]);

        finished.lock().unwrap().clear();
        let (running, wait_running) = channel();
        queue.request(task("c"), move |task| {
            running.send(()).unwrap();
            while !task.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            false
        });
        queue.request(task("d"), |_| true);
        wait_running.recv().unwrap();
        let unfinished = queue.cancel_all();
        let unfinished: Vec<_> = unfinished.iter().filter_map(|task| task.path()).collect();
        assert_eq!(unfinished, ["c", "d"]);
        assert!(queue.await_idle(long));
        assert_eq!(*finished.lock().unwrap(), ["c:false"]);
    }
}

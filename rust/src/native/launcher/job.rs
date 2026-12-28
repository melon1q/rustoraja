use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

/// Work on another thread whose result a later frame picks up
pub struct Job<T>(Receiver<T>);

pub enum Poll<T> {
    Running,
    Done(T),
    /// The thread ended without a result.
    Failed,
}

impl<T: Send + 'static> Job<T> {
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::channel();
        // Nobody waits for the result of a closed page.
        thread::spawn(move || drop(sender.send(work())));
        Self(receiver)
    }

    pub fn poll(&self) -> Poll<T> {
        match self.0.try_recv() {
            Ok(result) => Poll::Done(result),
            Err(TryRecvError::Empty) => Poll::Running,
            Err(TryRecvError::Disconnected) => Poll::Failed,
        }
    }
}

/// The result of a finished job, which is removed. A failed job gives `None` inside.
pub fn finished<T: Send + 'static>(job: &mut Option<Job<T>>) -> Option<Option<T>> {
    let result = match job.as_ref()?.poll() {
        Poll::Running => return None,
        Poll::Done(result) => Some(result),
        Poll::Failed => None,
    };
    *job = None;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_taken_once() {
        let mut job = Some(Job::start(|| 5));
        let result = loop {
            if let Some(result) = finished(&mut job) {
                break result;
            }
            thread::yield_now();
        };
        assert_eq!(result, Some(5));
        assert!(job.is_none() && finished(&mut job).is_none());
    }
}

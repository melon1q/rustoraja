use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::review::validate_chart;
use super::{
    InvalidReview, IrConnection, IrError, IrFavoriteUpdate, IrResult, IrReview, IrReviewState,
    IrStatus,
};
use crate::IrConfig;
use crate::song::SongDatabaseAccessor;

const MAX_PENDING: usize = 128;
const CACHE_TIME: Duration = Duration::from_secs(60);

/// Primary-only, account-scoped reaction requests; never replays an uncertain write.
pub struct IrFavoriteSync(Arc<Shared>);

/// The answer to one request, delivered when the background work is done
pub type Answer = Receiver<IrResult<IrReviewState>>;

type Listener = Sender<IrResult<IrReviewState>>;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Target {
    sha256: String,
    ln_mode: i32,
}

struct Pending {
    target: Target,
    update: Option<IrFavoriteUpdate>,
    listeners: Vec<Listener>,
}

impl Pending {
    fn is_for(&self, target: &Target, update: Option<IrFavoriteUpdate>) -> bool {
        let flag = |update: Option<IrFavoriteUpdate>| update.map_or(0, IrFavoriteUpdate::flag);
        self.target == *target && flag(self.update) == flag(update)
    }

    fn answer(self, result: &IrResult<IrReviewState>) {
        for listener in self.listeners {
            // 答えを待っていないなら、届かなくてよい
            let _ = listener.send(result.clone());
        }
    }
}

#[derive(Default)]
struct Queue {
    pending: Vec<Pending>,
    cache: HashMap<Target, (IrReviewState, Instant)>,
    draining: bool,
    closed: bool,
    last_request: Option<Instant>,
}

struct Shared {
    connection: Arc<dyn IrConnection>,
    database: Option<Arc<dyn SongDatabaseAccessor>>,
    account: String,
    spacing: Duration,
    queue: Mutex<Queue>,
}

fn answered(result: IrResult<IrReviewState>) -> Answer {
    let (sender, receiver) = channel();
    let _ = sender.send(result);
    receiver
}

impl IrFavoriteSync {
    pub fn for_primary(
        configured: &[IrConfig],
        logged_in: &[IrStatus],
        database: Option<Arc<dyn SongDatabaseAccessor>>,
    ) -> Option<Self> {
        let config = configured.first().filter(|config| config.sync_favorite)?;
        let primary = logged_in.iter().find(|status| status.slot == 0)?;
        let endpoint = primary.connection.player_url(&primary.player);
        let endpoint = endpoint.or_else(|| primary.player.id.clone());
        let endpoint = endpoint.as_deref().unwrap_or("null");
        let account = format!("{}|{endpoint}", config.irname);
        let spacing = Duration::from_secs(1);
        Some(Self::new(
            primary.connection.clone(),
            database,
            account,
            spacing,
        ))
    }

    /// `spacing`: the shortest time between two requests
    pub fn new(
        connection: Arc<dyn IrConnection>,
        database: Option<Arc<dyn SongDatabaseAccessor>>,
        account: String,
        spacing: Duration,
    ) -> Self {
        Self(Arc::new(Shared {
            connection,
            database,
            account,
            spacing,
            queue: Mutex::default(),
        }))
    }

    /// `force`: do not use a recent answer again
    pub fn query(&self, sha256: &str, ln_mode: i32, force: bool) -> Result<Answer, InvalidReview> {
        let target = Target {
            sha256: validate_chart(sha256, ln_mode)?,
            ln_mode,
        };
        let queue = self.0.queue();
        if !queue.closed
            && !force
            && let Some((state, fetched)) = queue.cache.get(&target)
            && fetched.elapsed() < CACHE_TIME
        {
            return Ok(answered(Ok(state.clone())));
        }
        Ok(self.enqueue(queue, target, None))
    }

    pub fn update(
        &self,
        sha256: &str,
        ln_mode: i32,
        update: IrFavoriteUpdate,
    ) -> Result<Answer, InvalidReview> {
        let target = Target {
            sha256: validate_chart(sha256, ln_mode)?,
            ln_mode,
        };
        let queue = self.0.queue();
        if !queue.cache.contains_key(&target) {
            let message = "Fetch the played chart review before updating";
            return Ok(answered(Err(IrError::failed(message))));
        }
        Ok(self.enqueue(queue, target, Some(update)))
    }

    fn enqueue(
        &self,
        mut queue: MutexGuard<'_, Queue>,
        target: Target,
        update: Option<IrFavoriteUpdate>,
    ) -> Answer {
        if queue.closed {
            return answered(Err(IrError::failed("Review sync closed")));
        }
        let (listener, answer) = channel();
        let mut waiting = queue.pending.iter_mut();
        if let Some(waiting) = waiting.find(|other| other.is_for(&target, update)) {
            waiting.update = update;
            waiting.listeners.push(listener);
        } else if queue.pending.len() >= MAX_PENDING {
            return answered(Err(IrError::failed("Review queue is full")));
        } else {
            queue.pending.push(Pending {
                target,
                update,
                listeners: vec![listener],
            });
        }
        if !queue.draining {
            queue.draining = true;
            let shared = self.0.clone();
            thread::spawn(move || shared.drain());
        }
        answer
    }

    /// The state saved in the song database
    pub fn cached(&self, sha256: &str, ln_mode: i32) -> Option<IrReviewState> {
        let sha256 = validate_chart(sha256, ln_mode).ok()?;
        let database = self.0.database.as_ref()?;
        database.ir_review(&self.0.account, &sha256, ln_mode)
    }

    pub fn close(&self) {
        let mut queue = self.0.queue();
        queue.closed = true;
        for pending in std::mem::take(&mut queue.pending) {
            pending.answer(&Err(IrError::failed("Review sync closed")));
        }
        queue.cache.clear();
    }
}

impl Drop for IrFavoriteSync {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pace(&self) {
        let last = self.queue().last_request;
        if let Some(wait) = last.and_then(|last| self.spacing.checked_sub(last.elapsed())) {
            thread::sleep(wait);
        }
        self.queue().last_request = Some(Instant::now());
    }

    fn drain(&self) {
        loop {
            let request = {
                let mut queue = self.queue();
                if queue.closed || queue.pending.is_empty() {
                    queue.draining = false;
                    return;
                }
                queue.pending.remove(0)
            };
            let result = self.request(&request);
            match &result {
                Ok(state) => {
                    let mut queue = self.queue();
                    if !queue.closed {
                        let entry = (state.clone(), Instant::now());
                        queue.cache.insert(request.target.clone(), entry);
                    }
                    drop(queue);
                    if let Some(database) = &self.database {
                        database.set_ir_review(&self.account, state);
                    }
                }
                Err(_) => {
                    self.queue().cache.remove(&request.target);
                }
            }
            request.answer(&result);
        }
    }

    fn request(&self, request: &Pending) -> IrResult<IrReviewState> {
        let Target { sha256, ln_mode } = &request.target;
        let failure = |error: IrError| {
            let message = error.message().trim();
            IrError::failed(if message.is_empty() {
                "Invalid review response"
            } else {
                message
            })
        };
        self.pace();
        let state = match request.update {
            None => self.connection.review(sha256, *ln_mode),
            Some(update) => {
                let review = IrReview::new(sha256, None, None, Some(update), Some(*ln_mode))?;
                match self.connection.set_review(&review) {
                    Ok(None) => {
                        self.pace();
                        self.connection.review(sha256, *ln_mode)
                    }
                    result => result,
                }
            }
        };
        let is_valid = |state: &IrReviewState| {
            let applied = |update: IrFavoriteUpdate| {
                (state.favorite() & update.flag() != 0) == update.selected()
            };
            state.sha256() == sha256
                && state.ln_mode() == *ln_mode
                && request.update.is_none_or(applied)
        };
        let state = state.map_err(failure)?.filter(is_valid);
        state.ok_or_else(|| IrError::failed("Invalid review response"))
    }
}

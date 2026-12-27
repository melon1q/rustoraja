use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use log::warn;

use super::{IrAccount, IrConnection, IrError, IrPlayerData, ir_connection_manager};
use crate::IrConfig;

/// ログインした IR
#[derive(Clone)]
pub struct IrStatus {
    /// 設定の何番目の IR か。0 が Primary
    pub slot: usize,
    pub name: String,
    pub connection: Arc<dyn IrConnection>,
    pub player: IrPlayerData,
}

type Connect = dyn Fn(&str) -> Option<Arc<dyn IrConnection>> + Send + Sync;

/// Coordinates parallel IR checks and login with per-IR connection reuse.
pub struct IrStartup {
    connect: Box<Connect>,
    entries: Vec<Entry>,
    closed: AtomicBool,
}

struct Entry {
    slot: usize,
    name: String,
    state: Mutex<EntryState>,
}

struct EntryState {
    /// ログインに使ったら捨てる
    account: Option<IrAccount>,
    connection: Option<Arc<dyn IrConnection>>,
}

impl Entry {
    fn state(&self) -> MutexGuard<'_, EntryState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close_connection(&self) {
        let connection = self.state().connection.take();
        if let Some(connection) = connection {
            connection.close();
        }
    }
}

struct IllegalSongs {
    hashes: Vec<String>,
    failed: bool,
}

impl IrStartup {
    pub fn new(configs: &[IrConfig]) -> Self {
        Self::with_connections(configs, ir_connection_manager::connect)
    }

    pub fn with_connections(
        configs: &[IrConfig],
        connect: impl Fn(&str) -> Option<Arc<dyn IrConnection>> + Send + Sync + 'static,
    ) -> Self {
        let entries = configs.iter().enumerate();
        let entries = entries.filter(|(_, config)| !config.irname.is_empty());
        let entry = |(slot, config): (usize, &IrConfig)| {
            let (id, password) = (config.userid(), config.password());
            let account = (!id.is_empty() && !password.is_empty()).then(|| IrAccount {
                id: Some(id),
                password: Some(password),
                name: Some(String::new()),
            });
            Entry {
                slot,
                name: config.irname.clone(),
                state: Mutex::new(EntryState {
                    account,
                    connection: None,
                }),
            }
        };
        Self {
            connect: Box::new(connect),
            entries: entries.map(entry).collect(),
            closed: AtomicBool::new(false),
        }
    }

    /// 起動を拒否する譜面を集める。1つでも取得に失敗したら `true`
    pub fn collect_illegal_songs(&self, mut collect: impl FnMut(Vec<String>)) -> bool {
        if self.is_closed() {
            return true;
        }
        let entries: Vec<_> = self.entries.iter().collect();
        let mut failed = false;
        for result in run_all(&entries, |entry| self.fetch_illegal_songs(entry)) {
            failed |= result.failed;
            collect(result.hashes);
        }
        failed
    }

    /// アカウントが設定されている IR にログインする
    pub fn login(&self) -> Vec<IrStatus> {
        if self.is_closed() {
            return Vec::new();
        }
        let targets = self.entries.iter();
        let targets: Vec<_> = targets
            .filter(|entry| entry.state().account.is_some())
            .collect();
        let results = run_all(&targets, |entry| self.perform_login(entry));
        let mut statuses = Vec::new();
        for (entry, status) in targets.iter().zip(results) {
            let mut state = entry.state();
            let owned = |status: &IrStatus| {
                let connection = state.connection.as_ref();
                connection.is_some_and(|connection| Arc::ptr_eq(connection, &status.connection))
            };
            if let Some(status) = status.filter(owned) {
                // ここからは呼び出し側の接続
                state.connection = None;
                statuses.push(status);
            } else {
                state.account = None;
                drop(state);
                entry.close_connection();
            }
        }
        statuses
    }

    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            for entry in &self.entries {
                entry.state().account = None;
                entry.close_connection();
            }
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn fetch_illegal_songs(&self, entry: &Entry) -> IllegalSongs {
        let none = |failed| IllegalSongs {
            hashes: Vec::new(),
            failed,
        };
        let Some(connection) = self.open_connection(entry) else {
            return none(false);
        };
        let result = match connection.illegal_songs() {
            Ok(hashes) => IllegalSongs {
                hashes,
                failed: false,
            },
            Err(IrError::Unsupported(_)) => none(false),
            Err(error) if matches!(error.message(), "" | "Not supported") => none(false),
            Err(error) => {
                let name = &entry.name;
                warn!("IR illegal song list取得失敗 - {name} : {error}");
                none(true)
            }
        };
        if entry.state().account.is_none() {
            entry.close_connection();
        }
        result
    }

    fn perform_login(&self, entry: &Entry) -> Option<IrStatus> {
        let account = entry.state().account.take()?;
        let connection = self.open_connection(entry)?;
        match connection.login(&account) {
            Ok(player) => Some(IrStatus {
                slot: entry.slot,
                name: entry.name.clone(),
                connection,
                player,
            }),
            Err(error) => {
                warn!("IRへのログイン失敗 : {error}");
                entry.close_connection();
                None
            }
        }
    }

    fn open_connection(&self, entry: &Entry) -> Option<Arc<dyn IrConnection>> {
        if self.is_closed() {
            return None;
        }
        if let Some(connection) = &entry.state().connection {
            return Some(connection.clone());
        }
        let connection = (self.connect)(&entry.name)?;
        entry.state().connection = Some(connection.clone());
        if self.is_closed() {
            entry.close_connection();
            return None;
        }
        Some(connection)
    }
}

impl Drop for IrStartup {
    fn drop(&mut self) {
        self.close();
    }
}

/// すべての IR に同時に行い、同じ順番で結果を返す
fn run_all<T: Send>(entries: &[&Entry], task: impl Fn(&Entry) -> T + Sync) -> Vec<T> {
    if let [entry] = entries {
        return vec![task(entry)];
    }
    thread::scope(|scope| {
        let task = &task;
        let threads: Vec<_> = entries
            .iter()
            .map(|entry| scope.spawn(move || task(entry)))
            .collect();
        let join = |thread: thread::ScopedJoinHandle<'_, T>| {
            thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        };
        threads.into_iter().map(join).collect()
    })
}

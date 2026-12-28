//! 利用できる IR の一覧。
//!
//! Java 版は IR プラグインの jar を別プロセスで調べて一覧を作る。Rust 版では起動時に [`register`] か
//! [`register_java_plugins`] で登録する。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use log::warn;

use super::ir_worker::JavaWorker;
use super::{IrConnection, IsolatedIrConnection};

/// IR の名称とホームページ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrMetadata {
    pub name: String,
    pub home: Option<String>,
}

type Connect = Arc<dyn Fn() -> Arc<dyn IrConnection> + Send + Sync>;

struct Entry {
    metadata: IrMetadata,
    connect: Connect,
}

fn connections() -> MutexGuard<'static, Vec<Entry>> {
    static CONNECTIONS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    CONNECTIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

static KEEPS_UNKNOWN_ACCOUNTS: AtomicBool = AtomicBool::new(false);

/// IR を登録しないプログラムが、他の環境で使うアカウントを設定から消さないようにする
pub fn keep_unknown_accounts() {
    KEEPS_UNKNOWN_ACCOUNTS.store(true, Ordering::Relaxed);
}

pub fn keeps_unknown_accounts() -> bool {
    KEEPS_UNKNOWN_ACCOUNTS.load(Ordering::Relaxed)
}

/// 同じ名称の IR は置き換える
pub fn register(
    metadata: IrMetadata,
    connect: impl Fn() -> Arc<dyn IrConnection> + Send + Sync + 'static,
) {
    let mut connections = connections();
    connections.retain(|other| other.metadata.name != metadata.name);
    let connect = Arc::new(connect);
    connections.push(Entry { metadata, connect });
}

/// Java で書かれた IR プラグインを調べて登録する
pub fn register_java_plugins(worker: &JavaWorker) {
    let discovered = match worker.discover(Duration::from_secs(30)) {
        Ok(discovered) => discovered,
        Err(error) => {
            warn!("IR metadata discovery failed : {error}");
            return;
        }
    };
    for metadata in discovered {
        let (name, worker) = (metadata.name.clone(), worker.clone());
        register(metadata, move || {
            let (argument, worker) = (name.clone(), worker.clone());
            Arc::new(IsolatedIrConnection::new(&name, move || {
                worker.start(&argument)
            }))
        });
    }
}

pub fn names() -> Vec<String> {
    let connections = connections();
    connections
        .iter()
        .map(|ir| ir.metadata.name.clone())
        .collect()
}

pub fn is_available(name: &str) -> bool {
    connections().iter().any(|ir| ir.metadata.name == name)
}

/// 新しい接続。登録されていない IR なら `None`
pub fn connect(name: &str) -> Option<Arc<dyn IrConnection>> {
    let connections = connections();
    let entry = connections.iter().find(|ir| ir.metadata.name == name)?;
    let connect = entry.connect.clone();
    drop(connections);
    Some(connect())
}

pub fn home_url(name: &str) -> Option<String> {
    let connections = connections();
    let entry = connections.iter().find(|ir| ir.metadata.name == name)?;
    entry.metadata.home.clone()
}

//! 利用できる IR の一覧。
//!
//! Java 版は IR プラグインの jar を別プロセスで調べて一覧を作る。Rust 版では起動時に [`register`] で登録する。

use std::sync::{Mutex, MutexGuard, PoisonError};

/// IR の名称とホームページ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrMetadata {
    pub name: String,
    pub home: Option<String>,
}

fn connections() -> MutexGuard<'static, Vec<IrMetadata>> {
    static CONNECTIONS: Mutex<Vec<IrMetadata>> = Mutex::new(Vec::new());
    CONNECTIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 同じ名称の IR は置き換える
pub fn register(metadata: IrMetadata) {
    let mut connections = connections();
    connections.retain(|other| other.name != metadata.name);
    connections.push(metadata);
}

pub fn names() -> Vec<String> {
    connections().iter().map(|ir| ir.name.clone()).collect()
}

pub fn is_available(name: &str) -> bool {
    connections().iter().any(|ir| ir.name == name)
}

pub fn home_url(name: &str) -> Option<String> {
    let connections = connections();
    connections.iter().find(|ir| ir.name == name)?.home.clone()
}

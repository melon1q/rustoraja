use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use log::debug;

/// スキンプレビュー1回分の隔離環境
///
/// - スキン(Lua の io)が書いたファイルは実ファイルに書かず、ここに保持する(プレビューを閉じると消える)
/// - プレビュー中に止めた副作用(音・保存・IR送信など)を記録する
#[derive(Debug, Default)]
pub struct PreviewSandbox {
    files: Mutex<HashMap<PathBuf, Vec<u8>>>,
    blocked: Mutex<HashMap<String, usize>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PreviewSandbox {
    /// 仮想ファイルの内容
    pub fn read_file(&self, path: &Path) -> Option<Vec<u8>> {
        lock(&self.files).get(&key(path)).cloned()
    }

    pub fn has_file(&self, path: &Path) -> bool {
        lock(&self.files).contains_key(&key(path))
    }

    pub fn write_file(&self, path: &Path, data: &[u8]) {
        lock(&self.files).insert(key(path), data.into());
    }

    pub fn file_count(&self) -> usize {
        lock(&self.files).len()
    }

    pub(super) fn record_blocked(&self, action: &str) {
        let mut blocked = lock(&self.blocked);
        let count = blocked.entry(action.into()).or_default();
        *count += 1;
        if *count == 1 {
            debug!("スキンプレビュー中のため実行しません: {action}");
        }
    }

    /// 止めた回数。`action` が `None` なら合計
    pub fn blocked_count(&self, action: Option<&str>) -> usize {
        let blocked = lock(&self.blocked);
        match action {
            Some(action) => blocked.get(action).copied().unwrap_or(0),
            None => blocked.values().sum(),
        }
    }
}

/// 絶対パスにして `.` と `..` を取り除く
fn key(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component),
        }
    }
    normalized
}

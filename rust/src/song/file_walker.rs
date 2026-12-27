use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::song_update_task::Cancelled;

/// 途中で見つけたファイルとフォルダの処理
pub(super) trait Visitor {
    /// フォルダの中を見る前。`false` なら中を見ない
    fn enter(&mut self, directory: &Path, metadata: &Metadata) -> Result<bool, Cancelled>;

    fn file(&mut self, file: &Path, metadata: &Metadata);

    /// 読めないファイルまたはフォルダ。`is_gone` は、なくなったファイルや、上のフォルダに戻るリンク
    fn failed(&mut self, path: &Path, error: &io::Error, is_gone: bool);

    /// フォルダの中を見た後。`error` は一覧の途中で起きたもの
    fn leave(&mut self, directory: &Path, error: Option<io::Error>);
}

/// フォルダの中をたどる。リンク先のフォルダも読む。 / Linked folders are read too.
pub(super) fn walk(start: &Path, visitor: &mut impl Visitor) -> Result<(), Cancelled> {
    walk_from(start, &mut Vec::new(), visitor)
}

fn walk_from(
    path: &Path,
    ancestors: &mut Vec<PathBuf>,
    visitor: &mut impl Visitor,
) -> Result<(), Cancelled> {
    // リンク先がないリンクは、リンク自身をファイルとして扱う
    let metadata = fs::metadata(path).or_else(|_| fs::symlink_metadata(path));
    let metadata = match metadata {
        Ok(metadata) => metadata,
        Err(error) => {
            visitor.failed(path, &error, error.kind() == io::ErrorKind::NotFound);
            return Ok(());
        }
    };
    if !metadata.is_dir() {
        visitor.file(path, &metadata);
        return Ok(());
    }
    if path.is_symlink() && is_ancestor(path, ancestors) {
        let error = io::Error::other("file system loop");
        visitor.failed(path, &error, true);
        return Ok(());
    }
    let children = match fs::read_dir(path) {
        Ok(children) => children,
        Err(error) => {
            visitor.failed(path, &error, error.kind() == io::ErrorKind::NotFound);
            return Ok(());
        }
    };
    if !visitor.enter(path, &metadata)? {
        return Ok(());
    }
    ancestors.push(path.into());
    let mut failure = None;
    for child in children {
        match child {
            Ok(child) => walk_from(&child.path(), ancestors, visitor)?,
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    ancestors.pop();
    visitor.leave(path, failure);
    Ok(())
}

fn is_ancestor(link: &Path, ancestors: &[PathBuf]) -> bool {
    let Ok(target) = fs::canonicalize(link) else {
        return false;
    };
    ancestors
        .iter()
        .any(|ancestor| fs::canonicalize(ancestor).is_ok_and(|ancestor| ancestor == target))
}

/// 更新日時(秒)
pub(super) fn modified_seconds(metadata: &Metadata) -> i64 {
    seconds(metadata.modified().unwrap_or(UNIX_EPOCH))
}

fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_secs() as i64,
        Err(before) => -(before.duration().as_millis() as i64 / 1000),
    }
}

/// `.` で始まる名前
pub(super) fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

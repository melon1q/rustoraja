//! 設定・リプレイなど、書き込みの途中で落ちても前の内容を失ってはいけないファイルの保存。
//!
//! Saves files whose previous content must survive a crash or a full disk in the middle of a save.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use log::warn;

const MOVE_ATTEMPTS: u64 = 5;
const MAX_BACKUPS: usize = 100;

/// 同じフォルダの一時ファイルに書き終えてから置き換える。失敗したら元のファイルはそのまま残る。
///
/// Writes a temporary file next to the target and then replaces it; a failed save leaves the
/// target untouched.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static SAVES: AtomicU64 = AtomicU64::new(0);

    // シンボリックリンクは、リンクではなくリンク先を置き換える。 / Replace what a symbolic link points to, not the link.
    let target = if path.exists() {
        path.canonicalize()?
    } else {
        std::path::absolute(path)?
    };
    let mut name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file path"))?
        .to_owned();
    let save = SAVES.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".{}-{save}.tmp", std::process::id()));
    let temporary = target.with_file_name(name);

    let opened = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary);
    let Ok(file) = opened else {
        // フォルダに新しいファイルを作れない。以前と同じように直接書く。 / No new files allowed here: write in place as before.
        return fs::write(&target, bytes);
    };
    let saved = write_and_sync(file, bytes).and_then(|()| replace(&temporary, &target, bytes));
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => saved.and(Err(error)),
        _ => saved,
    }
}

fn write_and_sync(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

fn replace(temporary: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    for attempt in 1..=MOVE_ATTEMPTS {
        if fs::rename(temporary, target).is_ok() {
            return Ok(());
        }
        // Windows ではウイルス対策ソフトなどが開いている間は置き換えられない。 / Windows refuses while another program has it open.
        thread::sleep(Duration::from_millis(20 * attempt));
    }
    fs::write(target, bytes)
}

/// 読めなかったファイルを、上書きされる前に別名で残す。前に残した別の内容は消さない。
/// 空のファイルや、コピーできなかったときは `None`
///
/// Keeps a copy of an unreadable file before it is overwritten, without replacing earlier,
/// different copies.
pub fn keep_copy(broken: &Path, name: &str) -> Option<PathBuf> {
    try_keep_copy(broken, name).unwrap_or_else(|error| {
        warn!(
            "読み込めなかった設定ファイルを残せませんでした : {} : {error}",
            broken.display()
        );
        None
    })
}

fn try_keep_copy(broken: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    if !broken.is_file() || broken.metadata()?.len() == 0 {
        return Ok(None);
    }
    let content = fs::read(broken)?;
    for i in 1..=MAX_BACKUPS {
        let number = if i == 1 {
            String::new()
        } else {
            format!("_{i}")
        };
        let copy = broken.with_file_name(format!("{name}{number}.json"));
        if !copy.try_exists()? {
            fs::write(&copy, &content)?;
            warn!(
                "読み込めなかった設定ファイルを残しました : {}",
                copy.display()
            );
            return Ok(Some(copy));
        }
        if copy.is_file() && fs::read(&copy)? == content {
            return Ok(Some(copy));
        }
    }
    Ok(None)
}

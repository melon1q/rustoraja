use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(100);

/// 更新の段階
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// 開始前 / not started
    Queued,
    /// フォルダを探索中 / looking for charts; the total is not known yet
    Scanning,
    /// 譜面を確認、解析中 / comparing and decoding charts
    Updating,
    /// プレイ終了待ち / waiting until writes are allowed again
    Waiting,
    /// 不要な行の削除など / final clean-up
    Finishing,
    /// 終了(中断、失敗を含む) / ended, also by cancellation or failure
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    /// 探索で見つかった譜面数 / charts found so far
    pub found: i32,
    /// 確認する譜面数。探索が終わるまでは 0 / charts to check; 0 until the scan ends
    pub total: i32,
    /// 確認済みの譜面数 / charts checked
    pub processed: i32,
    /// 追加、更新した譜面数 / charts added or rewritten
    pub updated: i32,
}

impl Progress {
    /// 0～1。まだ分からない間は `None`。 / 0 to 1, or `None` while unknown.
    pub fn ratio(&self) -> Option<f64> {
        if matches!(self.phase, Phase::Ended | Phase::Finishing) {
            return Some(1.0);
        }
        (self.total > 0).then(|| (f64::from(self.processed) / f64::from(self.total)).min(1.0))
    }
}

/// The update was cancelled
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

/// 楽曲データベース更新1回分の依頼内容、進捗、中断、書き込みの保留を受け渡す。更新スレッドと画面側のスレッドから使う。
///
/// One song database update: what to update, its progress, cancellation, and when writes must be held back.
/// Shared between the updating thread and the thread showing progress.
pub struct SongUpdateTask {
    path: Option<String>,
    roots: Vec<String>,
    rebuild_time: Option<i64>,
    write_held: Box<dyn Fn() -> bool + Send + Sync>,
    is_cancelled: AtomicBool,
    phase: Mutex<Phase>,
    // 更新スレッドだけが書く。 / Written by the updating thread only.
    found: AtomicI32,
    total: AtomicI32,
    processed: AtomicI32,
    updated: AtomicI32,
}

impl SongUpdateTask {
    /// - `path`: 更新するフォルダ。全ルートなら `None` / folder to update, or `None` for every root
    /// - `roots`: 楽曲ルートフォルダ / song roots
    /// - `rebuild_time`: 追加・変更・削除分だけの更新なら `None`。全更新なら始めた時刻(秒)で、中断した全更新に同じ値を渡すと、
    ///   登録し直した譜面を飛ばして続きから行う。 / `None` to update only added, changed and removed charts, or the time in
    ///   seconds a rebuild began; passing the same value again resumes an interrupted rebuild.
    /// - `write_held`: true の間はデータベースに書き込まない(プレイ中など) / no database writes while true, e.g. during play
    pub fn new(
        path: Option<String>,
        roots: Vec<String>,
        rebuild_time: Option<i64>,
        write_held: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            path,
            roots,
            rebuild_time,
            write_held: Box::new(write_held),
            is_cancelled: AtomicBool::new(false),
            phase: Mutex::new(Phase::Queued),
            found: AtomicI32::new(0),
            total: AtomicI32::new(0),
            processed: AtomicI32::new(0),
            updated: AtomicI32::new(0),
        }
    }

    /// 今から始める全更新の `rebuild_time`。 / `rebuild_time` for a rebuild starting now.
    pub fn new_rebuild_time() -> i64 {
        chrono::Utc::now().timestamp()
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn roots(&self) -> &[String] {
        &self.roots
    }

    pub fn rebuild_time(&self) -> Option<i64> {
        self.rebuild_time
    }

    pub fn is_rebuild(&self) -> bool {
        self.rebuild_time.is_some()
    }

    pub fn progress(&self) -> Progress {
        Progress {
            phase: *self.phase.lock().unwrap_or_else(PoisonError::into_inner),
            found: self.found.load(Relaxed),
            total: self.total.load(Relaxed),
            processed: self.processed.load(Relaxed),
            updated: self.updated.load(Relaxed),
        }
    }

    /// 区切りのよいところで更新を終える。確定済みの分は残る。 / Stops soon; charts already committed are kept.
    pub fn cancel(&self) {
        self.is_cancelled.store(true, Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.is_cancelled.load(Relaxed)
    }

    pub(super) fn is_write_held(&self) -> bool {
        (self.write_held)()
    }

    pub(super) fn check_cancelled(&self) -> Result<(), Cancelled> {
        if self.is_cancelled() {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }

    /// 書き込めるようになるまで待つ。 / Blocks until writes are allowed.
    pub(super) fn await_writable(&self) -> Result<(), Cancelled> {
        self.check_cancelled()?;
        if !self.is_write_held() {
            return Ok(());
        }
        let resumed = self.progress().phase;
        self.set_phase(Phase::Waiting);
        let mut result = Ok(());
        while result.is_ok() && self.is_write_held() {
            thread::sleep(POLL);
            result = self.check_cancelled();
        }
        self.set_phase(resumed);
        result
    }

    pub(super) fn set_phase(&self, phase: Phase) {
        *self.phase.lock().unwrap_or_else(PoisonError::into_inner) = phase;
    }

    pub(super) fn set_total(&self, total: i32) {
        self.total.store(total, Relaxed);
    }

    pub(super) fn add_found(&self, count: usize) {
        self.found.fetch_add(count as i32, Relaxed);
    }

    pub(super) fn add_processed(&self, count: usize) {
        self.processed.fetch_add(count as i32, Relaxed);
    }

    pub(super) fn add_updated(&self, count: usize) {
        self.updated.fetch_add(count as i32, Relaxed);
    }
}

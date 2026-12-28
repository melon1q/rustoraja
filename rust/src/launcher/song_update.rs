use std::sync::Arc;

use crate::song::SongUpdateTask;
use crate::song::song_update_task::Phase;

/// 更新中に表示する文
pub fn progress_text(task: &SongUpdateTask) -> String {
    if task.is_cancelled() {
        return "Loading songs: stopping…".into();
    }
    let progress = task.progress();
    match progress.phase {
        Phase::Queued | Phase::Scanning => {
            format!("Looking for charts… {} found", progress.found)
        }
        Phase::Updating | Phase::Waiting => format!(
            "Loading songs: {} / {} charts ({} updated)",
            progress.processed, progress.total, progress.updated
        ),
        Phase::Finishing | Phase::Ended => "Loading songs: finishing…".into(),
    }
}

/// 更新が終わったときに表示する文
pub fn result_text(task: &SongUpdateTask, is_completed: bool) -> String {
    let updated = task.progress().updated;
    if is_completed {
        format!("Songs loaded ({updated} charts updated)")
    } else if task.is_cancelled() {
        format!("Song loading stopped ({updated} charts updated)")
    } else {
        "Songs could not be loaded completely. See the log for details.".into()
    }
}

/// 中断した更新をゲームで続けるための値([`Launch::continued_song_update`])。
/// 全ルートの差分更新は、フォルダ単位の依頼も含む。
///
/// A differential update of every root covers single folders too.
///
/// [`Launch::continued_song_update`]: crate::main_controller::Launch::continued_song_update
pub fn continued_update(unfinished: &[Arc<SongUpdateTask>]) -> Option<Option<i64>> {
    unfinished.iter().map(|task| task.rebuild_time()).max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_updates_are_handed_over() {
        let task = |path: Option<&str>, rebuild_time| {
            let path = path.map(Into::into);
            Arc::new(SongUpdateTask::new(path, vec![], rebuild_time, || false))
        };
        assert_eq!(continued_update(&[]), None);
        assert_eq!(continued_update(&[task(Some("a"), None)]), Some(None));
        let rebuild = [task(Some("a"), None), task(None, Some(7))];
        assert_eq!(continued_update(&rebuild), Some(Some(7)));
    }

    #[test]
    fn texts() {
        let task = SongUpdateTask::new(None, vec![], None, || false);
        assert_eq!(progress_text(&task), "Looking for charts… 0 found");
        assert!(result_text(&task, false).starts_with("Songs could not"));
        task.cancel();
        assert_eq!(progress_text(&task), "Loading songs: stopping…");
        assert!(result_text(&task, false).starts_with("Song loading stopped"));
        assert!(result_text(&task, true).starts_with("Songs loaded"));
    }
}

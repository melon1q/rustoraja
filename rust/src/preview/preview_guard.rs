//! スキンプレビューの処理中かどうか(スレッドごと)。
//!
//! プレビューのスキン読み込みと描画は [`call`] の中で行う。音の再生・設定やスコアの保存・IR送信などの入口は
//! [`blocks`] を確認し、プレビュー中なら何もしない。

use std::cell::RefCell;
use std::sync::Arc;

use super::PreviewSandbox;

thread_local! {
    static CURRENT: RefCell<Option<Arc<PreviewSandbox>>> = const { RefCell::new(None) };
}

/// プレビュー中ならその隔離環境
pub fn current() -> Option<Arc<PreviewSandbox>> {
    CURRENT.with_borrow(Clone::clone)
}

pub fn is_active() -> bool {
    CURRENT.with_borrow(Option::is_some)
}

/// 副作用のある処理の入口で呼ぶ。プレビュー中なら記録して `true` を返すので、呼び出し側は処理をせずに戻る。
/// `action` は止めた処理の名前(記録・テスト用)
pub fn blocks(action: &str) -> bool {
    let sandbox = current();
    if let Some(sandbox) = &sandbox {
        sandbox.record_blocked(action);
    }
    sandbox.is_some()
}

pub fn call<T>(sandbox: Arc<PreviewSandbox>, action: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<PreviewSandbox>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }
    let _restore = Restore(CURRENT.replace(Some(sandbox)));
    action()
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::Path;

    use super::*;

    #[test]
    fn records_blocked_actions_only_inside_a_preview() {
        assert!(!blocks("save"));
        let outer = Arc::new(PreviewSandbox::default());
        let inner = Arc::new(PreviewSandbox::default());
        call(outer.clone(), || {
            assert!(is_active() && blocks("save") && blocks("save") && blocks("sound"));
            let failed = catch_unwind(AssertUnwindSafe(|| {
                call(inner.clone(), || {
                    assert!(blocks("inner"));
                    panic!("inner preview failed");
                })
            }));
            assert!(failed.is_err() && Arc::ptr_eq(&current().unwrap(), &outer));
        });
        assert!(!is_active());
        assert_eq!(outer.blocked_count(None), 3);
        assert_eq!(outer.blocked_count(Some("save")), 2);
        assert_eq!(outer.blocked_count(Some("inner")), 0);
        assert_eq!(inner.blocked_count(None), 1);
    }

    #[test]
    fn keeps_files_by_normalized_path() {
        let sandbox = PreviewSandbox::default();
        sandbox.write_file(Path::new("skin/a/../b.lua"), b"x");
        assert_eq!(
            sandbox.read_file(Path::new("./skin/b.lua")),
            Some(b"x".into())
        );
        assert!(!sandbox.has_file(Path::new("skin/a/b.lua")));
        assert_eq!(sandbox.file_count(), 1);
    }
}

//! `java.nio.file.Path` のうち、標準ライブラリにない操作

use std::path::{Component, Path, PathBuf};

/// `.` と `..` を、ファイルシステムを見ずに取り除く
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match result.components().next_back() {
                Some(Component::Normal(_)) => {
                    result.pop();
                }
                // ルートの親はルート
                Some(Component::RootDir) => {}
                _ => result.push(component),
            },
            _ => result.push(component),
        }
    }
    result
}

pub(crate) fn absolute(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return std::env::current_dir().unwrap_or_default();
    }
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

/// 最後の要素の名前。無ければパス全体
pub(crate) fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_without_the_file_system() {
        let normalized = |path: &str| normalize(Path::new(path)).display().to_string();
        assert_eq!(normalized("a/./b/../c"), "a/c");
        assert_eq!(normalized("../a/../../b"), "../../b");
        assert_eq!(normalized("/../a"), "/a");
        assert_eq!(normalized("a/.."), "");
    }
}

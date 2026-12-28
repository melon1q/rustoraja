//! `java.nio.file.Path` のうち、標準ライブラリにない操作

use std::io;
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

/// リンクをたどった絶対パス。Windows でも `\\?\` は付けない。Java はその形のパスを受け付けない
pub(crate) fn real(path: &Path) -> io::Result<PathBuf> {
    let real = path.canonicalize()?;
    Ok(real.to_str().and_then(without_verbatim).unwrap_or(real))
}

fn without_verbatim(path: &str) -> Option<PathBuf> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}").into());
    }
    // ドライブ以外の `\\?\Volume{…}` などは、この接頭辞がなければ意味が変わる
    (rest.as_bytes().get(1) == Some(&b':')).then(|| rest.into())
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

    #[test]
    fn verbatim_prefixes_are_removed() {
        let plain = |path| without_verbatim(path).map(|path| path.display().to_string());
        assert_eq!(plain(r"\\?\C:\a b").as_deref(), Some(r"C:\a b"));
        assert_eq!(plain(r"\\?\UNC\pc\bms").as_deref(), Some(r"\\pc\bms"));
        assert_eq!(plain(r"\\?\Volume{1}\a"), None);
        assert_eq!(plain("/a"), None);
    }
}

//! スキンが使うファイル。`*` を含むパスは、設定で選んだファイルか、当てはまるファイルのどれか

use std::fs;
use std::path::{Path, PathBuf};

use crate::java_random::JavaRandom;

/// `*` を含むパスと、代わりに使うファイル名
pub type FileMap = Vec<(String, String)>;

/// `*` の後ろ。`|` で挟まれた部分は除く
fn suffix(pattern: &str) -> Option<String> {
    let star = pattern.rfind('*')?;
    let rest = &pattern[star + 1..];
    let (Some(first), Some(last)) = (pattern.find('|'), pattern.rfind('|')) else {
        return Some(rest.to_owned());
    };
    let head = pattern.get(star + 1..first).unwrap_or_default();
    Some(format!("{head}{}", &pattern[last + 1..]))
}

/// `*` を含むパスに当てはまるファイルのどれか
pub fn random_file(pattern: &str) -> Option<PathBuf> {
    let suffix = suffix(pattern)?.to_lowercase();
    let directory = pattern
        .rfind('/')
        .map_or(pattern, |slash| &pattern[..slash]);
    let files = fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.path());
    let is_match = |path: &PathBuf| path.to_string_lossy().to_lowercase().ends_with(&suffix);
    let mut files: Vec<_> = files.filter(is_match).collect();
    files.sort();
    let index = (JavaRandom::from_entropy().next_double() * files.len() as f64) as usize;
    (index < files.len()).then(|| files.swap_remove(index))
}

/// 選んだファイルに置き換えたパス
fn mapped(path: &str, files: &FileMap) -> Option<PathBuf> {
    let (key, name) = files
        .iter()
        .find(|(key, _)| path.starts_with(key.as_str()))?;
    let rest = &path[key.len()..];
    let wildcard = key.rfind('*');
    let base = key[..wildcard.unwrap_or(key.len())]
        .rfind('/')
        .map_or(0, |slash| slash + 1);
    // 設定画面はファイル名全体を保存する。`*` に当たる部分だけの古い値では、その前を残す
    let is_full_name = wildcard.is_none_or(|wildcard| {
        let prefix = &key[base..wildcard];
        name.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    });
    let end = if is_full_name {
        base
    } else {
        wildcard.unwrap_or(base)
    };
    Some(PathBuf::from(format!("{}{name}{rest}", &key[..end])))
}

pub fn resolve(path: &str, files: &FileMap) -> PathBuf {
    mapped(path, files)
        .or_else(|| random_file(path))
        .unwrap_or_else(|| PathBuf::from(path))
}

/// スキンのファイルからの相対パス
pub fn resolve_in(directory: &Path, path: &str, files: &FileMap) -> PathBuf {
    resolve(&format!("{}/{path}", directory.display()), files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes() {
        assert_eq!(suffix("a/*.png").unwrap(), ".png");
        assert_eq!(suffix("a/*.png|x|.bmp").unwrap(), ".png.bmp");
        assert_eq!(suffix("a/*.png|x|").unwrap(), ".png");
        assert_eq!(suffix("a/b.png"), None);
    }

    #[test]
    fn selected_files_replace_the_pattern() {
        let map = |key: &str, name: &str| vec![(key.to_owned(), name.to_owned())];
        let path = |path: &str, files: &FileMap| resolve(path, files).display().to_string();
        assert_eq!(
            path("s/bg/*.png", &map("s/bg/*.png", "b.png")),
            "s/bg/b.png"
        );
        assert_eq!(path("s/bg/*/c.png", &map("s/bg/*", "b")), "s/bg/b/c.png");
        assert_eq!(
            path("s/bg_*.png", &map("s/bg_*.png", "BG_1.png")),
            "s/BG_1.png"
        );
        assert_eq!(
            path("s/bg_*.png", &map("s/bg_*.png", "1.png")),
            "s/bg_1.png"
        );
        assert_eq!(path("s/x.png", &map("s/bg_*.png", "1.png")), "s/x.png");

        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("a.PNG"), "").unwrap();
        fs::write(directory.path().join("a.txt"), "").unwrap();
        let file = resolve_in(directory.path(), "*.png", &Vec::new());
        assert_eq!(file, directory.path().join("a.PNG"));
        let missing = resolve_in(directory.path(), "*.bmp", &Vec::new());
        assert_eq!(missing, directory.path().join("*.bmp"));
    }
}

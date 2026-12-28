use std::path::{MAIN_SEPARATOR, Path};

/// 楽曲のルートフォルダを加える。`working` の中のフォルダは相対パスにする。登録済みのフォルダか、
/// その中のフォルダなら加えない。加えたら、設定に残したパスを返す
pub fn add_song_root(roots: &mut Vec<String>, folder: &Path, working: &Path) -> Option<String> {
    let relative = { folder.strip_prefix(working).ok() }.filter(|path| *path != Path::new(""));
    let path = relative.unwrap_or(folder).to_string_lossy().into_owned();
    let is_inside = |root: &String| {
        let rest = path.strip_prefix(root.as_str());
        rest.is_some_and(|rest| {
            rest.is_empty() || root.ends_with(MAIN_SEPARATOR) || rest.starts_with(MAIN_SEPARATOR)
        })
    };
    if roots.iter().any(is_inside) {
        return None;
    }
    roots.push(path.clone());
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_folders_are_not_added_again() {
        let working = std::env::temp_dir().join("beatoraja");
        let mut roots = Vec::new();
        let mut add = |path: &Path| add_song_root(&mut roots, path, &working);
        assert_eq!(add(&working.join("songs")), Some("songs".into()));
        assert_eq!(add(&working.join("songs")), None);
        assert_eq!(add(&working.join("songs").join("new")), None);
        assert_eq!(add(&working.join("songs2")), Some("songs2".into()));
        let other = std::env::temp_dir().join("other");
        assert_eq!(add(&other), Some(other.to_string_lossy().into_owned()));
        assert_eq!(add(&other.join("a")), None);
        // the working folder itself has no shorter name
        assert_eq!(add(&working), Some(working.to_string_lossy().into_owned()));
        assert_eq!(roots.len(), 4);
    }
}

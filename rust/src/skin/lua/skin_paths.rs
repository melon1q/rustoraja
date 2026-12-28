use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

/// スクリプトが触れるファイルを、スキンのディレクトリの中だけに限る
#[derive(Clone, Default)]
pub struct SkinPaths {
    root: Rc<RefCell<Option<PathBuf>>>,
}

/// 絶対パスにして `.` と `..` を取り除く。リンクは辿らない
pub fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    normalized
}

impl SkinPaths {
    pub fn set_root(&self, directory: &Path) {
        *self.root.borrow_mut() = Some(absolute(directory));
    }

    fn root(&self) -> Result<PathBuf, String> {
        let root = self.root.borrow().clone();
        root.ok_or_else(|| "skin directory is not specified".to_owned())
    }

    /// 相対パスは、作業ディレクトリから見てスキンの中ならそこ、そうでなければスキンのディレクトリから見たもの
    pub fn locate(&self, path: &str) -> Result<PathBuf, String> {
        let root = &self.root()?;
        let from_working_directory = absolute(Path::new(path));
        let is_inside = Path::new(path).is_absolute() || from_working_directory.starts_with(root);
        let resolved = if is_inside {
            from_working_directory
        } else {
            absolute(&root.join(path))
        };
        if resolved.starts_with(root) {
            Ok(resolved)
        } else {
            Err(format!("skin file access denied: {path}"))
        }
    }

    /// [`SkinPaths::locate`] と同じ。リンクは、行き先がどこでも使えない
    pub fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let resolved = self.locate(path)?;
        let mut component = self.root()?;
        let relative = resolved.strip_prefix(&component).unwrap_or(&resolved);
        let relative = relative.to_path_buf();
        let mut names = relative.components();
        loop {
            if component.is_symlink() {
                return Err("skin symbolic link access denied".to_owned());
            }
            match names.next() {
                Some(name) => component.push(name),
                None => return Ok(resolved),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_below_the_skin_are_reachable() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap().join("skin");
        std::fs::create_dir(&root).unwrap();
        let paths = SkinPaths::default();
        assert!(paths.resolve("a.txt").is_err());
        paths.set_root(&root);
        assert_eq!(paths.resolve("a/../b.txt"), Ok(root.join("b.txt")));
        assert!(paths.resolve("../a.txt").is_err());
        assert!(paths.resolve("/etc/passwd").is_err());
        let inside = root.join("c.txt");
        assert_eq!(paths.resolve(&inside.to_string_lossy()), Ok(inside));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", root.join("link")).unwrap();
            assert!(paths.resolve("link/passwd").is_err());
        }
    }
}

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::{TableData, Validatable, gdx_json, java_path};

pub const FILE_NAME: &str = "default.json";

/// Explicit edit session for the local, launcher-managed table.
#[derive(Debug)]
pub struct LocalTableFile {
    path: PathBuf,
    /// Contents the edits started from
    original: Option<Vec<u8>>,
}

impl LocalTableFile {
    pub fn new(path: &Path) -> Self {
        Self {
            path: java_path::absolute(path),
            original: None,
        }
    }

    pub fn load(&mut self) -> io::Result<TableData> {
        let bytes = self.read_existing()?;
        let table = match &bytes {
            None => TableData {
                name: "New Table".into(),
                ..TableData::default()
            },
            Some(bytes) => decode(&String::from_utf8_lossy(bytes), true)?,
        };
        self.original = bytes;
        Ok(table)
    }

    pub fn save(&mut self, draft: &TableData) -> io::Result<()> {
        // Shrinking removes transient chart metadata; never mutate the editor's live rows.
        let mut copy = decode(&draft.to_json(), false)?;
        copy.shrink();
        let bytes = copy.to_json().into_bytes();
        let directory = self.path.parent().unwrap_or(&self.path);
        fs::create_dir_all(directory)?;
        let (temporary, mut file) = create_temporary(directory)?;
        let result = file
            .write_all(&bytes)
            .and_then(|()| self.replace(&temporary));
        drop(file);
        if result.is_ok() {
            self.original = Some(bytes);
        } else {
            // 元の表はそのまま残っている
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn replace(&self, temporary: &Path) -> io::Result<()> {
        if self.original != self.read_existing()? {
            let message = "The table changed on disk. Cancel and reopen it before saving.";
            return Err(io::Error::other(message));
        }
        fs::rename(temporary, &self.path)
    }

    fn read_existing(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

fn create_temporary(directory: &Path) -> io::Result<(PathBuf, fs::File)> {
    let process = std::process::id();
    let mut number = 0;
    loop {
        let path = directory.join(format!(".local-table-{process}-{number}.tmp"));
        match fs::File::create_new(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            result => return Ok((path, result?)),
        }
    }
}

fn decode(text: &str, allow_empty_draft: bool) -> io::Result<TableData> {
    let mut table: TableData = gdx_json::from_str(text).map_err(|error| {
        io::Error::other(format!("The local table could not be read. ({error})"))
    })?;
    // Older launchers wrote named drafts before any folder or course was added.
    let empty_draft = allow_empty_draft
        && !table.name.is_empty()
        && table.folders.is_empty()
        && table.courses.is_empty();
    if table.validate() || empty_draft {
        return Ok(table);
    }
    let message = "The table needs a name and at least one valid folder or course.";
    Err(io::Error::other(message))
}

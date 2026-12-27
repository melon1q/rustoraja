use std::fs;
use std::path::{Path, PathBuf};

use log::{error, warn};

use crate::{CourseData, Validatable, gdx_json, safe_files};

/// コースデータへのアクセス
#[derive(Debug, Clone)]
pub struct CourseDataAccessor {
    directory: PathBuf,
}

fn is_course_file(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.is_file() && name.len() > ".json".len() && name.to_lowercase().ends_with(".json")
}

fn valid(course: Option<CourseData>) -> Option<CourseData> {
    course.and_then(|mut course| course.validate().then_some(course))
}

fn read_file(path: &Path) -> Vec<CourseData> {
    let text = match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            let path = path.display();
            warn!("コースデータの読み込み失敗 : {path} : {error}");
            return Vec::new();
        }
    };
    if let Ok(Some(courses)) = gdx_json::from_str::<Option<Vec<Option<CourseData>>>>(&text) {
        return courses.into_iter().filter_map(valid).collect();
    }
    // A single course object is supported as well.
    match gdx_json::from_str(&text).map(valid) {
        Ok(Some(course)) => return vec![course],
        Ok(None) => warn!("コースデータが不正です : {}", path.display()),
        Err(error) => {
            let path = path.display();
            warn!("コースデータの読み込み失敗 : {path} : {error}");
        }
    }
    Vec::new()
}

impl CourseDataAccessor {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        // 作れなければ、読むコースがないのと同じ
        let _ = fs::create_dir_all(&directory);
        Self { directory }
    }

    fn files(&self) -> Vec<PathBuf> {
        match fs::read_dir(&self.directory) {
            Ok(entries) => {
                let paths = entries.flatten().map(|entry| entry.path());
                paths.filter(|path| is_course_file(path)).collect()
            }
            Err(error) => {
                error!("{}: {error}", self.directory.display());
                Vec::new()
            }
        }
    }

    /// 全てのコースデータを読み込む
    pub fn read_all(&self) -> Vec<CourseData> {
        self.files()
            .iter()
            .flat_map(|path| read_file(path))
            .collect()
    }

    pub fn read_all_names(&self) -> Vec<String> {
        let files = self.files().into_iter();
        // ここに来るのは .json で終わる名前だけ
        files
            .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
            .collect()
    }

    /// 大文字小文字の違いは、同じ名前のファイルがなければ無視する
    pub fn read(&self, name: &str) -> Vec<CourseData> {
        let name = format!("{name}.json");
        let mut path = self.directory.join(&name);
        if !path.is_file() {
            let same = |path: &PathBuf| {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                file.to_lowercase() == name.to_lowercase()
            };
            path = self.files().into_iter().find(same).unwrap_or(path);
        }
        read_file(&path)
    }

    /// コースデータを保存する
    pub fn write(&self, name: &str, courses: &mut [CourseData]) {
        courses.iter_mut().for_each(CourseData::shrink);
        let path = self.directory.join(format!("{name}.json"));
        let json = gdx_json::to_string(courses);
        if let Err(error) = safe_files::write(&path, json.as_bytes()) {
            error!("{}: {error}", path.display());
        }
    }
}

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use log::error;
use serde::{Deserialize, Deserializer, Serialize};

use crate::song::SongData;
use crate::{CourseData, Validatable, gdx_json, safe_files};

/// 難易度表データ
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableData {
    /// 難易度表URL
    pub url: String,
    /// 難易度表名
    pub name: String,
    pub tag: String,
    #[serde(rename = "folder", deserialize_with = "skip_null")]
    pub folders: Vec<TableFolder>,
    #[serde(rename = "course", deserialize_with = "skip_null")]
    pub courses: Vec<CourseData>,
}

/// 難易度表のフォルダ
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableFolder {
    pub name: String,
    #[serde(deserialize_with = "skip_null")]
    pub songs: Vec<SongData>,
}

/// `validate` で取り除かれる null の要素は、読むときに飛ばす
fn skip_null<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let elements = Vec::<Option<T>>::deserialize(deserializer)?;
    Ok(elements.into_iter().flatten().collect())
}

enum Format {
    Gzip,
    Json,
}

impl Format {
    fn of(path: &Path) -> Option<Self> {
        let path = path.to_string_lossy().to_lowercase();
        if path.ends_with(".bmt") {
            Some(Self::Gzip)
        } else {
            path.ends_with(".json").then_some(Self::Json)
        }
    }
}

impl TableData {
    pub fn shrink(&mut self) {
        self.courses.iter_mut().for_each(CourseData::shrink);
        self.folders.iter_mut().for_each(TableFolder::shrink);
    }

    /// 表のファイル (`.bmt` または `.json`) を読む。使えない表は `None`
    pub fn read(path: &Path) -> Option<Self> {
        let bytes = match Format::of(path)? {
            Format::Gzip => {
                let mut bytes = Vec::new();
                let mut file = GzDecoder::new(fs::File::open(path).ok()?);
                file.read_to_end(&mut bytes).ok()?;
                bytes
            }
            Format::Json => fs::read(path).ok()?,
        };
        let mut table: Self = gdx_json::from_str(&String::from_utf8_lossy(&bytes)).ok()?;
        table.validate().then_some(table)
    }

    pub fn write(&mut self, path: &Path) {
        self.shrink();
        let json = self.to_json().into_bytes();
        let result = match Format::of(path) {
            Some(Format::Gzip) => gzip(&json).and_then(|bytes| safe_files::write(path, &bytes)),
            Some(Format::Json) => safe_files::write(path, &json),
            None => Ok(()),
        };
        if let Err(error) = result {
            error!("難易度表を保存できません: {} : {error}", path.display());
        }
    }

    pub fn to_json(&self) -> String {
        gdx_json::to_string(self)
    }
}

fn gzip(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    encoder.finish()
}

impl Validatable for TableData {
    fn validate(&mut self) -> bool {
        if self.name.is_empty() {
            return false;
        }
        self.folders.retain_mut(TableFolder::validate);
        self.courses.retain_mut(CourseData::validate);
        !(self.folders.is_empty() && self.courses.is_empty())
    }
}

impl TableFolder {
    pub fn shrink(&mut self) {
        self.songs.iter_mut().for_each(SongData::shrink);
    }
}

impl Validatable for TableFolder {
    fn validate(&mut self) -> bool {
        self.songs.retain_mut(SongData::validate);
        !self.name.is_empty() && !self.songs.is_empty()
    }
}

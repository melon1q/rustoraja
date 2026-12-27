use std::fmt::Debug;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 譜面データの取得元
pub trait ChartSource: Debug + Send + Sync {
    /// 譜面の場所。拡張子で譜面の形式を判別する
    fn location(&self) -> Option<&str>;

    fn read(&self) -> io::Result<Vec<u8>>;

    /// ファイルから取得する場合はそのパス
    fn path(&self) -> Option<&Path> {
        None
    }
}

/// ファイル
#[derive(Debug, Clone)]
pub struct PathChartSource {
    path: PathBuf,
    location: String,
}

impl PathChartSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let location = path.to_string_lossy().into_owned();
        Self { path, location }
    }
}

impl ChartSource for PathChartSource {
    fn location(&self) -> Option<&str> {
        Some(&self.location)
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        fs::read(&self.path)
    }

    fn path(&self) -> Option<&Path> {
        Some(&self.path)
    }
}

/// メモリ上のデータ
#[derive(Clone)]
pub struct ByteArrayChartSource {
    location: Option<String>,
    data: Arc<[u8]>,
}

impl ByteArrayChartSource {
    pub fn new(location: Option<String>, data: impl Into<Arc<[u8]>>) -> Self {
        let data = data.into();
        Self { location, data }
    }
}

impl Debug for ByteArrayChartSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByteArrayChartSource")
            .field("location", &self.location)
            .field("size", &self.data.len())
            .finish()
    }
}

impl ChartSource for ByteArrayChartSource {
    fn location(&self) -> Option<&str> {
        self.location.as_deref()
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        Ok(self.data.to_vec())
    }
}

/// 譜面のデコードに必要な情報
#[derive(Debug, Clone)]
pub struct ChartInformation {
    pub source: Arc<dyn ChartSource>,
    /// 種類が未指定のロングノートの種類
    pub lntype: i32,
    /// `#RANDOM` で選択された値
    pub selected_randoms: Option<Vec<i32>>,
}

impl ChartInformation {
    pub fn new(
        source: impl ChartSource + 'static,
        lntype: i32,
        selected_randoms: Option<Vec<i32>>,
    ) -> Self {
        Self {
            source: Arc::new(source),
            lntype,
            selected_randoms,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.source.path()
    }
}

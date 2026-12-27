use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, thread};

use log::{error, warn};
use sha2::{Digest, Sha256};

use crate::bms::model::{Mode, to_hex};
use crate::bms::table::{self, DifficultyTable, DifficultyTableElement, TableError};
use crate::course_data::TrophyData;
use crate::song::SongData;
use crate::{CourseData, CourseDataConstraint, TableData, TableFolder, Validatable};

/// 難易度表データアクセス用クラス
#[derive(Debug, Clone)]
pub struct TableDataAccessor {
    directory: PathBuf,
}

/// 表の URL に対応する保存ファイルの名前
pub fn file_name(url: &str) -> String {
    to_hex(&Sha256::digest(url)) + ".bmt"
}

fn is_table_file(name: &str) -> bool {
    name.to_lowercase().ends_with(".bmt")
}

impl TableDataAccessor {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    /// 保存フォルダにあるファイルの名前と場所
    fn files(&self) -> io::Result<Vec<(String, PathBuf)>> {
        let file = |entry: io::Result<fs::DirEntry>| {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Ok((name.into_owned(), path))
        };
        fs::read_dir(&self.directory)?.map(file).collect()
    }

    /// 難易度表を取得して保存する
    pub fn update_table_data(&self, urls: &[String]) {
        let next = AtomicUsize::new(0);
        let threads = thread::available_parallelism().map_or(1, usize::from);
        thread::scope(|scope| {
            for _ in 0..threads.min(urls.len()) {
                scope.spawn(|| {
                    while let Some(url) = urls.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if let Some(mut table) = DifficultyTableAccessor::new(url).read() {
                            self.write(&mut table);
                        }
                    }
                });
            }
        });
    }

    /// 登録されている難易度表をすべて取り直す。取得できた表だけを置き換え、取得できなかった表は保存済みのものを残す。
    /// 登録から外れた表の保存ファイル(.bmt)は消す。
    ///
    /// Downloads every registered table again. Only tables that were fetched are replaced; a table that failed keeps its
    /// saved copy. Saved files of tables no longer registered are removed.
    pub fn reload_all_table_data(&self, urls: &[String]) {
        self.update_table_data(urls);
        let registered: HashSet<_> = urls.iter().map(|url| file_name(url)).collect();
        let files = match self.files() {
            Ok(files) => files,
            Err(error) => {
                let directory = self.directory.display();
                warn!("難易度表フォルダを読めません: {directory} : {error}");
                return;
            }
        };
        for (name, path) in files {
            if is_table_file(&name)
                && !registered.contains(&name)
                && let Err(error) = fs::remove_file(&path)
            {
                let path = path.display();
                warn!("難易度表のキャッシュを削除できません: {path} : {error}");
            }
        }
    }

    /// まだ保存されていない難易度表だけを取得する
    pub fn load_new_table_data(&self, urls: &[String]) {
        let saved = self.files().unwrap_or_default();
        let saved: HashSet<_> = saved.into_iter().map(|(name, _)| name).collect();
        let new = urls.iter().filter(|url| !saved.contains(&file_name(url)));
        self.update_table_data(&new.cloned().collect::<Vec<_>>());
    }

    /// 保存されている表の名前。フォルダを読めなければ `None`
    pub fn read_local_table_names(
        &self,
        urls: &[String],
    ) -> Option<HashMap<String, Option<String>>> {
        let files = self.files().ok()?.into_iter();
        let names: HashMap<_, _> = files
            .filter(|(name, _)| is_table_file(name))
            .filter_map(|(name, path)| Some((name, TableData::read(&path)?.name)))
            .collect();
        let name = |url: &String| (url.clone(), names.get(&file_name(url)).cloned());
        Some(urls.iter().map(name).collect())
    }

    /// 難易度表データをキャッシュする
    pub fn write(&self, table: &mut TableData) {
        self.write_as(table, &file_name(&table.url));
    }

    pub fn write_as(&self, table: &mut TableData, filename: &str) {
        table.write(&self.directory.join(filename));
    }

    /// 全てのキャッシュされた難易度表データを読み込む
    pub fn read_all(&self) -> Vec<TableData> {
        self.read_all_except("")
    }

    pub fn read_all_except(&self, filename: &str) -> Vec<TableData> {
        match self.files() {
            Ok(files) => {
                let files = files.into_iter().filter(|(name, _)| name != filename);
                files
                    .filter_map(|(_, path)| TableData::read(&path))
                    .collect()
            }
            Err(error) => {
                error!("{}: {error}", self.directory.display());
                Vec::new()
            }
        }
    }

    /// 指定した URL のキャッシュされた難易度表データを読み込む
    pub fn read_cache(&self, url: &str) -> Option<TableData> {
        self.read(&file_name(url))
    }

    pub fn read(&self, filename: &str) -> Option<TableData> {
        TableData::read(&self.directory.join(Path::new(filename)))
    }
}

/// 難易度表の取得元
pub trait TableAccessor {
    fn name(&self) -> &str;
    /// 取得できなければ `None`
    fn read(&self) -> Option<TableData>;
}

/// Web 上の難易度表
#[derive(Debug, Clone)]
pub struct DifficultyTableAccessor {
    url: String,
}

impl DifficultyTableAccessor {
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }

    fn fetch(&self) -> Result<TableData, TableError> {
        let mut source = DifficultyTable::default();
        if self.url.ends_with(".json") {
            source.head_url.clone_from(&self.url);
        } else {
            source.source_url.clone_from(&self.url);
        }
        table::decode(&mut source)?;
        let mut table = table_data(&self.url, &source)?;
        if table.validate() {
            Ok(table)
        } else {
            Err(TableError::Unreadable("難易度表の値が不正です".into()))
        }
    }
}

impl TableAccessor for DifficultyTableAccessor {
    fn name(&self) -> &str {
        &self.url
    }

    fn read(&self) -> Option<TableData> {
        let table = self.fetch();
        if let Err(error) = &table {
            warn!("難易度表 - {}の読み込み失敗。 : {error}", self.url);
        }
        table.ok()
    }
}

fn table_data(url: &str, source: &DifficultyTable) -> Result<TableData, TableError> {
    let tag = source.tag()?;
    let default_mode = source.mode()?.and_then(Mode::from_hint);
    let elements = source.sorted_elements()?;
    let mut folders = Vec::new();
    for level in source.level_description() {
        let songs = elements.iter().filter(|element| element.level == level);
        let songs = songs.map(|element| song_data(element, default_mode));
        folders.push(TableFolder {
            name: format!("{}{level}", tag.unwrap_or("null")),
            songs: songs.collect::<Result<_, _>>()?,
        });
    }
    let mut courses = Vec::new();
    for source in source.courses.iter().flatten() {
        let songs = source.charts.iter();
        let songs = songs.map(|chart| song_data(chart, default_mode).map(Some));
        let constraint = source.constraint.iter();
        let trophies = source.trophy.iter().map(|trophy| TrophyData {
            name: Some(trophy.name.clone()),
            missrate: trophy.missrate as f32,
            scorerate: trophy.scorerate as f32,
        });
        courses.push(CourseData {
            name: source.name.clone(),
            songs: songs.collect::<Result<_, _>>()?,
            constraint: constraint
                .filter_map(|name| CourseDataConstraint::from_table_name(name))
                .collect(),
            trophy: trophies.map(Some).collect(),
            ..CourseData::default()
        });
    }
    Ok(TableData {
        url: url.into(),
        name: source.name()?.unwrap_or_default().into(),
        tag: tag.unwrap_or_default().into(),
        folders,
        courses,
    })
}

fn song_data(
    element: &DifficultyTableElement,
    default_mode: Option<Mode>,
) -> Result<SongData, TableError> {
    let owned = |text: Option<&str>| text.map(str::to_owned);
    let mut song = SongData::default();
    song.md5 = element.md5()?.unwrap_or_default().to_lowercase();
    song.title = element.title()?.unwrap_or_default().into();
    song.artist = element.artist()?.unwrap_or_default().into();
    song.url = owned(element.url()?);
    song.ipfs = owned(element.ipfs()?);
    song.org_md5 = element.parent_hashes();
    song.appendurl = owned(element.append_url()?);
    song.appendipfs = owned(element.append_ipfs()?);
    song.set_sha256(element.sha256()?.unwrap_or_default().to_lowercase());
    let mode = element.mode()?.and_then(Mode::from_hint).or(default_mode);
    song.mode = mode.map_or(0, Mode::id);
    Ok(song)
}

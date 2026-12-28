use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, RwLock};

use super::{Bar, GradeBar, SongSource, read, song_bars, song_bars_of, write};
use crate::java_path;
use crate::select::ModeFilter;
use crate::song::song_utils::{self, ROOT_CRC};
use crate::song::{FolderData, SongData};
use crate::table_data_accessor::TableAccessor;
use crate::{ClearType, ScoreData, TableData};

/// ランクの段階の数
const RANKS: usize = 28;

/// ディレクトリの選択バー
#[derive(Debug)]
pub struct DirectoryBar {
    pub kind: DirectoryKind,
    /// 不可視の譜面も表示するか
    pub shows_invisible_charts: bool,
    /// 子を並べ替えるか
    pub is_sortable: bool,
    status: RwLock<Status>,
}

#[derive(Debug)]
pub enum DirectoryKind {
    /// ファイルシステムのフォルダ。`folder` がなければ最上位
    Folder {
        folder: Option<FolderData>,
        crc: String,
    },
    /// ハッシュ集合を持ち、各ハッシュ値に該当する楽曲を含むフォルダ
    Hash {
        title: String,
        elements: Vec<SongData>,
    },
    /// 同じフォルダの譜面
    SameFolder { title: String, crc: String },
    /// 検索の結果
    Search(SearchWordBar),
    /// SQLで問い合わせた楽曲を表示する
    Command { title: String, sql: String },
    /// 決まったバーを含む
    Container { title: String, bars: Vec<Arc<Bar>> },
    /// 難易度表
    Table(TableBar),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchWordBar {
    pub text: String,
}

/// 難易度表
pub struct TableBar {
    pub accessor: Arc<dyn TableAccessor + Send + Sync>,
    contents: RwLock<Arc<TableContents>>,
}

#[derive(Debug, Default)]
pub struct TableContents {
    pub name: String,
    pub url: String,
    pub levels: Vec<Arc<Bar>>,
    pub grades: Vec<Arc<Bar>>,
}

#[derive(Debug, Clone)]
struct Status {
    /// クリアランプごとの譜面数
    lamps: [i32; ClearType::ALL.len()],
    ranks: [i32; RANKS],
}

impl Default for Status {
    fn default() -> Self {
        Self {
            lamps: [0; _],
            ranks: [0; _],
        }
    }
}

impl fmt::Debug for TableBar {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("TableBar")
            .field("accessor", &self.accessor.name())
            .field("contents", &self.contents)
            .finish()
    }
}

impl TableContents {
    /// コースの楽曲は、データベースにあるものに置き換える
    fn new(source: &SongSource, table: TableData) -> Self {
        let levels = table.folders.into_iter();
        let levels = levels.map(|folder| DirectoryBar::hash(folder.name, folder.songs).into());
        let levels = levels.collect();
        let courses = || table.courses.iter();
        let hashes: BTreeSet<&str> = courses()
            .flat_map(|course| course.songs.iter().flatten())
            .map(hash)
            .collect();
        let hashes: Vec<_> = hashes.into_iter().collect();
        let mut songs = source.database().songs_by_hashes(&hashes);
        let grades = courses().map(|course| {
            let mut course = course.clone();
            for element in course.songs.iter_mut().flatten() {
                let song = songs.iter_mut().find(|song| {
                    (!element.md5.is_empty() && element.md5 == song.md5)
                        || (!element.sha256().is_empty() && element.sha256() == song.sha256())
                });
                if let Some(song) = song {
                    song.merge(element);
                    *element = song.clone();
                }
            }
            GradeBar::new(course).into()
        });
        let grades = grades.collect();
        Self {
            name: table.name,
            url: table.url,
            levels,
            grades,
        }
    }
}

impl TableBar {
    pub fn new(
        source: &SongSource,
        table: TableData,
        accessor: Arc<dyn TableAccessor + Send + Sync>,
    ) -> Self {
        Self {
            accessor,
            contents: RwLock::new(Arc::new(TableContents::new(source, table))),
        }
    }

    pub fn contents(&self) -> Arc<TableContents> {
        read(&self.contents).clone()
    }

    pub fn set_table(&self, source: &SongSource, table: TableData) {
        let contents = TableContents::new(source, table);
        *write(&self.contents) = Arc::new(contents);
    }
}

/// 譜面を探すためのハッシュ。SHA256 を優先する
fn hash(song: &SongData) -> &str {
    if song.sha256().is_empty() {
        &song.md5
    } else {
        song.sha256()
    }
}

/// `path` にあるフォルダの、データベースでの ID
fn folder_crc(path: &str) -> String {
    let path = path.strip_suffix(std::path::MAIN_SEPARATOR).unwrap_or(path);
    let root = java_path::absolute(Path::new("")).join(".");
    song_utils::crc32(path, &[], &root.to_string_lossy())
}

impl From<DirectoryKind> for DirectoryBar {
    fn from(kind: DirectoryKind) -> Self {
        Self {
            kind,
            shows_invisible_charts: false,
            is_sortable: true,
            status: RwLock::default(),
        }
    }
}

impl DirectoryBar {
    /// 最上位のフォルダ
    pub fn root() -> Self {
        DirectoryKind::Folder {
            folder: None,
            crc: ROOT_CRC.into(),
        }
        .into()
    }

    pub fn hash(title: impl Into<String>, elements: Vec<SongData>) -> Self {
        DirectoryKind::Hash {
            title: title.into(),
            elements,
        }
        .into()
    }

    pub fn command(title: impl Into<String>, sql: impl Into<String>, invisible: bool) -> Self {
        Self {
            shows_invisible_charts: invisible,
            ..DirectoryKind::Command {
                title: title.into(),
                sql: sql.into(),
            }
            .into()
        }
    }

    pub fn container(title: impl Into<String>, bars: Vec<Arc<Bar>>) -> Self {
        DirectoryKind::Container {
            title: title.into(),
            bars,
        }
        .into()
    }

    pub fn search(text: impl Into<String>) -> Self {
        DirectoryKind::Search(SearchWordBar { text: text.into() }).into()
    }

    pub fn title(&self) -> String {
        match &self.kind {
            DirectoryKind::Folder { folder, .. } => folder
                .as_ref()
                .map_or_else(String::new, |folder| folder.title.clone()),
            DirectoryKind::Hash { title, .. }
            | DirectoryKind::SameFolder { title, .. }
            | DirectoryKind::Command { title, .. }
            | DirectoryKind::Container { title, .. } => title.clone(),
            DirectoryKind::Search(search) => format!("Search : '{}'", search.text),
            DirectoryKind::Table(table) => table.contents().name.clone(),
        }
    }

    pub fn table(&self) -> Option<&TableBar> {
        match &self.kind {
            DirectoryKind::Table(table) => Some(table),
            _ => None,
        }
    }

    pub fn folder(&self) -> Option<&FolderData> {
        match &self.kind {
            DirectoryKind::Folder { folder, .. } => folder.as_ref(),
            _ => None,
        }
    }

    /// 子のバー
    pub fn children(&self, source: &SongSource) -> Vec<Arc<Bar>> {
        let database = source.database();
        match &self.kind {
            DirectoryKind::Folder { crc, .. } => {
                let songs = database.songs_by("parent", crc);
                if !songs.is_empty() {
                    return song_bars(songs);
                }
                let folders = database.folders_by("parent", crc).into_iter();
                let bars = folders.map(|folder| {
                    let crc = folder_crc(&folder.path);
                    let folder = Some(folder);
                    Self::from(DirectoryKind::Folder { folder, crc }).into()
                });
                bars.collect()
            }
            DirectoryKind::Hash { elements, .. } => {
                song_bars_of(songs_of(source, elements), elements)
            }
            DirectoryKind::SameFolder { crc, .. } => song_bars(database.songs_by("folder", crc)),
            DirectoryKind::Search(search) => song_bars(database.songs_by_text(&search.text)),
            DirectoryKind::Command { sql, .. } => song_bars(source.query(sql)),
            DirectoryKind::Container { bars, .. } => {
                refresh_reviews(source, bars);
                bars.clone()
            }
            DirectoryKind::Table(table) => {
                let contents = table.contents();
                let bars = contents.levels.iter().chain(&contents.grades);
                bars.cloned().collect()
            }
        }
    }

    /// モードに合う子のバー。`same_folder` が false なら、同じフォルダの譜面は最初のものだけ
    pub fn filtered_children(
        &self,
        source: &SongSource,
        filter: ModeFilter,
        same_folder: bool,
    ) -> Vec<Arc<Bar>> {
        let mut folders = BTreeSet::new();
        let mut children = self.children(source);
        children.retain(|bar| {
            let Some(song) = bar.song() else { return true };
            let song = song.song();
            filter.matches(song.mode) && (folders.insert(song.folder.clone()) || same_folder)
        });
        children
    }

    /// 最も低いクリアランプ
    pub(super) fn lamp(&self, is_player: bool) -> i32 {
        if !is_player {
            return 0;
        }
        let lamps = self.lamps();
        let lamp = lamps.iter().position(|&count| count > 0);
        lamp.unwrap_or(0) as i32
    }

    /// クリアランプごとの譜面数
    pub fn lamps(&self) -> [i32; ClearType::ALL.len()] {
        read(&self.status).lamps
    }

    /// ランク(27 段階)ごとの譜面数
    pub fn ranks(&self) -> [i32; RANKS] {
        read(&self.status).ranks
    }

    /// クリアランプごとの譜面数を、数えずに決める(スキンプレビュー用)
    pub(crate) fn set_lamps(&self, lamps: [i32; ClearType::ALL.len()]) {
        write(&self.status).lamps = lamps;
    }

    pub fn clear(&self) {
        *write(&self.status) = Status::default();
    }

    /// 含まれる譜面のクリアランプとランクを数える
    pub fn update_folder_status(&self, source: &SongSource) {
        let database = source.database();
        let songs = match &self.kind {
            DirectoryKind::Folder { folder, .. } => {
                let path = folder.as_ref().map_or("", |folder| &folder.path);
                database.songs_by("parent", &folder_crc(path))
            }
            DirectoryKind::Hash { elements, .. } => songs_of(source, elements),
            DirectoryKind::Search(search) => database.songs_by_text(&search.text),
            DirectoryKind::Command { sql, .. } => source.query(sql),
            DirectoryKind::SameFolder { .. }
            | DirectoryKind::Container { .. }
            | DirectoryKind::Table(_) => return,
        };
        let filter = source.config.mode_filter();
        let mut status = Status::default();
        let count = |song: &SongData, score: Option<&ScoreData>| {
            if song.path().is_some() && filter.matches(song.mode) {
                status.count(score);
            }
        };
        let scores = source.scores();
        scores.read_scores(count, &songs, source.config.lnmode);
        *write(&self.status) = status;
    }
}

impl Status {
    fn count(&mut self, score: Option<&ScoreData>) {
        let Some(score) = score else {
            self.lamps[0] += 1;
            self.ranks[0] += 1;
            return;
        };
        if let Some(lamp) = self.lamps.get_mut(score.clear as usize) {
            *lamp += 1;
        }
        let maximum = i64::from(score.rule_max_score());
        let rank = if score.notes != 0 && maximum > 0 {
            i64::from(score.rule_score()) * 27 / maximum
        } else {
            0
        };
        self.ranks[(rank as usize).min(RANKS - 1)] += 1;
    }
}

fn songs_of(source: &SongSource, elements: &[SongData]) -> Vec<SongData> {
    let hashes: Vec<_> = elements.iter().map(hash).collect();
    source.database().songs_by_hashes(&hashes)
}

/// データベースにある、今の評価とお気に入りにする
fn refresh_reviews(source: &SongSource, bars: &[Arc<Bar>]) {
    let songs = || bars.iter().filter_map(|bar| bar.song());
    let current: Vec<_> = songs().map(|bar| bar.song()).collect();
    let mut hashes: Vec<_> = current.iter().map(|song| hash(song)).collect();
    hashes.retain(|hash| !hash.is_empty());
    hashes.sort_unstable();
    hashes.dedup();
    if hashes.is_empty() {
        return;
    }
    let latest = source.database().songs_by_hashes(&hashes);
    for bar in songs() {
        let song = bar.song();
        let updated = latest.iter().find(|updated| {
            (!song.sha256().is_empty() && song.sha256() == updated.sha256())
                || (!song.md5.is_empty() && song.md5 == updated.md5)
        });
        if let Some(updated) = updated {
            bar.update_song(|song| song.set_song_review(updated.review().cloned()));
        }
    }
}

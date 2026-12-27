//! 楽曲バーの管理

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use chrono::Utc;
use log::warn;
use serde::Deserialize;

use super::bar::{
    Bar, BarKind, DirectoryBar, DirectoryKind, ExecutableBar, GradeBar, REPLAYS, RandomCourseBar,
    RandomFolder, SongBar, SongLibrary, SongSource, TableBar, song_bars,
};
use super::ir_table_loader::{self, IrTableLoader};
use super::{BarSorter, DifficultyFilter, ModeFilter, RandomCourseData};
use crate::external::bms_search_accessor::BmsSearchAccessor;
use crate::ir::IrConnection;
use crate::rival_data_accessor::Rival;
use crate::song::{SongData, song_utils};
use crate::table_data_accessor::{DifficultyTableAccessor, TableAccessor};
use crate::{
    Config, CourseDataAccessor, PlayerConfig, TableData, TableDataAccessor, gdx_json,
    local_table_file,
};

/// 残しておく、抽選したコースの数
const MAX_RANDOM_COURSES: usize = 100;
/// 更新のフォルダの日数
const UPDATE_DAYS: i64 = 30;
const SECONDS_PER_DAY: i64 = 86400;
/// 譜面情報を一度に読む数
const INFORMATION_BATCH: usize = 512;

/// バーの更新に使うもの
pub struct BarEnvironment<'a> {
    pub library: &'a SongLibrary,
    pub config: &'a Config,
    pub player: &'a mut PlayerConfig,
    pub rival: Option<&'a RivalSelection>,
}

/// 選択しているライバル
#[derive(Clone)]
pub struct RivalSelection {
    pub rivals: Arc<Vec<Rival>>,
    pub index: usize,
}

impl RivalSelection {
    pub fn rival(&self) -> &Rival {
        &self.rivals[self.index]
    }
}

/// [`BarManager::update`] で開くもの
#[derive(Debug, Clone)]
pub enum Target {
    /// 今のフォルダを更新する
    Current,
    /// 最上位
    Top,
    /// `Bar` は [`DirectoryBar`] でなければならない
    Directory(Arc<Bar>),
}

/// 難易度表以外の、最上位のフォルダの設定 (`folder/default.json`)
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CommandFolder {
    pub name: String,
    pub folder: Vec<CommandFolder>,
    pub sql: String,
    pub rcourse: Vec<RandomCourseData>,
    /// 不可視の譜面も表示するか
    pub showall: bool,
}

/// 抽選したコースと、それを抽選したフォルダ
#[derive(Debug, Clone)]
struct RandomCourseResult {
    course: Arc<Bar>,
    directory: String,
}

/// ローカルの難易度表を更新した結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalTableUpdate {
    /// 開いている表は古いまま。最上位に戻ると新しくなる
    ReloadedWhileOpen,
    Reloaded,
    Failed,
}

impl LocalTableUpdate {
    pub const fn message(self) -> &'static str {
        match self {
            Self::ReloadedWhileOpen => "Local table reloaded. Return to the root and reopen it.",
            Self::Reloaded => "Local table reloaded",
            Self::Failed => "Local table reload failed. Previous table kept.",
        }
    }
}

/// 楽曲バー管理用クラス
#[derive(Default)]
pub struct BarManager {
    /// 難易度表バー一覧
    tables: Vec<Arc<Bar>>,
    local_table: Option<Arc<Bar>>,
    /// 更新する前から開いている、古いローカルの難易度表
    open_local_table: Option<Arc<Bar>>,
    ir_tables: IrTableLoader,
    /// コマンドフォルダ
    commands: Vec<Arc<Bar>>,
    /// コース
    courses: Option<Arc<Bar>>,
    favorites: Vec<Arc<Bar>>,
    /// 外部から追加したフォルダ。追加した順
    append_folders: Vec<(String, Arc<Bar>)>,
    /// 検索結果バー一覧
    searches: Vec<Arc<Bar>>,
    random_folders: Vec<RandomFolder>,
    random_courses: Vec<RandomCourseResult>,
    /// 現在のフォルダ階層
    directories: Vec<Arc<Bar>>,
    directory_text: String,
    /// 階層ごとの、開いたときに選んでいたバー
    sources: Vec<Option<Arc<Bar>>>,
    /// 現在表示中のバー一覧
    songs: Vec<Arc<Bar>>,
    /// 選択中のバーのインデックス
    selected: usize,
    /// 一覧を作り直すたびに増える
    revision: u64,
    loader: Option<BarContentsLoader>,
    is_disposed: bool,
    is_suspended: bool,
}

/// コースの一覧
#[derive(Debug)]
struct CourseTableAccessor {
    directory: PathBuf,
}

impl TableAccessor for CourseTableAccessor {
    fn name(&self) -> &str {
        "course"
    }

    fn read(&self) -> Option<TableData> {
        Some(TableData {
            name: "COURSE".into(),
            courses: CourseDataAccessor::new(&self.directory).read_all(),
            ..TableData::default()
        })
    }
}

fn table_bar(
    source: &SongSource,
    table: TableData,
    accessor: Arc<dyn TableAccessor + Send + Sync>,
) -> Arc<Bar> {
    DirectoryBar::from(DirectoryKind::Table(TableBar::new(source, table, accessor))).into()
}

fn difficulty_table_bar(source: &SongSource, table: TableData) -> Arc<Bar> {
    let accessor = DifficultyTableAccessor::new(table.url.clone());
    table_bar(source, table, Arc::new(accessor))
}

fn command_bar(folder: CommandFolder) -> Arc<Bar> {
    if folder.folder.is_empty() && folder.rcourse.is_empty() {
        return DirectoryBar::command(folder.name, folder.sql, folder.showall).into();
    }
    let courses = folder.rcourse.into_iter();
    let courses = courses.map(|course| BarKind::RandomCourse(RandomCourseBar::new(course)).into());
    let bars = folder.folder.into_iter().map(command_bar).chain(courses);
    DirectoryBar::container(folder.name, bars.collect()).into()
}

/// 日ごとの、クリアランプとスコアの更新
fn update_bars(now_seconds: i64) -> [Arc<Bar>; 2] {
    let folder = |title: &str, condition: &str| {
        let bars = (0..UPDATE_DAYS).map(|days| {
            let start = (now_seconds / SECONDS_PER_DAY - days) * SECONDS_PER_DAY;
            let end = start + SECONDS_PER_DAY;
            let name = if days == 0 {
                "TODAY".into()
            } else {
                format!("{days}DAYS AGO")
            };
            let sql = format!("{condition} AND scorelog.date >= {start} AND scorelog.date < {end}");
            DirectoryBar::command(name, sql, false).into()
        });
        DirectoryBar::container(title, bars.collect()).into()
    };
    [
        folder("LAMP UPDATE", "scorelog.clear > scorelog.oldclear"),
        folder("SCORE UPDATE", "scorelog.score > scorelog.oldscore"),
    ]
}

fn read_command_folders(path: &Path) -> io::Result<Vec<CommandFolder>> {
    let text = fs::read_to_string(path)?;
    gdx_json::from_str(&text).map_err(io::Error::other)
}

fn read_random_folders(path: &Path) -> io::Result<Vec<RandomFolder>> {
    let text = fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(io::Error::other)
}

/// `last` に選ばれていたバーの、新しい一覧での位置
fn position_of(bars: &[Arc<Bar>], last: &Bar) -> Option<usize> {
    if let Some(last) = last.song().filter(|song| song.exists_song()) {
        let last = last.song();
        return bars.iter().position(|bar| {
            bar.song()
                .is_some_and(|bar| bar.exists_song() && bar.song().sha256() == last.sha256())
        });
    }
    let title = last.title();
    bars.iter()
        .position(|bar| bar.is_same_kind(last) && bar.title() == title)
}

const INVISIBLE: i32 = SongData::INVISIBLE_SONG | SongData::INVISIBLE_CHART;

impl BarManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// BMS Search の新着譜面を、バックグラウンドで保存する。次に [`init`](Self::init) すると表示される
    pub fn update_bms_search_table(config: &Config) {
        let accessor = TableDataAccessor::new(&config.tablepath);
        thread::spawn(move || {
            if let Some(mut table) = BmsSearchAccessor.read() {
                accessor.write(&mut table);
            }
        });
    }

    /// 難易度表、コース、設定されたフォルダを読む。
    ///
    /// - `root`: `course`、`favorite`、`folder`、`random` があるディレクトリ
    pub fn init(&mut self, environment: &BarEnvironment, root: &Path) {
        let source = environment.library.with(environment.player);
        let config = environment.config;
        let accessor = TableDataAccessor::new(&config.tablepath);
        let mut unsorted: Vec<_> = accessor.read_all_except(local_table_file::FILE_NAME);
        // 設定にある順
        let mut tables = Vec::new();
        for url in &config.table_url {
            if let Some(index) = unsorted.iter().position(|table| table.url == *url) {
                tables.push(unsorted.remove(index));
            }
        }
        tables.append(&mut unsorted);
        let bars = tables.into_iter().map(|table| {
            if table.name == BmsSearchAccessor.name() {
                table_bar(&source, table, Arc::new(BmsSearchAccessor))
            } else {
                difficulty_table_bar(&source, table)
            }
        });
        self.tables = bars.collect();
        let local = accessor.read(local_table_file::FILE_NAME);
        self.local_table = local.map(|table| difficulty_table_bar(&source, table));
        self.tables.extend(self.local_table.clone());

        let courses = CourseTableAccessor {
            directory: root.join("course"),
        };
        let table = courses.read();
        self.courses = table.map(|table| table_bar(&source, table, Arc::new(courses)));
        let favorites = CourseDataAccessor::new(root.join("favorite"))
            .read_all()
            .into_iter();
        let favorites = favorites.map(|course| {
            DirectoryBar::hash(course.name, course.songs.into_iter().flatten().collect()).into()
        });
        self.favorites = favorites.collect();

        self.commands = update_bars(Utc::now().timestamp()).into();
        match read_command_folders(&root.join("folder/default.json")) {
            Ok(folders) => self.commands.extend(folders.into_iter().map(command_bar)),
            Err(error) => warn!("folder/default.json を読めません : {error}"),
        }
        let random = read_random_folders(&root.join("random/default.json"));
        self.random_folders = random.unwrap_or_else(|error| {
            warn!("random/default.json を読めません : {error}");
            vec![RandomFolder {
                name: Some("RANDOM SELECT".into()),
                filter: None,
            }]
        });
    }

    /// 表を IR から読み始める。[`update_ir_tables`](Self::update_ir_tables) で追加する
    pub fn load_ir_tables(&self, ir: Arc<dyn IrConnection>) {
        self.ir_tables.start(ir);
    }

    /// 読めなければ、前の表のまま
    fn reload_local_table(&mut self, environment: &mut BarEnvironment) -> bool {
        let accessor = TableDataAccessor::new(&environment.config.tablepath);
        let Some(table) = accessor.read(local_table_file::FILE_NAME) else {
            return false;
        };
        let source = environment.library.with(environment.player);
        let replacement = difficulty_table_bar(&source, table);
        let previous = self.tables.clone();
        let local = self.local_table.as_ref();
        let index = previous
            .iter()
            .position(|table| local.is_some_and(|local| Arc::ptr_eq(table, local)));
        match index {
            Some(index) => self.tables[index] = replacement.clone(),
            None => self.tables.push(replacement.clone()),
        }
        if self.directories.is_empty() && !self.update(environment, Target::Current) {
            self.tables = previous;
            return false;
        }
        self.local_table = Some(replacement);
        true
    }

    /// ローカルの難易度表を選んでいるか開いていれば、読み直す。違えば `None`
    pub fn update_local_table(
        &mut self,
        environment: &mut BarEnvironment,
        selected: Option<&Arc<Bar>>,
    ) -> Option<LocalTableUpdate> {
        let is = |bar: Option<&Arc<Bar>>, other: Option<&Arc<Bar>>| matches!((bar, other), (Some(bar), Some(other)) if Arc::ptr_eq(bar, other));
        let root = self.directories.first();
        let is_open =
            is(root, self.local_table.as_ref()) || is(root, self.open_local_table.as_ref());
        let is_first_load = self.local_table.is_none()
            && root.is_none()
            && is(selected, self.courses.as_ref())
            && Path::new(&environment.config.tablepath)
                .join(local_table_file::FILE_NAME)
                .is_file();
        if !is_open && !is_first_load && !is(selected, self.local_table.as_ref()) {
            return None;
        }
        let root = root.cloned().filter(|_| is_open);
        if !self.reload_local_table(environment) {
            return Some(LocalTableUpdate::Failed);
        }
        self.open_local_table = root;
        Some(if is_open {
            LocalTableUpdate::ReloadedWhileOpen
        } else {
            LocalTableUpdate::Reloaded
        })
    }

    /// IR の表を読み終わっていれば追加する。一覧を作り直したら true
    pub fn update_ir_tables(&mut self, environment: &mut BarEnvironment) -> bool {
        if self.is_disposed {
            return false;
        }
        let Some(tables) = self.ir_tables.take() else {
            return false;
        };
        let source = environment.library.with(environment.player);
        let count = self.tables.len();
        let tables = tables.into_iter().filter_map(ir_table_loader::table_data);
        self.tables
            .extend(tables.map(|table| difficulty_table_bar(&source, table)));
        self.tables.len() != count
            && self.directories.is_empty()
            && self.update(environment, Target::Current)
    }

    pub fn dispose(&mut self) {
        self.is_disposed = true;
        self.loader = None;
        self.ir_tables.close();
    }

    /// 選曲画面を離れる間は、バーの内容を読まない
    pub fn suspend_loading(&mut self) {
        self.is_suspended = true;
        self.loader = None;
    }

    pub fn resume_loading(&mut self) {
        self.is_suspended = false;
    }

    /// 最上位のバー
    fn top_bars(&self, source: &SongSource) -> Vec<Arc<Bar>> {
        let mut bars = DirectoryBar::root().children(source);
        bars.extend(self.courses.clone());
        bars.extend_from_slice(&self.favorites);
        bars.extend(self.append_folders.iter().map(|(_, bar)| bar.clone()));
        bars.extend_from_slice(&self.tables);
        bars.extend_from_slice(&self.commands);
        bars.extend_from_slice(&self.searches);
        bars
    }

    /// フォルダを開いて、表示するバーを更新する。
    ///
    /// 表示するバーがなければ、元のフォルダに戻して false を返す。
    /// true なら、呼び出した側は選択の変化を処理する
    pub fn update(&mut self, environment: &mut BarEnvironment, target: Target) -> bool {
        let directory = match target {
            Target::Current => self.directories.last().cloned(),
            Target::Top => None,
            Target::Directory(bar) => Some(bar),
        };
        if self.open(environment, directory) {
            return true;
        }
        warn!("楽曲がありません");
        // 元のフォルダも空なら、その親に戻る。開けなかったフォルダは階層から消えている
        while let Some(last) = self.directories.last().cloned() {
            if self.open(environment, Some(last)) {
                return false;
            }
        }
        self.open(environment, None);
        false
    }

    fn open(&mut self, environment: &mut BarEnvironment, directory: Option<Arc<Bar>>) -> bool {
        self.loader = None;
        let mut previous = self.selected().cloned();
        let depth = self.directories.len();
        let mut source_bar = None;
        let source = environment.library.with(environment.player);

        let illegal = illegal_songs(&source);
        let mut shows_invisible = false;
        let mut is_sortable = true;
        let mut bars = if !illegal.is_empty() {
            song_bars(illegal)
        } else if let Some(bar) = &directory {
            let kind = bar.directory().expect("開くバーはディレクトリ");
            shows_invisible = kind.shows_invisible_charts;
            is_sortable = kind.is_sortable;
            let position = self
                .directories
                .iter()
                .position(|dir| Arc::ptr_eq(dir, bar));
            if let Some(position) = position {
                // 開いている階層に戻る
                let closed = self.directories.len() - 1 - position;
                if closed > 0 {
                    previous = Some(self.directories[position + 1].clone());
                    let index = self.sources.len().saturating_sub(closed);
                    source_bar = self.sources.get(index).cloned().flatten();
                    self.sources.truncate(index);
                }
                self.directories.truncate(position);
            }
            let mut bars = kind.children(&source);
            if matches!(kind.kind, DirectoryKind::Container { .. }) {
                let path = self.directories.iter().chain([bar]);
                let path = directory_text(path);
                let courses = self.random_courses.iter();
                let courses = courses.filter(|result| result.directory == path);
                bars.extend(courses.map(|result| result.course.clone()));
            }
            bars
        } else {
            if let Some(first) = self.directories.first() {
                previous = Some(first.clone());
            }
            self.directories.clear();
            self.sources.clear();
            self.top_bars(&source)
        };

        if !environment.config.show_no_song_existing_bar {
            bars.retain(|bar| match &bar.kind {
                BarKind::Song(song) => song.exists_song(),
                BarKind::Grade(grade) => grade.exists_all_songs(),
                _ => true,
            });
        }
        if !shows_invisible {
            bars.retain(|bar| {
                bar.song()
                    .is_none_or(|song| song.song().favorite_flags() & INVISIBLE == 0)
            });
        }
        if bars.is_empty() {
            return false;
        }
        filter(environment, &mut bars);

        if let Some(bar) = directory {
            self.directories.push(bar);
            if self.directories.len() > depth {
                self.sources.push(previous.clone());
            }
        }

        // 変更前と同じバーがあればカーソル位置を保持する
        let source = environment.library.with(environment.player);
        let scores = source.scores();
        let lnmode = source.config.lnmode;
        for bar in &bars {
            let Some(song) = bar.song() else { continue };
            let song = song.song();
            if scores.contains(&song, lnmode) {
                bar.set_score(scores.read_score(&song, lnmode));
            }
        }
        if is_sortable {
            let sorter = source.config.sortid().and_then(BarSorter::from_name);
            sorter.unwrap_or(BarSorter::Title).sort(&mut bars);
        }
        if source.config.random_select {
            bars.splice(0..0, self.random_bars(&source, &bars));
        }
        self.songs = bars;
        self.revision += 1;
        let previous = source_bar.or(previous);
        let position = previous.and_then(|previous| position_of(&self.songs, &previous));
        self.selected = position.unwrap_or(0);

        if !self.is_disposed && !self.is_suspended {
            let bars = self.songs.clone();
            self.loader = Some(BarContentsLoader::start(environment, bars));
        }
        self.directory_text = directory_text(&self.directories);
        true
    }

    /// ランダム選曲のバー
    fn random_bars(&self, source: &SongSource, bars: &[Arc<Bar>]) -> Vec<Arc<Bar>> {
        let songs = bars.iter().filter_map(|bar| bar.song());
        let songs: Vec<_> = songs
            .filter(|song| song.exists_song())
            .map(SongBar::song)
            .collect();
        let scores = source.scores();
        let lnmode = source.config.lnmode;
        let mut is_loaded = false;
        let bars = self.random_folders.iter().filter_map(|folder| {
            let songs: Vec<_> = if folder.filter.is_some() {
                if !is_loaded && !songs.is_empty() {
                    // 1曲ずつデータベースを読まないように、まとめて読んでおく
                    let songs: Vec<_> = songs.iter().map(|song| (**song).clone()).collect();
                    scores.read_scores(|_, _| {}, &songs, lnmode);
                    is_loaded = true;
                }
                let matches = |song: &&Arc<SongData>| {
                    folder.matches(scores.read_score(song, lnmode).as_ref())
                };
                songs.iter().filter(matches).cloned().collect()
            } else {
                songs.clone()
            };
            let minimum = if folder.filter.is_some() { 1 } else { 2 };
            (songs.len() >= minimum)
                .then(|| BarKind::Executable(ExecutableBar::new(songs, folder.title())).into())
        });
        bars.collect()
    }

    /// 表示するバーを直接決める
    pub fn set_bars(&mut self, parent: Option<Arc<Bar>>, bars: Vec<Arc<Bar>>, selected: usize) {
        self.loader = None;
        self.sources.clear();
        self.directories = parent.into_iter().collect();
        self.directory_text = directory_text(&self.directories);
        self.songs = bars;
        self.selected = selected;
        self.revision += 1;
    }

    /// 開いているフォルダの親。最上位を開いていれば `None`
    pub fn parent(&self) -> Option<Target> {
        let depth = self.directories.len();
        match depth {
            0 => None,
            1 => Some(Target::Top),
            _ => Some(Target::Directory(self.directories[depth - 2].clone())),
        }
    }

    pub fn directories(&self) -> &[Arc<Bar>] {
        &self.directories
    }

    /// 開いているフォルダの階層を表す文字列
    pub fn directory_text(&self) -> &str {
        &self.directory_text
    }

    pub fn bars(&self) -> &[Arc<Bar>] {
        &self.songs
    }

    /// バーの一覧を作り直すたびに変わる値
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn tables(&self) -> &[Arc<Bar>] {
        &self.tables
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn set_selected_index(&mut self, index: usize) {
        if index < self.songs.len() {
            self.selected = index;
        }
    }

    pub fn selected(&self) -> Option<&Arc<Bar>> {
        self.songs.get(self.selected)
    }

    /// 同じ名前のバーを選択する
    pub fn select(&mut self, bar: &Bar) {
        let title = bar.title();
        let position = self.songs.iter().position(|song| song.title() == title);
        if let Some(position) = position {
            self.selected = position;
        }
    }

    /// 選択しているバーの位置(0-1)
    pub fn selected_position(&self) -> f32 {
        if self.songs.is_empty() {
            0.0
        } else {
            self.selected as f32 / self.songs.len() as f32
        }
    }

    pub fn set_selected_position(&mut self, position: f32) {
        if (0.0..1.0).contains(&position) {
            self.selected = (self.songs.len() as f32 * position) as usize;
        }
    }

    pub fn move_selection(&mut self, forward: bool) {
        let count = self.songs.len();
        if count > 0 {
            let step = if forward { 1 } else { count - 1 };
            self.selected = (self.selected + step) % count;
        }
    }

    /// 検索結果のバーを追加する。同じ検索は置き換え、多すぎれば古いものを消す
    pub fn add_search(&mut self, bar: Arc<Bar>, maximum: usize) {
        let title = bar.title();
        let position = self.searches.iter().position(|bar| bar.title() == title);
        if let Some(position) = position {
            self.searches.remove(position);
        }
        if self.searches.len() >= maximum && !self.searches.is_empty() {
            self.searches.remove(0);
        }
        self.searches.push(bar);
    }

    pub fn add_random_course(&mut self, course: Arc<Bar>) {
        if self.random_courses.len() >= MAX_RANDOM_COURSES {
            self.random_courses.remove(0);
        }
        self.random_courses.push(RandomCourseResult {
            course,
            directory: self.directory_text.clone(),
        });
    }

    /// 最上位のフォルダを追加する。同じ `key` のものは置き換える
    pub fn set_append_directory(&mut self, key: &str, bar: Arc<Bar>) {
        match self.append_folders.iter_mut().find(|(k, _)| k == key) {
            Some((_, current)) => *current = bar,
            None => self.append_folders.push((key.into(), bar)),
        }
    }
}

fn directory_text<'a>(directories: impl IntoIterator<Item = &'a Arc<Bar>>) -> String {
    let titles = directories.into_iter();
    titles.map(|bar| bar.title() + " > ").collect()
}

/// IR が使えないとした楽曲のうち、持っているもの
fn illegal_songs(source: &SongSource) -> Vec<SongData> {
    let hashes = song_utils::illegal_songs();
    if hashes.is_empty() {
        return Vec::new();
    }
    let hashes: Vec<_> = hashes.iter().map(String::as_str).collect();
    let mut songs = source.database().songs_by_hashes(&hashes);
    songs.retain(|song| song.path().is_some() && song.favorite_flags() & INVISIBLE == 0);
    songs
}

/// モードと難易度で絞り込む。何も残らなければ、次の設定に変える
fn filter(environment: &mut BarEnvironment, bars: &mut Vec<Arc<Bar>>) {
    let player = &mut *environment.player;
    let start = player.difficulty_filter as usize;
    let mut is_information_loaded = false;
    for i in 0..DifficultyFilter::ALL.len() {
        let difficulty = DifficultyFilter::ALL[(start + i) % DifficultyFilter::ALL.len()];
        if difficulty.requires_song_information() && !is_information_loaded {
            load_information(environment.library, bars);
            is_information_loaded = true;
        }
        let start = player.mode_filter() as usize;
        for i in 0..ModeFilter::ALL.len() {
            let mode = ModeFilter::ALL[(start + i) % ModeFilter::ALL.len()];
            if !player.is_mode_filter_enabled(mode) {
                continue;
            }
            let matches = |bar: &Arc<Bar>| {
                bar.song().is_none_or(|song| {
                    let song = song.song();
                    mode.matches(song.mode) && difficulty.matches(&song)
                })
            };
            let remaining: Vec<_> = bars.iter().filter(|bar| matches(bar)).cloned().collect();
            if !remaining.is_empty() {
                player.set_mode_filter(mode);
                player.difficulty_filter = difficulty;
                *bars = remaining;
                return;
            }
        }
    }
}

fn load_information(library: &SongLibrary, bars: &[Arc<Bar>]) {
    let Some(information) = &library.information else {
        return;
    };
    let bars: Vec<_> = bars.iter().filter_map(|bar| bar.song()).collect();
    let mut songs: Vec<_> = bars.iter().map(|bar| (*bar.song()).clone()).collect();
    information.set_information_of(&mut songs);
    for (bar, song) in bars.into_iter().zip(songs) {
        if song.information.is_some() {
            bar.update_song(|current| current.information = song.information);
        }
    }
}

/// 表示しているバーのスコアなどを、バックグラウンドで読む。破棄すると中断する
struct BarContentsLoader {
    is_stopped: Arc<AtomicBool>,
}

impl Drop for BarContentsLoader {
    fn drop(&mut self) {
        self.is_stopped.store(true, Ordering::SeqCst);
    }
}

struct Load {
    library: SongLibrary,
    player: PlayerConfig,
    rival: Option<RivalSelection>,
    folder_lamp: bool,
    bars: Vec<Arc<Bar>>,
    is_stopped: Arc<AtomicBool>,
}

impl BarContentsLoader {
    fn start(environment: &BarEnvironment, bars: Vec<Arc<Bar>>) -> Self {
        let is_stopped = Arc::<AtomicBool>::default();
        let load = Load {
            library: environment.library.clone(),
            player: environment.player.clone(),
            rival: environment.rival.cloned(),
            folder_lamp: environment.config.folderlamp,
            bars,
            is_stopped: is_stopped.clone(),
        };
        let thread = thread::Builder::new().name("selection-bar-loader".into());
        if let Err(error) = thread.spawn(move || load.run()) {
            warn!("選曲バーの情報を読み込めませんでした : {error}");
        }
        Self { is_stopped }
    }
}

impl Load {
    fn is_stopped(&self) -> bool {
        self.is_stopped.load(Ordering::SeqCst)
    }

    fn run(&self) {
        for bar in &self.bars {
            match &bar.kind {
                BarKind::Song(song) if song.exists_song() => self.load_song(bar, &song.song()),
                BarKind::Grade(grade) if grade.exists_all_songs() => self.load_grade(bar, grade),
                BarKind::Directory(directory) if self.folder_lamp && !self.is_stopped() => {
                    directory.update_folder_status(&self.source());
                }
                _ => {}
            }
            if self.is_stopped() {
                return;
            }
        }
        let songs: Vec<_> = self.bars.iter().cloned().collect();
        let songs: Vec<_> = songs
            .into_iter()
            .filter(|bar| bar.song().is_some_and(SongBar::exists_song))
            .collect();
        for songs in songs.chunks(INFORMATION_BATCH) {
            if self.is_stopped() {
                return;
            }
            load_information(&self.library, songs);
        }
    }

    fn source(&self) -> SongSource<'_> {
        self.library.with(&self.player)
    }

    fn load_song(&self, bar: &Bar, song: &SongData) {
        let source = self.source();
        let scores = source.scores();
        let lnmode = self.player.lnmode;
        if bar.score().is_none() {
            bar.set_score(scores.read_score(song, lnmode));
        }
        if self.is_stopped() {
            return;
        }
        // 他のルールのスコアは、ライバルの beatoraja のスコアと比べられない
        if !scores.uses_standard_rule(song, lnmode) {
            bar.set_rival_score(None);
        } else if let Some(rival) = &self.rival
            && bar.rival_score().is_none()
        {
            let rival = rival.rival();
            let mut score = rival.read_score(song, lnmode);
            if let Some(score) = &mut score {
                score.player = rival.information.name.clone().unwrap_or_default();
            }
            bar.set_rival_score(score);
        }
        let has_ln = song.has_undefined_long_note();
        let data = &self.library.play_data;
        for i in 0..REPLAYS {
            if self.is_stopped() {
                return;
            }
            let exists = data.exists_replay_data(song.sha256(), has_ln, lnmode, i);
            bar.set_has_replay(i, exists);
        }
    }

    fn load_grade(&self, bar: &Bar, grade: &GradeBar) {
        let songs = || grade.songs().iter().flatten();
        let hashes: Vec<_> = songs().map(SongData::sha256).collect();
        let has_ln = songs().any(SongData::has_undefined_long_note);
        let constraint = &grade.course.constraint;
        let lnmode = self.player.lnmode;
        let data = &self.library.play_data;
        let score =
            |option| data.read_course_score_data(&hashes, has_ln, lnmode, option, constraint);
        bar.set_score(score(0));
        if self.is_stopped() {
            return;
        }
        grade.set_mirror_score(score(1));
        if self.is_stopped() {
            return;
        }
        grade.set_random_score(score(2));
        for i in 0..REPLAYS {
            if self.is_stopped() {
                return;
            }
            let exists = data.exists_course_replay_data(&hashes, has_ln, lnmode, i, constraint);
            bar.set_has_replay(i, exists);
        }
    }
}

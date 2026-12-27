//! 選曲画面のバー

mod directory_bar;
mod executable_bar;
mod grade_bar;
mod random_course_bar;
mod song_bar;
mod song_library;

use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

pub use directory_bar::{DirectoryBar, DirectoryKind, SearchWordBar, TableBar, TableContents};
pub use executable_bar::{ExecutableBar, RandomFolder};
pub use grade_bar::{CourseScores, GradeBar};
pub use random_course_bar::RandomCourseBar;
pub use song_bar::{SongBar, song_bars, song_bars_of};
pub use song_library::{SongLibrary, SongSource};

use crate::ScoreData;

/// 保存可能な最大リプレイ数
pub const REPLAYS: usize = 4;

/// 選曲用バー。読み込みのスレッドと共有する
#[derive(Debug)]
pub struct Bar {
    pub kind: BarKind,
    scores: RwLock<Scores>,
}

#[derive(Debug)]
pub enum BarKind {
    /// 楽曲バー
    Song(SongBar),
    /// 段位(コース)バー
    Grade(GradeBar),
    /// ランダムコース選択用のバー
    RandomCourse(RandomCourseBar),
    /// ランダム選曲のバー
    Executable(ExecutableBar),
    /// ディレクトリの選択バー
    Directory(DirectoryBar),
}

#[derive(Debug, Clone, Default)]
struct Scores {
    /// 自身のスコア
    score: Option<Arc<ScoreData>>,
    /// ライバルのスコア
    rival: Option<Arc<ScoreData>>,
    /// リプレイデータがあるか
    replays: [bool; REPLAYS],
}

pub(super) fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

impl From<BarKind> for Bar {
    fn from(kind: BarKind) -> Self {
        Self {
            kind,
            scores: RwLock::default(),
        }
    }
}

impl From<BarKind> for Arc<Bar> {
    fn from(kind: BarKind) -> Self {
        Self::new(kind.into())
    }
}

impl From<DirectoryBar> for Arc<Bar> {
    fn from(directory: DirectoryBar) -> Self {
        BarKind::Directory(directory).into()
    }
}

impl From<GradeBar> for Arc<Bar> {
    fn from(grade: GradeBar) -> Self {
        BarKind::Grade(grade).into()
    }
}

impl From<SongBar> for Arc<Bar> {
    fn from(song: SongBar) -> Self {
        BarKind::Song(song).into()
    }
}

impl Bar {
    pub fn title(&self) -> String {
        match &self.kind {
            BarKind::Song(bar) => bar.song().full_title(),
            BarKind::Grade(bar) => bar.course.name.clone(),
            BarKind::RandomCourse(bar) => bar.course().name.clone().unwrap_or_default(),
            BarKind::Executable(bar) => bar.title.clone(),
            BarKind::Directory(bar) => bar.title(),
        }
    }

    /// クリアランプ。`is_player` が false ならライバルのもの
    pub fn lamp(&self, is_player: bool) -> i32 {
        match &self.kind {
            BarKind::Song(_) => {
                let score = if is_player {
                    self.score()
                } else {
                    self.rival_score()
                };
                score.map_or(0, |score| score.clear)
            }
            BarKind::Grade(bar) => bar.lamp(self.score().as_deref()),
            BarKind::Directory(bar) => bar.lamp(is_player),
            BarKind::RandomCourse(_) | BarKind::Executable(_) => 0,
        }
    }

    pub fn score(&self) -> Option<Arc<ScoreData>> {
        read(&self.scores).score.clone()
    }

    pub fn set_score(&self, score: Option<ScoreData>) {
        write(&self.scores).score = score.map(Arc::new);
    }

    pub fn rival_score(&self) -> Option<Arc<ScoreData>> {
        read(&self.scores).rival.clone()
    }

    pub fn set_rival_score(&self, score: Option<ScoreData>) {
        write(&self.scores).rival = score.map(Arc::new);
    }

    pub fn song(&self) -> Option<&SongBar> {
        match &self.kind {
            BarKind::Song(song) => Some(song),
            _ => None,
        }
    }

    pub fn grade(&self) -> Option<&GradeBar> {
        match &self.kind {
            BarKind::Grade(grade) => Some(grade),
            _ => None,
        }
    }

    pub fn random_course(&self) -> Option<&RandomCourseBar> {
        match &self.kind {
            BarKind::RandomCourse(course) => Some(course),
            _ => None,
        }
    }

    pub fn executable(&self) -> Option<&ExecutableBar> {
        match &self.kind {
            BarKind::Executable(executable) => Some(executable),
            _ => None,
        }
    }

    pub fn directory(&self) -> Option<&DirectoryBar> {
        match &self.kind {
            BarKind::Directory(directory) => Some(directory),
            _ => None,
        }
    }

    /// 選択するとプレイが始まるバーか。リプレイデータはこれらのバーだけが持つ
    pub fn is_selectable(&self) -> bool {
        self.directory().is_none()
    }

    pub fn has_replay(&self, index: usize) -> bool {
        read(&self.scores)
            .replays
            .get(index)
            .is_some_and(|&exists| exists)
    }

    pub fn has_any_replay(&self) -> bool {
        read(&self.scores).replays.contains(&true)
    }

    pub fn set_has_replay(&self, index: usize, exists: bool) {
        if let Some(replay) = write(&self.scores).replays.get_mut(index) {
            *replay = exists;
        }
    }

    /// 並べ替えたり読み直したりした後で、同じバーとみなせるか
    pub fn is_same_kind(&self, other: &Self) -> bool {
        match (&self.kind, &other.kind) {
            (BarKind::Directory(a), BarKind::Directory(b)) => {
                std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
            }
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        }
    }
}

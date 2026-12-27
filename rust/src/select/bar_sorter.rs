use std::cmp::Ordering;
use std::sync::Arc;

use super::bar::{Bar, BarKind, DirectoryKind};
use crate::ScoreData;
use crate::gdx_json::serde_by_name;
use crate::java_text::compare_ignore_case;
use crate::song::SongData;

/// バーのソートアルゴリズム
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BarSorter {
    Title,
    Artist,
    Bpm,
    Length,
    Level,
    Clear,
    Score,
    MissCount,
    Duration,
    LastUpdate,
    RivalCompareClear,
    RivalCompareScore,
}

impl BarSorter {
    pub const ALL: [Self; 12] = [
        Self::Title,
        Self::Artist,
        Self::Bpm,
        Self::Length,
        Self::Level,
        Self::Clear,
        Self::Score,
        Self::MissCount,
        Self::Duration,
        Self::LastUpdate,
        Self::RivalCompareClear,
        Self::RivalCompareScore,
    ];

    /// 設定ファイルに保存される名前
    pub const fn name(self) -> &'static str {
        match self {
            Self::Title => "TITLE",
            Self::Artist => "ARTIST",
            Self::Bpm => "BPM",
            Self::Length => "LENGTH",
            Self::Level => "LEVEL",
            Self::Clear => "CLEAR",
            Self::Score => "SCORE",
            Self::MissCount => "MISSCOUNT",
            Self::Duration => "DURATION",
            Self::LastUpdate => "LASTUPDATE",
            Self::RivalCompareClear => "RIVALCOMPARE_CLEAR",
            Self::RivalCompareScore => "RIVALCOMPARE_SCORE",
        }
    }

    /// 初期設定で選べるソート
    pub const DEFAULT: [Self; 8] = [
        Self::Title,
        Self::Artist,
        Self::Bpm,
        Self::Length,
        Self::Level,
        Self::Clear,
        Self::Score,
        Self::MissCount,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sorter| sorter.name() == name)
    }

    /// 並べ替える。同じ順位のバーの順序は変わらない
    pub fn sort(self, bars: &mut Vec<Arc<Bar>>) {
        let entries = bars.drain(..).map(Entry::new).collect();
        let sorted = merge_sort(entries, &|a, b| self.compare(a, b));
        bars.extend(sorted.into_iter().map(|entry| entry.bar));
    }

    fn compare(self, a: &Entry, b: &Entry) -> Ordering {
        // ファイルのない楽曲は最後
        match (a.is_missing(), b.is_missing()) {
            (true, true) => return compare_ignore_case(&a.title, &b.title),
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            (false, false) => {}
        }
        let (Some(x), Some(y)) = (&a.song, &b.song) else {
            return compare_titles(a, b);
        };
        match self {
            Self::Title => compare_titles(a, b),
            Self::Artist => compare_ignore_case(&x.artist, &y.artist),
            Self::Bpm => x.maxbpm.cmp(&y.maxbpm),
            Self::Length => x.length.cmp(&y.length),
            Self::Level => (x.level, x.difficulty).cmp(&(y.level, y.difficulty)),
            Self::Clear => by_key(a, b, |entry| Some(entry.score()?.clear)),
            Self::Score => by_rate(a, b, |entry| {
                let score = entry.score().filter(|score| score.notes != 0)?;
                let maximum = score.rule_max_score();
                Some(if maximum > 0 {
                    score.rule_score() as f32 / maximum as f32
                } else {
                    0.0
                })
            }),
            Self::MissCount => by_key(a, b, |entry| Some(entry.score()?.minbp)),
            Self::Duration => by_key(a, b, |entry| {
                let duration = entry.score()?.avgjudge;
                (duration != i64::MAX).then_some(duration)
            }),
            Self::LastUpdate => by_key(a, b, |entry| Some(entry.score()?.date)),
            Self::RivalCompareClear => by_key(a, b, |entry| {
                Some(entry.score()?.clear - entry.rival.as_ref()?.clear)
            }),
            Self::RivalCompareScore => by_rate(a, b, |entry| {
                let rate = |score: &ScoreData| {
                    (score.notes != 0).then(|| score.exscore() as f32 / score.notes as f32)
                };
                Some(rate(entry.score()?)? - rate(entry.rival.as_ref()?)?)
            }),
        }
    }
}

/// 並べ替えの間に、読み込みのスレッドがバーを変えることがあるので、先に値を取り出す
struct Entry {
    bar: Arc<Bar>,
    title: String,
    song: Option<Arc<SongData>>,
    score: Option<Arc<ScoreData>>,
    rival: Option<Arc<ScoreData>>,
}

impl Entry {
    fn new(bar: Arc<Bar>) -> Self {
        Self {
            title: bar.title(),
            song: bar.song().map(|song| song.song()),
            score: bar.score(),
            rival: bar.rival_score(),
            bar,
        }
    }

    fn score(&self) -> Option<&ScoreData> {
        self.score.as_deref()
    }

    fn is_missing(&self) -> bool {
        self.song.as_ref().is_some_and(|song| song.path().is_none())
    }

    fn is_song_or_folder(&self) -> bool {
        match &self.bar.kind {
            BarKind::Song(_) => true,
            BarKind::Directory(directory) => {
                matches!(directory.kind, DirectoryKind::Folder { .. })
            }
            _ => false,
        }
    }
}

/// 楽曲とフォルダ以外は、元の順序のまま後ろに置く
fn compare_titles(a: &Entry, b: &Entry) -> Ordering {
    match (a.is_song_or_folder(), b.is_song_or_folder()) {
        (false, false) => return Ordering::Equal,
        (false, true) => return Ordering::Greater,
        (true, false) => return Ordering::Less,
        (true, true) => {}
    }
    match (&a.song, &b.song) {
        (Some(x), Some(y)) => {
            compare_ignore_case(&x.title, &y.title).then(x.difficulty.cmp(&y.difficulty))
        }
        _ => compare_ignore_case(&a.title, &b.title),
    }
}

/// 値のないものは後ろ
fn compare_options<T>(a: Option<T>, b: Option<T>, compare: fn(&T, &T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => compare(&a, &b),
        (a, b) => a.is_none().cmp(&b.is_none()),
    }
}

fn by_key<T: Ord>(a: &Entry, b: &Entry, key: impl Fn(&Entry) -> Option<T>) -> Ordering {
    compare_options(key(a), key(b), T::cmp)
}

fn by_rate(a: &Entry, b: &Entry, rate: impl Fn(&Entry) -> Option<f32>) -> Ordering {
    compare_options(rate(a), rate(b), f32::total_cmp)
}

/// 標準の `sort_by` と違い、比較に矛盾があっても panic しない
/// (楽曲とそれ以外が混ざると、比べる値が組によって変わる)
fn merge_sort<T>(mut items: Vec<T>, compare: &impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    if items.len() < 2 {
        return items;
    }
    let right = merge_sort(items.split_off(items.len() / 2), compare);
    let left = merge_sort(items, compare);
    let mut sorted = Vec::with_capacity(left.len() + right.len());
    let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
    while let (Some(a), Some(b)) = (left.peek(), right.peek()) {
        let next = if compare(a, b).is_le() {
            left.next()
        } else {
            right.next()
        };
        sorted.extend(next);
    }
    sorted.extend(left.chain(right));
    sorted
}

serde_by_name!(BarSorter);

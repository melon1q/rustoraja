use std::io;
use std::path::Path;

use super::chart_hash;
use crate::course_data::TrophyData;
use crate::song::SongData;
use crate::{
    CourseData, CourseDataConstraint as Constraint, LocalTableFile, TableData, TableFolder,
};

/// 一緒に使えない制約の組と、その名前
pub const CONSTRAINT_GROUPS: [(&str, &[Constraint]); 5] = [
    (
        "Random",
        &[Constraint::Class, Constraint::Mirror, Constraint::Random],
    ),
    ("HI-SPEED", &[Constraint::NoSpeed]),
    ("Judge", &[Constraint::NoGreat, Constraint::NoGood]),
    (
        "Gauge",
        &[
            Constraint::GaugeLr2,
            Constraint::Gauge5Keys,
            Constraint::Gauge7Keys,
            Constraint::Gauge9Keys,
            Constraint::Gauge24Keys,
        ],
    ),
    (
        "LN Mode",
        &[Constraint::Ln, Constraint::Cn, Constraint::Hcn],
    ),
];

/// 表のフォルダかコース
#[derive(Debug, Clone)]
pub enum TableEntry {
    Folder(TableFolder),
    Course(CourseData),
}

impl TableEntry {
    pub fn name(&self) -> &str {
        match self {
            Self::Folder(folder) => &folder.name,
            Self::Course(course) => &course.name,
        }
    }

    pub fn rename(&mut self, name: &str) {
        let current = match self {
            Self::Folder(folder) => &mut folder.name,
            Self::Course(course) => &mut course.name,
        };
        name.clone_into(current);
    }

    pub fn is_course(&self) -> bool {
        matches!(self, Self::Course(_))
    }

    pub fn charts(&self) -> Vec<&SongData> {
        match self {
            Self::Folder(folder) => folder.songs.iter().collect(),
            Self::Course(course) => course.songs.iter().flatten().collect(),
        }
    }

    fn take_charts(&mut self) -> Vec<SongData> {
        match self {
            Self::Folder(folder) => std::mem::take(&mut folder.songs),
            Self::Course(course) => {
                let songs = std::mem::take(&mut course.songs);
                songs.into_iter().flatten().collect()
            }
        }
    }

    fn set_charts(&mut self, charts: Vec<SongData>) {
        match self {
            Self::Folder(folder) => folder.songs = charts,
            Self::Course(course) => course.songs = charts.into_iter().map(Some).collect(),
        }
    }

    fn edit_charts<T>(&mut self, edit: impl FnOnce(&mut Vec<SongData>) -> T) -> T {
        let mut charts = self.take_charts();
        let result = edit(&mut charts);
        self.set_charts(charts);
        result
    }

    /// 譜面を加え、加えた範囲を返す。コースには同じ譜面を何度でも入れられる
    pub fn insert_charts(&mut self, songs: Vec<SongData>, index: usize) -> std::ops::Range<usize> {
        let allows_duplicates = self.is_course();
        self.edit_charts(|charts| {
            let mut additions: Vec<SongData> = Vec::new();
            for song in songs {
                let is_same = |other: &SongData| is_same_chart(other, &song);
                if allows_duplicates || !charts.iter().chain(&additions).any(is_same) {
                    additions.push(song);
                }
            }
            let index = index.min(charts.len());
            let count = additions.len();
            charts.splice(index..index, additions);
            index..index + count
        })
    }

    /// 指定した行を消す
    pub fn remove_charts(&mut self, rows: &[usize]) {
        self.edit_charts(|charts| {
            let mut row = 0;
            charts.retain(|_| {
                row += 1;
                !rows.contains(&(row - 1))
            });
        });
    }

    /// 指定した行を、`index` 行目の前に移す。移した先の範囲を返す
    pub fn move_charts(&mut self, rows: &[usize], index: usize) -> std::ops::Range<usize> {
        self.edit_charts(|charts| {
            let index = index.min(charts.len());
            let target = index - rows.iter().filter(|&&row| row < index).count();
            let (mut moved, mut rest) = (Vec::new(), Vec::new());
            for (row, song) in std::mem::take(charts).into_iter().enumerate() {
                if rows.contains(&row) {
                    moved.push(song);
                } else {
                    rest.push(song);
                }
            }
            let count = moved.len();
            rest.splice(target..target, moved);
            *charts = rest;
            target..target + count
        })
    }
}

fn is_same_chart(first: &SongData, second: &SongData) -> bool {
    if !first.sha256().is_empty() && !second.sha256().is_empty() {
        return first.sha256().eq_ignore_ascii_case(second.sha256());
    }
    !first.md5.is_empty() && first.md5.eq_ignore_ascii_case(&second.md5)
}

/// ランチャーで編集中のローカルの表
pub struct TableDraft {
    file: LocalTableFile,
    loaded: TableData,
    /// 最後に読み書きしたときの内容
    saved: String,
    pub name: String,
    entries: Vec<TableEntry>,
}

impl TableDraft {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = LocalTableFile::new(path);
        let mut loaded = file.load()?;
        let folders = std::mem::take(&mut loaded.folders).into_iter();
        let courses = std::mem::take(&mut loaded.courses).into_iter();
        let entries = folders
            .map(TableEntry::Folder)
            .chain(courses.map(TableEntry::Course));
        let mut draft = Self {
            file,
            name: loaded.name.clone(),
            entries: entries.collect(),
            loaded,
            saved: String::new(),
        };
        draft.saved = draft.table().to_json();
        Ok(draft)
    }

    pub fn entries(&self) -> &[TableEntry] {
        &self.entries
    }

    pub fn entry_mut(&mut self, index: usize) -> Option<&mut TableEntry> {
        self.entries.get_mut(index)
    }

    fn table(&self) -> TableData {
        let mut table = TableData {
            url: self.loaded.url.clone(),
            tag: self.loaded.tag.clone(),
            name: self.name.clone(),
            ..TableData::default()
        };
        for entry in &self.entries {
            match entry {
                TableEntry::Folder(folder) => table.folders.push(folder.clone()),
                TableEntry::Course(course) => table.courses.push(course.clone()),
            }
        }
        table
    }

    /// まだ保存していない変更があるか
    pub fn is_changed(&self) -> bool {
        self.table().to_json() != self.saved
    }

    pub fn save(&mut self) -> io::Result<()> {
        let table = self.table();
        self.file.save(&table)?;
        self.saved = table.to_json();
        Ok(())
    }

    /// フォルダはコースの前に加える。加えた番号を返す
    pub fn add_folder(&mut self) -> usize {
        let courses = self.entries.iter().position(TableEntry::is_course);
        let index = courses.unwrap_or(self.entries.len());
        let folder = TableFolder {
            name: "New Folder".into(),
            ..TableFolder::default()
        };
        self.entries.insert(index, TableEntry::Folder(folder));
        index
    }

    pub fn add_course(&mut self) -> usize {
        let trophy = |name: &str, missrate, scorerate| {
            Some(TrophyData {
                name: Some(name.into()),
                missrate,
                scorerate,
            })
        };
        let course = CourseData {
            name: "New Course".into(),
            trophy: vec![
                trophy("bronzemedal", 7.5, 55.0),
                trophy("silvermedal", 5.0, 70.0),
                trophy("goldmedal", 2.5, 85.0),
            ],
            ..CourseData::default()
        };
        self.entries.push(TableEntry::Course(course));
        self.entries.len() - 1
    }

    pub fn remove_entry(&mut self, index: usize) {
        self.entries.remove(index);
    }

    /// 前か後ろのものと入れ替え、移した先の番号を返す。フォルダとコースは混ぜない
    pub fn move_entry(&mut self, index: usize, step: isize) -> usize {
        let Some(next) = index.checked_add_signed(step) else {
            return index;
        };
        let is_course = |index| self.entries.get(index).map(TableEntry::is_course);
        if is_course(next).is_none() || is_course(next) != is_course(index) {
            return index;
        }
        self.entries.swap(index, next);
        next
    }
}

/// 組の中で選ばれている制約の番号
pub(super) fn selected_constraint(course: &CourseData, group: &[Constraint]) -> Option<usize> {
    let selected = course.constraint.iter().find(|it| group.contains(it))?;
    group.iter().position(|constraint| constraint == selected)
}

impl CourseData {
    /// [`CONSTRAINT_GROUPS`] の組ごとに選ばれている制約の番号
    pub fn constraint_choices(&self) -> [Option<usize>; CONSTRAINT_GROUPS.len()] {
        CONSTRAINT_GROUPS.map(|(_, group)| selected_constraint(self, group))
    }

    /// 選び直した組の制約だけを置き換える
    pub fn set_constraint_choices(&mut self, choices: [Option<usize>; CONSTRAINT_GROUPS.len()]) {
        let current = self.constraint_choices();
        for (index, (_, group)) in CONSTRAINT_GROUPS.iter().enumerate() {
            if choices[index] != current[index] {
                self.constraint.retain(|other| !group.contains(other));
                self.constraint
                    .extend(choices[index].and_then(|choice| group.get(choice)));
            }
        }
    }
}

impl TableDraft {
    /// 場所の分からない譜面のハッシュ
    pub fn unresolved_hashes(entry: &TableEntry) -> Vec<String> {
        let charts = entry.charts().into_iter();
        let mut hashes: Vec<_> = charts
            .filter(|song| song.paths.is_empty())
            .filter_map(chart_hash)
            .collect();
        hashes.sort();
        hashes.dedup();
        hashes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: char) -> SongData {
        let mut song = SongData::default();
        song.title = id.to_string();
        song.set_sha256(id.to_string().repeat(64));
        song
    }

    fn titles(entry: &TableEntry) -> String {
        let charts = entry.charts().into_iter();
        charts.map(|song| song.title.as_str()).collect()
    }

    /// `TableEditorViewTest` の、画面によらない部分の移植
    #[test]
    fn folders_have_no_duplicate_charts() {
        let mut folder = TableEntry::Folder(TableFolder::default());
        let added = folder.insert_charts(vec![song('a'), song('b'), song('a')], 0);
        assert_eq!((added, titles(&folder).as_str()), (0..2, "ab"));
        let mut md5_only = SongData::default();
        md5_only.md5 = "F".repeat(32);
        let mut same = md5_only.clone();
        same.md5 = "f".repeat(32);
        assert_eq!(folder.insert_charts(vec![md5_only, same], 9), 2..3);

        let mut course = TableEntry::Course(CourseData::default());
        course.insert_charts(vec![song('a'), song('a')], 0);
        assert_eq!(course.insert_charts(vec![song('b')], 1), 1..2);
        assert_eq!(titles(&course), "aba");
    }

    #[test]
    fn charts_move_to_the_insertion_line() {
        let entry = |charts: &str| {
            let mut entry = TableEntry::Course(CourseData::default());
            entry.insert_charts(charts.chars().map(song).collect(), 0);
            entry
        };
        let moved = |rows: &[usize], index| {
            let mut entry = entry("abcde");
            let range = entry.move_charts(rows, index);
            (titles(&entry), range)
        };
        assert_eq!(moved(&[0, 2], 4), ("bdace".into(), 2..4));
        assert_eq!(moved(&[3], 0), ("dabce".into(), 0..1));
        assert_eq!(moved(&[1, 2], 2), ("abcde".into(), 1..3));
        assert_eq!(moved(&[0], 9), ("bcdea".into(), 4..5));
        let mut entry = entry("aabc");
        entry.remove_charts(&[0, 3]);
        assert_eq!(titles(&entry), "ab");
    }

    #[test]
    fn only_changed_constraints_are_replaced() {
        let mut course = CourseData::default();
        course.constraint = vec![Constraint::Ln, Constraint::Mirror];
        let mut choices = course.constraint_choices();
        assert_eq!(choices, [Some(1), None, None, None, Some(0)]);
        course.set_constraint_choices(choices);
        assert_eq!(course.constraint, [Constraint::Ln, Constraint::Mirror]);
        choices[0] = None;
        choices[3] = Some(2);
        course.set_constraint_choices(choices);
        assert_eq!(course.constraint, [Constraint::Ln, Constraint::Gauge7Keys]);
    }

    #[test]
    fn drafts_are_saved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("table").join("default.json");
        let mut draft = TableDraft::open(&path).unwrap();
        assert!(draft.entries().is_empty() && !draft.is_changed());
        assert_eq!(draft.add_course(), 0);
        assert_eq!(draft.add_folder(), 0, "folders come first");
        assert_eq!(draft.add_folder(), 1);
        assert!(draft.is_changed());
        assert_eq!(draft.move_entry(1, 1), 1, "folders stay before courses");
        assert_eq!(draft.move_entry(1, -1), 0);
        assert_eq!(draft.move_entry(0, -1), 0);
        draft.remove_entry(1);
        for index in 0..2 {
            let entry = draft.entry_mut(index).unwrap();
            entry.insert_charts(vec![song('a')], 0);
            entry.rename(if index == 0 { "Folder" } else { "Course" });
        }
        draft.name = "Mine".into();
        draft.save().unwrap();
        assert!(!draft.is_changed());

        let reopened = TableDraft::open(&path).unwrap();
        assert_eq!(reopened.name, "Mine");
        let names: Vec<_> = reopened.entries().iter().map(TableEntry::name).collect();
        assert_eq!(names, ["Folder", "Course"]);
        let other = draft.entry_mut(0).unwrap();
        other.remove_charts(&[0]);
        assert!(draft.is_changed());
    }
}

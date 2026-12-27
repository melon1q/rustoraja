use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::config::SongArchiveExtractMode;
use beatoraja::ir::IrReviewState;
use beatoraja::song::song_database_accessor::{
    ScoreSelection, ScoringSource, ScoringTarget, SongDatabaseAccessor,
};
use beatoraja::song::sqlite_song_database_accessor::{ArchiveOptions, SqliteSongDatabaseAccessor};
use beatoraja::song::{SongData, SongInformationAccessor, SongUpdateTask, song_utils};
use rusqlite::Connection;
use rusqlite::types::Value;

use crate::chart_dump::hash;
use crate::database::text_or_null;
use crate::{Line, b, replay};

const RECENT: i64 = 1_700_000_000;
const TABLES: [&str; 7] = [
    "folder",
    "song",
    "song_resource",
    "information",
    "review",
    "review_migration",
    "ir_review",
];
const RULES: [&str; 3] = ["beatoraja", "lr2", "o'2"];

fn decode(text: &str) -> Vec<u8> {
    match text {
        "-" => Vec::new(),
        text => BASE64_URL_SAFE_NO_PAD.decode(text).unwrap(),
    }
}

fn decode_text(text: &str) -> String {
    String::from_utf8(decode(text)).unwrap()
}

fn list(text: &str) -> Vec<&str> {
    match text {
        "-" => Vec::new(),
        text => text.split('|').filter(|text| !text.is_empty()).collect(),
    }
}

struct State {
    root: tempfile::TempDir,
    database: Option<SqliteSongDatabaseAccessor>,
    information: Option<SongInformationAccessor>,
    archives: ArchiveOptions,
    is_reviewed: bool,
    rules: HashMap<String, String>,
    modes: HashMap<String, i32>,
}

impl State {
    fn new(line: &Line) -> Self {
        let root = tempfile::tempdir().unwrap();
        for name in ["songs", "more"] {
            fs::create_dir(root.path().join(name)).unwrap();
        }
        let extract_mode = SongArchiveExtractMode::ALL
            .into_iter()
            .find(|mode| mode.name() == line.args[1]);
        Self {
            root,
            database: None,
            information: None,
            archives: ArchiveOptions {
                scan: extract_mode.is_some(),
                extract_mode: extract_mode.unwrap_or(SongArchiveExtractMode::NoTemporaryFiles),
            },
            is_reviewed: line.flag(0),
            rules: HashMap::new(),
            modes: HashMap::new(),
        }
    }

    fn root(&self) -> &Path {
        self.root.path()
    }

    fn path(&self, name: &str) -> String {
        self.root().join(name).display().to_string()
    }

    fn hide_root(&self, text: &str) -> String {
        text.replace(&self.root().display().to_string(), "$")
    }

    fn database(&self) -> &SqliteSongDatabaseAccessor {
        self.database.as_ref().unwrap()
    }

    fn songs_at(&self, path: &str) -> Vec<SongData> {
        let path = path.replacen('$', &self.root().display().to_string(), 1);
        self.database().songs_by("path", &path)
    }

    fn open(&mut self) {
        self.information = Some(SongInformationAccessor::new(&self.root().join("info.db")));
        let reviews = self.root().join("review.db");
        let reviews = self.is_reviewed.then_some(&*reviews);
        let path = self.root().join("song.db");
        let database = SqliteSongDatabaseAccessor::new(&path, reviews, self.archives);
        self.database = Some(database);
    }

    fn set_times(&self, times: &str) {
        for entry in list(times) {
            let (name, time) = entry.rsplit_once(':').unwrap();
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(time.parse().unwrap());
            if let Ok(file) = fs::File::open(self.root().join(name)) {
                file.set_modified(time).unwrap();
            }
        }
    }

    fn update(&self, line: &Line) -> String {
        let path = line.args[0];
        let path = (path != "-").then(|| self.path(path));
        let root = self.root().display();
        let roots = list(line.args[1]).into_iter();
        let roots = roots.map(|name| format!("{root}/{name}")).collect();
        let time: i64 = line.arg(2);
        let task = SongUpdateTask::new(path, roots, (time != 0).then_some(time), || false);
        let information = self.information.as_ref().filter(|_| line.flag(3));
        let completed = self.database().update(&task, information);
        let progress = task.progress();
        format!(
            "{} {} {} {} {} {} {}",
            b(completed),
            format!("{:?}", progress.phase).to_uppercase(),
            progress.found,
            progress.total,
            progress.processed,
            progress.updated,
            self.dump()
        )
    }

    /// All rows, with folder IDs replaced by the folders, because the IDs depend on the place of the test.
    fn dump(&self) -> String {
        let mut text = String::new();
        for name in ["song.db", "info.db", "review.db"] {
            let path = self.root().join(name);
            if !path.exists() {
                continue;
            }
            let _ = writeln!(text, "== {name}");
            let connection = Connection::open(path).unwrap();
            let mut folders = BTreeSet::new();
            if name == "song.db" {
                let sql = "SELECT path FROM song UNION ALL SELECT path FROM folder";
                let mut statement = connection.prepare(sql).unwrap();
                let paths = statement.query_map([], |row| row.get(0)).unwrap();
                for path in paths {
                    let path: String = path.unwrap();
                    let ancestors = Path::new(&path).ancestors();
                    let ancestors = ancestors.filter(|path| !path.as_os_str().is_empty());
                    // normalizes the trailing separator
                    folders.extend(ancestors.map(|path| {
                        let path: std::path::PathBuf = path.components().collect();
                        path.display().to_string()
                    }));
                }
            }
            let mut ids = HashMap::new();
            for folder in folders {
                let id = song_utils::crc32(&folder, &[], ".");
                ids.entry(id).or_insert(format!("#{folder}"));
            }
            for table in TABLES {
                self.dump_table(&mut text, &connection, table, &ids);
            }
        }
        hash(&text)
    }

    fn dump_table(
        &self,
        text: &mut String,
        connection: &Connection,
        table: &str,
        ids: &HashMap<String, String>,
    ) {
        let sql = format!("PRAGMA table_info({table})");
        let mut statement = connection.prepare(&sql).unwrap();
        let mut names = Vec::new();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let column = |index| text_or_null(&row.get(index).unwrap());
            let columns: Vec<_> = (1..=5).map(column).collect();
            let _ = write!(text, "{},", columns.join(" "));
            names.push(column(1));
        }
        if names.is_empty() {
            return;
        }
        text.push('\n');
        let sql = format!("SELECT * FROM {table}");
        let mut statement = connection.prepare(&sql).unwrap();
        let mut rows = statement.query([]).unwrap();
        let mut lines = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let mut line = String::new();
            for (index, name) in names.iter().enumerate() {
                let value: Value = row.get(index).unwrap();
                let is_now = matches!(value, Value::Integer(value) if value > RECENT);
                let value = text_or_null(&value);
                let is_id = name == "folder" || name == "parent";
                let value = match ids.get(&value).filter(|_| is_id) {
                    _ if is_now => "now".into(),
                    Some(folder) => self.hide_root(folder),
                    None => self.hide_root(&value),
                };
                line.push_str(&value);
                line.push('|');
            }
            lines.push(line);
        }
        lines.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        for line in lines {
            text.push_str(&line);
            text.push('\n');
        }
    }

    fn describe(&self, song: &SongData) -> String {
        let null = |text: Option<&str>| text.unwrap_or("null").to_string();
        let fields = [
            song.title.clone(),
            song.subtitle.clone(),
            song.genre.clone(),
            song.artist.clone(),
            song.subartist.clone(),
            song.md5.clone(),
            song.sha256().into(),
            self.hide_root(song.path().unwrap()),
            song.stagefile.clone(),
            song.banner.clone(),
            song.backbmp.clone(),
            song.preview.clone(),
            song.level.to_string(),
            song.difficulty.to_string(),
            song.maxbpm.to_string(),
            song.minbpm.to_string(),
            song.length.to_string(),
            song.mode.to_string(),
            song.judge.to_string(),
            song.feature.to_string(),
            song.content.to_string(),
            song.notes.to_string(),
            null(song.charthash.as_deref()),
            song.tag.clone(),
            song.favorite.to_string(),
        ];
        hash(&fields.join("|"))
    }

    fn sources(&self) -> Vec<ScoringSource> {
        let rules = RULES.iter().enumerate();
        rules
            .map(|(index, rule)| ScoringSource {
                rule: rule.to_string(),
                score: self.path(&format!("score{index}.sqlite")),
                scorelog: self.path(&format!("log{index}.sqlite")),
            })
            .collect()
    }

    fn search(&self, condition: &str, selection: ScoreSelection, info: bool) -> String {
        let info = info.then(|| self.path("info.db"));
        let sources = self.sources();
        let database = self.database();
        let songs = database.songs_where(condition, &sources, selection, info.as_deref());
        sha256_of(&songs, true)
    }

    fn rules<'a>(
        &'a self,
        modes: Option<&'a HashMap<String, i32>>,
        lnmode: i32,
    ) -> ScoreSelection<'a> {
        ScoreSelection::Rules {
            rules: &self.rules,
            modes,
            lnmode,
        }
    }

    fn search_all(&self, line: &Line) -> String {
        let condition = decode_text(line.args[0]);
        let resolver = |song: &SongData| ScoringTarget {
            rule: self.rules[song.sha256()].clone(),
            mode: (song.mode + song.feature) % 3,
        };
        let selections = [
            ScoreSelection::All,
            ScoreSelection::LnMode(2),
            self.rules(Some(&self.modes), 1),
            self.rules(None, 2),
            ScoreSelection::Resolver(&resolver),
        ];
        selections
            .map(|selection| self.search(&condition, selection, line.flag(1)))
            .join(" ")
    }
}

fn sha256_of(songs: &[SongData], sorted: bool) -> String {
    let mut hashes: Vec<_> = songs.iter().map(SongData::sha256).collect();
    if sorted {
        hashes.sort_unstable();
    }
    format!("{}:{}", songs.len(), hash(&hashes.join("|")))
}

fn quoted(text: &str) -> String {
    match text {
        "" => "\"\"".into(),
        text => text.replace(' ', "_"),
    }
}

fn check(state: &mut State, line: &Line) -> Option<String> {
    match line.name {
        "file" => {
            let file = state.root().join(line.args[0]);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, decode(line.args[1])).unwrap();
        }
        "remove" => {
            let path = state.root().join(line.args[0]);
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        "times" => state.set_times(line.args[0]),
        "sql" => {
            let connection = Connection::open(state.root().join(line.args[0])).unwrap();
            connection.busy_timeout(Duration::from_secs(3)).unwrap();
            connection
                .execute_batch(&decode_text(line.args[1]))
                .unwrap();
        }
        "open" => {
            state.open();
            return Some(state.dump());
        }
        "update" => return Some(state.update(line)),
        "changed" => return Some(state.dump()),
        "found" => return Some(state.songs_at(line.args[0]).len().to_string()),
        "song" => {
            let mut song = state.songs_at(line.args[0]).remove(0);
            let description = state.describe(&song);
            let review = song.song_review();
            return Some(format!(
                "{description} {} {} {} {}",
                quoted(review.tag.as_deref().unwrap()),
                review.favorite(),
                review.hidden(),
                quoted(review.level_review_text())
            ));
        }
        "review" => {
            let mut songs = state.songs_at(line.args[0]);
            let review = songs[0].song_review();
            review.tag = Some(line.args[1].replace('"', ""));
            review.set_favorite(line.arg(2));
            state.database().set_song_reviews(&mut songs[..1]);
        }
        "level" => {
            let mut song = state.songs_at(line.args[0]).remove(0);
            let level = line.f64(1);
            let set = state.database().set_song_review_level(&mut song, level);
            let text = quoted(song.song_review().level_review_text());
            return Some(format!("{} {text}", b(set)));
        }
        "set" => {
            let mut songs = state.songs_at(line.args[0]);
            songs[0].title = line.args[1].replace('_', " ");
            songs[0].favorite = line.arg(2);
            state.database().set_songs(&mut songs[..1]);
        }
        "check" => {
            let database = state.database();
            return Some(format!(
                "{} {} {} {}",
                database.count_unchecked_resource_songs(),
                database.count_missing_resource_songs(),
                database.check_unchecked_resources(line.arg(0), &|| false),
                database.count_unchecked_resource_songs()
            ));
        }
        "ir" => {
            let state_of = IrReviewState::new(line.args[0], line.arg(1), line.arg(2)).unwrap();
            state.database().set_ir_review("account", &state_of);
        }
        "ir_get" => {
            let get = |account| {
                let state = state
                    .database()
                    .ir_review(account, line.args[0], line.arg(1));
                state.map_or("null".into(), |state| state.favorite().to_string())
            };
            return Some(format!("{} {}", get("account"), get("other")));
        }
        "information" => {
            let accessor = state.information.as_ref().unwrap();
            let mut songs = state.database().songs_by("mode", "7");
            accessor.set_information_of(&mut songs);
            let descriptions = songs.iter().map(|song| {
                let information = song.information.as_ref();
                let information = information.map_or("-".into(), |information| {
                    let (n, density) = (information.n, information.density);
                    format!("{n}/{density:?}/{}", information.distribution())
                });
                format!("{}{information}", song.sha256())
            });
            let descriptions: BTreeSet<_> = descriptions.collect();
            let descriptions: Vec<_> = descriptions.into_iter().collect();
            let found = accessor.informations_where("n > 5");
            let mut found: Vec<_> = found.iter().map(|found| found.sha256.as_str()).collect();
            found.sort_unstable();
            let found = hash(&found.join("\n"));
            return Some(format!("{} {found}", hash(&descriptions.join("\n"))));
        }
        "resource" => {
            let path = line.args[0].replacen('$', &state.root().display().to_string(), 1);
            let check = state.database().resource_check(&path);
            return Some(check.map_or("null".into(), |check| {
                quoted(&format!(
                    "{}/{}/{}/{}/{}",
                    check.sound_events,
                    check.sound_missing_events,
                    check.bga_refs,
                    check.bga_missing,
                    check.to_json()
                ))
            }));
        }
        "all" => return Some(sha256_of(&state.database().all_songs(), true)),
        "text" => {
            let songs = state.database().songs_by_text(&decode_text(line.args[0]));
            return Some(sha256_of(&songs, true));
        }
        "hashes" => {
            // The MD5 of a bmson chart is empty
            let hashes = Some(line.args[0]).filter(|hashes| *hashes != "-");
            let hashes: Vec<_> = hashes.iter().flat_map(|hashes| hashes.split('|')).collect();
            let songs = state.database().songs_by_hashes(&hashes);
            return Some(sha256_of(&songs, false));
        }
        "rules" => {
            for entry in list(line.args[0]) {
                let fields: Vec<_> = entry.split(',').collect();
                state.rules.insert(fields[0].into(), fields[1].into());
                let mode = fields[2].parse().unwrap();
                if mode >= 0 {
                    state.modes.insert(fields[0].into(), mode);
                }
            }
        }
        "where" => return Some(state.search_all(line)),
        "points" => {
            let condition = decode_text(line.args[0]);
            return Some(state.search(&condition, state.rules(None, 2), true));
        }
        "folders" => {
            let folders = state.database().folders_by("title", line.args[0]);
            let folders = folders.iter().map(|folder| {
                let is_now = i64::from(folder.date) > RECENT;
                let date = if is_now {
                    "now".into()
                } else {
                    folder.date.to_string()
                };
                format!("{}:{date}", state.hide_root(&folder.path))
            });
            let mut folders: Vec<_> = folders.collect();
            folders.sort();
            return Some(quoted(&folders.join("|")));
        }
        name => panic!("unknown line {name}"),
    }
    None
}

#[test]
fn song_database() {
    let mut state = None;
    let golden = include_str!("../golden/song_database.txt");
    replay("song_database", golden, |line| {
        if line.name == "new" {
            state = Some(State::new(line));
            return None;
        }
        check(state.as_mut().unwrap(), line)
    });
}

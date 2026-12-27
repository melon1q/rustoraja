//! Course files, the table edited in the launcher and its chart search.

use std::fs;
use std::io;

use beatoraja::launcher::{TableChartLookup, chart_hash};
use beatoraja::local_table_file::{FILE_NAME, LocalTableFile};
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{SongData, SongDatabaseAccessor, SqliteSongDatabaseAccessor};
use beatoraja::table_data_accessor::file_name;
use beatoraja::{CourseData, CourseDataAccessor, TableData, TableDataAccessor, TableFolder};

fn song(title: &str, md5: &str, sha256: &str) -> SongData {
    let mut song = SongData::default();
    song.title = title.into();
    song.md5 = md5.into();
    song.set_sha256(sha256.into());
    song
}

fn table(name: &str) -> TableData {
    TableData {
        name: name.into(),
        folders: vec![TableFolder {
            name: "Folder".into(),
            songs: vec![song("Chart", &"a".repeat(32), "")],
        }],
        ..TableData::default()
    }
}

#[test]
fn course_files() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, text| fs::write(root.path().join(name), text).unwrap();
    write("valid.json", "[]");
    write("upper.JSON", "[]");
    write("invalid.json", "{");
    write("no-extension", "");
    write("ignored.txt", "");
    fs::create_dir(root.path().join("directory.json")).unwrap();
    let courses = CourseDataAccessor::new(root.path());
    let mut names = courses.read_all_names();
    names.sort();
    assert_eq!(names, ["invalid", "upper", "valid"]);
    assert!(courses.read_all().is_empty());

    let course = CourseData {
        name: "Course".into(),
        songs: vec![Some(song("Chart", &"a".repeat(32), ""))],
        ..CourseData::default()
    };
    courses.write("valid", &mut [course]);
    let read = courses.read("valid");
    assert_eq!((read.len(), read[0].name.as_str()), (1, "Course"));
    assert_eq!(courses.read_all().len(), 1);
}

#[test]
fn the_local_table_is_not_overwritten_by_an_older_draft() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join(FILE_NAME);
    let mut file = LocalTableFile::new(&path);
    file.load()?;
    assert!(!path.exists(), "opening a missing table");
    let empty = r#"{"name":"New Table"}"#;
    fs::write(&path, empty)?;
    let mut draft = file.load()?;
    assert_eq!(draft.name, "New Table");
    assert!(draft.folders.is_empty() && draft.courses.is_empty());
    assert!(file.save(&draft).is_err());
    assert!(TableData::read(&path).is_none());
    draft.name = "First".into();
    draft.folders = table("").folders;
    assert_eq!(fs::read_to_string(&path)?, empty);
    file.save(&draft)?;
    let saved = || TableData::read(&path).map(|table| table.name);
    assert_eq!(saved().as_deref(), Some("First"));

    let mut second = LocalTableFile::new(&path);
    let mut newer = second.load()?;
    newer.name = "Second".into();
    second.save(&newer)?;
    draft.name = "Stale".into();
    assert!(file.save(&draft).is_err());
    newer.folders.clear();
    assert!(second.save(&newer).is_err());
    assert_eq!(saved().as_deref(), Some("Second"));
    fs::write(&path, "{broken")?;
    assert_eq!(saved(), None);
    assert_eq!(fs::read_dir(root.path())?.count(), 1, "no temporary files");
    Ok(())
}

#[test]
fn saved_tables() {
    let root = tempfile::tempdir().unwrap();
    let accessor = TableDataAccessor::new(root.path());
    let page = root.path().join("page.json");
    let header = r#"{"name":"New","symbol":"s","data_url":"data.json"}"#;
    fs::write(&page, header).unwrap();
    let chart = r#"[{"md5":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","level":"1","title":"t"}]"#;
    fs::write(root.path().join("data.json"), chart).unwrap();
    let url = format!("file://{}", page.display());
    let missing = "file:///missing/table.json".to_owned();
    let removed = "http://example.com/removed".to_owned();
    for url in [&missing, &removed] {
        accessor.write(&mut TableData {
            url: url.clone(),
            ..table("Old")
        });
    }
    let urls = [url.clone(), missing.clone()];
    accessor.reload_all_table_data(&urls);
    let names = accessor.read_local_table_names(&urls).unwrap();
    assert_eq!(names[&url].as_deref(), Some("New"));
    assert_eq!(names[&missing].as_deref(), Some("Old"));
    assert!(accessor.read_cache(&removed).is_none());
    assert!(!root.path().join(file_name(&removed)).exists());
    let read = accessor.read_cache(&url).unwrap();
    assert_eq!(read.folders[0].name, "s1");
    assert_eq!(read.folders[0].songs[0].title, "t");
}

#[test]
fn charts_are_looked_up_without_changing_the_database() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("song.db");
    let lookup = TableChartLookup::new(&path);
    let (md5, sha256) = ("Ab".repeat(16), "Cd".repeat(32));
    assert!(lookup.by_hash(&md5).is_empty());
    assert!(!path.exists());
    let songs = SqliteSongDatabaseAccessor::new(&path, None, ArchiveOptions::default());
    let mut rows = [
        song("First song", &md5, &sha256),
        song("Second", "", &"e".repeat(64)),
    ];
    for (index, row) in rows.iter_mut().enumerate() {
        row.set_path(format!("{index}.bms"));
    }
    songs.set_songs(&mut rows);
    let titles = |songs: Vec<SongData>| -> Vec<String> {
        songs.into_iter().map(|song| song.title).collect()
    };
    assert_eq!(titles(lookup.by_hash(&md5)), ["First song"]);
    assert_eq!(titles(lookup.by_hash(&sha256)), ["First song"]);
    assert!(lookup.by_hash("x").is_empty());
    assert_eq!(titles(lookup.by_text("song")), ["First song"]);
    assert_eq!(lookup.by_text("").len(), 2);
    let hashes = [md5.as_str(), "short", &sha256];
    let found = lookup.by_hashes(hashes.into_iter());
    assert_eq!(found.len(), 2);
    assert_eq!(found[&md5.to_lowercase()].title, "First song");
    assert_eq!(chart_hash(&rows[0]), Some(sha256.to_lowercase()));
    assert_eq!(chart_hash(&song("", &md5, "")), Some(md5.to_lowercase()));
    assert_eq!(chart_hash(&song("", "", "")), None);
}

//! Song updates that depend on time and other threads: held writes, cancellation, resuming and a busy database.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use beatoraja::song::song_update_task::Phase;
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{
    ResourceBackfill, SongDatabaseAccessor, SongInformationAccessor, SongUpdateTask,
    SqliteSongDatabaseAccessor,
};
use rusqlite::Connection;

const SONGS: i32 = 1200;

fn write_song(songs: &Path, name: &str, index: i32) {
    let folder = songs.join(name);
    fs::create_dir_all(&folder).unwrap();
    let chart = format!(
        "#PLAYER 1\n#TITLE {name}\n#BPM 120\n#PLAYLEVEL 1\n#TOTAL 100\n#WAV01 a.wav\n#{:03}11:01\n",
        index % 999
    );
    fs::write(folder.join("chart.bms"), chart).unwrap();
}

struct Library {
    root: tempfile::TempDir,
    database: SqliteSongDatabaseAccessor,
}

impl Library {
    fn new(songs: i32) -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("songs")).unwrap();
        for index in 0..songs {
            write_song(&root.path().join("songs"), &format!("song{index}"), index);
        }
        let path = root.path().join("songdata.db");
        let database = SqliteSongDatabaseAccessor::new(&path, None, ArchiveOptions::default());
        Self { root, database }
    }

    fn roots(&self, names: &[&str]) -> Vec<String> {
        let paths = names.iter().map(|name| self.root.path().join(name));
        paths.map(|path| path.display().to_string()).collect()
    }

    fn task(&self, rebuild_time: Option<i64>) -> SongUpdateTask {
        SongUpdateTask::new(None, self.roots(&["songs"]), rebuild_time, || false)
    }

    fn connect(&self) -> Connection {
        Connection::open(self.root.path().join("songdata.db")).unwrap()
    }

    fn count(&self, condition: &str) -> i32 {
        let sql = format!("SELECT COUNT(*) FROM {condition}");
        self.connect()
            .query_row(&sql, [], |row| row.get(0))
            .unwrap()
    }
}

fn wait_for(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn writes_are_held_during_play() {
    let library = Library::new(SONGS);
    let info = SongInformationAccessor::new(&library.root.path().join("songinfo.db"));
    let playing = Arc::new(AtomicBool::new(true));
    let held = playing.clone();
    let held = move || held.load(Ordering::Relaxed);
    let task = SongUpdateTask::new(None, library.roots(&["songs"]), None, held);
    assert_eq!(task.progress().ratio(), None);
    thread::scope(|scope| {
        let update = scope.spawn(|| library.database.update(&task, Some(&info)));
        wait_for(|| task.progress().phase == Phase::Waiting);
        let progress = task.progress();
        assert_eq!((progress.found, progress.total), (SONGS, SONGS));
        assert_eq!(progress.processed, SONGS);
        thread::sleep(Duration::from_millis(300));
        assert_eq!((library.count("song"), library.count("folder")), (0, 0));
        assert!(info.informations_where("1").is_empty());
        playing.store(false, Ordering::Relaxed);
        assert!(update.join().unwrap());
    });
    let progress = task.progress();
    assert_eq!((progress.phase, progress.updated), (Phase::Ended, SONGS));
    assert_eq!(progress.ratio(), Some(1.0));
    assert_eq!(library.count("song"), SONGS);
    assert_eq!(info.informations_where("1").len(), SONGS as usize);
}

#[test]
fn a_cancelled_rebuild_is_resumed() {
    let library = Library::new(SONGS);
    assert!(library.database.update(&library.task(None), None));
    let changes = "UPDATE song SET title = 'old', adddate = 1;
        UPDATE folder SET adddate = 1;
        INSERT INTO song (md5, sha256, path, adddate) VALUES ('x', 'x', 'stale', 1)";
    library.connect().execute_batch(changes).unwrap();

    // Stopped after the first transactions: every chart is still selectable.
    let time = Some(SongUpdateTask::new_rebuild_time() + 100);
    let current = Arc::new(Mutex::new(Weak::<SongUpdateTask>::new()));
    let this = current.clone();
    let held = move || {
        let task = this.lock().unwrap().upgrade();
        if let Some(task) = task.filter(|task| task.progress().processed >= SONGS / 2) {
            task.cancel();
        }
        false
    };
    let task = Arc::new(SongUpdateTask::new(
        None,
        library.roots(&["songs"]),
        time,
        held,
    ));
    *current.lock().unwrap() = Arc::downgrade(&task);
    assert!(!library.database.update(&task, None));
    let rewritten = SONGS - library.count("song WHERE title = 'old'");
    assert!((SONGS / 2..SONGS).contains(&rewritten), "{rewritten}");
    assert_eq!(library.count("song"), SONGS + 1);

    let resumed = library.task(time);
    assert!(library.database.update(&resumed, None));
    assert_eq!(resumed.progress().updated, SONGS - rewritten);
    assert_eq!(library.count("song"), SONGS);
    assert_eq!(
        library.count("song WHERE title = 'old' OR path = 'stale'"),
        0
    );
    assert_eq!(library.count("folder WHERE adddate = 1"), 0);
}

#[test]
fn waits_for_another_writer() {
    let library = Library::new(1);
    let task = library.task(None);
    let other = library.connect();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    thread::scope(|scope| {
        let update = scope.spawn(|| library.database.update(&task, None));
        // Longer than SQLite's own 3 s timeout.
        thread::sleep(Duration::from_millis(4000));
        other.execute_batch("ROLLBACK").unwrap();
        assert!(update.join().unwrap());
    });
    assert_eq!(library.count("song"), 1);
}

#[cfg(unix)]
#[test]
fn follows_links_but_not_loops() {
    use std::os::unix::fs::symlink;
    let library = Library::new(1);
    let songs = library.root.path().join("songs");
    write_song(&library.root.path().join("real"), "b", 2);
    symlink(library.root.path().join("real"), songs.join("link")).unwrap();
    symlink(&songs, songs.join("loop")).unwrap();
    symlink("nothing", songs.join("dangling")).unwrap();
    assert!(library.database.update(&library.task(None), None));
    assert_eq!(library.count("song"), 2);
}

#[test]
fn songs_of_a_disconnected_root_are_kept() {
    let library = Library::new(1);
    let drive = library.root.path().join("drive");
    write_song(&drive, "b", 2);
    let update = |rebuild: bool, roots: &[&str]| {
        let time = rebuild.then(|| SongUpdateTask::new_rebuild_time() + 100);
        let task = SongUpdateTask::new(None, library.roots(roots), time, || false);
        assert!(library.database.update(&task, None));
        library.count("song")
    };
    assert_eq!(update(false, &["songs", "drive"]), 2);
    fs::rename(&drive, library.root.path().join("disconnected")).unwrap();
    assert_eq!(update(false, &["songs", "drive"]), 2);
    assert_eq!(update(true, &["songs", "drive"]), 2);
    assert_eq!(update(false, &["songs"]), 1);
}

#[test]
fn resources_of_older_rows_are_checked_in_the_background() {
    let library = Library::new(45);
    library.database.update(&library.task(None), None);
    fs::write(library.root.path().join("songs/song0/a.ogg"), "").unwrap();
    let connection = library.connect();
    connection
        .execute_batch("UPDATE song SET content = 0; DELETE FROM song_resource")
        .unwrap();
    let paused = Arc::new(AtomicBool::new(true));
    let messages = Arc::new(Mutex::new(Vec::new()));
    let (is_paused, log) = (paused.clone(), messages.clone());
    let notifier = move |message: &str| log.lock().unwrap().push(message.to_string());
    let Library { root, database } = library;
    let database = Arc::new(database);
    let backfill = ResourceBackfill::start(
        database.clone(),
        move || is_paused.load(Ordering::Relaxed),
        Some(Box::new(notifier)),
    );
    thread::sleep(Duration::from_millis(50));
    assert_eq!(backfill.progress(), None);
    assert_eq!(database.count_unchecked_resource_songs(), 45);
    paused.store(false, Ordering::Relaxed);
    backfill.join();
    assert_eq!(database.count_unchecked_resource_songs(), 0);
    assert_eq!(database.count_missing_resource_songs(), 44);
    let expected = ["リソースチェック完了 : 45 譜面 (不足 44)"];
    assert_eq!(*messages.lock().unwrap(), expected);
    drop(root);
}

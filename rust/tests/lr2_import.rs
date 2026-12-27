//! Scores from LR2.

use std::path::Path;

use beatoraja::external::score_data_importer::import_lr2;
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{SongData, SongDatabaseAccessor, SqliteSongDatabaseAccessor};
use beatoraja::{ScoreData, ScoreDatabaseAccessor};
use rusqlite::Connection;

fn hash(digit: &str, length: usize) -> String {
    digit.repeat(length)
}

fn write_lr2(path: &Path) {
    let lr2 = Connection::open(path).unwrap();
    let columns = "hash TEXT, clear INTEGER, perfect INTEGER, great INTEGER, good INTEGER, \
        bad INTEGER, poor INTEGER, minbp INTEGER, playcount INTEGER, clearcount INTEGER";
    lr2.execute_batch(&format!("CREATE TABLE score ({columns})"))
        .unwrap();
    let insert = |md5: String, rest: &str| {
        let sql = format!("INSERT INTO score VALUES ('{md5}', {rest})");
        lr2.execute(&sql, []).unwrap();
    };
    insert(hash("a", 32), "3, 50, 30, 10, 5, 5, 9, 7, 4");
    insert(hash("b", 32), "5, 1, 1, 0, 0, 98, 98, 2, 1");
    insert(hash("c", 32), "2, 9, 9, 9, 9, 9, 9, 9, 9");
}

#[test]
fn better_scores_are_imported() {
    let root = tempfile::tempdir().unwrap();
    let path = |name: &str| root.path().join(name);
    write_lr2(&path("lr2.db"));
    let songs = SqliteSongDatabaseAccessor::new(&path("song.db"), None, ArchiveOptions::default());
    let mut known: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|digit| {
            let mut song = SongData::default();
            song.title = digit.into();
            song.md5 = hash(digit, 32);
            song.set_sha256(hash(digit, 64));
            song.set_path(format!("{digit}.bms"));
            song.notes = 100;
            song
        })
        .collect();
    songs.set_songs(&mut known);
    let scores = ScoreDatabaseAccessor::new(&path("score.db"));
    scores.create_table();
    let mut own = ScoreData::default();
    own.sha256 = hash("b", 64);
    own.clear = 4;
    own.notes = 100;
    own.early[0] = 80;
    own.minbp = 3;
    own.playcount = 20;
    assert!(scores.set_score_data(&[own.clone()]));

    import_lr2(&scores, &path("lr2.db"), &songs);

    let new = scores.score_data(&hash("a", 64), 0).unwrap();
    assert_eq!((new.clear, new.notes, new.minbp), (5, 100, 9));
    assert_eq!(new.early, [50, 30, 10, 5, 5, 0]);
    assert_eq!((new.playcount, new.clearcount), (7, 4));
    assert_eq!(new.scorehash, "LR2");
    // Only the lamp is better
    let updated = scores.score_data(&hash("b", 64), 0).unwrap();
    assert_eq!(
        (updated.clear, updated.minbp, updated.playcount),
        (8, 3, 20)
    );
    assert_eq!(updated.early[0], 80);
    assert!(
        scores.score_data(&hash("c", 64), 0).is_none(),
        "unknown chart"
    );
}

#[test]
fn nothing_is_written_after_an_error() {
    let root = tempfile::tempdir().unwrap();
    let path = |name: &str| root.path().join(name);
    write_lr2(&path("lr2.db"));
    let lr2 = Connection::open(path("lr2.db")).unwrap();
    lr2.execute("UPDATE score SET clear = 70 WHERE clear = 5", [])
        .unwrap();
    let songs = SqliteSongDatabaseAccessor::new(&path("song.db"), None, ArchiveOptions::default());
    let mut song = SongData::default();
    song.md5 = hash("b", 32);
    song.set_sha256(hash("b", 64));
    song.set_path("b.bms".into());
    songs.set_songs(&mut [song]);
    let scores = ScoreDatabaseAccessor::new(&path("score.db"));
    import_lr2(&scores, &path("lr2.db"), &songs);
    assert!(scores.score_data(&hash("b", 64), 0).is_none());
}

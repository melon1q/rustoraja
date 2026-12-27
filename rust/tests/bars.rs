//! The contents of the bars are read in the background, and course and random bars by hand.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use beatoraja::select::bar::{Bar, BarKind, DirectoryBar, GradeBar, SongBar, SongLibrary};
use beatoraja::select::bar_manager::{BarEnvironment, BarManager, Target};
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{SongData, SongDatabaseAccessor, SqliteSongDatabaseAccessor};
use beatoraja::{Config, CourseData, PlayDataAccessor, PlayerConfig, ScoreData, TrophyData};

fn wait(description: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20), "{description}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn song(number: usize) -> SongData {
    let mut song = SongData::default();
    song.title = format!("song {number}");
    song.set_sha256(format!("{number}").repeat(64));
    song.md5 = format!("{number}").repeat(32);
    song.mode = 7;
    song.notes = 100;
    song.paths.push(format!("lib/{number}.bms"));
    song
}

fn library(root: &Path, config: &mut Config) -> SongLibrary {
    fs::create_dir_all(root.join("player/test")).unwrap();
    config.playerpath = root.join("player").display().to_string();
    config.playername = "test".into();
    config.tablepath = root.join("table").display().to_string();
    let play_data = PlayDataAccessor::new(config);
    let reviews = root.join("reviews.db");
    let archives = ArchiveOptions::default();
    let database =
        SqliteSongDatabaseAccessor::new(&root.join("songs.db"), Some(&reviews), archives);
    database.set_songs(&mut [song(1), song(2)]);
    let scores = rusqlite::Connection::open(root.join("player/test/score.db")).unwrap();
    let insert = "INSERT INTO score(sha256, mode, clear, epg, notes, minbp, trophy, ghost, scorehash) VALUES(?, 0, 6, 80, 100, 3, '', '', '')";
    scores.execute(insert, [song(1).sha256()]).unwrap();
    SongLibrary {
        database: Arc::new(database),
        information: None,
        information_path: None,
        play_data: Arc::new(play_data),
        scores: Arc::default(),
    }
}

#[test]
fn contents_are_loaded_in_the_background() {
    let root = tempfile::tempdir().unwrap();
    let mut config = Config::default();
    let library = library(root.path(), &mut config);
    config.folderlamp = true;
    let replay = root.path().join("player/test/replay");
    fs::create_dir_all(&replay).unwrap();
    fs::write(replay.join(format!("{}_2.brd", song(2).sha256())), "").unwrap();

    let folder: Arc<Bar> = DirectoryBar::hash("level", vec![song(1), song(2)]).into();
    let songs: Vec<Arc<Bar>> = vec![SongBar::new(song(2)).into(), SongBar::new(song(1)).into()];
    let songs: Arc<Bar> = DirectoryBar::container("songs", songs).into();
    let mut player = PlayerConfig::default();
    player.random_select = false;
    let mut environment = BarEnvironment {
        library: &library,
        config: &config,
        player: &mut player,
        rival: None,
    };
    let mut manager = BarManager::new();
    manager.set_append_directory("a", folder.clone());
    assert!(manager.update(&mut environment, Target::Top));
    assert_eq!(manager.bars().len(), 1);
    wait("folder lamps", || {
        folder.directory().unwrap().lamps()[6] == 1
    });
    assert_eq!(folder.directory().unwrap().lamps()[0], 1);
    assert_eq!(folder.directory().unwrap().ranks()[21], 1);

    assert!(manager.update(&mut environment, Target::Directory(songs)));
    let bars = manager.bars().to_vec();
    assert_eq!(bars[0].title(), "song 1");
    wait("scores", || {
        bars[0].lamp(true) == 6 && bars[1].has_replay(2)
    });
    assert!(!bars[0].has_any_replay());
    assert!(!bars[1].has_replay(0));
    assert_eq!(manager.directory_text(), "songs > ");
    manager.dispose();
}

#[test]
fn courses_keep_the_best_of_their_scores() {
    let trophy = |name: &str, missrate, scorerate| {
        Some(TrophyData {
            name: Some(name.into()),
            missrate,
            scorerate,
        })
    };
    let course = CourseData {
        name: "course".into(),
        songs: vec![Some(song(1)), Some(song(2))],
        trophy: vec![trophy("bronze", 10.0, 50.0), trophy("silver", 5.0, 70.0)],
        ..CourseData::default()
    };
    let score = |clear, exscore, minbp| {
        let mut score = ScoreData::default();
        score.clear = clear;
        score.notes = 100;
        score.minbp = minbp;
        score.add_judge_count(1, true, exscore);
        score
    };
    let bar = Bar::from(BarKind::Grade(GradeBar::new(course)));
    let grade = bar.grade().unwrap();
    let trophy = |bar: &Bar| {
        let score = bar.score();
        let trophy = bar.grade().unwrap().trophy(score.as_deref());
        trophy.and_then(|trophy| trophy.name.clone())
    };
    assert!(grade.exists_all_songs());
    assert_eq!((bar.lamp(true), trophy(&bar)), (0, None));
    bar.set_score(Some(score(5, 99, 10)));
    assert_eq!((bar.lamp(true), trophy(&bar)), (5, None));
    grade.set_random_score(Some(score(3, 100, 10)));
    assert_eq!((bar.lamp(true), trophy(&bar)), (5, Some("bronze".into())));
    grade.set_mirror_score(Some(score(7, 140, 5)));
    assert_eq!((bar.lamp(true), trophy(&bar)), (7, Some("silver".into())));
}

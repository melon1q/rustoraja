//! The bars of the select screen: sorting, random folders and walking through a real song database.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::bms::model::Mode;
use beatoraja::select::bar::{
    Bar, BarKind, DirectoryBar, DirectoryKind, RandomFolder, SongBar, SongLibrary,
};
use beatoraja::select::bar_manager::{BarEnvironment, BarManager, Target};
use beatoraja::select::{BarSorter, DifficultyFilter, ModeFilter};
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{FolderData, SongData, SqliteSongDatabaseAccessor};
use beatoraja::{Config, PlayDataAccessor, PlayerConfig, ScoreData};
use serde::Deserialize;

use crate::chart_dump::hash;
use crate::{Line, b, join, replay};

#[test]
fn bars_match_java() {
    replay("bars", include_str!("../golden/bars.txt"), |line: &Line| {
        Some(match line.name {
            "bar_sort" => sort(line),
            "bar_filter" => {
                let folder: RandomFolder = serde_json::from_slice(&decode(line.args[0])).unwrap();
                let mut score = score(line.args[1]);
                if let Some(score) = &mut score {
                    score.playcount = line.arg(2);
                }
                b(folder.matches(score.as_ref())).to_string()
            }
            "bar_walk" => walk(line),
            name => panic!("{name}"),
        })
    });
}

fn decode(text: &str) -> Vec<u8> {
    BASE64_URL_SAFE_NO_PAD.decode(text).unwrap()
}

fn score(text: &str) -> Option<ScoreData> {
    if text == "-" {
        return None;
    }
    let values: Vec<i64> = text.split(':').map(|v| v.parse().unwrap()).collect();
    let mut score = ScoreData::new(Mode::Beat7K);
    score.clear = values[0] as i32;
    score.notes = values[1] as i32;
    score.add_judge_count(0, true, values[2] as i32);
    score.add_judge_count(1, false, values[3] as i32);
    score.minbp = values[4] as i32;
    score.avgjudge = values[5];
    score.date = values[6];
    Some(score)
}

fn bar(text: &str) -> Arc<Bar> {
    let parts: Vec<_> = text.split('|').collect();
    let title = parts[1].replace('_', " ");
    let bar: Arc<Bar> = match parts[0].parse().unwrap() {
        kind @ ..10 => {
            let values: Vec<_> = parts[2].split(':').collect();
            let value = |index: usize| values[index].parse().unwrap();
            let mut song = SongData::default();
            song.title = title;
            song.artist = values[0].replace('_', " ");
            song.difficulty = value(1);
            song.level = value(2);
            song.maxbpm = value(3);
            song.length = value(4);
            if kind > 1 {
                song.paths.push("a.bms".into());
            }
            SongBar::new(song).into()
        }
        10 => {
            let folder = FolderData {
                title,
                ..Default::default()
            };
            DirectoryBar::from(DirectoryKind::Folder {
                folder: Some(folder),
                crc: "0".into(),
            })
            .into()
        }
        _ => DirectoryBar::container(title, Vec::new()).into(),
    };
    bar.set_score(score(parts[3]));
    bar.set_rival_score(score(parts[4]));
    bar
}

fn sort(line: &Line) -> String {
    let bars: Vec<_> = line.args[1].split(';').map(bar).collect();
    let mut sorted = bars.clone();
    let sorter = BarSorter::from_name(line.args[0]).unwrap();
    sorter.sort(&mut sorted);
    let index = |bar| bars.iter().position(|b| Arc::ptr_eq(b, &bar)).unwrap();
    join(sorted, |bar| index(bar).to_string())
}

#[derive(Deserialize)]
struct Walk {
    missing: bool,
    random: bool,
    song: Vec<String>,
    score: Vec<String>,
    log: Vec<String>,
    files: BTreeMap<String, String>,
    operations: Vec<String>,
}

fn execute(database: &Path, statements: &[String]) {
    let mut connection = rusqlite::Connection::open(database).unwrap();
    let transaction = connection.transaction().unwrap();
    for statement in statements {
        transaction.execute(statement, []).unwrap();
    }
    transaction.commit().unwrap();
}

fn walk(line: &Line) -> String {
    let mut json = String::new();
    let compressed = decode(line.args[0]);
    let mut decoder = flate2::read::GzDecoder::new(&*compressed);
    decoder.read_to_string(&mut json).unwrap();
    let walk: Walk = serde_json::from_str(&json).unwrap();
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    fs::create_dir_all(root.join("player/test")).unwrap();
    for (name, content) in &walk.files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    let mut config = Config::default();
    config.playerpath = root.join("player").display().to_string();
    config.playername = "test".into();
    config.tablepath = root.join("table").display().to_string();
    config.table_url = [2, 1]
        .map(|i| format!("http://example.com/table{i}"))
        .into();
    config.show_no_song_existing_bar = walk.missing;
    config.max_search_bar_count = 2;
    let mut player = PlayerConfig::default();
    player.random_select = walk.random;
    let songs = root.join("songs.db");
    let reviews = root.join("reviews.db");
    let archives = ArchiveOptions::default();
    let database = SqliteSongDatabaseAccessor::new(&songs, Some(&reviews), archives);
    let play_data = PlayDataAccessor::new(&config);
    execute(&songs, &walk.song);
    execute(&root.join("player/test/score.db"), &walk.score);
    execute(&root.join("player/test/scorelog.db"), &walk.log);
    let library = SongLibrary {
        database: Arc::new(database),
        information: None,
        information_path: None,
        play_data: Arc::new(play_data),
        scores: Arc::default(),
    };

    let mut manager = BarManager::new();
    manager.suspend_loading();
    let environment = BarEnvironment {
        library: &library,
        config: &config,
        player: &mut player,
        rival: None,
    };
    manager.init(&environment, root);
    let mut text = String::new();
    for operation in &walk.operations {
        operate(
            &mut manager,
            &library,
            &config,
            &mut player,
            operation,
            &mut text,
        );
    }
    hash(&text)
}

fn operate(
    manager: &mut BarManager,
    library: &SongLibrary,
    config: &Config,
    player: &mut PlayerConfig,
    operation: &str,
    text: &mut String,
) {
    let (name, argument) = operation.split_once(' ').unwrap_or((operation, ""));
    let index = || argument.parse::<usize>().unwrap();
    let mut target = None;
    let mut result = true;
    match name {
        "top" => target = Some(Target::Current),
        "open" => {
            manager.set_selected_index(index());
            target = Some(Target::Directory(manager.bars()[index()].clone()));
        }
        "close" => target = manager.parent(),
        "search" => {
            let bar: Arc<Bar> = DirectoryBar::search(argument).into();
            let children = bar.directory().unwrap().children(&library.with(player));
            result = !children.is_empty();
            if result {
                manager.add_search(bar.clone(), 2);
                let mut environment = BarEnvironment {
                    library,
                    config,
                    player,
                    rival: None,
                };
                manager.update(&mut environment, Target::Top);
                manager.select(&bar);
            }
        }
        "mode" => {
            player.set_mode_filter(ModeFilter::ALL[index()]);
            target = Some(Target::Current);
        }
        "difficulty" => {
            player.difficulty_filter = DifficultyFilter::ALL[index()];
            target = Some(Target::Current);
        }
        "sort" => {
            player.set_sortid(Some(argument));
            target = Some(Target::Current);
        }
        "next" | "previous" => {
            manager.set_selected_index(index());
            manager.move_selection(name == "next");
        }
        "status" => {
            let bar = manager.selected().unwrap().clone();
            let directory = bar.directory().unwrap();
            directory.update_folder_status(&library.with(player));
        }
        _ => panic!("{operation}"),
    }
    if let Some(target) = target {
        let mut environment = BarEnvironment {
            library,
            config,
            player,
            rival: None,
        };
        result = manager.update(&mut environment, target);
    }
    writeln!(
        text,
        "{operation} {result} {} {} {} {}",
        manager.directory_text(),
        manager.selected_index(),
        player.mode_filter().name(),
        player.difficulty_filter.name()
    )
    .unwrap();
    manager.bars().iter().for_each(|bar| describe(bar, text));
    if name == "status" {
        let bar = manager.selected().unwrap();
        let directory = bar.directory().unwrap();
        writeln!(text, "{:?}{:?}", directory.lamps(), directory.ranks()).unwrap();
    }
}

fn describe(bar: &Bar, text: &mut String) {
    let kind = match &bar.kind {
        BarKind::Song(_) => "SongBar",
        BarKind::Grade(_) => "GradeBar",
        BarKind::RandomCourse(_) => "RandomCourseBar",
        BarKind::Executable(_) => "ExecutableBar",
        BarKind::Directory(directory) => match directory.kind {
            DirectoryKind::Folder { .. } => "FolderBar",
            DirectoryKind::Hash { .. } => "HashBar",
            DirectoryKind::SameFolder { .. } => "SameFolderBar",
            DirectoryKind::Search(_) => "SearchWordBar",
            DirectoryKind::Command { .. } => "CommandBar",
            DirectoryKind::Container { .. } => "ContainerBar",
            DirectoryKind::Table(_) => "TableBar",
        },
    };
    write!(text, "  {kind} {} {}", bar.title(), bar.lamp(true)).unwrap();
    if let Some(bar) = bar.song() {
        let song = bar.song();
        let url = song.url.as_deref().unwrap_or("null");
        write!(text, " {} {} {url}", bar.exists_song(), song.sha256()).unwrap();
    } else if let Some(grade) = bar.grade() {
        write!(text, " {}", grade.exists_all_songs()).unwrap();
        for song in grade.songs().iter().flatten() {
            write!(text, " {}", song.title).unwrap();
        }
    }
    text.push('\n');
}

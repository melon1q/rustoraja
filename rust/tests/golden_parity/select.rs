//! Difficulty tables read from their pages, and courses of songs drawn at random.

use std::fmt::Write;
use std::fs;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::TableData;
use beatoraja::java_random::JavaRandom;
use beatoraja::select::{RandomCourseData, RandomCourseDataConstraint, RandomStageData};
use beatoraja::song::SongData;
use beatoraja::table_data_accessor::{DifficultyTableAccessor, TableAccessor};
use url::Url;

use crate::chart_dump::hash;
use crate::{Line, replay};

fn describe_song(song: &SongData) -> String {
    let optional = |text: &Option<String>| text.clone().unwrap_or_else(|| "null".into());
    [
        song.md5.clone(),
        song.sha256().into(),
        song.title.clone(),
        song.artist.clone(),
        song.mode.to_string(),
        optional(&song.url),
        optional(&song.ipfs),
        optional(&song.org_md5.as_ref().map(|hashes| hashes.join(","))),
        optional(&song.appendurl),
        optional(&song.appendipfs),
    ]
    .join("|")
        + "\n"
}

fn describe(table: &TableData) -> String {
    let mut text = format!("{}|{}\n", table.name, table.tag);
    for folder in &table.folders {
        writeln!(text, "folder {}", folder.name).unwrap();
        text.extend(folder.songs.iter().map(describe_song));
    }
    for course in &table.courses {
        let constraint = course.constraint.iter();
        let constraint: String = constraint.map(|c| format!(" {}", c.name())).collect();
        writeln!(text, "course {}{constraint}", course.name).unwrap();
        text.extend(course.songs.iter().flatten().map(describe_song));
        for trophy in course.trophy.iter().flatten() {
            let name = trophy.name.as_deref().unwrap_or("null");
            let rates = [trophy.missrate, trophy.scorerate].map(|rate| rate.to_bits() as i32);
            writeln!(text, "{name} {} {}", rates[0], rates[1]).unwrap();
        }
    }
    text
}

fn draw(line: &Line) -> String {
    let count: i32 = line.arg(2);
    let sql = |stage: i32| (stage > 0).then(|| stage.to_string());
    let stages = line.list(3).into_iter().map(|stage| RandomStageData {
        sql: sql(stage),
        ..RandomStageData::default()
    });
    let mut course = RandomCourseData {
        stages: stages.collect(),
        ..RandomCourseData::default()
    };
    if line.flag(1) {
        course.rconstraint = vec![RandomCourseDataConstraint::Distinct];
    }
    course.draw_songs(&mut JavaRandom::new(line.arg(0)), |sql| {
        let step: usize = sql.parse().unwrap();
        let numbers = (step as i32..=count).step_by(step);
        let song = |number| {
            let mut song = SongData::default();
            song.set_sha256(format!("s{number}"));
            song
        };
        numbers.map(song).collect()
    });
    let song = |song: &Option<SongData>| song.as_ref().map_or("-".into(), |s| s.sha256().into());
    course
        .songs
        .iter()
        .map(song)
        .collect::<Vec<String>>()
        .concat()
}

#[test]
fn select() {
    let mut directory = tempfile::tempdir().unwrap();
    replay("select", include_str!("../golden/select.txt"), |line| {
        Some(match line.name {
            "new_table" => {
                directory = tempfile::tempdir().unwrap();
                return None;
            }
            "file" => {
                let data = BASE64_URL_SAFE_NO_PAD.decode(line.args[1]).unwrap();
                fs::write(directory.path().join(line.args[0]), data).unwrap();
                return None;
            }
            "table" => {
                let url = Url::from_file_path(directory.path().join(line.args[0])).unwrap();
                let table = DifficultyTableAccessor::new(url).read();
                table.map_or("null".into(), |table| hash(&describe(&table)))
            }
            "draw" => draw(line),
            name => panic!("unknown line {name}"),
        })
    });
}

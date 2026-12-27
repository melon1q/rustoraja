use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use log::warn;

use crate::bms::model::Mode;
use crate::ir::{IrChartData, IrConnection, IrTableData};
use crate::song::SongData;
use crate::{CourseData, TableData, TableFolder, TrophyData, Validatable};

/// IR に設定されている表を、バックグラウンドで一度だけ読む
#[derive(Debug, Default)]
pub struct IrTableLoader {
    state: Arc<Mutex<State>>,
}

#[derive(Debug, Default)]
struct State {
    is_started: bool,
    is_closed: bool,
    tables: Option<Vec<IrTableData>>,
}

impl IrTableLoader {
    fn update<T>(state: &Mutex<State>, update: impl FnOnce(&mut State) -> T) -> T {
        update(&mut state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn start(&self, connection: Arc<dyn IrConnection>) {
        let is_new = Self::update(&self.state, |state| {
            let is_new = !state.is_started && !state.is_closed;
            state.is_started = true;
            is_new
        });
        if !is_new {
            return;
        }
        let state = self.state.clone();
        let load = move || match connection.table_data() {
            Ok(tables) => Self::update(&state, |state| {
                if !state.is_closed {
                    state.tables = Some(tables);
                }
            }),
            Err(error) => warn!("IRからのテーブル取得失敗 : {error}"),
        };
        let thread = thread::Builder::new().name("ir-table-loader".into());
        if let Err(error) = thread.spawn(load) {
            warn!("IRからのテーブル取得失敗 : {error}");
        }
    }

    /// 読み終わった表。一度だけ返す
    pub fn take(&self) -> Option<Vec<IrTableData>> {
        Self::update(&self.state, |state| state.tables.take())
    }

    /// 読み終わっていない表は捨てる
    pub fn close(&self) {
        Self::update(&self.state, |state| {
            state.is_closed = true;
            state.tables = None;
        });
    }
}

/// 使えない表なら `None`
pub fn table_data(table: IrTableData) -> Option<TableData> {
    let folders = table.folders.into_iter().map(|folder| TableFolder {
        name: folder.name,
        songs: folder.charts.into_iter().map(song_data).collect(),
    });
    let courses = table.courses.into_iter().map(|course| {
        let trophy = course.trophy.into_iter().map(|trophy| {
            Some(TrophyData {
                name: trophy.name,
                missrate: trophy.smissrate,
                scorerate: trophy.scorerate,
            })
        });
        CourseData {
            name: course.name,
            songs: course.charts.into_iter().map(song_data).map(Some).collect(),
            constraint: course.constraint,
            trophy: trophy.collect(),
            release: true,
        }
    });
    let mut table = TableData {
        name: table.name,
        folders: folders.collect(),
        courses: courses.collect(),
        ..TableData::default()
    };
    table.validate().then_some(table)
}

fn song_data(chart: IrChartData) -> SongData {
    let mut song = SongData::default();
    song.set_sha256(chart.sha256);
    song.md5 = chart.md5;
    song.title = chart.title;
    song.artist = chart.artist;
    song.genre = chart.genre;
    song.url = chart.url;
    song.appendurl = chart.appendurl;
    song.mode = chart.mode.map_or(0, Mode::id);
    song
}

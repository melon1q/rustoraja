use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use beatoraja::config::SongArchiveExtractMode;
use beatoraja::launcher::add_song_root;
use beatoraja::main_controller::Launch;
use beatoraja::song::{SongDatabaseAccessor, SongInformationAccessor, SongUpdateTask};
use beatoraja::{BmsPlayerMode, TableDataAccessor, main_loader};

use super::job::Job;
use super::ui::{List, ListEvent, Selection, Ui, WARNING};
use super::{Dialog, End, Launcher};

const EXTRACT_MODES: [(SongArchiveExtractMode, &str); 3] = [
    (
        SongArchiveExtractMode::NoTemporaryFiles,
        "No temporary files",
    ),
    (SongArchiveExtractMode::Temporary, "Temporary directory"),
    (
        SongArchiveExtractMode::SongDirectory,
        "Song directory during update",
    ),
];

#[derive(Default)]
pub struct ResourcePage {
    roots: Selection,
    tables: Selection,
    new_table: String,
    error: &'static str,
    /// The names of the loaded tables by URL, once they were checked
    names: Option<TableNames>,
}

type TableNames = HashMap<String, Option<String>>;

#[derive(Clone, Copy)]
pub enum LoadTables {
    CheckOnly,
    New,
    Selected,
    All,
}

/// Moves the selected rows by one row. Rows at the end stay there.
fn move_rows<T>(items: &mut [T], selection: &mut Selection, step: isize) {
    let mut rows: Vec<_> = selection.rows.iter().copied().collect();
    if step > 0 {
        rows.reverse();
    }
    let is_at_end = |&row: &usize| {
        row.checked_add_signed(step)
            .is_none_or(|row| row >= items.len())
    };
    if rows.first().is_none_or(is_at_end) {
        return;
    }
    for row in &rows {
        items.swap(*row, row.saturating_add_signed(step));
    }
    selection.rows = rows
        .iter()
        .map(|row| row.saturating_add_signed(step))
        .collect();
}

impl Launcher {
    pub(super) fn resource_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Resource");
        self.chart_buttons(ui);
        self.root_list(ui);
        self.table_list(ui);
    }

    fn chart_buttons(&mut self, ui: &mut Ui<'_, '_>) {
        let chart = self.chart.as_deref().and_then(Path::file_name);
        let chart = chart.map(|name| name.to_string_lossy().into_owned());
        ui.show(
            "Single chart",
            chart.as_deref().unwrap_or("Choose or drop a BMS file"),
        );
        let has_chart = chart.is_some();
        let labels = [
            ("Choose a chart…", true),
            ("Play chart", has_chart),
            ("Autoplay", has_chart),
        ];
        let mode = match ui.buttons(&labels) {
            Some(0) => {
                let extensions = &["bms", "bme", "bml", "pms", "bmson"];
                let dialog = rfd::FileDialog::new().add_filter("BMS charts", extensions);
                self.chart = dialog.pick_file().or(self.chart.take());
                return;
            }
            Some(1) => BmsPlayerMode::PLAY,
            Some(_) => BmsPlayerMode::AUTOPLAY,
            None => return,
        };
        let chart = self.chart.clone().map(|path| (path, mode));
        self.finish(End::Start(Launch {
            chart,
            is_song_updated: true,
            ..Launch::default()
        }));
    }

    fn root_list(&mut self, ui: &mut Ui<'_, '_>) {
        ui.heading("BMS Path");
        let roots = &self.config.bmsroot;
        let list = List {
            id: "roots",
            columns: &[("", 1.0)],
            rows: roots.len(),
            is_multiple: false,
            accepts: &[],
        };
        ui.list(110.0, &list, &mut self.resource.roots, |row, _| {
            roots[row].clone()
        });
        let selected = self.resource.roots.first().filter(|&row| row < roots.len());
        match ui.buttons(&[
            ("+ Add folder", true),
            ("− Remove entry", selected.is_some()),
        ]) {
            Some(0) => {
                let dialog = rfd::FileDialog::new().set_title("Select a BMS folder");
                if let Some(folder) = dialog.pick_folder() {
                    self.add_root(&folder);
                }
            }
            Some(_) => {
                if let Some(row) = selected {
                    self.config.bmsroot.remove(row);
                    self.resource.roots.clear();
                }
            }
            None => {}
        }
        ui.columns(2);
        ui.toggle(
            "Update Song Database when starting",
            &mut self.config.updatesong,
        );
        ui.toggle("Scan song archives", &mut self.config.scan_song_archives);
        ui.columns(1);
        ui.enabled = self.config.scan_song_archives;
        let mode = &mut self.config.song_archive_extract_mode;
        ui.choice("Archive extraction", mode, &EXTRACT_MODES);
        ui.enabled = true;
    }

    /// Adds a folder with songs and loads the songs in it.
    pub(super) fn add_root(&mut self, folder: &Path) {
        let working = std::env::current_dir().unwrap_or_default();
        match add_song_root(&mut self.config.bmsroot, folder, &working) {
            Some(path) => {
                self.resource.roots.set(self.config.bmsroot.len() - 1);
                self.update_songs(Some(path), None);
            }
            None => self.status = "This folder is already covered by the BMS path".into(),
        }
    }

    pub(super) fn update_songs(&mut self, path: Option<String>, rebuild_time: Option<i64>) {
        self.commit();
        let roots = self.config.bmsroot.clone();
        let task = Arc::new(SongUpdateTask::new(path, roots, rebuild_time, || false));
        let (config, player) = (self.config.clone(), self.config.playername.clone());
        self.updates.request(task, move |task| {
            let database = main_loader::open_song_database(&config, &player);
            let information = { config.use_song_info }
                .then(|| SongInformationAccessor::new(Path::new(&config.songinfopath)));
            database.update(task, information.as_ref())
        });
    }

    fn table_list(&mut self, ui: &mut Ui<'_, '_>) {
        ui.heading("Table URL");
        let (page, urls) = (&mut self.resource, &mut self.config.table_url);
        if ui.field_with_button("Table URL", &mut page.new_table, "+ Add") {
            let url = page.new_table.trim();
            page.error = if !url.starts_with("http") {
                "Enter an HTTP(S) URL."
            } else if urls.iter().any(|other| other == url) {
                "This table is already registered."
            } else {
                urls.push(url.into());
                page.tables.set(urls.len() - 1);
                page.new_table.clear();
                ""
            };
        }
        if !page.error.is_empty() {
            ui.note(page.error, WARNING);
        }
        let list = List {
            id: "tables",
            columns: &[("URL", 0.68), ("Status / Name", 0.32)],
            rows: urls.len(),
            is_multiple: true,
            accepts: &["tables"],
        };
        let names = &page.names;
        let event = ui.list(200.0, &list, &mut page.tables, |row, column| {
            match (column, names) {
                (0, _) => urls[row].clone(),
                (_, None) => String::new(),
                (_, Some(names)) => { names.get(&urls[row]).cloned().flatten() }
                    .unwrap_or_else(|| "not loaded".into()),
            }
        });
        if let Some(ListEvent::Dropped { index, .. }) = event {
            let rows = std::mem::take(&mut page.tables.rows);
            let target = index - rows.range(..index).count();
            let mut row = 0;
            let mut moved = Vec::new();
            urls.retain(|url| {
                let is_moved = rows.contains(&row);
                row += 1;
                moved.extend(is_moved.then(|| url.clone()));
                !is_moved
            });
            page.tables.set_range(target..target + moved.len());
            urls.splice(target..target, moved);
        }
        let is_selected = !page.tables.rows.is_empty();
        match ui.buttons(&[
            ("− Remove", is_selected),
            ("Up", is_selected),
            ("Down", is_selected),
        ]) {
            Some(0) => {
                let mut row = 0;
                urls.retain(|_| {
                    row += 1;
                    !page.tables.rows.contains(&(row - 1))
                });
                page.tables.clear();
            }
            Some(1) => move_rows(urls, &mut page.tables, -1),
            Some(_) => move_rows(urls, &mut page.tables, 1),
            None => {}
        }
        let load = match ui.buttons(&[
            ("Check table status", true),
            ("Load new tables", true),
            ("Load selected tables", is_selected),
            ("Reload all tables", true),
        ]) {
            Some(0) => LoadTables::CheckOnly,
            Some(1) => LoadTables::New,
            Some(2) => LoadTables::Selected,
            Some(_) => LoadTables::All,
            None => return self.editor_button(ui),
        };
        self.load_tables(load);
    }

    fn editor_button(&mut self, ui: &mut Ui<'_, '_>) {
        ui.heading("Local table");
        if ui.button("Table Editor…") {
            self.open_editor();
        }
    }

    pub(super) fn load_tables(&mut self, load: LoadTables) {
        self.commit();
        let urls = self.config.table_url.clone();
        let directory = PathBuf::from(&self.config.tablepath);
        let selected = self.resource.tables.rows.iter();
        let selected: Vec<_> = selected.filter_map(|&row| urls.get(row).cloned()).collect();
        let job = Job::start(move || {
            if !matches!(load, LoadTables::CheckOnly)
                && let Err(error) = std::fs::create_dir_all(&directory)
            {
                log::warn!("Cannot create the table folder: {error}");
            }
            let tables = TableDataAccessor::new(directory);
            match load {
                LoadTables::CheckOnly => {}
                LoadTables::New => tables.load_new_table_data(&urls),
                LoadTables::Selected => tables.update_table_data(&selected),
                LoadTables::All => tables.reload_all_table_data(&urls),
            }
            let names = tables.read_local_table_names(&urls).unwrap_or_default();
            Box::new(move |launcher: &mut Launcher| launcher.resource.names = Some(names)) as _
        });
        self.dialog = Some(Dialog::Busy(
            "Loading Table Info. Please wait...",
            Some(job),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_rows_move_together() {
        let mut items = ['a', 'b', 'c', 'd'];
        let mut selection = Selection::default();
        selection.rows = [1, 2].into();
        move_rows(&mut items, &mut selection, 1);
        assert_eq!(
            (items, selection.rows.clone()),
            (['a', 'd', 'b', 'c'], [2, 3].into())
        );
        move_rows(&mut items, &mut selection, 1);
        assert_eq!(items, ['a', 'd', 'b', 'c']);
        move_rows(&mut items, &mut selection, -1);
        move_rows(&mut items, &mut selection, -1);
        move_rows(&mut items, &mut selection, -1);
        assert_eq!(
            (items, selection.rows),
            (['b', 'c', 'a', 'd'], [0, 1].into())
        );
    }
}

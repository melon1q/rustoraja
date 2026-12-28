use std::collections::HashMap;
use std::path::Path;

use beatoraja::CourseData;
use beatoraja::course_data::TrophyData;
use beatoraja::external::desktop_actions;
use beatoraja::launcher::{
    CONSTRAINT_GROUPS, TableChartLookup, TableDraft, TableEntry, chart_hash,
};
use beatoraja::local_table_file::FILE_NAME;
use beatoraja::song::{SongData, archive};

use super::connect::open;
use super::job::{Job, finished};
use super::ui::{Area, Key, List, ListEvent, NOTE, Selection, Ui, WARNING, area};
use super::{Launcher, SIZE};

/// The window that edits the local table
pub struct TableEditor {
    draft: TableDraft,
    songs: String,
    entries: Selection,
    charts: Selection,
    results: Selection,
    query: String,
    found: Vec<SongData>,
    search: Option<Job<Vec<SongData>>>,
    search_status: String,
    /// The songs of charts that only have a hash in the table
    known: HashMap<String, SongData>,
    lookup: Option<Job<HashMap<String, SongData>>>,
    status: String,
    dialog: Option<EditorDialog>,
}

enum EditorDialog {
    Rename(String),
    Course(Box<CourseSettings>),
    Details(Box<ChartDetails>),
    Discard,
    Error(String),
}

struct CourseSettings {
    course: CourseData,
    choices: [Option<usize>; CONSTRAINT_GROUPS.len()],
    /// Names, miss rates and score rates
    trophies: Vec<(String, String, String)>,
    is_invalid: bool,
}

struct ChartDetails {
    rows: Vec<(&'static str, String)>,
    summary: String,
    folder: Option<std::path::PathBuf>,
}

fn join(main: &str, sub: &str) -> String {
    if sub.is_empty() {
        main.into()
    } else {
        format!("{main} {sub}")
    }
}

fn mode_level(song: &SongData) -> String {
    format!("{} / {}", song.mode, song.level)
}

fn parse_rate(text: &str) -> Option<f32> {
    let rate = text.trim().parse::<f32>().ok()?;
    (0.0..=100.0).contains(&rate).then_some(rate)
}

impl CourseSettings {
    fn new(course: &CourseData) -> Self {
        let trophies = course.trophy.iter().flatten().map(|trophy| {
            let name = trophy.name.clone().unwrap_or_default();
            (
                name,
                trophy.missrate.to_string(),
                trophy.scorerate.to_string(),
            )
        });
        Self {
            choices: course.constraint_choices(),
            trophies: trophies.collect(),
            course: course.clone(),
            is_invalid: false,
        }
    }

    /// The edited course, if every rate is valid
    fn result(&self) -> Option<CourseData> {
        let mut course = self.course.clone();
        let trophies = self.trophies.iter().map(|(name, miss, score)| {
            Some(Some(TrophyData {
                name: Some(name.clone()),
                missrate: parse_rate(miss)?,
                scorerate: parse_rate(score)?,
            }))
        });
        course.trophy = trophies.collect::<Option<_>>()?;
        course.set_constraint_choices(self.choices);
        Some(course)
    }
}

impl ChartDetails {
    /// `known`: the song in the database, if there is one
    fn new(chart: &SongData, known: Option<&SongData>) -> Self {
        let or_known = |own: &str, of: fn(&SongData) -> &str| match known {
            Some(known) if own.is_empty() => of(known).to_owned(),
            _ => own.to_owned(),
        };
        let rows = vec![
            ("Title", join(&chart.title, &chart.subtitle)),
            ("Artist", join(&chart.artist, &chart.subartist)),
            ("Genre", chart.genre.clone()),
            ("MD5 Hash", or_known(&chart.md5, |song| &song.md5)),
            ("SHA256 Hash", or_known(chart.sha256(), SongData::sha256)),
        ];
        let known = known.filter(|song| !song.paths.is_empty());
        let summary = known.map(|song| {
            let difficulty = match song.difficulty {
                1 => "BEGINNER",
                2 => "NORMAL",
                3 => "HYPER",
                4 => "ANOTHER",
                5 => "INSANE",
                _ => "UNKNOWN",
            };
            let judge = match song.judge {
                ..=25 => "VERY HARD",
                26..=50 => "HARD",
                51..=75 => "NORMAL",
                76..=100 => "EASY",
                _ => "VERY EASY",
            };
            let bpm = if song.minbpm == song.maxbpm {
                format!("{}bpm", song.maxbpm)
            } else {
                format!("{}-{}bpm", song.minbpm, song.maxbpm)
            };
            let seconds = song.length / 1000;
            format!(
                "{}keys / {difficulty} {} / {} notes / {}:{:02} / {bpm} / {judge}",
                song.mode,
                song.level,
                song.notes,
                seconds / 60,
                seconds % 60
            )
        });
        let folder = known.and_then(|song| {
            let path = Path::new(&song.paths[0]);
            // Songs in an archive have no folder of their own.
            let path = archive::archive_path(path).unwrap_or_else(|| path.into());
            path.parent().map(Path::to_path_buf)
        });
        Self {
            rows,
            summary: summary.unwrap_or_else(|| "This chart is not in the song database.".into()),
            folder,
        }
    }
}

impl TableEditor {
    fn new(table: &Path, songs: &str) -> std::io::Result<Self> {
        let mut editor = Self {
            draft: TableDraft::open(&table.join(FILE_NAME))?,
            songs: songs.into(),
            entries: Selection::default(),
            charts: Selection::default(),
            results: Selection::default(),
            query: String::new(),
            found: Vec::new(),
            search: None,
            search_status: String::new(),
            known: HashMap::new(),
            lookup: None,
            status: String::new(),
            dialog: None,
        };
        if !editor.draft.entries().is_empty() {
            editor.select(0);
        }
        Ok(editor)
    }

    fn selected(&self) -> Option<usize> {
        let count = self.draft.entries().len();
        self.entries.first().filter(|&index| index < count)
    }

    fn select(&mut self, index: usize) {
        self.entries.set(index);
        self.show_entry();
    }

    /// Looks up the charts of the selected folder or course.
    fn show_entry(&mut self) {
        self.charts.clear();
        self.known.clear();
        self.lookup = None;
        let Some(index) = self.selected() else {
            return;
        };
        let hashes = TableDraft::unresolved_hashes(&self.draft.entries()[index]);
        if !hashes.is_empty() {
            let lookup = TableChartLookup::new(&self.songs);
            let job = move || lookup.by_hashes(hashes.iter().map(String::as_str));
            self.lookup = Some(Job::start(job));
        }
    }

    fn start_search(&mut self) {
        self.found.clear();
        self.results.clear();
        self.search = None;
        self.search_status.clear();
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.search_status = "Searching...".into();
        let lookup = TableChartLookup::new(&self.songs);
        let is_hash =
            matches!(query.len(), 32 | 64) && query.bytes().all(|c| c.is_ascii_hexdigit());
        self.search = Some(Job::start(move || {
            if is_hash {
                lookup.by_hash(&query)
            } else {
                lookup.by_text(&query)
            }
        }));
    }

    pub fn update(&mut self) {
        if let Some(found) = finished(&mut self.search) {
            self.found = found.unwrap_or_default();
            self.search_status = format!("{} found", self.found.len());
        }
        if let Some(known) = finished(&mut self.lookup) {
            self.known = known.unwrap_or_default();
        }
    }

    fn insert_results(&mut self, index: usize) {
        let rows = self.results.rows.iter();
        let songs: Vec<_> = rows
            .filter_map(|&row| self.found.get(row).cloned())
            .collect();
        let selected = self.selected();
        if let Some(entry) = selected.and_then(|index| self.draft.entry_mut(index)) {
            let added = entry.insert_charts(songs, index);
            self.charts.set_range(added);
        }
    }

    fn details(&mut self, chart: &SongData) {
        let known = if chart.paths.is_empty() {
            chart_hash(chart).and_then(|hash| self.known.get(&hash))
        } else {
            Some(chart)
        };
        let details = ChartDetails::new(chart, known);
        self.dialog = Some(EditorDialog::Details(Box::new(details)));
    }

    /// Whether the editor can be closed. Otherwise it asks.
    pub fn close(&mut self) -> bool {
        let can_close = !self.draft.is_changed();
        if !can_close {
            self.dialog = Some(EditorDialog::Discard);
        }
        can_close
    }

    /// Returns whether the editor stays open.
    pub fn draw(&mut self, ui: &mut Ui<'_, '_>) -> bool {
        let input = self.dialog.is_some().then(|| ui.suspend());
        ui.scope = "table".into();
        ui.enabled = true;
        let is_closed = self.draw_panes(ui);
        let Some(input) = input else {
            return !is_closed;
        };
        ui.resume(input);
        self.draw_dialog(ui)
    }

    fn draw_panes(&mut self, ui: &mut Ui<'_, '_>) -> bool {
        let (width, height) = (SIZE.0 as f32, SIZE.1 as f32);
        let top = 62.0;
        let bottom = height - 54.0;
        ui.begin_page("table name", area(16.0, 12.0, width - 32.0, 46.0));
        ui.scope = "table".into();
        ui.columns(2);
        ui.show("Table Editor", "Local table");
        ui.text_field("Table name", &mut self.draft.name);
        ui.end_page();
        ui.scope = "table".into();

        self.entry_pane(ui, area(16.0, top, 236.0, bottom - top));
        self.chart_pane(ui, area(264.0, top, 424.0, bottom - top));
        self.search_pane(ui, area(700.0, top, width - 716.0, bottom - top));

        let y = height - 44.0;
        if ui.button_at(area(16.0, y, 90.0, 32.0), "Save", true) {
            match self.draft.save() {
                Ok(()) => {
                    self.status = "Saved. Select the local table (or COURSE on first load) \
                                   and press F2."
                        .into();
                }
                Err(error) => self.dialog = Some(EditorDialog::Error(error.to_string())),
            }
        }
        ui.text(214.0, y + 8.0, &self.status, 15, NOTE);
        ui.button_at(area(114.0, y, 90.0, 32.0), "Close", false) && self.close()
    }

    fn entry_pane(&mut self, ui: &mut Ui<'_, '_>, place: Area) {
        ui.text(place.x, place.y, "Folders and Courses", 15, NOTE);
        let entries = self.draft.entries();
        let list = List {
            id: "entries",
            columns: &[("", 1.0)],
            rows: entries.len(),
            is_multiple: false,
            accepts: &[],
        };
        let before = self.entries.first();
        let view = area(place.x, place.y + 24.0, place.w, place.h - 138.0);
        ui.list_at(view, &list, &mut self.entries, |row, _| {
            let kind = if entries[row].is_course() {
                "Course"
            } else {
                "Folder"
            };
            format!("{kind}: {}", entries[row].name())
        });
        if self.entries.first() != before {
            self.show_entry();
        }
        let selected = self.selected();
        let width = (place.w - 6.0) / 2.0;
        let y = place.y + place.h - 106.0;
        let mut button = |row: usize, column: usize, label: &str, enabled: bool| {
            ui.enabled = enabled;
            let x = place.x + column as f32 * (width + 6.0);
            let clicked = ui.button_at(area(x, y + row as f32 * 36.0, width, 32.0), label, false);
            ui.enabled = true;
            clicked
        };
        let has_entry = selected.is_some();
        if button(0, 0, "+ Folder", true) {
            let index = self.draft.add_folder();
            self.select(index);
        }
        if button(0, 1, "+ Course", true) {
            let index = self.draft.add_course();
            self.select(index);
        }
        let rename = button(1, 0, "Rename", has_entry);
        let remove = button(1, 1, "Remove", has_entry);
        let up = button(2, 0, "Up", has_entry);
        let down = button(2, 1, "Down", has_entry);
        let Some(index) = selected else { return };
        if rename {
            let name = self.draft.entries()[index].name().to_owned();
            ui.scope = "rename".into();
            ui.focus("Name", &name);
            self.dialog = Some(EditorDialog::Rename(name));
            ui.scope = "table".into();
        } else if remove {
            self.draft.remove_entry(index);
            self.entries.clear();
            if !self.draft.entries().is_empty() {
                self.entries.set(index.min(self.draft.entries().len() - 1));
            }
            self.show_entry();
        } else if up || down {
            let index = self.draft.move_entry(index, if up { -1 } else { 1 });
            self.entries.set(index);
        }
    }

    fn chart_pane(&mut self, ui: &mut Ui<'_, '_>, place: Area) {
        ui.text(place.x, place.y, "Charts", 15, NOTE);
        let selected = self.selected();
        let entry = selected.map(|index| &self.draft.entries()[index]);
        let charts = entry.map(TableEntry::charts).unwrap_or_default();
        let is_course = entry.is_some_and(TableEntry::is_course);
        let count = charts.len();
        self.charts.rows.retain(|&row| row < count);
        let accepts: &[&str] = if entry.is_some() {
            &["charts", "results"]
        } else {
            &[]
        };
        let list = List {
            id: "charts",
            columns: &[("Title", 0.44), ("Artist", 0.29), ("Mode / Level", 0.27)],
            rows: count,
            is_multiple: true,
            accepts,
        };
        let known = &self.known;
        let view = area(place.x, place.y + 24.0, place.w, place.h - 66.0);
        let event = ui.list_at(view, &list, &mut self.charts, |row, column| {
            let chart = charts[row];
            match column {
                0 => join(&chart.title, &chart.subtitle),
                1 => join(&chart.artist, &chart.subartist),
                _ if !chart.paths.is_empty() => mode_level(chart),
                _ => { chart_hash(chart).and_then(|hash| known.get(&hash)) }
                    .map_or_else(|| "— / —".into(), mode_level),
            }
        });
        let opened = match &event {
            Some(ListEvent::Open(row)) => charts.get(*row).map(|chart| (*chart).clone()),
            _ => None,
        };
        if let Some(chart) = opened {
            return self.details(&chart);
        }
        let rows: Vec<_> = self.charts.rows.iter().copied().collect();
        if let (Some(ListEvent::Dropped { from, index }), Some(entry)) = (event, selected) {
            if from == "results" {
                self.insert_results(index);
            } else if let Some(entry) = self.draft.entry_mut(entry) {
                self.charts.set_range(entry.move_charts(&rows, index));
            }
            return;
        }
        let y = place.y + place.h - 34.0;
        ui.enabled = !rows.is_empty();
        let remove = ui.button_at(area(place.x, y, 86.0, 32.0), "Remove", false);
        let up = ui.button_at(area(place.x + 92.0, y, 60.0, 32.0), "Up", false);
        let down = ui.button_at(area(place.x + 158.0, y, 66.0, 32.0), "Down", false);
        ui.enabled = true;
        let settings = area(place.x + place.w - 140.0, y, 140.0, 32.0);
        let opens_settings = is_course && ui.button_at(settings, "Course Settings", false);
        let Some(entry) = selected.and_then(|index| self.draft.entry_mut(index)) else {
            return;
        };
        if remove {
            entry.remove_charts(&rows);
            self.charts.clear();
        } else if up && rows[0] > 0 {
            self.charts.set_range(entry.move_charts(&rows, rows[0] - 1));
        } else if down && rows[rows.len() - 1] + 1 < count {
            self.charts
                .set_range(entry.move_charts(&rows, rows[rows.len() - 1] + 2));
        } else if opens_settings && let TableEntry::Course(course) = entry {
            let settings = CourseSettings::new(course);
            self.dialog = Some(EditorDialog::Course(Box::new(settings)));
        }
    }

    fn search_pane(&mut self, ui: &mut Ui<'_, '_>, place: Area) {
        ui.text(place.x, place.y, "Search: title, artist or hash", 15, NOTE);
        ui.begin_page(
            "table query",
            area(place.x, place.y + 21.0, place.w + 16.0, 40.0),
        );
        let is_requested = ui.field_with_button("", &mut self.query, "Search");
        ui.end_page();
        ui.scope = "table".into();
        if is_requested {
            self.start_search();
        }
        let list = List {
            id: "results",
            columns: &[("Title", 0.42), ("Artist", 0.27), ("Mode / Level", 0.31)],
            rows: self.found.len(),
            is_multiple: true,
            accepts: &[],
        };
        let found = &self.found;
        let view = area(place.x, place.y + 64.0, place.w, place.h - 106.0);
        let event = ui.list_at(view, &list, &mut self.results, |row, column| {
            let song = &found[row];
            match column {
                0 => join(&song.title, &song.subtitle),
                1 => join(&song.artist, &song.subartist),
                _ => mode_level(song),
            }
        });
        if let Some(ListEvent::Open(row)) = event {
            let song = self.found[row].clone();
            self.details(&song);
        }
        let y = place.y + place.h - 34.0;
        ui.enabled = self.selected().is_some() && !self.results.rows.is_empty();
        if ui.button_at(area(place.x, y, 120.0, 32.0), "Add Selected", false) {
            self.insert_results(usize::MAX);
        }
        ui.enabled = true;
        ui.text(place.x + 132.0, y + 8.0, &self.search_status, 15, NOTE);
    }

    /// Returns whether the editor stays open.
    fn draw_dialog(&mut self, ui: &mut Ui<'_, '_>) -> bool {
        let Some(mut dialog) = self.dialog.take() else {
            return true;
        };
        let mut is_open = true;
        let mut stays = true;
        match &mut dialog {
            EditorDialog::Rename(name) => {
                let outer = ui.begin_dialog("rename", "Rename", 460.0, 146.0);
                let is_entered = ui.text_field("Name", name);
                let clicked = ui.buttons(&[("OK", true), ("Cancel", true)]);
                if is_entered || clicked == Some(0) {
                    let index = self.selected();
                    let entry = index.and_then(|index| self.draft.entry_mut(index));
                    if let Some(entry) = entry.filter(|_| !name.trim().is_empty()) {
                        entry.rename(name.trim());
                    }
                }
                is_open = !is_entered && clicked.is_none() && !ui.take_key(&Key::Escape);
                ui.end_dialog(outer);
            }
            EditorDialog::Course(settings) => {
                is_open = self.course_dialog(ui, settings);
            }
            EditorDialog::Details(details) => {
                let outer = ui.begin_dialog("details", "Chart details", 640.0, 330.0);
                for (label, value) in &details.rows {
                    // The text can be selected and copied, but changes are lost.
                    ui.text_field(label, &mut value.clone());
                }
                ui.note(&details.summary, NOTE);
                let folder = details.folder.clone();
                match ui.buttons(&[("Open Folder", folder.is_some()), ("Close", true)]) {
                    Some(0) => {
                        let folder = folder.unwrap_or_default();
                        open(move || desktop_actions::open_path(&folder));
                    }
                    Some(_) => is_open = false,
                    None => is_open = !ui.take_key(&Key::Escape),
                }
                ui.end_dialog(outer);
            }
            EditorDialog::Discard => {
                let outer = ui.begin_dialog("discard", "Table Editor", 460.0, 130.0);
                ui.note("Discard unsaved table changes?", WARNING);
                let clicked = ui.buttons(&[("Discard", true), ("Cancel", true)]);
                stays = clicked != Some(0);
                is_open = clicked.is_none() && !ui.take_key(&Key::Escape);
                ui.end_dialog(outer);
            }
            EditorDialog::Error(error) => {
                let outer = ui.begin_dialog("error", "Could not save the table", 560.0, 170.0);
                ui.note(error, WARNING);
                is_open = !ui.button("OK") && !ui.take_key(&Key::Escape);
                ui.end_dialog(outer);
            }
        }
        if is_open {
            self.dialog = Some(dialog);
        }
        stays
    }

    fn course_dialog(&mut self, ui: &mut Ui<'_, '_>, settings: &mut CourseSettings) -> bool {
        let height = 380.0 + settings.trophies.len().min(5) as f32 * 38.0;
        let outer = ui.begin_dialog("course", "Course Settings", 620.0, height.min(640.0));
        ui.toggle("Release", &mut settings.course.release);
        for ((label, group), choice) in CONSTRAINT_GROUPS.iter().zip(&mut settings.choices) {
            let names = group.iter().map(|constraint| constraint.name());
            let names: Vec<_> = std::iter::once("None").chain(names).collect();
            let current = choice.map_or(0, |choice| choice + 1);
            if let Some(index) = ui.select(label, Some(current), &names) {
                *choice = index.checked_sub(1);
            }
        }
        ui.columns(3);
        for title in ["Trophy", "Miss Rate", "Score Rate"] {
            ui.show(title, "");
        }
        for (index, (name, miss, score)) in settings.trophies.iter_mut().enumerate().take(5) {
            ui.scope = format!("course {index}");
            ui.show("", name);
            for (id, rate) in [("miss", miss), ("score", score)] {
                ui.unlabeled_field(id, rate);
            }
        }
        ui.scope = "course".into();
        ui.columns(1);
        if settings.is_invalid {
            ui.note("Trophy rates must be between 0 and 100.", WARNING);
        }
        let clicked = ui.buttons(&[("OK", true), ("Cancel", true)]);
        let is_cancelled = clicked == Some(1) || ui.take_key(&Key::Escape);
        ui.end_dialog(outer);
        if clicked != Some(0) {
            return !is_cancelled;
        }
        let Some(course) = settings.result() else {
            settings.is_invalid = true;
            return true;
        };
        let index = self.selected();
        if let Some(TableEntry::Course(edited)) =
            index.and_then(|index| self.draft.entry_mut(index))
        {
            *edited = course;
        }
        false
    }
}

impl TableEditor {
    /// The titles in the selected entry and of the found songs, for the smoke test
    pub fn sample_titles(&self) -> (Vec<String>, Vec<String>) {
        let entry = self.selected().map(|index| &self.draft.entries()[index]);
        let charts = entry.map(TableEntry::charts).unwrap_or_default();
        (
            charts.iter().map(|chart| chart.title.clone()).collect(),
            self.found.iter().map(|song| song.title.clone()).collect(),
        )
    }
}

impl Launcher {
    pub(super) fn open_editor(&mut self) {
        match TableEditor::new(Path::new(&self.config.tablepath), &self.config.songpath) {
            Ok(editor) => self.editor = Some(editor),
            Err(error) => {
                log::warn!("Cannot open local table editor: {error}");
                self.status = "Could not open the local table.".into();
            }
        }
    }

    /// An editor with an entry of each kind and every dialog, for the smoke test
    pub(super) fn sample_editors(&mut self) -> Vec<(&'static str, TableEditor)> {
        let open = |dialog: Option<EditorDialog>| {
            let table = Path::new("missing folder of the smoke test");
            let mut editor = TableEditor::new(table, "missing.db").ok()?;
            editor.draft.add_folder();
            let index = editor.draft.add_course();
            let mut song = SongData::default();
            song.title = "Sample chart with a title that does not fit into its column".into();
            song.artist = "Artist".into();
            song.md5 = "0".repeat(32);
            if let Some(entry) = editor.draft.entry_mut(index) {
                entry.insert_charts(vec![song.clone(), song], 0);
            }
            editor.select(index);
            editor.dialog = dialog;
            Some(editor)
        };
        let course = open(None).and_then(|editor| {
            let index = editor.selected()?;
            match &editor.draft.entries()[index] {
                TableEntry::Course(course) => Some(CourseSettings::new(course)),
                TableEntry::Folder(_) => None,
            }
        });
        let details = ChartDetails::new(&SongData::default(), None);
        let editors = [
            ("table", None),
            (
                "table-rename",
                Some(EditorDialog::Rename("New Course".into())),
            ),
            (
                "table-course",
                course.map(|course| EditorDialog::Course(Box::new(course))),
            ),
            (
                "table-details",
                Some(EditorDialog::Details(Box::new(details))),
            ),
            ("table-discard", Some(EditorDialog::Discard)),
            ("table-error", Some(EditorDialog::Error("Example".into()))),
        ];
        let editors = editors.into_iter();
        editors
            .filter_map(|(name, dialog)| Some((name, open(dialog)?)))
            .collect()
    }
}

use std::io;
use std::path::{Path, PathBuf};

use beatoraja::config::{Config, PreviewSetting, SongPreview};
use beatoraja::external::{desktop_actions, score_data_importer};
use beatoraja::select::ChartReplicationMode;
use beatoraja::select::brewer_cache::BrewerCache;
use beatoraja::tool::Tool;
use beatoraja::tool::external_tool_manager::{self, Purpose};
use beatoraja::tool::tool_registry::{self, Entry};
use beatoraja::{ScoreDatabaseAccessor, main_loader};

use super::connect::open;
use super::job::{Job, finished};
use super::ui::{NOTE, Ui, WARNING};
use super::{Dialog, Launcher};

#[derive(Default)]
pub struct ToolsPage {
    entries: Option<Vec<Entry>>,
    report: String,
    job: Option<Job<io::Result<()>>>,
}

const INCOMPATIBLE: &str = "Unsupported protocol, capability or lifecycle";

fn is_usable(entry: &Entry, purpose: Purpose) -> bool {
    let tool = entry.tool.as_ref();
    tool.is_ok_and(|tool| external_tool_manager::is_compatible(tool, purpose))
}

/// Selects a tool. The configured one stays visible when it is missing or cannot be used.
fn select_tool(
    ui: &mut Ui<'_, '_>,
    label: &str,
    entries: &[Entry],
    id: &str,
    purpose: Purpose,
) -> Option<String> {
    let mut choices = vec![(String::new(), "-".to_owned())];
    for entry in entries.iter().filter(|entry| is_usable(entry, purpose)) {
        if let Ok(tool) = &entry.tool {
            let (name, version, id) = (&tool.name, &tool.version, &entry.id);
            choices.push((id.clone(), format!("{name} {version} ({id})")));
        }
    }
    if !choices.iter().any(|(other, _)| other == id) {
        let is_found = entries.iter().any(|entry| entry.id == id);
        let suffix = if is_found { "" } else { " (Not found)" };
        choices.push((id.to_owned(), format!("{id}{suffix}")));
    }
    let current = choices.iter().position(|(other, _)| other == id);
    let names: Vec<_> = choices.iter().map(|(_, name)| name).collect();
    let picked = ui.select(label, current, &names)?;
    Some(choices.swap_remove(picked).0)
}

fn status(entries: &[Entry], id: &str, purpose: Purpose, is_enabled: bool) -> String {
    let entry = entries.iter().find(|entry| entry.id == id);
    match entry {
        _ if id.is_empty() => "Disabled".into(),
        None => "Not found".into(),
        Some(Entry {
            tool: Err(error), ..
        }) => format!("{id} · {error}"),
        Some(entry @ Entry { tool: Ok(tool), .. }) => {
            let state = match (is_usable(entry, purpose), is_enabled) {
                (false, _) => INCOMPATIBLE,
                (true, true) => "Enabled",
                (true, false) => "Disabled",
            };
            let (registration, name, version) = (tool.registration(), &tool.name, &tool.version);
            format!("{registration} · {name} {version} · {state}")
        }
    }
}

fn usable_tool(entries: &[Entry], id: &str, purpose: Purpose) -> Option<Tool> {
    let mut entries = entries.iter();
    let entry = entries.find(|entry| entry.id == id && is_usable(entry, purpose))?;
    entry.tool.clone().ok()
}

impl ToolsPage {
    fn scan(&mut self) {
        let entries = tool_registry::discover(Path::new(""));
        let mut problems = Vec::new();
        match &entries {
            Ok(entries) => {
                for Entry { id, tool } in entries {
                    match tool {
                        Err(error) => problems.push(format!("{id} · {error}")),
                        Ok(tool)
                            if [Purpose::Download, Purpose::Preview]
                                .iter()
                                .any(|&it| external_tool_manager::is_compatible(tool, it)) => {}
                        Ok(_) => problems.push(format!("{id} · {INCOMPATIBLE}")),
                    }
                }
            }
            Err(error) => problems.push(error.to_string()),
        }
        self.report = problems.join("\n");
        self.entries = Some(entries.unwrap_or_default());
    }

    pub fn update(&mut self) {
        if let Some(result) = finished(&mut self.job) {
            self.report = match result {
                Some(Ok(())) => "Completed".into(),
                Some(Err(error)) => format!("Failed · {error}"),
                None => "Failed".into(),
            };
        }
    }

    fn run(&mut self, tool: Tool, action: impl FnOnce(&Tool) -> io::Result<()> + Send + 'static) {
        self.start(move || {
            let entries = tool_registry::discover(Path::new(""))?;
            if !entries.iter().any(|entry| entry.tool.as_ref() == Ok(&tool)) {
                let error = "Registration changed. Rescan before launching.";
                return Err(io::Error::other(error));
            }
            action(&tool)
        });
    }

    fn start(&mut self, action: impl FnOnce() -> io::Result<()> + Send + 'static) {
        self.report = "Checking…".into();
        self.job = Some(Job::start(action));
    }

    /// Deletes the previews that the tool has generated.
    pub fn clear_previews(&mut self, id: &str) {
        let directory = Path::new("cache").join(id);
        self.start(move || BrewerCache::clear(&directory));
    }
}

impl Launcher {
    pub(super) fn select_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Music Select");
        let config = &mut self.config;
        let range = Config::SCROLL_DURATION_LOW_MIN..=Config::SCROLL_DURATION_LOW_MAX;
        let duration = &mut config.scrolldurationlow;
        ui.int("First song selection list scroll (ms)", duration, range, 1);
        ui.int(
            "After that (ms)",
            &mut config.scrolldurationhigh,
            1..=1000,
            1,
        );
        ui.toggle("Analog turntable menu scroll", &mut config.analog_scroll);
        ui.tip("Use analog turntable for menus. (Analog Scratch must be ON)");
        ui.enabled = config.analog_scroll;
        let range = Config::ANALOG_TICKS_PER_SCROLL_MIN..=Config::ANALOG_TICKS_PER_SCROLL_MAX;
        let ticks = &mut config.analog_ticks_per_scroll;
        ui.int("Analog ticks per scroll", ticks, range, 1);
        ui.tip("The smaller the value, the faster the scroll.");
        ui.enabled = true;
        ui.int(
            "Max Search Bar Count",
            &mut config.max_search_bar_count,
            1..=100,
            1,
        );
        let modes = ChartReplicationMode::SELECTABLE;
        let current = ChartReplicationMode::from_name(&self.player.chart_replication_mode);
        let current = modes.iter().position(|mode| *mode == current);
        if let Some(index) = ui.select("Chart replication", current, &modes.map(|mode| mode.name()))
        {
            self.player.chart_replication_mode = modes[index].name().into();
        }
        ui.toggle(
            "Use music detailed information database",
            &mut config.use_song_info,
        );
        ui.toggle("Enable folder lamps", &mut config.folderlamp);
        ui.toggle(
            "Show No Song Existing Bar",
            &mut config.show_no_song_existing_bar,
        );
        ui.toggle("RANDOM SELECT", &mut self.player.random_select);
        let modes = SongPreview::ALL;
        let current = modes.iter().position(|mode| *mode == config.song_preview);
        let names = modes.map(SongPreview::name);
        if let Some(index) = ui.select("Play preview music", current, &names) {
            config.song_preview = modes[index];
        }
    }

    pub(super) fn tools_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("External Tools");
        let page = &mut self.tools;
        if page.entries.is_none() {
            page.scan();
        }
        match ui.buttons(&[("Rescan", page.job.is_none()), ("Open tools folder", true)]) {
            Some(0) => page.scan(),
            Some(_) => {
                let folder = PathBuf::from(tool_registry::DIRECTORY);
                match std::fs::create_dir_all(&folder) {
                    Ok(()) => open(move || desktop_actions::open_path(&folder)),
                    Err(error) => page.report = error.to_string(),
                }
            }
            None => {}
        }
        ui.note(
            "Selecting a plugin allows it to run with your permissions. \
             Choose only trusted plugins.",
            NOTE,
        );

        ui.heading("Song downloader");
        let purpose = Purpose::Download;
        let entries = page.entries.as_deref().unwrap_or_default();
        let id = self.config.downloader();
        if let Some(id) = select_tool(ui, "Song downloader", entries, id, purpose) {
            self.config.set_downloader(&id);
        }
        let id = self.config.downloader();
        ui.show("Status", &status(entries, id, purpose, true));
        let tool = usable_tool(entries, id, purpose);
        let is_ready = tool.is_some() && page.job.is_none();
        let has_gui = is_ready && tool.as_ref().is_some_and(|tool| tool.gui.is_some());
        let clicked = ui.buttons(&[("Open settings", has_gui), ("Test connection", is_ready)]);
        if let (Some(button), Some(tool)) = (clicked, tool) {
            let roots = self.config.bmsroot.clone();
            page.run(tool, move |tool| match button {
                0 => external_tool_manager::launch_gui(tool).map(drop),
                _ => external_tool_manager::check(tool, purpose, &roots, ""),
            });
        }

        self.preview_tool(ui);
        if !self.tools.report.is_empty() {
            ui.note(&self.tools.report, NOTE);
        }
    }

    fn preview_tool(&mut self, ui: &mut Ui<'_, '_>) {
        let page = &mut self.tools;
        let config = &mut self.config;
        let purpose = Purpose::Preview;
        ui.heading("Preview generation");
        ui.note(
            "AUTO uses the selected tool when available. ON warns if unavailable. \
             OFF disables generation. Included previews take priority.",
            NOTE,
        );
        let entries = page.entries.as_deref().unwrap_or_default();
        let mut mode = config.preview_mode();
        let id = config.preview_provider();
        if let Some(id) = select_tool(ui, "Preview generator", entries, id, purpose) {
            config.select_preview(&id, mode);
        }
        let modes = PreviewSetting::ALL.map(|mode| (mode, mode.name()));
        if ui.choice("Generation", &mut mode, &modes) {
            let id = config.preview_provider().to_owned();
            config.select_preview(&id, mode);
        }

        let mut quality = config.brewer_quality().to_owned();
        let mut upgrades = config.is_brewer_upgrade();
        let (mut seconds, mut cache) = (config.brewer_seconds(), config.brewer_cache_mib());
        let qualities = ["fast", "standard", "quality"].map(|name| (name.to_owned(), name));
        let is_changed = [
            ui.choice("Initial quality", &mut quality, &qualities),
            ui.toggle("Upgrade while idle", &mut upgrades),
            ui.int("Duration (s)", &mut seconds, 5..=30, 1),
            ui.int("Cache limit (MiB)", &mut cache, 32..=8192, 32),
        ];
        if is_changed.contains(&true) {
            config.set_brewer_options(seconds, cache, &quality, upgrades);
        }

        let id = config.preview_provider();
        let is_enabled = mode != PreviewSetting::Off;
        ui.show("Status", &status(entries, id, purpose, is_enabled));
        let tool = usable_tool(entries, id, purpose);
        if mode == PreviewSetting::On && tool.is_none() {
            ui.note("The preview generator is unavailable.", WARNING);
        }
        let is_idle = page.job.is_none();
        let is_ready = tool.is_some() && is_enabled && is_idle;
        let has_gui = is_ready && tool.as_ref().is_some_and(|tool| tool.gui.is_some());
        let clicked = ui.buttons(&[
            ("Open settings", has_gui),
            ("Test connection", is_ready),
            (
                "Clear generated previews…",
                is_idle && tool_registry::is_valid_id(id),
            ),
        ]);
        match (clicked, tool) {
            (Some(2), _) => self.dialog = Some(Dialog::ClearPreviews(id.to_owned())),
            (Some(button), Some(tool)) => page.run(tool, move |tool| match button {
                0 => external_tool_manager::launch_gui(tool).map(drop),
                _ => external_tool_manager::check(tool, purpose, &[], &quality),
            }),
            _ => {}
        }
    }

    pub(super) fn other_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Other");
        let config = &mut self.config;
        ui.toggle(
            "Copying image data to the clipboard when taking screenshots",
            &mut config.set_clipboard_screenshot,
        );
        ui.toggle(
            "Add the ipfs folder to the BMS root folders",
            &mut config.enable_ipfs,
        );
        ui.heading("System sounds");
        for (label, path) in [
            ("BGM Path (LR2)", &mut config.bgmpath),
            ("Sound Path (LR2)", &mut config.soundpath),
        ] {
            if ui.field_with_button(label, path, "Browse…")
                && let Some(folder) = rfd::FileDialog::new().set_title(label).pick_folder()
            {
                *path = folder.to_string_lossy().into_owned();
            }
        }
        ui.heading("Scores");
        if ui.button("Import LR2 score…")
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("Lunatic Rave 2 Score Database File", &["db"])
                .pick_file()
        {
            self.import_scores(file);
        }
    }

    fn import_scores(&mut self, file: PathBuf) {
        self.commit();
        let config = self.config.clone();
        let job = Job::start(move || {
            let songs = main_loader::open_song_database(&config, &config.playername);
            let scores = Path::new(&config.playerpath).join(&config.playername);
            let scores = ScoreDatabaseAccessor::new(&scores.join("score.db"));
            scores.create_table();
            score_data_importer::import_lr2(&scores, &file, &songs);
            let finish = |launcher: &mut Launcher| {
                launcher.status = "Finished importing LR2 scores".into();
            };
            Box::new(finish) as _
        });
        self.dialog = Some(Dialog::Busy(
            "Importing LR2 scores. Please wait...",
            Some(job),
        ));
    }
}

use std::io;

use beatoraja::external::obs::{ConnectionInfo, inspect};
use beatoraja::external::{ObsControlCommand, desktop_actions, discord_webhook};
use beatoraja::ir::ir_connection_manager;
use beatoraja::launcher::IrAccounts;
use beatoraja::{Config, IrConfig, MainStateType, PlayerConfig, Validatable};

use super::Launcher;
use super::job::{Job, finished};
use super::ui::{List, NOTE, Selection, Ui, WARNING};
use crate::native::ir;

const MAX_COMMANDS: usize = 128;

pub struct IrPage {
    names: Vec<String>,
    accounts: IrAccounts,
    selected: usize,
}

impl IrPage {
    pub fn new(player: &PlayerConfig) -> Self {
        let names = ir_connection_manager::names();
        let accounts = IrAccounts::new(player, &names);
        let selected = accounts.primary();
        Self {
            names,
            accounts,
            selected,
        }
    }

    pub fn commit(&self, player: &mut PlayerConfig) {
        self.accounts.commit(player);
    }
}

/// The command being put together, and what OBS offers for it
pub struct ObsPage {
    timing: String,
    action: String,
    scene: String,
    source: String,
    commands: Selection,
    probe: Option<Job<io::Result<ConnectionInfo>>>,
    scenes: Vec<(String, Vec<String>)>,
    status: String,
}

impl Default for ObsPage {
    fn default() -> Self {
        Self {
            timing: "PLAY_START".into(),
            action: "SetScene".into(),
            scene: String::new(),
            source: String::new(),
            commands: Selection::default(),
            probe: None,
            scenes: Vec::new(),
            status: String::new(),
        }
    }
}

fn action_name(action: &str) -> &str {
    match action {
        "SetScene" => "Switch scene",
        "ShowSource" => "Show source",
        "HideSource" => "Hide source",
        "StartRecord" => "Start recording",
        "StopRecord" => "Stop recording",
        action => action,
    }
}

impl ObsPage {
    pub fn update(&mut self) {
        // The error may name the host, but never the password.
        match finished(&mut self.probe) {
            Some(Some(Ok(info))) => {
                self.status = format!("Connected to OBS {}", info.version);
                self.scenes = info.scenes;
            }
            Some(_) => self.status = "Could not connect to OBS".into(),
            None => {}
        }
    }
}

#[derive(Default)]
pub struct DiscordPage {
    url: String,
    destinations: Selection,
    error: &'static str,
}

impl DiscordPage {
    /// Adds the URL that was entered.
    pub fn add(&mut self, config: &mut Config) {
        if self.url.trim().is_empty() {
            return;
        }
        let Some(url) = discord_webhook::normalize_url(&self.url) else {
            self.error = "Enter an HTTPS Discord Webhook URL.";
            return;
        };
        let urls = &mut config.webhook_url;
        let index = urls.iter().position(|other| *other == url);
        if index.is_none() && urls.len() >= discord_webhook::MAX_DESTINATIONS {
            self.error = "The destination list is full.";
            return;
        }
        let index = index.unwrap_or_else(|| {
            urls.push(url);
            urls.len() - 1
        });
        self.destinations.set(index);
        self.url.clear();
        self.error = "";
    }
}

impl Launcher {
    pub(super) fn ir_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("IR");
        let page = &mut self.ir;
        let count = page.names.len();
        if count == 0 {
            ui.note(ir::problem(), WARNING);
            ui.note(
                "Put the IR plugin (.jar) in the ir folder and start the program again. \
                 Plugins run with your permissions: use only ones you trust.",
                NOTE,
            );
            if !self.player.irconfig.is_empty() {
                ui.note("Saved accounts are kept as they are.", NOTE);
            }
            return;
        }
        if let Some(index) = ui.select("IR", Some(page.selected), &page.names) {
            page.selected = index;
        }
        ui.scope = format!("ir {}", page.selected);
        let is_primary = page.selected == page.accounts.primary();
        if is_primary {
            ui.show("", "Primary IR");
        } else if ui.button("Set Primary") {
            page.accounts.set_primary(page.selected);
        }
        if let Some(home) = ir_connection_manager::home_url(&page.names[page.selected])
            && ui.button(&home)
        {
            open(move || desktop_actions::open_uri(&home));
        }
        let Some(ir) = page.accounts.account_mut(page.selected) else {
            return;
        };
        let (old, mut user, mut password) = (ir.userid(), ir.userid(), ir.password());
        ui.text_field("User ID", &mut user);
        if user != old {
            ir.set_userid(&user);
        }
        ui.secret_field("Password", &mut password);
        if password != ir.password() {
            ir.set_password(&password);
        }
        let sends = [
            (IrConfig::SEND_ALWAYS, "Always"),
            (IrConfig::SEND_COMPLETE_SONG, "Finish songs"),
            (IrConfig::SEND_UPDATE_SCORE, "Update scores"),
        ];
        ui.choice("Send to IR", &mut ir.irsend, &sends);
        ui.columns(2);
        ui.toggle("Import Score from IR", &mut ir.importscore);
        ui.toggle("Get Rival Score from IR", &mut ir.importrival);
        ui.enabled = is_primary;
        ui.toggle(
            "Sync review levels to Primary IR",
            &mut ir.sync_review_level,
        );
        ui.toggle("Sync reactions to Primary IR", &mut ir.sync_favorite);
        ui.enabled = true;
    }

    pub(super) fn obs_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("OBS");
        let (page, config) = (&mut self.obs, &mut self.config);
        ui.toggle("Enable OBS WebSocket integration", &mut config.use_obs_ws);
        ui.text_field("Host", &mut config.obs_ws_host);
        ui.int("Port", &mut config.obs_ws_port, 1..=65535, 1);
        ui.secret_field("Password", &mut config.obs_ws_pass);
        if ui
            .buttons(&[("Test connection", page.probe.is_none())])
            .is_some()
        {
            let mut settings = Config::default();
            settings.obs_ws_host = config.obs_ws_host.trim().into();
            settings.obs_ws_port = config.obs_ws_port;
            settings.obs_ws_pass = config.obs_ws_pass.clone();
            settings.validate();
            page.status = "Connecting to OBS…".into();
            page.probe = Some(Job::start(move || inspect(&settings)));
        }
        if !page.status.is_empty() {
            ui.note(&page.status, NOTE);
        }
        let delay = &mut config.obs_ws_rec_stop_wait;
        ui.int("Recording stop delay (ms)", delay, 0..=10_000, 100);
        let modes = [
            "Keep all recordings",
            "Keep recordings marked by screenshots",
            "Keep recordings marked by replay saves",
        ];
        ui.index("Recording retention", &mut config.obs_ws_rec_mode, &modes);
        ui.note(
            "Selective retention removes only verified recordings started and stopped by \
             beatoraja on local OBS. Other recordings are kept.",
            NOTE,
        );

        ui.heading("Commands");
        ui.columns(2);
        let mut timings = vec!["MAIN_START".to_owned()];
        for state in MainStateType::ALL {
            timings.push(format!("{}_START", state.name()));
            timings.push(format!("{}_END", state.name()));
        }
        timings.push("MAIN_END".into());
        let current = timings.iter().position(|timing| *timing == page.timing);
        if let Some(index) = ui.select("Timing", current, &timings) {
            page.timing = timings.swap_remove(index);
        }
        let actions =
            ObsControlCommand::ACTIONS.map(|action| (action.to_owned(), action_name(action)));
        ui.choice("Action", &mut page.action, &actions);
        let is_source = matches!(&*page.action, "ShowSource" | "HideSource");
        ui.enabled = is_source || page.action == "SetScene";
        ui.text_field("Scene", &mut page.scene);
        ui.enabled = is_source;
        ui.text_field("Source", &mut page.source);
        if !page.scenes.is_empty() {
            ui.enabled = is_source || page.action == "SetScene";
            let scenes = page.scenes.iter().map(|(scene, _)| scene.as_str());
            let scenes: Vec<_> = scenes.collect();
            let current = scenes.iter().position(|scene| *scene == page.scene);
            if let Some(index) = ui.select("Scenes in OBS", current, &scenes) {
                page.scene = scenes[index].into();
            }
            ui.enabled = is_source;
            let sources = current.map_or(&[][..], |index| &page.scenes[index].1);
            let current = sources.iter().position(|source| *source == page.source);
            if let Some(index) = ui.select("Sources in OBS", current, sources) {
                page.source = sources[index].clone();
            }
        }
        ui.enabled = true;
        let source = if is_source { page.source.trim() } else { "" };
        let command = ObsControlCommand::new(&page.timing, &page.action, page.scene.trim(), source);
        let commands = &mut config.obs_commands;
        let can_add = command.is_valid() && commands.len() < MAX_COMMANDS;
        let selected = page.commands.first().filter(|&row| row < commands.len());
        match ui.buttons(&[
            ("Add command", can_add),
            ("Remove selected", selected.is_some()),
        ]) {
            Some(0) => commands.push(command),
            Some(_) => {
                commands.remove(selected.unwrap_or_default());
                page.commands.clear();
            }
            None => {}
        }
        let list = List {
            id: "commands",
            columns: &[
                ("Timing", 0.28),
                ("Action", 0.2),
                ("Scene", 0.26),
                ("Source", 0.26),
            ],
            rows: commands.len(),
            is_multiple: false,
            accepts: &[],
        };
        ui.list(160.0, &list, &mut page.commands, |row, column| {
            let command = &commands[row];
            let text = match column {
                0 => &command.timing,
                1 => action_name(&command.action),
                2 => command.target_display(),
                _ => &command.target_source,
            };
            text.into()
        });
    }

    pub(super) fn discord_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Discord");
        let (page, config) = (&mut self.discord, &mut self.config);
        ui.toggle("Discord Rich Presence", &mut config.use_discord_rpc);
        ui.heading("Webhook");
        ui.note(
            "Saving a screenshot posts it to every configured Discord destination. \
             Score cards are attached on result screens.",
            NOTE,
        );
        let modes = ["Off", "Image only", "Image with score card"];
        ui.index("Post format", &mut config.webhook_option, &modes);
        ui.text_field("Display name (optional)", &mut config.webhook_name);
        ui.text_field("Avatar HTTPS URL (optional)", &mut config.webhook_avatar);
        // The URL lets anybody post, so it is never shown.
        let is_entered = ui.secret_field("Discord Webhook URL", &mut page.url);
        let can_add = !page.url.trim().is_empty();
        if ui.buttons(&[("Add URL", can_add)]).is_some() || is_entered {
            page.add(config);
        }
        if !page.error.is_empty() {
            ui.note(page.error, WARNING);
        }
        let urls = &mut config.webhook_url;
        let list = List {
            id: "destinations",
            columns: &[("Destinations (Webhook IDs)", 1.0)],
            rows: urls.len(),
            is_multiple: false,
            accepts: &[],
        };
        ui.list(140.0, &list, &mut page.destinations, |row, _| {
            discord_webhook::destination_name(&urls[row])
        });
        let selected = page.destinations.first().filter(|&row| row < urls.len());
        if ui
            .buttons(&[("Remove selected", selected.is_some())])
            .is_some()
        {
            urls.remove(selected.unwrap_or_default());
            page.destinations.clear();
        }
    }

    pub(super) fn stream_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Stream");
        let player = &mut self.player;
        ui.toggle("ENABLE REQUEST (\"!!req\")", &mut player.enable_request);
        ui.toggle("NOTIFY REQUEST", &mut player.notify_request);
        let range = PlayerConfig::MAX_REQUEST_COUNT_MIN..=PlayerConfig::MAX_REQUEST_COUNT_MAX;
        ui.int(
            "MAX REQUEST HISTORY COUNT",
            &mut player.max_request_count,
            range,
            1,
        );
    }
}

/// Starts a program without stopping the launcher until it runs.
pub fn open(action: impl FnOnce() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        if !action() {
            log::warn!("Could not open the page or folder");
        }
    });
}

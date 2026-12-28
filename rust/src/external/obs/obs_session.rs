use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::ObsControlCommand;
use super::recording::Recording;
use crate::Config;

const RECORDING_TIMEOUT: Duration = Duration::from_secs(5);

/// The connection to OBS. Answers arrive later through [`ObsSession::response`].
pub trait ObsTransport {
    fn is_ready(&self) -> bool;

    /// Sends a request and returns its number, or `None` if it cannot be sent.
    fn request(&mut self, kind: &str, data: Value) -> Option<u64>;
}

/// What an answer is for
#[derive(Debug, Clone, PartialEq, Eq)]
enum Purpose {
    Other,
    SceneItem {
        key: (String, String),
        change: u64,
        shows: bool,
    },
    /// The steps of starting the recording with this number
    RecordStatus(u64),
    RecordDirectory(u64),
    StartRecord(u64),
    StopRecord(u64),
}

#[derive(Debug)]
struct Starting {
    id: u64,
    recording: Recording,
    deadline: Instant,
    /// Stop as soon as it has started
    stops: bool,
}

#[derive(Debug)]
struct Stopping {
    id: u64,
    recording: Recording,
    deadline: Instant,
    /// OBS is still writing the file
    is_active: bool,
}

/// All OBS state and recording ownership. Times and answers are given from outside.
#[derive(Debug)]
pub struct ObsSession {
    commands: Vec<ObsControlCommand>,
    stop_delay: Duration,
    /// 0 keeps everything, 1 keeps recordings with a screenshot, 2 those with a saved replay
    recording_mode: i32,
    is_local: bool,
    is_closing: bool,
    state: Option<String>,
    has_main_started: bool,
    has_play_ended: bool,
    scheduled_stop: Option<Instant>,
    starting: Option<Starting>,
    active: Option<(u64, Recording)>,
    stopping: Option<Stopping>,
    completed: Option<Recording>,
    /// Start another recording once this one has stopped
    restarts: bool,
    source_changes: HashMap<(String, String), u64>,
    pending: HashMap<u64, (Purpose, &'static str)>,
    sequence: u64,
}

fn is_local(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let address = host.parse::<IpAddr>();
    host.eq_ignore_ascii_case("localhost")
        || address.is_ok_and(|address| ["127.0.0.1", "::1"].contains(&&*address.to_string()))
}

fn text(data: &Value, key: &str) -> String {
    data[key].as_str().unwrap_or_default().to_owned()
}

impl ObsSession {
    pub fn new(config: &Config) -> Self {
        Self {
            commands: config.obs_commands.clone(),
            stop_delay: Duration::from_millis(config.obs_ws_rec_stop_wait.max(0) as u64),
            recording_mode: config.obs_ws_rec_mode,
            is_local: is_local(&config.obs_ws_host),
            is_closing: false,
            state: None,
            has_main_started: false,
            has_play_ended: false,
            scheduled_stop: None,
            starting: None,
            active: None,
            stopping: None,
            completed: None,
            restarts: false,
            source_changes: HashMap::new(),
            pending: HashMap::new(),
            sequence: 0,
        }
    }

    /// The game entered a screen.
    pub fn state_changed(&mut self, transport: &mut dyn ObsTransport, now: Instant, state: &str) {
        if let Some(previous) = self.state.take()
            && !(previous == "PLAY" && self.has_play_ended)
        {
            self.run_commands(transport, now, &format!("{previous}_END"));
        }
        self.state = Some(state.into());
        self.has_play_ended = false;
        self.run_commands(transport, now, &format!("{state}_START"));
    }

    pub fn play_ended(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        if !self.has_play_ended && self.state.as_deref() == Some("PLAY") {
            self.has_play_ended = true;
            self.run_commands(transport, now, "PLAY_END");
        }
    }

    /// A screenshot was taken or a replay was saved
    pub fn keep_recording(&mut self, is_screenshot: bool) {
        if self.recording_mode != if is_screenshot { 1 } else { 2 } {
            return;
        }
        let stopping = self.stopping.as_mut();
        let (active, stopping) = match stopping {
            Some(stopping) if stopping.is_active => (Some(&mut stopping.recording), None),
            stopping => {
                let active = self.active.as_mut().map(|(_, recording)| recording);
                (active, stopping.map(|stopping| &mut stopping.recording))
            }
        };
        let starting = self.starting.as_mut();
        let recording = active
            .or(starting.map(|starting| &mut starting.recording))
            .or(stopping)
            .or(self.completed.as_mut());
        if let Some(recording) = recording {
            recording.keep = true;
            recording.release_identity();
        }
    }

    pub fn ready(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        if self.is_closing {
            return;
        }
        if !std::mem::replace(&mut self.has_main_started, true) {
            self.run_commands(transport, now, "MAIN_START");
        }
        if let Some(state) = &self.state {
            let timing = if self.has_play_ended { "END" } else { "START" };
            self.run_commands(transport, now, &format!("{state}_{timing}"));
        }
    }

    pub fn disconnected(&mut self) {
        self.pending.clear();
        self.scheduled_stop = None;
        self.source_changes.clear();
        self.restarts = false;
        if let Some(completed) = &mut self.completed {
            completed.disown();
            completed.release_identity();
        }
        self.active = None;
        self.starting = None;
        self.stopping = None;
    }

    fn request(
        &mut self,
        transport: &mut dyn ObsTransport,
        kind: &'static str,
        data: Value,
        purpose: Purpose,
    ) {
        match transport.request(kind, data) {
            Some(id) => {
                self.pending.insert(id, (purpose, kind));
            }
            None => {
                log::info!("OBS: Request failed: {kind}");
                self.failed(&purpose);
            }
        }
    }

    fn run_commands(&mut self, transport: &mut dyn ObsTransport, now: Instant, timing: &str) {
        if !transport.is_ready() {
            return;
        }
        let commands = self.commands.iter();
        let commands = commands.filter(|command| command.is_valid() && command.timing == timing);
        for command in commands.cloned().collect::<Vec<_>>() {
            match command.action.as_str() {
                "SetScene" => {
                    let data = json!({ "sceneName": command.target_display() });
                    let kind = "SetCurrentProgramScene";
                    self.request(transport, kind, data, Purpose::Other);
                }
                "ShowSource" | "HideSource" => self.change_source(transport, &command),
                "StartRecord" => self.start_recording(transport, now),
                "StopRecord" => self.scheduled_stop = Some(now + self.stop_delay),
                _ => {}
            }
        }
    }

    fn change_source(&mut self, transport: &mut dyn ObsTransport, command: &ObsControlCommand) {
        let scene = command.target_display().to_owned();
        let source = command.target_source.clone();
        let data = json!({ "sceneName": scene, "sourceName": source });
        let key = (scene, source);
        self.sequence += 1;
        self.source_changes.insert(key.clone(), self.sequence);
        let purpose = Purpose::SceneItem {
            key,
            change: self.sequence,
            shows: command.action == "ShowSource",
        };
        self.request(transport, "GetSceneItemId", data, purpose);
    }

    fn start_recording(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        if self.is_closing {
            return;
        }
        let flushes = self.scheduled_stop.take().is_some();
        if flushes || self.stopping.is_some() {
            self.stop_recording(transport, now);
            if self.stopping.is_some() || self.starting.is_some() {
                self.restarts = true;
                return;
            }
        }
        if self.active.is_some() || self.starting.is_some() || !transport.is_ready() {
            return;
        }
        self.sequence += 1;
        let id = self.sequence;
        self.starting = Some(Starting {
            id,
            recording: Recording::default(),
            deadline: now + RECORDING_TIMEOUT,
            stops: false,
        });
        let purpose = Purpose::RecordStatus(id);
        self.request(transport, "GetRecordStatus", json!({}), purpose);
    }

    fn send_start(&mut self, transport: &mut dyn ObsTransport, id: u64, data: &Value) {
        let is_local = self.is_local;
        let Some(starting) = self.starting.as_mut().filter(|starting| starting.id == id) else {
            return;
        };
        let recording = &mut starting.recording;
        if recording.invalid || !transport.is_ready() {
            self.starting = None;
            self.restarts = false;
            return;
        }
        if is_local {
            recording.capture_directory(&text(data, "recordDirectory"));
        }
        recording.mark_requested();
        recording.start_sent = true;
        let purpose = Purpose::StartRecord(id);
        self.request(transport, "StartRecord", json!({}), purpose);
    }

    fn complete_start(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        let starting = self.starting.take_if(|starting| {
            let recording = &starting.recording;
            recording.acknowledged && recording.started && !recording.invalid
        });
        let Some(starting) = starting else {
            return;
        };
        self.finish_previous();
        self.active = Some((starting.id, starting.recording));
        if starting.stops {
            self.stop_recording(transport, now);
        }
    }

    fn stop_recording(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        if self.stopping.is_some() {
            return;
        }
        if let Some(starting) = &mut self.starting {
            starting.stops = true;
            return;
        }
        if self
            .active
            .as_ref()
            .is_none_or(|(_, active)| active.invalid)
            || !transport.is_ready()
        {
            return;
        }
        let Some((id, recording)) = self.active.take() else {
            return;
        };
        self.stopping = Some(Stopping {
            id,
            recording,
            deadline: now + RECORDING_TIMEOUT,
            is_active: true,
        });
        let purpose = Purpose::StopRecord(id);
        self.request(transport, "StopRecord", json!({}), purpose);
    }

    /// The recording has stopped, or OBS failed to stop it
    fn after_stop(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        if std::mem::take(&mut self.restarts) {
            self.start_recording(transport, now);
        }
    }

    fn complete_stop(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        let stopping = self.stopping.take_if(|stopping| {
            let recording = &stopping.recording;
            recording.stop_path.is_some() && recording.event_path.is_some()
        });
        let Some(mut recording) = stopping.map(|stopping| stopping.recording) else {
            return;
        };
        recording.invalid |= recording.stop_path != recording.event_path;
        if self.recording_mode != 0 && !recording.keep && !recording.invalid {
            recording.capture_stopped_file();
        }
        self.completed = Some(recording);
        self.after_stop(transport, now);
    }

    fn finish_previous(&mut self) {
        if let Some(mut recording) = self.completed.take() {
            if self.recording_mode != 0 && !recording.keep && !recording.invalid {
                recording.delete_owned_file();
            }
            recording.release_identity();
        }
    }

    /// The recording cannot be started or stopped
    fn failed(&mut self, purpose: &Purpose) {
        match *purpose {
            Purpose::RecordStatus(id) | Purpose::StartRecord(id) => {
                if self
                    .starting
                    .take_if(|starting| starting.id == id)
                    .is_some()
                {
                    self.restarts = false;
                }
            }
            Purpose::StopRecord(id) => {
                self.stopping.take_if(|stopping| stopping.id == id);
            }
            _ => {}
        }
    }

    /// OBS answered a request. `Err` if it was refused or timed out.
    pub fn response(
        &mut self,
        transport: &mut dyn ObsTransport,
        now: Instant,
        id: u64,
        response: Result<Value, String>,
    ) {
        let Some((purpose, kind)) = self.pending.remove(&id) else {
            return;
        };
        let data = match (response, &purpose) {
            (Ok(data), _) => data,
            (Err(error), purpose) => {
                log::info!("OBS: Request failed: {kind} : {error}");
                if let &Purpose::RecordDirectory(id) = purpose {
                    self.send_start(transport, id, &json!({}));
                    return;
                }
                self.failed(purpose);
                if matches!(purpose, Purpose::StopRecord(_)) {
                    self.after_stop(transport, now);
                }
                return;
            }
        };
        match purpose {
            Purpose::Other => {}
            Purpose::SceneItem { key, change, shows } => {
                if self.source_changes.get(&key) == Some(&change) {
                    let data = json!({
                        "sceneName": key.0,
                        "sceneItemId": data["sceneItemId"].as_i64().unwrap_or(0),
                        "sceneItemEnabled": shows,
                    });
                    self.request(transport, "SetSceneItemEnabled", data, Purpose::Other);
                }
            }
            Purpose::RecordStatus(id) => {
                // Somebody else is recording.
                if data["outputActive"].as_bool() != Some(false) {
                    self.failed(&Purpose::RecordStatus(id));
                } else if self.is_local && self.recording_mode != 0 {
                    let purpose = Purpose::RecordDirectory(id);
                    self.request(transport, "GetRecordDirectory", json!({}), purpose);
                } else {
                    self.send_start(transport, id, &json!({}));
                }
            }
            Purpose::RecordDirectory(id) => self.send_start(transport, id, &data),
            Purpose::StartRecord(id) => {
                let starting = self.starting.as_mut().filter(|starting| starting.id == id);
                match starting {
                    Some(starting) if !starting.recording.invalid => {
                        starting.recording.acknowledged = true;
                        self.complete_start(transport, now);
                    }
                    _ => self.failed(&Purpose::StartRecord(id)),
                }
            }
            Purpose::StopRecord(id) => {
                let stopping = self.stopping.as_mut().filter(|stopping| stopping.id == id);
                if let Some(stopping) = stopping {
                    stopping.recording.stop_path = Some(text(&data, "outputPath"));
                    self.complete_stop(transport, now);
                }
            }
        }
    }

    /// Something happened in OBS.
    pub fn event(
        &mut self,
        transport: &mut dyn ObsTransport,
        now: Instant,
        kind: &str,
        data: &Value,
    ) {
        if kind == "RecordFileChanged" {
            // Split files require more ownership information than 5.0 supplies.
            let stopping = self.stopping.as_mut();
            let stopping = stopping.filter(|stopping| stopping.is_active);
            let stopping = stopping.map(|stopping| &mut stopping.recording);
            let active = self.active.as_mut().map(|(_, recording)| recording);
            if let Some(recording) = active.or(stopping) {
                recording.keep = true;
            }
            return;
        }
        if kind != "RecordStateChanged" {
            return;
        }
        match data["outputState"].as_str() {
            Some("OBS_WEBSOCKET_OUTPUT_STARTED") => {
                let starting = self
                    .starting
                    .as_mut()
                    .map(|starting| &mut starting.recording);
                match starting.filter(|starting| starting.start_sent && !starting.started) {
                    Some(starting) => {
                        starting.started = true;
                        self.complete_start(transport, now);
                    }
                    // Somebody else started a recording.
                    None => {
                        self.active = None;
                        if let Some(stopping) = &mut self.stopping {
                            stopping.recording.disown();
                            stopping.is_active = false;
                        }
                    }
                }
            }
            Some("OBS_WEBSOCKET_OUTPUT_STOPPED") => match &mut self.stopping {
                Some(stopping) if stopping.is_active => {
                    stopping.is_active = false;
                    stopping.recording.event_path = Some(text(data, "outputPath"));
                    self.complete_stop(transport, now);
                }
                _ => {
                    self.active = None;
                    if let Some(starting) = &mut self.starting {
                        starting.recording.disown();
                    }
                }
            },
            _ => {}
        }
    }

    /// Runs what is due.
    pub fn tick(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        if self.scheduled_stop.take_if(|time| *time <= now).is_some() {
            self.stop_recording(transport, now);
        }
        let starting = self.starting.take_if(|starting| starting.deadline <= now);
        if starting.is_some() {
            log::info!("OBS: recording start timed out");
            self.restarts = false;
        }
        let stopping = self.stopping.take_if(|stopping| stopping.deadline <= now);
        if stopping.is_some() {
            self.after_stop(transport, now);
        }
    }

    /// Runs the commands for the end of the game and stops its recording. The connection may be
    /// closed when [`is_idle`](Self::is_idle).
    pub fn begin_close(&mut self, transport: &mut dyn ObsTransport, now: Instant) {
        self.is_closing = true;
        self.restarts = false;
        self.scheduled_stop = None;
        self.run_commands(transport, now, "MAIN_END");
        self.scheduled_stop = None;
        self.stop_recording(transport, now);
    }

    pub fn is_idle(&self) -> bool {
        self.pending.is_empty() && self.stopping.is_none() && self.starting.is_none()
    }

    pub fn finish_close(&mut self) {
        if self.is_idle() {
            self.finish_previous();
        }
        self.disconnected();
        self.completed = None;
    }
}

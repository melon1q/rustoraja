use std::collections::HashMap;
use std::io;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::obs_web_socket::{Incoming, ObsWebSocket};
use super::{ObsSession, ObsTransport};
use crate::{Config, MainStateType};

const PING_INTERVAL: Duration = Duration::from_secs(5);
/// Closing from the game never waits longer for an unreachable OBS instance
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_SCENES: usize = 64;

#[derive(Debug, Clone, Copy)]
enum Command {
    StateChanged(MainStateType),
    PlayEnded,
    KeepRecording { is_screenshot: bool },
}

/// Nonblocking game hooks. All OBS state and recording ownership live on one thread.
#[derive(Debug)]
pub struct ObsController {
    commands: Option<Sender<Command>>,
    finished: Receiver<()>,
}

impl ObsController {
    pub fn start(config: &Config) -> io::Result<Self> {
        Self::with_ping_interval(config, PING_INTERVAL)
    }

    pub fn with_ping_interval(config: &Config, interval: Duration) -> io::Result<Self> {
        let session = ObsSession::new(config);
        let socket = ObsWebSocket::new(config, interval);
        let (commands, receiver) = channel();
        let (finish, finished) = channel();
        thread::Builder::new()
            .name("OBS control".into())
            .spawn(move || {
                run(session, socket, &receiver);
                // The controller may already have stopped waiting.
                let _ = finish.send(());
            })?;
        Ok(Self {
            commands: Some(commands),
            finished,
        })
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            // The thread runs until this controller is closed.
            let _ = commands.send(command);
        }
    }

    pub fn state_changed(&self, state: MainStateType) {
        self.send(Command::StateChanged(state));
    }

    pub fn play_ended(&self) {
        self.send(Command::PlayEnded);
    }

    /// A screenshot was taken or, if not, a replay was saved
    pub fn keep_recording(&self, is_screenshot: bool) {
        self.send(Command::KeepRecording { is_screenshot });
    }

    /// Bounded shutdown that stops an owned recording before closing the connection.
    pub fn close(&mut self) {
        if self.commands.take().is_some() {
            // The thread goes on alone if OBS does not answer in time.
            let _ = self
                .finished
                .recv_timeout(CLOSE_TIMEOUT + CLOSE_TIMEOUT / 4);
        }
    }
}

impl Drop for ObsController {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(mut session: ObsSession, mut socket: ObsWebSocket, commands: &Receiver<Command>) {
    use std::sync::mpsc::TryRecvError;
    let is_open = loop {
        match commands.try_recv() {
            Ok(command) => {
                let now = Instant::now();
                match command {
                    Command::StateChanged(state) => {
                        session.state_changed(&mut socket, now, state.name());
                    }
                    Command::PlayEnded => session.play_ended(&mut socket, now),
                    Command::KeepRecording { is_screenshot } => {
                        session.keep_recording(is_screenshot);
                    }
                }
            }
            Err(TryRecvError::Empty) => poll(&mut session, &mut socket),
            Err(TryRecvError::Disconnected) => break socket.is_ready(),
        }
    };
    if is_open {
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        session.begin_close(&mut socket, Instant::now());
        while !session.is_idle() && Instant::now() < deadline {
            poll(&mut session, &mut socket);
        }
    }
    session.finish_close();
}

fn poll(session: &mut ObsSession, socket: &mut ObsWebSocket) {
    for incoming in socket.poll() {
        let now = Instant::now();
        match incoming {
            Incoming::Ready => session.ready(socket, now),
            Incoming::Lost => session.disconnected(),
            Incoming::Event(kind, data) => session.event(socket, now, &kind, &data),
            Incoming::Response(id, response) => session.response(socket, now, id, response),
        }
    }
    session.tick(socket, Instant::now());
}

/// What the launcher shows about an OBS instance: its scenes and their sources
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub version: String,
    pub scenes: Vec<(String, Vec<String>)>,
}

/// Asks OBS for its scenes. Blocks up to 8 seconds and performs only read requests.
pub fn inspect(config: &Config) -> io::Result<ConnectionInfo> {
    let mut socket = ObsWebSocket::new(config, PING_INTERVAL);
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let mut responses = HashMap::new();
    let mut wait = |socket: &mut ObsWebSocket, id: Option<u64>| {
        loop {
            if let Some(response) = id.and_then(|id| responses.remove(&id)) {
                return response;
            }
            if Instant::now() > deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "OBS probe timed out",
                ));
            }
            for incoming in socket.poll() {
                match incoming {
                    Incoming::Ready if id.is_none() => return Ok(Value::Null),
                    Incoming::Lost => return Err(io::Error::other("OBS disconnected")),
                    Incoming::Response(id, response) => {
                        responses.insert(id, response.map_err(io::Error::other));
                    }
                    _ => {}
                }
            }
        }
    };
    let request = |socket: &mut ObsWebSocket, kind: &str, data: Value| {
        let id = socket.request(kind, data);
        id.ok_or_else(|| io::Error::other("OBS disconnected"))
    };
    wait(&mut socket, None)?;
    let version = request(&mut socket, "GetVersion", json!({}))?;
    let version = wait(&mut socket, Some(version))?;
    let list = request(&mut socket, "GetSceneList", json!({}))?;
    let list = wait(&mut socket, Some(list))?;
    let names = |list: &Value, key: &str| {
        let entries = list.as_array().into_iter().flatten();
        let mut names = Vec::new();
        for name in entries.filter_map(|entry| entry[key].as_str()) {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        names
    };
    let mut scenes = names(&list["scenes"], "sceneName");
    scenes.truncate(MAX_SCENES);
    let mut requests = Vec::new();
    for scene in scenes {
        let data = json!({ "sceneName": scene });
        requests.push((scene, request(&mut socket, "GetSceneItemList", data)?));
    }
    let mut scenes = Vec::new();
    for (scene, id) in requests {
        // A scene that cannot be read has no sources.
        let items = wait(&mut socket, Some(id)).unwrap_or_default();
        scenes.push((scene, names(&items["sceneItems"], "sourceName")));
    }
    let version = version["obsVersion"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    Ok(ConnectionInfo { version, scenes })
}

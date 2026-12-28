//! OBS: ownership of recordings with a scripted transport, and the protocol over loopback.

use std::collections::VecDeque;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use beatoraja::external::ObsControlCommand;
use beatoraja::external::obs::{ObsController, ObsSession, ObsTransport, inspect};
use beatoraja::{Config, MainStateType};
use serde_json::{Value, json};
use tempfile::TempDir;
use tungstenite::{Message, WebSocket};

enum Answer {
    Response(u64, Result<Value, String>),
    Event(Value),
}

struct Fake {
    root: PathBuf,
    is_ready: bool,
    requests: Vec<String>,
    answers: VecDeque<Answer>,
    current: Option<PathBuf>,
    report_path: Option<PathBuf>,
    mismatch: bool,
    ignores_stop: bool,
}

impl Fake {
    fn count(&self, kind: &str) -> usize {
        self.requests
            .iter()
            .filter(|request| *request == kind)
            .count()
    }

    fn record_event(&mut self, state: &str, path: &str) {
        let state = format!("OBS_WEBSOCKET_OUTPUT_{state}");
        let event = json!({ "outputState": state, "outputPath": path });
        self.answers.push_back(Answer::Event(event));
    }
}

impl ObsTransport for Fake {
    fn is_ready(&self) -> bool {
        self.is_ready
    }

    fn request(&mut self, kind: &str, _data: Value) -> Option<u64> {
        self.requests.push(kind.into());
        let id = self.requests.len() as u64;
        let data = match kind {
            "GetRecordStatus" => json!({ "outputActive": self.current.is_some() }),
            "GetRecordDirectory" => json!({ "recordDirectory": self.root }),
            "StartRecord" => {
                let starts = self.count("StartRecord");
                let path = self.root.join(format!("owned-{starts}.mkv"));
                fs::write(&path, "game recording").unwrap();
                self.current = Some(path);
                if starts.is_multiple_of(2) {
                    self.record_event("STARTED", "");
                }
                json!({})
            }
            "StopRecord" if self.ignores_stop => return Some(id),
            "StopRecord" => {
                let current = self.current.take().unwrap();
                let path = self.report_path.clone().unwrap_or(current);
                let event = match self.mismatch {
                    true => self.root.join("different.mkv"),
                    false => path.clone(),
                };
                self.record_event("STOPPED", event.to_str().unwrap());
                json!({ "outputPath": path })
            }
            "GetSceneItemId" => json!({ "sceneItemId": 42 }),
            _ => json!({}),
        };
        self.answers.push_back(Answer::Response(id, Ok(data)));
        if kind == "StartRecord" && !self.count("StartRecord").is_multiple_of(2) {
            self.record_event("STARTED", "");
        }
        Some(id)
    }
}

struct Fixture {
    root: TempDir,
    session: ObsSession,
    transport: Fake,
    now: Instant,
}

impl Fixture {
    fn new(host: &str, mode: i32, delay: i32) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.obs_ws_host = host.into();
        config.obs_ws_rec_mode = mode;
        config.obs_ws_rec_stop_wait = delay;
        config.obs_commands = vec![
            ObsControlCommand::new("PLAY_START", "StartRecord", "", ""),
            ObsControlCommand::new("PLAY_END", "StopRecord", "", ""),
            ObsControlCommand::new("RESULT_START", "SetScene", "Result", ""),
            ObsControlCommand::new("RESULT_START", "ShowSource", "Result", "Summary"),
        ];
        let transport = Fake {
            root: root.path().canonicalize().unwrap(),
            is_ready: true,
            requests: Vec::new(),
            answers: VecDeque::new(),
            current: None,
            report_path: None,
            mismatch: false,
            ignores_stop: false,
        };
        let now = Instant::now();
        let mut fixture = Self {
            root,
            session: ObsSession::new(&config),
            transport,
            now,
        };
        fixture.session.ready(&mut fixture.transport, now);
        fixture
    }

    fn drain(&mut self) {
        let (session, transport) = (&mut self.session, &mut self.transport);
        loop {
            session.tick(transport, self.now);
            match transport.answers.pop_front() {
                Some(Answer::Response(id, response)) => {
                    session.response(transport, self.now, id, response);
                }
                Some(Answer::Event(data)) => {
                    session.event(transport, self.now, "RecordStateChanged", &data);
                }
                None => return,
            }
        }
    }

    fn enter(&mut self, state: &str) {
        self.session
            .state_changed(&mut self.transport, self.now, state);
        self.drain();
    }

    fn end_play(&mut self) {
        self.session.play_ended(&mut self.transport, self.now);
        self.drain();
    }

    fn close(&mut self) {
        self.session.begin_close(&mut self.transport, self.now);
        self.drain();
        self.session.finish_close();
        let entries = fs::read_dir(self.root.path()).unwrap();
        for entry in entries {
            assert!(
                entry.unwrap().path().is_file(),
                "identity links are removed"
            );
        }
    }

    fn current(&self) -> PathBuf {
        self.transport.current.clone().unwrap()
    }
}

#[test]
fn delayed_stops_are_flushed_by_a_retry() {
    let mut fixture = Fixture::new("localhost", 1, 5000);
    fixture.enter("PLAY");
    let first = fixture.current();
    fixture.end_play();
    fixture.enter("RESULT");
    assert_eq!(fixture.transport.count("StopRecord"), 0);
    assert_eq!(fixture.transport.count("SetSceneItemEnabled"), 1);
    fixture.enter("PLAY");
    assert_eq!(fixture.transport.count("StopRecord"), 1);
    assert_eq!(fixture.transport.count("StartRecord"), 2);
    assert!(!first.exists());
    let marked = fixture.current();
    fixture.session.keep_recording(true);
    fixture.end_play();
    fixture.close();
    assert_eq!(fixture.transport.count("StopRecord"), 2);
    assert!(marked.exists());

    let mut fixture = Fixture::new("localhost", 2, 0);
    fixture.enter("PLAY");
    let recording = fixture.current();
    fixture.end_play();
    assert_eq!(fixture.transport.count("StopRecord"), 1);
    assert!(recording.exists());
    fixture.session.keep_recording(false);
    fixture.close();
    assert!(recording.exists());
}

#[test]
fn recordings_of_others_are_left_alone() {
    let mut fixture = Fixture::new("localhost", 1, 0);
    let manual = fixture.root.path().join("manual.mkv");
    fs::write(&manual, "manual").unwrap();
    fixture.transport.current = Some(manual.clone());
    fixture.enter("PLAY");
    fixture.end_play();
    fixture.close();
    assert_eq!(fixture.transport.count("StartRecord"), 0);
    assert_eq!(fixture.transport.count("StopRecord"), 0);
    assert!(manual.exists());

    // The ownership does not survive a lost connection.
    let mut fixture = Fixture::new("localhost", 1, 5000);
    fixture.enter("PLAY");
    let original = fixture.current();
    fixture.end_play();
    fixture.transport.is_ready = false;
    fixture.session.disconnected();
    fixture.enter("RESULT");
    fixture.transport.is_ready = true;
    fixture.session.ready(&mut fixture.transport, fixture.now);
    fixture.drain();
    assert_eq!(fixture.transport.count("SetSceneItemEnabled"), 1);
    fixture.close();
    assert_eq!(fixture.transport.count("StopRecord"), 0);
    assert!(original.exists());

    // Paths of another computer are never deleted here.
    let mut fixture = Fixture::new("192.0.2.1", 1, 0);
    fixture.enter("PLAY");
    let recording = fixture.current();
    fixture.close();
    assert_eq!(fixture.transport.count("StopRecord"), 1);
    assert!(recording.exists());
}

#[test]
fn unverified_files_are_kept() {
    let mut fixture = Fixture::new("localhost", 1, 0);
    let existing = fixture.root.path().join("old.mkv");
    fs::write(&existing, "existing").unwrap();
    fixture.transport.report_path = Some(existing.clone());
    fixture.enter("PLAY");
    fixture.close();
    assert_eq!(fs::read_to_string(existing).unwrap(), "existing");

    let mut fixture = Fixture::new("localhost", 1, 0);
    fixture.enter("PLAY");
    let recording = fixture.current();
    fixture.end_play();
    fs::rename(&recording, fixture.root.path().join("renamed.mkv")).unwrap();
    fs::write(&recording, "game recording").unwrap();
    fixture.close();
    assert!(recording.exists());

    let mut fixture = Fixture::new("localhost", 1, 0);
    fixture.enter("PLAY");
    let recording = fixture.current();
    fixture.transport.mismatch = true;
    fixture.close();
    assert!(recording.exists());

    let mut fixture = Fixture::new("localhost", 1, 0);
    fixture.enter("PLAY");
    let recording = fixture.current();
    fixture.transport.ignores_stop = true;
    fixture
        .session
        .begin_close(&mut fixture.transport, fixture.now);
    fixture.drain();
    assert!(!fixture.session.is_idle());
    fixture.session.finish_close();
    assert!(recording.exists());
}

struct Wire(WebSocket<TcpStream>);

impl Wire {
    fn accept(listener: &TcpListener) -> Self {
        let (stream, _) = listener.accept().unwrap();
        let timeout = Some(Duration::from_secs(10));
        stream.set_read_timeout(timeout).unwrap();
        let mut wire = Self(tungstenite::accept(stream).unwrap());
        let salts = json!({ "salt": "salt", "challenge": "challenge" });
        wire.send(&json!({ "op": 0, "d": { "rpcVersion": 1, "authentication": salts } }));
        let identify = wire.receive().unwrap();
        assert_eq!(identify["op"], 1);
        // Expected value of the Java test
        let expected = "VBq4oJYHmPPiUPOgV7plUbnlg+g3GXDz09R0/ZksMN4=";
        assert_eq!(identify["d"]["authentication"], expected);
        wire.send(&json!({ "op": 2, "d": { "negotiatedRpcVersion": 1 } }));
        wire
    }

    fn send(&mut self, packet: &Value) {
        self.0.send(Message::text(packet.to_string())).unwrap();
    }

    fn receive(&mut self) -> Option<Value> {
        loop {
            if let Message::Text(text) = self.0.read().ok()? {
                return serde_json::from_str(&text).ok();
            }
        }
    }

    fn request(&mut self, kind: &str) -> Value {
        let packet = self.receive().unwrap();
        assert_eq!(
            (&packet["op"], &packet["d"]["requestType"]),
            (&json!(6), &json!(kind))
        );
        packet["d"].clone()
    }

    fn respond(&mut self, request: &Value, data: Value) {
        self.send(&json!({ "op": 7, "d": {
            "requestType": request["requestType"],
            "requestId": request["requestId"],
            "requestStatus": { "result": true, "code": 100 },
            "responseData": data,
        } }));
    }

    fn respond_items(&mut self, request: &Value) {
        let scene = request["requestData"]["sceneName"].as_str().unwrap();
        let items = json!([{ "sourceName": format!("{scene} source") }]);
        self.respond(request, json!({ "sceneItems": items }));
    }

    fn scene(&mut self) -> String {
        let request = self.request("SetCurrentProgramScene");
        self.respond(&request, json!({}));
        request["requestData"]["sceneName"].as_str().unwrap().into()
    }
}

fn listen() -> (TcpListener, Config) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = Config::default();
    config.obs_ws_host = "127.0.0.1".into();
    config.obs_ws_port = listener.local_addr().unwrap().port().into();
    config.obs_ws_pass = "fixture-password".into();
    config.obs_commands = vec![
        ObsControlCommand::new("PLAY_START", "SetScene", "Play", ""),
        ObsControlCommand::new("RESULT_START", "SetScene", "Result", ""),
        ObsControlCommand::new("MAIN_END", "SetScene", "Exit", ""),
    ];
    (listener, config)
}

#[test]
fn a_probe_lists_the_scenes() {
    let (listener, config) = listen();
    let server = thread::spawn(move || {
        let mut wire = Wire::accept(&listener);
        let request = wire.request("GetVersion");
        wire.respond(&request, json!({ "obsVersion": "Fixture OBS" }));
        let request = wire.request("GetSceneList");
        let scenes = json!([{ "sceneName": "Play" }, { "sceneName": "Result" }]);
        wire.respond(&request, json!({ "scenes": scenes }));
        let requests = ["GetSceneItemList"; 2].map(|kind| wire.request(kind));
        // Answers out of order still reach their own request.
        requests
            .iter()
            .rev()
            .for_each(|request| wire.respond_items(request));
        while wire.receive().is_some() {}
    });
    let info = inspect(&config).unwrap();
    assert_eq!(info.version, "Fixture OBS");
    let expected = ["Play", "Result"].map(|name| (name.into(), vec![format!("{name} source")]));
    assert_eq!(info.scenes, expected);
    server.join().unwrap();
}

#[test]
fn a_lost_connection_is_made_again() {
    let (listener, config) = listen();
    let (offline, reports) = channel();
    let (reapplied, results) = channel();
    let server = thread::spawn(move || {
        let mut wire = Wire::accept(&listener);
        assert_eq!(wire.scene(), "Play");
        drop(wire);
        offline.send(()).unwrap();
        let mut wire = Wire::accept(&listener);
        assert_eq!(wire.scene(), "Result");
        reapplied.send(()).unwrap();
        assert_eq!(wire.scene(), "Exit");
        assert!(wire.receive().is_none());
    });
    let mut controller = ObsController::start(&config).unwrap();
    controller.state_changed(MainStateType::Play);
    reports.recv_timeout(Duration::from_secs(10)).unwrap();
    // Let the controller notice the end; it retries after a second.
    thread::sleep(Duration::from_millis(200));
    controller.state_changed(MainStateType::Result);
    results.recv_timeout(Duration::from_secs(10)).unwrap();
    controller.close();
    server.join().unwrap();
}

fn serve(silent_first: bool, again: Sender<()>) -> Config {
    let (listener, config) = listen();
    thread::spawn(move || {
        let mut wires = Vec::new();
        if silent_first {
            // Connected, but nobody reads.
            wires.push(Wire::accept(&listener));
        }
        let mut wire = Wire::accept(&listener);
        wire.request("SetCurrentProgramScene");
        again.send(()).unwrap();
        while wire.receive().is_some() {}
        again.send(()).unwrap();
    });
    config
}

#[test]
fn silence_ends_a_connection_but_slow_requests_do_not() {
    let interval = Duration::from_millis(300);
    for silent_first in [true, false] {
        let (again, reports) = channel();
        let config = serve(silent_first, again);
        let mut controller = ObsController::with_ping_interval(&config, interval).unwrap();
        controller.state_changed(MainStateType::Play);
        reports.recv_timeout(Duration::from_secs(10)).unwrap();
        if !silent_first {
            assert!(
                reports.recv_timeout(interval * 4).is_err(),
                "still connected"
            );
        }
        controller.close();
    }
}

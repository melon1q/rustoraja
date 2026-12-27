//! The download service with a downloader in another process. This program is its own downloader.

use std::cell::Cell;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use std::{env, process, thread};

use beatoraja::download::downloader_error::{
    CANCELLED, HOST_CRASHED, HOST_REJECTED, HOST_UNAVAILABLE, NOT_FOUND,
};
use beatoraja::download::{
    self, DownloadRequest, DownloaderError, Event, SongDownloadService, SubmitResult,
};
use beatoraja::song::SongData;
use beatoraja::tool::external_tool_manager::{self, Purpose};
use beatoraja::tool::tool_process::{CallError, Listener};
use beatoraja::tool::tool_registry::{Lifecycle, Tool, current_os};
use md5::Md5;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DOWNLOADER: &str = "--downloader";

/// Behaves as `hints.title` says and returns the path in `hints.url` as the downloaded chart.
fn run_downloader(mode: &str, pid: Option<&str>) {
    if let Some(file) = pid {
        fs::write(file, process::id().to_string()).unwrap();
    }
    let send = |message: Value| {
        let mut out = io::stdout().lock();
        writeln!(out, "{message}")
            .and_then(|()| out.flush())
            .unwrap();
    };
    let result = |id: &Value, result: Value| {
        send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    };
    let error = |id: &Value, code: i32, message: &str, data: Value| {
        let error = json!({"code": code, "message": message, "data": data});
        send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
    };
    let notify = |method: &str, params: Value| {
        send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    };
    let mut slow = Value::Null;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let (id, params) = (&request["id"], &request["params"]);
        match request["method"].as_str().unwrap() {
            "initialize" => match mode {
                "init-hang" => {}
                "init-null" => result(id, Value::Null),
                "init-exit" => process::exit(1),
                _ if params["protocolVersion"] == 1
                    && params["bmsRoots"]
                        .as_array()
                        .is_some_and(|roots| !roots.is_empty()) =>
                {
                    result(id, json!({"maxConcurrent": 4}));
                }
                _ => error(id, -32602, "bad\ninitialize", Value::Null),
            },
            "shutdown" => {
                result(id, json!({}));
                return;
            }
            "$/cancelRequest" => {
                if params["id"] == slow {
                    error(&slow, CANCELLED, "cancelled", Value::Null);
                }
            }
            "download" if mode == "no-read" => thread::sleep(Duration::from_secs(60)),
            "download" => {
                let hints = &params["hints"];
                let path = &hints["url"];
                match hints["title"].as_str().unwrap() {
                    "ok" => {
                        eprintln!("downloading {path}");
                        let progress = json!({
                            "id": id, "receivedBytes": 1 << 20, "message": "progress",
                        });
                        notify("download/progress", progress);
                        result(id, json!({"files": [path]}));
                    }
                    "added" => {
                        // appendUrl には登録してはいけないパスを渡す
                        let files = json!([path, hints["appendUrl"], "relative.bms"]);
                        notify("library/added", json!({"files": files}));
                        notify("library/added", json!({"files": "not an array"}));
                        error(id, NOT_FOUND, "not found", Value::Null);
                    }
                    "notfound" => {
                        let data = json!({"fallbackUrl": "https://example.com/song"});
                        error(id, NOT_FOUND, "not found", data);
                    }
                    "crash" => process::exit(3),
                    "garbage" => println!("this is not json"),
                    "slow" => slow = id.clone(),
                    "progress" => {
                        let progress =
                            json!({"id": id, "receivedBytes": 3 << 20, "totalBytes": 9 << 20});
                        notify("download/progress", progress);
                    }
                    "hang" => {}
                    _ => error(id, -32004, "unknown behavior", Value::Null),
                }
            }
            _ => error(id, -32601, "Method not found", Value::Null),
        }
    }
}

struct Test {
    directory: tempfile::TempDir,
    root: PathBuf,
    counter: Cell<u32>,
}

impl Test {
    fn count(&self) -> u32 {
        self.counter.set(self.counter.get() + 1);
        self.counter.get()
    }

    fn tool(&self, id: &str, protocol: i32, arguments: &[&str]) -> Tool {
        let tools = self.directory.path().join("tools");
        let program = env::current_exe().unwrap().display().to_string();
        let mut command = vec![program, DOWNLOADER.into()];
        command.extend(arguments.iter().map(|&argument| argument.into()));
        let manifest = json!({
            "manifestVersion": 1, "id": id, "name": "Test", "version": "1",
            "lifecycle": "persistent",
            "capabilities": {"song.download": [1], "library.notify": [1]},
            "rpc": {"protocol": [protocol], "command": {current_os(): command}},
        });
        fs::create_dir_all(tools.join(id)).unwrap();
        fs::write(tools.join(id).join("tool.json"), manifest.to_string()).unwrap();
        download::find(&tools, id).unwrap()
    }

    fn service(&self, tool: Tool) -> SongDownloadService {
        let root = self.root.display().to_string();
        SongDownloadService::new(tool, move || vec![root.clone()], "test")
    }

    fn chart(&self, folder: impl AsRef<Path>, name: &str) -> PathBuf {
        let folder = self.root.join(folder);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        fs::write(&file, format!("#TITLE chart {}\n", self.count())).unwrap();
        file
    }

    fn failing(&self, behavior: &str) -> SongData {
        let mut song = SongData::default();
        song.md5 = format!("{:032x}", self.count());
        song.title = behavior.into();
        song
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A song whose hash is the one of `file`
fn song(behavior: &str, file: &Path) -> SongData {
    let mut song = SongData::default();
    song.md5 = hex(&Md5::digest(fs::read(file).unwrap()));
    song.title = behavior.into();
    song.url = Some(file.display().to_string());
    song
}

fn submit(service: &SongDownloadService, song: &SongData) -> SubmitResult {
    service.submit(DownloadRequest::new(song, None).unwrap())
}

fn wait_until(what: &str, seconds: u64, mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !condition() {
        assert!(Instant::now() < end, "Timeout: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn next_event(service: &SongDownloadService, seconds: u64) -> Event {
    let mut events = Vec::new();
    wait_until("an event", seconds, || {
        events = service.drain_events();
        !events.is_empty()
    });
    assert_eq!(events.len(), 1, "{events:?}");
    events.remove(0)
}

fn error(event: Event) -> DownloaderError {
    match event {
        Event::Failed { error, .. } => error,
        event => panic!("{event:?}"),
    }
}

fn next_error(service: &SongDownloadService) -> i32 {
    error(next_event(service, 15)).code
}

fn folders(event: Event) -> Vec<String> {
    match event {
        Event::Completed { folders, .. } | Event::LibraryAdded { folders } => folders,
        event => panic!("{event:?}"),
    }
}

fn download_flow(test: &Test) {
    let service = test.service(test.tool("fake", 1, &[]));
    let folder = |name: &str| [test.root.join(name).display().to_string()];
    let chart = test.chart("[artist]song", "chart.bms");
    let good = song("ok", &chart);
    // Requests wait until the downloader has started
    assert_eq!(submit(&service, &good), SubmitResult::Queued);
    assert!(service.is_active(&good));
    service.start();
    assert_eq!(folders(next_event(&service, 15)), folder("[artist]song"));
    assert!(!service.is_active(&good) && service.status_text().is_none());

    let outside = test.chart(test.directory.path().join("outside"), "h.bms");
    let mut added = song("added", &test.chart("added by gui", "g.bms"));
    added.appendurl = Some(outside.display().to_string());
    submit(&service, &added);
    let mut events = Vec::new();
    wait_until("the answer", 15, || {
        events.extend(service.drain_events());
        matches!(events.last(), Some(Event::Failed { .. }))
    });
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(error(events.remove(1)).code, NOT_FOUND);
    assert_eq!(folders(events.remove(0)), folder("added by gui"));

    let hanging = song("hang", &test.chart("hang", "a.bme"));
    assert_eq!(submit(&service, &hanging), SubmitResult::Queued);
    assert_eq!(submit(&service, &hanging), SubmitResult::AlreadyQueued);
    assert_eq!(service.status_text().unwrap(), "downloading: hang");

    let missing = test.failing("notfound");
    submit(&service, &missing);
    let not_found = error(next_event(&service, 15));
    assert_eq!(
        (not_found.code, &*not_found.message),
        (NOT_FOUND, "not found")
    );
    let url = service.fallback_url(&missing);
    assert_eq!(url.as_deref(), Some("https://example.com/song"));
    assert_eq!(service.fallback_url(&hanging), None);

    let mut other = good.clone();
    let mismatch = test.chart("mismatch", "b.bms");
    other.url = Some(mismatch.display().to_string());
    submit(&service, &other);
    assert_eq!(next_error(&service), HOST_REJECTED, "other hash");

    let mut both = good.clone();
    both.set_sha256("0".repeat(64));
    submit(&service, &both);
    assert_eq!(
        next_error(&service),
        HOST_REJECTED,
        "SHA-256 takes precedence"
    );
    both.set_sha256(hex(&Sha256::digest(fs::read(&chart).unwrap())));
    submit(&service, &both);
    assert_eq!(folders(next_event(&service, 15)), folder("[artist]song"));

    submit(&service, &song("ok", &outside));
    assert_eq!(next_error(&service), HOST_REJECTED, "outside the BMS root");
    #[cfg(unix)]
    {
        let link = test.root.join("link.bms");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        submit(&service, &song("ok", &link));
        assert_eq!(next_error(&service), HOST_REJECTED, "symbolic link");
    }

    let slow = test.failing("slow");
    submit(&service, &slow);
    service.cancel(&slow);
    assert_eq!(next_error(&service), CANCELLED);

    // 応答待ちは失敗し、再起動後は処理を続ける
    let crash = test.failing("crash");
    submit(&service, &crash);
    let mut lost = Vec::new();
    wait_until("the lost requests", 15, || {
        lost.extend(service.drain_events());
        lost.len() == 2
    });
    assert!(
        lost.into_iter()
            .all(|event| error(event).code == HOST_CRASHED)
    );
    submit(&service, &song("ok", &test.chart("after-crash", "e.bms")));
    assert_eq!(folders(next_event(&service, 15)), folder("after-crash"));

    submit(&service, &test.failing("progress"));
    submit(&service, &test.failing("hang"));
    let expected = "downloading: progress 3MB / 9MB (+1)";
    wait_until("the progress", 5, || {
        service.status_text().unwrap() == expected
    });

    let start = Instant::now();
    service.close();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(submit(&service, &good), SubmitResult::Unavailable);
    assert_eq!(service.drain_events(), []);
}

fn restarts_after_a_protocol_violation(test: &Test) {
    let service = test.service(test.tool("garbage", 1, &[]));
    service.start();
    submit(&service, &test.failing("garbage"));
    assert_eq!(next_error(&service), HOST_CRASHED);
    submit(
        &service,
        &song("ok", &test.chart("after-garbage", "f.bmson")),
    );
    assert_eq!(folders(next_event(&service, 15)).len(), 1);
}

/// 1秒後と5秒後の再起動まで確認する
fn restarts_after_a_crash_at_the_start(test: &Test) {
    let pid = test.directory.path().join("exit.pid");
    let service = test.service(test.tool("exit", 1, &["init-exit", pid.to_str().unwrap()]));
    let start = Instant::now();
    service.start();
    let mut pids = Vec::new();
    wait_until("three starts", 15, || {
        let pid = fs::read_to_string(&pid).unwrap_or_default();
        if !pid.is_empty() && !pids.contains(&pid) {
            pids.push(pid);
        }
        pids.len() == 3
    });
    assert!(start.elapsed() >= Duration::from_secs(6) && service.is_available());
}

fn disabled_downloaders(test: &Test) {
    let mut service = test.service(test.tool("future", 2, &[]));
    let waiting = test.failing("ok");
    submit(&service, &waiting);
    service.start();
    let expect_disabled = |service: &SongDownloadService| {
        let mut events = Vec::new();
        wait_until("the downloader is disabled", 10, || {
            events.extend(service.drain_events());
            matches!(events.last(), Some(Event::Disabled { .. }))
        });
        assert!(!service.is_available());
        assert_eq!(
            submit(service, &test.failing("ok")),
            SubmitResult::Unavailable
        );
        events
    };
    let events = expect_disabled(&service);
    assert_eq!(error(events[0].clone()).code, HOST_UNAVAILABLE);

    service = test.service(test.tool("invalid", 1, &["init-null"]));
    service.start();
    assert_eq!(expect_disabled(&service).len(), 1);

    // Refuses to start without a song folder
    service = SongDownloadService::new(test.tool("refusing", 1, &[]), Vec::new, "test");
    service.start();
    let events = expect_disabled(&service);
    let message = "ダウンローダーの初期化に失敗しました: bad initialize".into();
    assert_eq!(events, [Event::Disabled { message }]);
}

fn close_while_starting(test: &Test) {
    let pid = test.directory.path().join("hang.pid");
    let service = test.service(test.tool("hang", 1, &["init-hang", pid.to_str().unwrap()]));
    service.start();
    let read = || fs::read_to_string(&pid).unwrap_or_default();
    wait_until("the downloader starts", 5, || !read().is_empty());
    service.close();
    let is_running = || {
        let command = Command::new("kill").args(["-0", &read()]).output();
        command.unwrap().status.success()
    };
    if cfg!(unix) {
        wait_until("the downloader exits", 2, || !is_running());
    }
}

struct Ignore;

impl Listener for Ignore {
    fn notification(&self, _: &str, _: &Value) {}
}

fn blocked_pipe(test: &Test) {
    let tool = test.tool("blocked", 1, &["no-read"]);
    let lifecycle = Lifecycle::Persistent;
    let process = external_tool_manager::start(&tool, "song.download", lifecycle, &[], Ignore);
    let process = process.unwrap();
    // Several MiB exceed the pipe buffer. The downloader stops reading at the first download.
    let start = Instant::now();
    for _ in 0..512 {
        let params = json!({"payload": "x".repeat(8192)});
        let timeout = Duration::from_secs(1);
        process.call("download", Some(params), Some(timeout), |_, result| {
            assert_eq!(result, Err(CallError::Lost("Timeout: download".into())));
        });
    }
    assert!(
        start.elapsed() < Duration::from_millis(900),
        "The caller was blocked"
    );
    wait_until("deadlines end the downloader", 4, || {
        process.is_terminated()
    });
}

fn checks_from_the_launcher(test: &Test) {
    let check = |tool: &Tool, roots: &[String]| {
        external_tool_manager::check(tool, Purpose::Download, roots, "")
    };
    let roots = [test.root.display().to_string()];
    let tool = test.tool("checked", 1, &[]);
    check(&tool, &roots).unwrap();
    assert_eq!(
        check(&tool, &[]).unwrap_err().to_string(),
        "bad\ninitialize"
    );
    assert!(check(&test.tool("null", 1, &["init-null"]), &roots).is_err());
    assert!(check(&test.tool("future", 2, &[]), &roots).is_err());
}

fn main() {
    let arguments: Vec<_> = env::args().skip(1).collect();
    if arguments
        .first()
        .is_some_and(|argument| argument == DOWNLOADER)
    {
        let mode = arguments.get(1).map_or("", String::as_str);
        return run_downloader(mode, arguments.get(2).map(String::as_str));
    }
    type Scenario = (&'static str, fn(&Test));
    let scenarios: [Scenario; 7] = [
        ("download_flow", download_flow),
        (
            "restarts_after_a_protocol_violation",
            restarts_after_a_protocol_violation,
        ),
        (
            "restarts_after_a_crash_at_the_start",
            restarts_after_a_crash_at_the_start,
        ),
        ("disabled_downloaders", disabled_downloaders),
        ("close_while_starting", close_while_starting),
        ("blocked_pipe", blocked_pipe),
        ("checks_from_the_launcher", checks_from_the_launcher),
    ];
    thread::scope(|scope| {
        for (name, scenario) in scenarios {
            scope.spawn(move || {
                let directory = tempfile::tempdir().unwrap();
                let root = directory.path().canonicalize().unwrap().join("bms");
                fs::create_dir(&root).unwrap();
                scenario(&Test {
                    directory,
                    root,
                    counter: Cell::new(0),
                });
                println!("{name} ... ok");
            });
        }
    });
}

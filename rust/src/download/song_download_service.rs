use std::collections::VecDeque;
use std::ffi::OsStr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use log::{Level, info, log, warn};
use serde_json::{Value, json};

use super::downloader_error::{CANCELLED, HOST_CRASHED, HOST_UNAVAILABLE};
use super::{DownloadRequest, DownloaderError, downloaded_chart_validator};
use crate::java_text::utf16_prefix;
use crate::song::SongData;
use crate::tool::external_tool_manager::{self, absolute_roots};
use crate::tool::tool_process::{CallError, Listener, ToolProcess};
use crate::tool::tool_registry::{Lifecycle, Tool};

pub const PROTOCOL_VERSION: i32 = 1;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const RESTART_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];
const MAX_CONCURRENT_LIMIT: i64 = 16;
const MAX_FALLBACK_URLS: usize = 256;
const MAX_LOG_LINE: usize = 2000;
const MAX_MESSAGE: usize = 200;

/// [`SongDownloadService::submit`] の結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitResult {
    /// 要求を受け付けた
    Queued,
    /// 同じ譜面を既に処理中
    AlreadyQueued,
    /// ダウンローダーを利用できない
    Unavailable,
}

/// メインスレッドへ渡す出来事
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// ダウンロードと検証が終わった。`folders` を楽曲データベースへ登録する
    Completed {
        request: DownloadRequest,
        folders: Vec<String>,
    },
    Failed {
        request: DownloadRequest,
        error: DownloaderError,
    },
    /// ダウンローダーが要求によらず楽曲を配置した(`library/added`)。`folders` を楽曲データベースへ登録する
    LibraryAdded { folders: Vec<String> },
    /// ダウンローダーを使えなくなった
    Disabled { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Ready,
    Restarting,
    Disabled,
    Closed,
}

struct Job {
    request: DownloadRequest,
    call: i64,
    message: Option<String>,
    received_bytes: Option<i64>,
    total_bytes: Option<i64>,
}

/// ダウンローダーを管理するスレッドの仕事
enum Task {
    Finished(i64, Result<Value, CallError>),
    /// 何番目に起動したプロセスが終わったか
    Terminated(usize, String),
    Close,
}

type Roots = dyn Fn() -> Vec<String> + Send + Sync;

/// 外部楽曲ダウンローダーへの要求を管理する。
///
/// 要求の順番待ち、同じ譜面の重複防止、同時実行数の制御、異常終了時の再起動、応答の検証を受け持つ。
/// 結果は [`Self::drain_events`] でメインスレッドが受け取り、楽曲データベースの更新を行う。
/// 仕様は `docs/song-downloader-protocol-ja.md` を参照
pub struct SongDownloadService(Arc<Shared>);

struct Shared {
    tool: Tool,
    bmsroot: Box<Roots>,
    host_version: String,
    tasks: Sender<Task>,
    state: Mutex<State>,
}

struct State {
    phase: Phase,
    /// 開始するときにスレッドへ渡す
    receiver: Option<Receiver<Task>>,
    process: Option<Arc<ToolProcess>>,
    launches: usize,
    restarts: usize,
    max_concurrent: usize,
    waiting: VecDeque<Job>,
    running: Vec<Job>,
    /// ハッシュとURL。古いものから順
    fallback_urls: Vec<(String, String)>,
    events: Vec<Event>,
}

fn clean(text: &str) -> String {
    let text = text.replace(|c: char| c.is_ascii_control(), " ");
    utf16_prefix(&text, MAX_MESSAGE).into()
}

fn to_error(error: CallError) -> DownloaderError {
    let error = match error {
        CallError::Remote(error) => error,
        CallError::Lost(reason) => return DownloaderError::new(HOST_CRASHED, reason),
    };
    let code = error["code"].as_i64().unwrap_or(-32603);
    let code = code.clamp(i32::MIN.into(), i32::MAX.into()) as i32;
    let url = error["data"]["fallbackUrl"].as_str().filter(|url| {
        url.encode_utf16().count() <= 4096
            && (url.starts_with("https://") || url.starts_with("http://"))
    });
    DownloaderError {
        code,
        message: clean(error["message"].as_str().unwrap_or_default()),
        fallback_url: url.map(str::to_owned),
    }
}

impl SongDownloadService {
    /// - `bmsroot`: 楽曲ルートの供給元(検証のたびに参照する)
    /// - `host_version`: `initialize` で渡す本体のバージョン
    pub fn new(
        tool: Tool,
        bmsroot: impl Fn() -> Vec<String> + Send + Sync + 'static,
        host_version: &str,
    ) -> Self {
        let (tasks, receiver) = channel();
        Self(Arc::new(Shared {
            tool,
            bmsroot: Box::new(bmsroot),
            host_version: host_version.into(),
            tasks,
            state: Mutex::new(State {
                phase: Phase::Starting,
                receiver: Some(receiver),
                process: None,
                launches: 0,
                restarts: 0,
                max_concurrent: 1,
                waiting: VecDeque::new(),
                running: Vec::new(),
                fallback_urls: Vec::new(),
                events: Vec::new(),
            }),
        }))
    }

    /// ダウンローダーを起動する(非同期)
    pub fn start(&self) {
        let mut state = self.0.state();
        if !state.is_available() {
            return;
        }
        let Some(tasks) = state.receiver.take() else {
            return;
        };
        let shared = self.0.clone();
        let name = format!("downloader-{}", shared.tool.id);
        let thread = thread::Builder::new().name(name);
        let spawned = thread.spawn(move || shared.run(&tasks));
        if let Err(error) = spawned {
            state.disable(&error.to_string());
        }
    }

    /// 要求を受け付けられる状態か(再起動中も含む)
    pub fn is_available(&self) -> bool {
        self.0.state().is_available()
    }

    /// 譜面のダウンロードを要求する
    pub fn submit(&self, request: DownloadRequest) -> SubmitResult {
        let mut state = self.0.state();
        if !state.is_available() {
            return SubmitResult::Unavailable;
        }
        if state.jobs().any(|job| job.request.is_same_chart(&request)) {
            return SubmitResult::AlreadyQueued;
        }
        state.waiting.push_back(Job {
            request,
            call: -1,
            message: None,
            received_bytes: None,
            total_bytes: None,
        });
        self.0.dispatch(&mut state);
        SubmitResult::Queued
    }

    /// 譜面の要求が処理中(順番待ちを含む)か
    pub fn is_active(&self, song: &SongData) -> bool {
        let state = self.0.state();
        state.jobs().any(|job| job.request.is_for_song(song))
    }

    /// 譜面の要求を取り消す。応答待ちなら `$/cancelRequest` を送る
    pub fn cancel(&self, song: &SongData) {
        let state = &mut *self.0.state();
        let waiting = std::mem::take(&mut state.waiting);
        for job in waiting {
            if job.request.is_for_song(song) {
                state.events.push(Event::Failed {
                    request: job.request,
                    error: DownloaderError::new(CANCELLED, "取り消しました"),
                });
            } else {
                state.waiting.push_back(job);
            }
        }
        if let Some(process) = &state.process {
            for job in state
                .running
                .iter()
                .filter(|job| job.request.is_for_song(song))
            {
                process.cancel(job.call);
            }
        }
    }

    /// 直近の失敗でダウンローダーが示した、配布サイト等のURL
    pub fn fallback_url(&self, song: &SongData) -> Option<String> {
        let state = self.0.state();
        [song.sha256(), &song.md5].into_iter().find_map(|hash| {
            let hash = hash.to_lowercase();
            let mut urls = state.fallback_urls.iter();
            let (_, url) = urls.find(|(key, _)| !hash.is_empty() && *key == hash)?;
            Some(url.clone())
        })
    }

    /// 画面に表示する進捗。処理中の要求がなければ `None`
    pub fn status_text(&self) -> Option<String> {
        const MB: i64 = 1024 * 1024;
        let state = self.0.state();
        let job = state.running.first().or(state.waiting.front())?;
        let mut text = format!("downloading: {}", job.request.display_name());
        if let Some(message) = &job.message {
            text += &format!(" {message}");
        } else if let Some(received) = job.received_bytes.filter(|&bytes| bytes >= 0) {
            text += &format!(" {}MB", received / MB);
            if let Some(total) = job.total_bytes.filter(|&bytes| bytes > 0) {
                text += &format!(" / {}MB", total / MB);
            }
        }
        let others = state.jobs().count() - 1;
        if others > 0 {
            text += &format!(" (+{others})");
        }
        Some(text)
    }

    /// 溜まった出来事を取り出す(メインスレッドから呼ぶ)
    pub fn drain_events(&self) -> Vec<Event> {
        std::mem::take(&mut self.0.state().events)
    }

    /// ダウンローダーを終了させる。応答待ちの要求は破棄する
    pub fn close(&self) {
        let process = {
            let mut state = self.0.state();
            if state.phase == Phase::Closed {
                return;
            }
            state.phase = Phase::Closed;
            state.waiting.clear();
            state.running.clear();
            state.process.take()
        };
        if let Some(process) = process {
            self.0.shutdown(&process);
        }
        let _ = self.0.tasks.send(Task::Close);
    }
}

impl Drop for SongDownloadService {
    fn drop(&mut self) {
        self.close();
    }
}

impl State {
    fn is_available(&self) -> bool {
        !matches!(self.phase, Phase::Disabled | Phase::Closed)
    }

    fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.waiting.iter().chain(&self.running)
    }

    fn disable(&mut self, message: &str) {
        if self.phase == Phase::Closed {
            return;
        }
        self.phase = Phase::Disabled;
        for job in std::mem::take(&mut self.waiting) {
            self.events.push(Event::Failed {
                request: job.request,
                error: DownloaderError::new(HOST_UNAVAILABLE, message),
            });
        }
        self.events.push(Event::Disabled {
            message: message.into(),
        });
        warn!("{message}");
    }

    fn remember_fallback(&mut self, request: &DownloadRequest, url: &str) {
        for hash in [request.sha256(), request.md5()].into_iter().flatten() {
            self.fallback_urls.retain(|(key, _)| key != hash);
            self.fallback_urls.push((hash.into(), url.into()));
        }
        let extra = self.fallback_urls.len().saturating_sub(MAX_FALLBACK_URLS);
        self.fallback_urls.drain(..extra);
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn shutdown(&self, process: &ToolProcess) {
        if let Err(error) = process.shutdown(SHUTDOWN_TIMEOUT) {
            info!("[downloader:{}] {error}", self.tool.id);
        }
    }

    /// 起動と再起動、応答の処理をする専用のスレッド
    fn run(self: &Arc<Self>, tasks: &Receiver<Task>) {
        let mut launch = Some(Instant::now());
        loop {
            let task = match launch {
                Some(time) => {
                    let wait = time.saturating_duration_since(Instant::now());
                    tasks.recv_timeout(wait)
                }
                None => tasks.recv().map_err(RecvTimeoutError::from),
            };
            match task {
                Err(RecvTimeoutError::Timeout) => {
                    let failure = self.launch();
                    launch = failure.and_then(|reason| self.schedule_restart(&reason));
                }
                Ok(Task::Finished(call, result)) => self.finish(call, result),
                Ok(Task::Terminated(launched, reason)) => {
                    let is_current = {
                        let state = self.state();
                        launched == state.launches && state.process.is_some()
                    };
                    if is_current {
                        launch = self.schedule_restart(&reason);
                    }
                }
                Ok(Task::Close) | Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// 再起動が必要なら、その理由を返す
    fn launch(self: &Arc<Self>) -> Option<String> {
        let tool = &self.tool;
        let Some(protocol) = tool.select_protocol(&[PROTOCOL_VERSION]) else {
            let name = &tool.name;
            let message = format!("ダウンローダー {name} は対応していないプロトコルです");
            self.state().disable(&message);
            return None;
        };
        let launched = {
            let mut state = self.state();
            if !state.is_available() {
                return None;
            }
            state.launches += 1;
            state.launches
        };
        let listener = ProcessListener {
            launched,
            tool: tool.id.clone(),
            notifies_library: tool.supports("library.notify", 1),
            service: Arc::downgrade(self),
        };
        let version = PROTOCOL_VERSION.to_string();
        let environment = [("BEATORAJA_DOWNLOADER_PROTOCOL", OsStr::new(&version))];
        let lifecycle = Lifecycle::Persistent;
        let process =
            external_tool_manager::start(tool, "song.download", lifecycle, &environment, listener);
        let process = match process {
            Ok(process) => Arc::new(process),
            Err(error) => {
                warn!("ダウンローダーを起動できません: {tool} : {error}");
                return Some(format!("起動できません: {error}"));
            }
        };
        {
            let mut state = self.state();
            if state.phase == Phase::Closed {
                drop(state);
                self.shutdown(&process);
                return None;
            }
            // `close` must also own the process while initialize is still pending.
            state.process = Some(process.clone());
        }
        let params = self.initialize_params(protocol);
        let failure = match process.request("initialize", Some(params), REQUEST_TIMEOUT) {
            Ok(result) if result.is_object() => {
                self.become_ready(&process, &result);
                return None;
            }
            Ok(_) => "ダウンローダーの初期化応答が不正です".to_owned(),
            // initialize をエラーで拒否した。再起動しても同じなので無効化する
            Err(error @ CallError::Remote(_)) => {
                let error = to_error(error);
                format!("ダウンローダーの初期化に失敗しました: {error}")
            }
            // 異常終了の場合は `Task::Terminated` で再起動する
            Err(CallError::Lost(_)) => return None,
        };
        self.shutdown(&process);
        self.state().disable(&failure);
        None
    }

    fn become_ready(self: &Arc<Self>, process: &Arc<ToolProcess>, result: &Value) {
        let concurrent = result["maxConcurrent"].as_i64().unwrap_or(1);
        let mut state = self.state();
        if state.phase == Phase::Closed {
            drop(state);
            return self.shutdown(process);
        }
        state.max_concurrent = concurrent.clamp(1, MAX_CONCURRENT_LIMIT) as usize;
        state.phase = Phase::Ready;
        info!("ダウンローダーを起動しました: {}", self.tool);
        self.dispatch(&mut state);
    }

    fn initialize_params(&self, protocol: i32) -> Value {
        json!({
            "protocolVersion": protocol,
            "host": {"name": "beatoraja", "version": self.host_version},
            "locale": locale(),
            "bmsRoots": absolute_roots(&(self.bmsroot)()),
            "capabilities": {"libraryAdded": true},
        })
    }

    fn dispatch(&self, state: &mut State) {
        // 異常終了した直後は再起動を待つ(順番待ちの要求は失敗させない)
        let process = state.process.clone();
        let process = process.filter(|process| !process.is_terminated());
        let Some(process) = process.filter(|_| state.phase == Phase::Ready) else {
            return;
        };
        while state.running.len() < state.max_concurrent
            && let Some(mut job) = state.waiting.pop_front()
        {
            let tasks = self.tasks.clone();
            job.call = process.call(
                "download",
                Some(job.request.to_params()),
                None,
                move |call, result| {
                    let _ = tasks.send(Task::Finished(call, result));
                },
            );
            info!("ダウンロード要求: {}", job.request.display_name());
            state.running.push(job);
        }
    }

    fn finish(&self, call: i64, result: Result<Value, CallError>) {
        let request = {
            let state = self.state();
            let job = state.running.iter().find(|job| job.call == call);
            let Some(job) = job else { return };
            job.request.clone()
        };
        let result = result.map_err(to_error).and_then(|result| {
            downloaded_chart_validator::validate(&result, &(self.bmsroot)(), &request)
        });
        let mut state = self.state();
        if state.phase == Phase::Closed {
            return;
        }
        state.running.retain(|job| job.call != call);
        let name = request.display_name();
        let event = match result {
            Ok(folders) => {
                info!("ダウンロード完了: {name}");
                Event::Completed { request, folders }
            }
            Err(error) => {
                if let Some(url) = &error.fallback_url {
                    state.remember_fallback(&request, url);
                }
                warn!("ダウンロード失敗: {name} : {error} (code {})", error.code);
                Event::Failed { request, error }
            }
        };
        state.events.push(event);
        self.dispatch(&mut state);
    }

    /// 再起動する時刻。繰り返し失敗していれば無効にする
    fn schedule_restart(&self, reason: &str) -> Option<Instant> {
        let mut state = self.state();
        if !state.is_available() {
            return None;
        }
        state.process = None;
        let Some(&delay) = RESTART_DELAYS.get(state.restarts) else {
            state.disable(&format!(
                "ダウンローダーが繰り返し異常終了したため無効化しました: {reason}"
            ));
            return None;
        };
        state.restarts += 1;
        state.phase = Phase::Restarting;
        let milliseconds = delay.as_millis();
        warn!("ダウンローダーを {milliseconds}ms 後に再起動します: {reason}");
        Some(Instant::now() + delay)
    }
}

/// 環境変数の `ja_JP.UTF-8` を `ja-JP` の形にする
fn locale() -> String {
    let variables = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter();
    let mut locales = variables.filter_map(|name| std::env::var(name).ok());
    let locale = locales
        .find(|locale| !locale.is_empty())
        .unwrap_or_default();
    let name = locale.split(['.', '@']).next().unwrap_or_default();
    match name {
        "" | "C" | "POSIX" => "en".into(),
        name => name.replace('_', "-"),
    }
}

struct ProcessListener {
    launched: usize,
    tool: String,
    notifies_library: bool,
    service: Weak<Shared>,
}

impl ProcessListener {
    fn progress(&self, service: &Shared, params: &Value) {
        let mut state = service.state();
        let id = params["id"].as_i64();
        let Some(job) = state.running.iter_mut().find(|job| Some(job.call) == id) else {
            return;
        };
        job.received_bytes = params["receivedBytes"].as_i64();
        job.total_bytes = params["totalBytes"].as_i64();
        job.message = params["message"].as_str().map(clean);
    }
}

impl Listener for ProcessListener {
    fn notification(&self, method: &str, params: &Value) {
        let Some(service) = self.service.upgrade().filter(|_| params.is_object()) else {
            return;
        };
        match method {
            "download/progress" => self.progress(&service, params),
            "library/added" if self.notifies_library => {
                let roots = (service.bmsroot)();
                let folders = downloaded_chart_validator::added_folders(params, &roots);
                if !folders.is_empty() {
                    let event = Event::LibraryAdded { folders };
                    service.state().events.push(event);
                }
            }
            "log" => {
                let Some(text) = params["message"].as_str() else {
                    return;
                };
                let level = match params["level"].as_str() {
                    Some("error") => Level::Error,
                    Some("warn") => Level::Warn,
                    Some("debug") => Level::Debug,
                    _ => Level::Info,
                };
                let text = utf16_prefix(text, MAX_LOG_LINE);
                log!(level, "[downloader:{}] {text}", self.tool);
            }
            // 知らない通知は無視する
            _ => {}
        }
    }

    fn disconnected(&self, reason: &str) {
        if let Some(service) = self.service.upgrade() {
            let task = Task::Terminated(self.launched, reason.into());
            let _ = service.tasks.send(task);
        }
    }
}

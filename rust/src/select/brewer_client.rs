//! プレビュー作成ツールとの通信。描画スレッドからは呼ばない

use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::song::archive::Active;
use crate::tool::external_tool_manager::{self, supports_preview};
use crate::tool::tool_process::{CallError, Listener, ToolProcess};
use crate::tool::tool_registry::{Lifecycle, Tool};

/// 選択が変わったかどうかを調べる間隔
const POLL: Duration = Duration::from_millis(20);
/// ツールの登録が変わったかどうかを調べる間隔
const INSPECTION: Duration = Duration::from_secs(1);
/// The deadline also ends a process that nobody waits for any more.
const INITIALIZE_DEADLINE: Duration = Duration::from_secs(10);
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(11);
const GENERATE_TIMEOUT: Duration = Duration::from_secs(60);
const CANCEL_TIMEOUT: Duration = Duration::from_millis(500);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);

type Reply = Receiver<Result<Value, CallError>>;
type CurrentProcess = Arc<Mutex<Option<Arc<ToolProcess>>>>;

/// Jackson の `asBoolean`
pub(super) fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => value == "true",
        _ => false,
    }
}

enum Failure {
    /// The process has no unfinished generation: none was sent, or its terminal response was
    /// consumed.
    Cancelled,
    /// ツールがエラーを返した
    Remote(CallError),
    /// 接続を続けられない
    Broken(io::Error),
}

impl Failure {
    fn broken(reason: &str) -> Self {
        Self::Broken(io::Error::other(reason))
    }
}

impl From<CallError> for Failure {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Remote(_) => Self::Remote(error),
            CallError::Lost(_) => Self::Broken(io::Error::other(error)),
        }
    }
}

impl From<Failure> for io::Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Cancelled => Self::other("Selection changed"),
            Failure::Remote(error) => Self::other(error),
            Failure::Broken(error) => error,
        }
    }
}

/// 進み具合の通知だけを受け付ける
struct ProgressOnly(Arc<AtomicBool>);

impl Listener for ProgressOnly {
    fn notification(&self, method: &str, _: &Value) {
        if method != "task/progress" {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

enum State {
    /// The reply to initialize. It outlives the selection that started the process.
    Starting(Reply),
    /// `initialize` の結果
    Ready(Value),
}

struct Running {
    registration: Tool,
    process: Arc<ToolProcess>,
    /// 想定していない通知を受け取った
    is_violated: Arc<AtomicBool>,
    state: State,
}

fn call(
    process: &ToolProcess,
    method: &str,
    params: Value,
    deadline: Option<Duration>,
) -> (i64, Reply) {
    let (sender, reply) = channel();
    let id = process.call(method, Some(params), deadline, move |_, result| {
        // 待っていなければ、結果は要らない
        let _ = sender.send(result);
    });
    (id, reply)
}

impl Running {
    fn start(registration: Tool) -> io::Result<Self> {
        let is_violated = Arc::<AtomicBool>::default();
        let process = external_tool_manager::start(
            &registration,
            "preview.generate",
            Lifecycle::OnDemand,
            &[],
            ProgressOnly(is_violated.clone()),
        )?;
        let params = json!({"protocolVersion": 1, "host": {"name": "beatoraja"}});
        let (_, hello) = call(&process, "initialize", params, Some(INITIALIZE_DEADLINE));
        Ok(Self {
            registration,
            process: Arc::new(process),
            is_violated,
            state: State::Starting(hello),
        })
    }

    fn is_usable(&self) -> bool {
        !self.process.is_terminated() && !self.is_violated.load(Ordering::SeqCst)
    }

    fn is_registered(&self) -> bool {
        let tool = external_tool_manager::preview(&self.registration.directory);
        tool.is_ok_and(|tool| tool == self.registration)
    }

    fn require_registered(&self) -> Result<(), Failure> {
        { self.is_registered().then_some(()) }
            .ok_or_else(|| Failure::broken("Preview registration changed"))
    }

    /// `None` when the selection changed first
    fn wait(
        &self,
        reply: &Reply,
        active: &Active,
        timeout: Duration,
    ) -> Result<Option<Value>, Failure> {
        let start = Instant::now();
        let mut inspected = start;
        while active() {
            if start.elapsed() >= timeout {
                return Err(Failure::broken("Preview timed out"));
            }
            if self.is_violated.load(Ordering::SeqCst) {
                return Err(Failure::broken("Unexpected notification"));
            }
            if inspected.elapsed() >= INSPECTION {
                self.require_registered()?;
                inspected = Instant::now();
            }
            match reply.recv_timeout(POLL) {
                Ok(result) => return Ok(Some(result?)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Failure::broken("Tool exited"));
                }
            }
        }
        Ok(None)
    }

    fn initialize(&mut self, active: &Active) -> Result<&Value, Failure> {
        if let State::Starting(hello) = &self.state {
            // Scrolling through songs must not restart the process each time. The next one waits
            // for this reply.
            let reply = self.wait(hello, active, INITIALIZE_TIMEOUT)?;
            self.state = State::Ready(reply.ok_or(Failure::Cancelled)?);
        }
        match &self.state {
            State::Ready(capabilities) => Ok(capabilities),
            State::Starting(_) => Err(Failure::Cancelled),
        }
    }

    fn generate(
        &mut self,
        job: &Generation,
        seconds: i32,
        active: &Active,
    ) -> Result<Value, Failure> {
        let capabilities = self.initialize(active)?;
        let mode = job.mode;
        if !supports_preview(capabilities, mode) {
            return Err(Failure::broken(&format!("Missing {mode} WAV support")));
        }
        let mut params = json!({
            "outputDirectory": job.output.to_string_lossy(),
            "mode": mode,
            "preset": "auto",
            "duration": seconds,
            "type": "audio",
            "acceptedFormats": ["wav"],
            "chart": {"path": job.chart.to_string_lossy(), "sha256": job.sha256},
        });
        let policies = capabilities["missingPolicies"].as_array();
        if policies.is_some_and(|policies| policies.iter().any(|policy| policy == "skip")) {
            params["missing"] = "skip".into();
        }
        if is_truthy(&capabilities["audioReuse"]) {
            params["reuseKeys"] = json!(job.reuse_keys);
        }
        let result = self.request(params, active)?;
        if !result.is_object() {
            return Err(Failure::broken("Missing result"));
        }
        self.require_registered()?;
        Ok(result)
    }

    fn request(&self, params: Value, active: &Active) -> Result<Value, Failure> {
        if !active() {
            return Err(Failure::Cancelled);
        }
        let (id, reply) = call(&self.process, "preview/generate", params, None);
        if let Some(result) = self.wait(&reply, active, GENERATE_TIMEOUT)? {
            return Ok(result);
        }
        self.process.cancel(id);
        match reply.recv_timeout(CANCEL_TIMEOUT) {
            Ok(Ok(_) | Err(CallError::Remote(_))) => Err(Failure::Cancelled),
            Ok(Err(lost)) => Err(lost.into()),
            Err(_) => Err(Failure::broken("The tool did not cancel the preview")),
        }
    }
}

/// 起動したツール。設定が許せば、次の曲や次の選曲画面でも使う
///
/// Standalone sessions always shut the tool down after one job.
pub struct Session {
    allows_reuse: bool,
    running: Option<Running>,
    current: CurrentProcess,
}

/// 別のスレッドから、起動中のツールを強制的に終わらせる
pub struct AbortHandle(CurrentProcess);

impl AbortHandle {
    pub fn abort(&self) {
        let process = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let process = process.clone();
        if let Some(process) = process {
            process.close();
        }
    }
}

impl Session {
    pub fn new(allows_reuse: bool) -> Self {
        Self {
            allows_reuse,
            running: None,
            current: CurrentProcess::default(),
        }
    }

    pub fn abort_handle(&self) -> AbortHandle {
        AbortHandle(self.current.clone())
    }

    /// 起動中のツールのプロセス ID
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|running| running.process.pid())
    }

    fn set_running(&mut self, running: Option<Running>) {
        let process = running.as_ref().map(|running| running.process.clone());
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = process;
        self.running = running;
    }

    /// Revalidates the registration, even for cache hits.
    fn load(&mut self, directory: &Path) -> io::Result<Tool> {
        let tool = external_tool_manager::preview(directory);
        let is_kept = |running: &Running| {
            running.is_usable()
                && tool
                    .as_ref()
                    .is_ok_and(|tool| *tool == running.registration)
        };
        if !self.running.as_ref().is_some_and(is_kept) {
            self.close();
        }
        tool
    }

    /// 選曲画面に戻った。`provider` を使い続けられなければ終わらせる
    pub fn resume(&mut self, provider: Option<&str>) {
        let is_kept = |running: &Running| {
            Some(running.registration.id.as_str()) == provider
                && running.is_usable()
                && running.is_registered()
        };
        if !self.running.as_ref().is_some_and(is_kept) {
            self.close();
        }
    }

    pub fn close(&mut self) {
        if let Some(running) = &self.running {
            if matches!(running.state, State::Ready(_))
                && running.is_usable()
                && let Err(error) = running.process.shutdown(SHUTDOWN_TIMEOUT)
            {
                log::debug!("{}: {error}", running.registration.id);
            }
            running.process.close();
        }
        self.set_running(None);
    }

    fn release(&mut self, is_healthy: bool) {
        let Some(running) = &self.running else {
            return;
        };
        if !is_healthy {
            running.process.close();
        }
        let is_reusable = match &running.state {
            State::Starting(_) => true,
            State::Ready(capabilities) => capabilities["sessionReuse"] == true,
        };
        if !(self.allows_reuse && is_reusable && running.is_usable()) {
            self.close();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// ツールに頼む仕事
pub struct Generation<'a> {
    pub chart: &'a Path,
    pub sha256: &'a str,
    /// `preview.wav` を書き込むフォルダ
    pub output: &'a Path,
    pub mode: &'a str,
    /// これらの音声と同じになるなら、作らなくてよい
    pub reuse_keys: BTreeSet<&'a str>,
}

/// 1つの設定でプレビューを作る
pub struct BrewerClient<'a> {
    session: &'a mut Session,
    tool: Tool,
    seconds: i32,
}

impl<'a> BrewerClient<'a> {
    /// `directory` は `tools/<id>`
    pub fn new(session: &'a mut Session, directory: &Path, seconds: i32) -> io::Result<Self> {
        let tool = session.load(directory)?;
        Ok(Self {
            session,
            tool,
            seconds,
        })
    }

    pub fn version(&self) -> &str {
        &self.tool.version
    }

    pub fn seconds(&self) -> i32 {
        self.seconds
    }

    pub fn generate(&mut self, job: &Generation, active: &Active) -> io::Result<Value> {
        if !active() {
            return Err(Failure::Cancelled.into());
        }
        // Archive extraction or an idle quality upgrade may outlive the registration.
        if self.session.load(&self.tool.directory)? != self.tool {
            self.session.close();
            return Err(Failure::broken("Preview registration changed").into());
        }
        if !active() {
            return Err(Failure::Cancelled.into());
        }
        if self.session.running.is_none() {
            let running = Running::start(self.tool.clone())?;
            self.session.set_running(Some(running));
        }
        let Some(running) = &mut self.session.running else {
            return Err(Failure::broken("Tool exited").into());
        };
        let result = running.generate(job, self.seconds, active);
        let is_healthy = match &result {
            Ok(_) | Err(Failure::Cancelled) => true,
            Err(Failure::Remote(_)) => matches!(running.state, State::Ready(_)),
            Err(Failure::Broken(_)) => false,
        };
        self.session.release(is_healthy);
        Ok(result?)
    }
}

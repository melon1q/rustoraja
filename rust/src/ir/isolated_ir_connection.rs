use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use log::{info, warn};

use super::ir_worker_protocol::{Method, Request, Response};
use super::review::validate_chart;
use super::{
    IrAccount, IrChartData, IrConnection, IrCourseData, IrError, IrPlayerData, IrResult, IrReview,
    IrReviewState, IrScoreData, IrScoreSync, IrTableData, IrVersionInfo,
};
use crate::gdx_json;
use crate::preview::preview_guard;

const TIMEOUT: Duration = Duration::from_secs(30);

type WorkerFactory = dyn Fn() -> io::Result<Child> + Send + Sync;

/// [`IrConnection`] を別プロセスで実行するためのプロキシ実装。
///
/// 本体からは通常の [`IrConnection`] として扱えるが、実際の IR 実装は worker プロセスで動き、
/// stdin/stdout の1行 JSON で要求と応答をやり取りする。worker には stdin と stdout をパイプで渡す
pub struct IsolatedIrConnection {
    name: String,
    timeout: Duration,
    start: Box<WorkerFactory>,
    /// 要求は1つずつ送る
    requests: Mutex<()>,
    lifecycle: Mutex<Lifecycle>,
}

#[derive(Default)]
struct Lifecycle {
    worker: Option<Arc<Worker>>,
    last_login: Option<IrAccount>,
    closed: bool,
}

/// One worker process. Its pipes belong to one thread, so `stop` never waits for blocked I/O.
struct Worker {
    process: Mutex<Child>,
    requests: Mutex<Sender<String>>,
    responses: Mutex<Receiver<io::Result<Option<String>>>>,
    authenticated: Mutex<bool>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn exchange_line(
    input: &mut ChildStdin,
    output: &mut BufReader<ChildStdout>,
    request: &str,
) -> io::Result<Option<String>> {
    input.write_all(request.as_bytes())?;
    input.write_all(b"\n")?;
    input.flush()?;
    let mut line = Vec::new();
    let length = output.read_until(b'\n', &mut line)?;
    Ok((length > 0).then(|| String::from_utf8_lossy(&line).into_owned()))
}

impl Worker {
    fn new(mut process: Child, name: &str) -> io::Result<Self> {
        let pipes = process.stdin.take().zip(process.stdout.take());
        let Some((mut input, output)) = pipes else {
            return Err(io::Error::other("The worker has no pipes"));
        };
        let (requests, received) = channel::<String>();
        let (answers, responses) = channel();
        thread::Builder::new()
            .name(format!("isolated-ir-io-{name}"))
            .spawn(move || {
                let mut output = BufReader::new(output);
                for request in received {
                    let answer = exchange_line(&mut input, &mut output, &request);
                    if answers.send(answer).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            process: Mutex::new(process),
            requests: Mutex::new(requests),
            responses: Mutex::new(responses),
            authenticated: Mutex::new(false),
        })
    }

    fn is_alive(&self) -> bool {
        matches!(lock(&self.process).try_wait(), Ok(None))
    }

    /// 応答待ちの要求は、パイプが閉じて終わる
    fn stop(&self, name: &str) {
        let mut process = lock(&self.process);
        // 既に終わっていれば失敗する
        let _ = process.kill();
        if let Err(error) = process.wait() {
            warn!("IR worker termination failed : {name} : {error}");
        }
    }

    fn exchange(&self, request: &Request, timeout: Duration) -> Result<Response, String> {
        let request = serde_json::to_string(request).expect("requests contain only JSON values");
        let exited = || "IR worker exited".to_owned();
        lock(&self.requests).send(request).map_err(|_| exited())?;
        let line = match lock(&self.responses).recv_timeout(timeout) {
            Ok(Ok(Some(line))) => line,
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => return Err(exited()),
            // The content of requests and responses must not get into messages.
            Ok(Err(error)) => return Err(format!("IR worker error : {:?}", error.kind())),
            Err(RecvTimeoutError::Timeout) => return Err("IR worker timeout".into()),
        };
        let response = gdx_json::from_str::<Option<Response>>(&line);
        let response = response.map_err(|_| "IR worker error : invalid response")?;
        response.ok_or_else(|| "IR worker error : empty response".into())
    }
}

/// 応答と、要求を worker に送ったかどうか
struct Invocation {
    response: Response,
    attempted: bool,
}

impl Invocation {
    fn error(message: impl Into<String>, attempted: bool) -> Self {
        Self {
            response: Response::error(message),
            attempted,
        }
    }
}

fn present<T>(values: Vec<Option<T>>) -> Vec<T> {
    values.into_iter().flatten().collect()
}

impl IsolatedIrConnection {
    pub fn new(
        name: impl Into<String>,
        start: impl Fn() -> io::Result<Child> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            timeout: TIMEOUT,
            start: Box::new(start),
            requests: Mutex::default(),
            lifecycle: Mutex::default(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn is_current(&self, worker: &Arc<Worker>) -> bool {
        let lifecycle = lock(&self.lifecycle);
        let current = lifecycle.worker.as_ref();
        !lifecycle.closed && current.is_some_and(|current| Arc::ptr_eq(current, worker))
    }

    fn invalidate(&self, worker: &Arc<Worker>) {
        let mut lifecycle = lock(&self.lifecycle);
        let current = lifecycle.worker.as_ref();
        if current.is_some_and(|current| Arc::ptr_eq(current, worker)) {
            lifecycle.worker = None;
        }
        drop(lifecycle);
        worker.stop(&self.name);
    }

    /// Starts a fresh process when needed; authentication is restored by `execute` before any API
    /// call.
    fn ensure_worker(&self) -> Result<Arc<Worker>, String> {
        let old = {
            let mut lifecycle = lock(&self.lifecycle);
            if let Some(worker) = &lifecycle.worker
                && worker.is_alive()
            {
                return Ok(worker.clone());
            }
            lifecycle.worker.take()
        };
        if let Some(old) = old {
            old.stop(&self.name);
        }
        let worker = (self.start)().and_then(|process| Worker::new(process, &self.name));
        let worker = worker.map_err(|error| format!("IR worker error : {:?}", error.kind()))?;
        let worker = Arc::new(worker);
        let mut lifecycle = lock(&self.lifecycle);
        if !lifecycle.closed {
            lifecycle.worker = Some(worker.clone());
            info!("IR worker started : {}", self.name);
            return Ok(worker);
        }
        drop(lifecycle);
        worker.stop(&self.name);
        Err("IR connection closed".into())
    }

    fn execute(&self, request: &Request) -> Invocation {
        let _one_at_a_time = lock(&self.requests);
        let is_login = request.method == Method::Login;
        let account = {
            let mut lifecycle = lock(&self.lifecycle);
            if lifecycle.closed {
                return Invocation::error("IR connection closed", false);
            }
            if is_login {
                lifecycle.last_login = None;
            }
            lifecycle.last_login.clone()
        };
        if matches!(request.method, Method::SetReview | Method::GetReview) && account.is_none() {
            return Invocation::error("IR review requires login", false);
        }
        let worker = match self.ensure_worker() {
            Ok(worker) => worker,
            Err(message) => return Invocation::error(message, false),
        };
        if account.is_some()
            && !*lock(&worker.authenticated)
            && !matches!(request.method, Method::Login | Method::Register)
        {
            let mut login = Request::new(Method::Login);
            login.account = account;
            let failure = match worker.exchange(&login, self.timeout) {
                Ok(response) if response.succeeded => None,
                Ok(response) => Some(format!(
                    "IR worker reauthentication failed : {}",
                    response.message
                )),
                Err(message) => Some(message),
            };
            if let Some(message) = failure {
                self.invalidate(&worker);
                return Invocation::error(message, false);
            }
            *lock(&worker.authenticated) = true;
            info!("IR worker reauthenticated : {}", self.name);
        }
        // No request is replayed after this point, including read-only calls.
        let response = match worker.exchange(request, self.timeout) {
            Ok(response) => response,
            Err(message) => {
                self.invalidate(&worker);
                return Invocation::error(message, true);
            }
        };
        if !self.is_current(&worker) {
            return Invocation::error("IR connection closed", true);
        }
        if is_login {
            if response.succeeded {
                lock(&self.lifecycle)
                    .last_login
                    .clone_from(&request.account);
                *lock(&worker.authenticated) = true;
            } else {
                self.invalidate(&worker);
            }
        }
        Invocation {
            response,
            attempted: true,
        }
    }

    fn invoke(&self, request: &Request) -> IrResult<Response> {
        let response = self.execute(request).response;
        if response.succeeded {
            Ok(response)
        } else {
            Err(IrError::Failed(response.message))
        }
    }

    /// 送信系の要求。届いたかどうか分からない失敗を区別する
    fn submit(&self, request: &Request) -> IrResult<Response> {
        if preview_guard::blocks("ir submit") {
            return Err(IrError::failed("Not sent during skin preview"));
        }
        let result = self.execute(request);
        let response = result.response;
        if request.method == Method::SetReview && response.review_unsupported {
            Err(IrReview::unsupported())
        } else if response.succeeded {
            Ok(response)
        } else if result.attempted {
            Err(IrError::OutcomeUnknown(response.message))
        } else {
            Err(IrError::Failed(response.message))
        }
    }
}

impl IrConnection for IsolatedIrConnection {
    fn register(&self, account: &IrAccount) -> IrResult<IrPlayerData> {
        let mut request = Request::new(Method::Register);
        request.account = Some(account.clone());
        Ok(self.invoke(&request)?.player.unwrap_or_default())
    }

    fn login(&self, account: &IrAccount) -> IrResult<IrPlayerData> {
        let mut request = Request::new(Method::Login);
        request.account = Some(account.clone());
        Ok(self.invoke(&request)?.player.unwrap_or_default())
    }

    fn rivals(&self) -> IrResult<Vec<IrPlayerData>> {
        let response = self.invoke(&Request::new(Method::GetRivals))?;
        Ok(present(response.players))
    }

    fn table_data(&self) -> IrResult<Vec<IrTableData>> {
        let response = self.invoke(&Request::new(Method::GetTableDatas))?;
        Ok(present(response.tables))
    }

    fn play_data(
        &self,
        player: Option<&IrPlayerData>,
        chart: Option<&IrChartData>,
    ) -> IrResult<Vec<IrScoreData>> {
        let mut request = Request::new(Method::GetPlayData);
        request.player = player.cloned();
        request.chart = chart.cloned();
        Ok(present(self.invoke(&request)?.scores))
    }

    fn play_data_since(
        &self,
        player: Option<&IrPlayerData>,
        score_revision: i64,
    ) -> IrResult<IrScoreSync> {
        let mut request = Request::new(Method::GetPlayData);
        request.player = player.cloned();
        request.score_revision = score_revision;
        let response = self.invoke(&request)?;
        Ok(IrScoreSync {
            scores: present(response.scores),
            score_revision: response.score_revision,
            has_more: response.has_more,
        })
    }

    fn course_play_data(
        &self,
        player: Option<&IrPlayerData>,
        course: &IrCourseData,
    ) -> IrResult<Vec<IrScoreData>> {
        let mut request = Request::new(Method::GetCoursePlayData);
        request.player = player.cloned();
        request.course = Some(course.clone());
        Ok(present(self.invoke(&request)?.scores))
    }

    fn send_play_data(&self, chart: &IrChartData, score: &IrScoreData) -> IrResult<()> {
        let mut request = Request::new(Method::SendPlayData);
        request.chart = Some(chart.clone());
        request.score = Some(score.clone());
        self.submit(&request).map(drop)
    }

    fn review(&self, sha256: &str, ln_mode: i32) -> IrResult<Option<IrReviewState>> {
        let mut request = Request::new(Method::GetReview);
        request.review_sha256 = Some(validate_chart(sha256, ln_mode)?);
        request.review_ln_mode = ln_mode;
        let response = self.execute(&request).response;
        if response.review_unsupported {
            return Err(IrReviewState::unsupported());
        }
        if !response.succeeded {
            return Err(IrError::Failed(response.message));
        }
        let state = response.review_state;
        Ok(state.map(|state| state.to_state()).transpose()?)
    }

    fn set_review(&self, review: &IrReview) -> IrResult<Option<IrReviewState>> {
        let mut request = Request::new(Method::SetReview);
        request.review = Some(review.into());
        let state = self.submit(&request)?.review_state;
        Ok(state.map(|state| state.to_state()).transpose()?)
    }

    fn send_course_play_data(&self, course: &IrCourseData, score: &IrScoreData) -> IrResult<()> {
        let mut request = Request::new(Method::SendCoursePlayData);
        request.course = Some(course.clone());
        request.score = Some(score.clone());
        self.submit(&request).map(drop)
    }

    fn song_url(&self, chart: &IrChartData) -> Option<String> {
        let mut request = Request::new(Method::GetSongUrl);
        request.chart = Some(chart.clone());
        self.execute(&request).response.text
    }

    fn course_url(&self, course: &IrCourseData) -> Option<String> {
        let mut request = Request::new(Method::GetCourseUrl);
        request.course = Some(course.clone());
        self.execute(&request).response.text
    }

    fn player_url(&self, player: &IrPlayerData) -> Option<String> {
        let mut request = Request::new(Method::GetPlayerUrl);
        request.player = Some(player.clone());
        self.execute(&request).response.text
    }

    fn version_info(&self, current_version: &str) -> IrResult<Option<IrVersionInfo>> {
        let mut request = Request::new(Method::GetVersionInfo);
        request.current_version = Some(current_version.into());
        Ok(self.invoke(&request)?.version)
    }

    fn illegal_songs(&self) -> IrResult<Vec<String>> {
        let response = self.invoke(&Request::new(Method::GetIllegalSongs))?;
        Ok(present(response.illegal_songs))
    }

    /// Never waits for a running request.
    fn close(&self) {
        let mut lifecycle = lock(&self.lifecycle);
        lifecycle.closed = true;
        lifecycle.last_login = None;
        let worker = lifecycle.worker.take();
        drop(lifecycle);
        if let Some(worker) = worker {
            worker.stop(&self.name);
        }
    }
}

impl Drop for IsolatedIrConnection {
    fn drop(&mut self) {
        self.close();
    }
}

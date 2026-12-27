use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{fmt, thread};

use log::info;
use serde_json::{Value, json};

use super::strict_json;

/// 1行の長さの上限
pub const LIMIT: usize = 1 << 20;
const MAX_LOG_LINE: usize = 2000;

/// ツールからの通知を受け取る。読み取りスレッドから呼ばれる
pub trait Listener: Send + Sync {
    /// `params` がなければ `Value::Null`
    fn notification(&self, method: &str, params: &Value);

    /// 異常終了。[`ToolProcess::shutdown`] と [`ToolProcess::close`] による終了では呼ばれない
    fn disconnected(&self, _reason: &str) {}
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// ツールが返した JSON-RPC の `error`
    Remote(Value),
    /// 応答がないまま接続が終わった
    Lost(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remote(error) => f.write_str(error["message"].as_str().unwrap_or("RPC error")),
            Self::Lost(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for CallError {}

type Done = Box<dyn FnOnce(i64, Result<Value, CallError>) + Send>;

struct Pending {
    method: String,
    deadline: Option<Instant>,
    done: Done,
}

/// One NDJSON session. Neither the caller nor the response reader writes to a pipe.
pub struct ToolProcess(Arc<Session>);

struct Session {
    name: String,
    listener: Box<dyn Listener>,
    process: Mutex<Child>,
    pending: Mutex<HashMap<i64, Pending>>,
    /// 応答の期限が増えたか、終了した
    deadlines_changed: Condvar,
    writer: Mutex<Option<Sender<Value>>>,
    next: AtomicI64,
    terminated: AtomicBool,
    closing: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn message(method: &str, params: Option<Value>) -> Value {
    let mut message = json!({"jsonrpc": "2.0", "method": method});
    if let Some(params) = params {
        message["params"] = params;
    }
    message
}

impl ToolProcess {
    /// `process` の stdin, stdout, stderr はパイプにしておく
    pub fn new(
        name: &str,
        mut process: Child,
        listener: impl Listener + 'static,
    ) -> io::Result<Self> {
        let pipes = process.stdin.take().zip(process.stdout.take());
        let pipes = pipes.zip(process.stderr.take());
        let Some(((input, output), errors)) = pipes else {
            return Err(io::Error::other("The tool has no pipes"));
        };
        let (writer, requests) = channel();
        let session = Arc::new(Session {
            name: name.into(),
            listener: Box::new(listener),
            process: Mutex::new(process),
            pending: Mutex::default(),
            deadlines_changed: Condvar::new(),
            writer: Mutex::new(Some(writer)),
            next: AtomicI64::new(1),
            terminated: AtomicBool::new(false),
            closing: AtomicBool::new(false),
        });
        let this = Self(session);
        this.spawn("stderr", |session| session.read_log(errors))?;
        this.spawn("stdout", |session| session.read_messages(output))?;
        this.spawn("writer", |session| session.write(input, requests))?;
        this.spawn("deadline", |session| session.watch_deadlines())?;
        Ok(this)
    }

    fn spawn(&self, kind: &str, job: impl FnOnce(&Session) + Send + 'static) -> io::Result<()> {
        let session = self.0.clone();
        let thread = thread::Builder::new().name(format!("{}-{kind}", session.name));
        let spawned = thread.spawn(move || job(&session));
        if let Err(error) = &spawned {
            self.0.closing.store(true, Ordering::SeqCst);
            self.0.fail(&error.to_string());
        }
        spawned.map(drop)
    }

    pub fn is_terminated(&self) -> bool {
        self.0.terminated.load(Ordering::SeqCst)
    }

    pub fn pid(&self) -> u32 {
        lock(&self.0.process).id()
    }

    /// 要求を送り、その ID を返す。`done` は応答か接続の終わりに、その ID とともに一度だけ呼ばれる。
    /// `timeout` までに応答がなければ、接続ごと終わらせる
    pub fn call(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Option<Duration>,
        done: impl FnOnce(i64, Result<Value, CallError>) + Send + 'static,
    ) -> i64 {
        let session = &self.0;
        let id = session.next.fetch_add(1, Ordering::Relaxed);
        let mut pending = lock(&session.pending);
        // `fail` takes the pending calls after it has set this
        if session.terminated.load(Ordering::SeqCst) {
            drop(pending);
            done(id, Err(CallError::Lost("Tool exited".into())));
            return id;
        }
        let call = Pending {
            method: method.into(),
            deadline: timeout.map(|timeout| Instant::now() + timeout),
            done: Box::new(done),
        };
        pending.insert(id, call);
        drop(pending);
        session.deadlines_changed.notify_all();
        let mut request = message(method, params);
        request["id"] = id.into();
        session.send(request);
        id
    }

    /// [`Self::call`] の結果を待つ
    pub fn request(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let (sender, receiver) = channel();
        self.call(method, params, Some(timeout), move |_, result| {
            let _ = sender.send(result);
        });
        let result = receiver.recv();
        result.unwrap_or_else(|_| Err(CallError::Lost("Tool exited".into())))
    }

    /// 応答待ちの要求を取り消すように伝える
    pub fn cancel(&self, id: i64) {
        if lock(&self.0.pending).contains_key(&id) {
            self.0
                .send(message("$/cancelRequest", Some(json!({"id": id}))));
        }
    }

    /// 正常に終了するのを待つ。終了しなければ強制的に終わらせ、エラーを返す
    pub fn shutdown(&self, timeout: Duration) -> io::Result<()> {
        let session = &self.0;
        session.closing.store(true, Ordering::SeqCst);
        let end = Instant::now() + timeout;
        let result = self.request("shutdown", None, timeout);
        let exited = result.map(|_| {
            loop {
                let status = lock(&session.process).try_wait();
                match status {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(5)),
                    _ => break false,
                }
            }
        });
        self.close();
        match exited {
            Ok(true) => Ok(()),
            Ok(false) => {
                let name = &session.name;
                Err(io::Error::other(format!("{name} did not exit cleanly")))
            }
            Err(error) => Err(io::Error::other(format!("Shutdown failed: {error}"))),
        }
    }

    pub fn close(&self) {
        self.0.closing.store(true, Ordering::SeqCst);
        self.0.fail("Closed");
    }
}

impl Drop for ToolProcess {
    fn drop(&mut self) {
        self.close();
    }
}

impl Session {
    fn send(&self, message: Value) {
        if let Some(writer) = &*lock(&self.writer) {
            // 終了していれば届かなくてよい
            let _ = writer.send(message);
        }
    }

    fn write(&self, mut input: ChildStdin, requests: Receiver<Value>) {
        for request in requests {
            let mut line = request.to_string();
            let result = if line.len() > LIMIT {
                Err(io::Error::other("Oversize request"))
            } else {
                line.push('\n');
                input
                    .write_all(line.as_bytes())
                    .and_then(|()| input.flush())
            };
            if let Err(error) = result {
                return self.fail(&error.to_string());
            }
        }
    }

    fn watch_deadlines(&self) {
        let mut pending = lock(&self.pending);
        while !self.terminated.load(Ordering::SeqCst) {
            let deadlines = pending.values();
            let deadlines = deadlines.filter_map(|call| Some((call.deadline?, &call.method)));
            let Some((next, method)) = deadlines.min() else {
                pending = self
                    .deadlines_changed
                    .wait(pending)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let rest = next.saturating_duration_since(Instant::now());
            if rest.is_zero() {
                let reason = format!("Timeout: {method}");
                drop(pending);
                return self.fail(&reason);
            }
            let woken = self.deadlines_changed.wait_timeout(pending, rest);
            pending = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn receive(&self, node: &Value) -> Result<(), String> {
        if node["jsonrpc"].as_str() != Some("2.0") {
            return Err("Invalid JSON-RPC message".into());
        }
        let has = |name| node.get(name).is_some();
        if let Some(method) = node.get("method") {
            let method = method.as_str().filter(|_| !has("result") && !has("error"));
            let method = method.ok_or("Invalid notification")?;
            if node["id"].is_null() {
                self.listener.notification(method, &node["params"]);
            } else {
                self.send(json!({
                    "jsonrpc": "2.0",
                    "id": node["id"],
                    "error": {"code": -32601, "message": "Method not found"},
                }));
            }
            return Ok(());
        }
        let result = match (node.get("result"), node.get("error")) {
            (Some(result), None) => Ok(result.clone()),
            (None, Some(error)) if error.is_object() => Err(CallError::Remote(error.clone())),
            _ => return Err("Invalid response".into()),
        };
        let id = node["id"].as_i64().ok_or("Invalid response")?;
        let call = lock(&self.pending).remove(&id);
        let call = call.ok_or_else(|| format!("Unexpected response id: {id}"))?;
        (call.done)(id, result);
        Ok(())
    }

    fn read_messages(&self, output: ChildStdout) {
        let mut output = BufReader::new(output);
        let result = loop {
            let line = match read_line(&mut output, LIMIT, false) {
                Ok(Some(line)) if line.is_empty() => continue,
                Ok(Some(line)) => line,
                Ok(None)
                    if self.closing.load(Ordering::SeqCst) && lock(&self.pending).is_empty() =>
                {
                    return;
                }
                Ok(None) => break format!("{} disconnected", self.name),
                Err(error) => break error.to_string(),
            };
            let node = strict_json::parse(&line).map_err(|error| error.to_string());
            if let Err(reason) = node.and_then(|node| self.receive(&node)) {
                break reason;
            }
        };
        self.fail(&result);
    }

    fn read_log(&self, errors: ChildStderr) {
        let mut errors = BufReader::new(errors);
        while let Ok(Some(line)) = read_line(&mut errors, MAX_LOG_LINE, true) {
            info!("[{}] {}", self.name, String::from_utf8_lossy(&line));
        }
    }

    fn fail(&self, reason: &str) {
        let pending = {
            let mut pending = lock(&self.pending);
            if self.terminated.swap(true, Ordering::SeqCst) {
                return;
            }
            std::mem::take(&mut *pending)
        };
        self.deadlines_changed.notify_all();
        *lock(&self.writer) = None;
        {
            let mut process = lock(&self.process);
            // 既に終わっていれば失敗する
            let _ = process.kill();
            let _ = process.wait();
        }
        for (id, call) in pending {
            (call.done)(id, Err(CallError::Lost(reason.into())));
        }
        if !self.closing.load(Ordering::SeqCst) {
            self.listener.disconnected(reason);
        }
    }
}

/// `\n` までを1行として読む。末尾の `\r` は取り除く。EOF なら `None`。
/// 上限を超えた分は `truncate` なら捨て、違えば失敗する
fn read_line(input: &mut impl BufRead, max: usize, truncate: bool) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    if input
        .by_ref()
        .take(max as u64 + 1)
        .read_until(b'\n', &mut line)?
        == 0
    {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    } else if line.len() > max {
        if !truncate {
            return Err(ErrorKind::InvalidData.into());
        }
        line.truncate(max);
        input.skip_until(b'\n')?;
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(line))
}

#[test]
fn lines_are_limited() {
    let read = |mut text: &[u8], truncate| -> Vec<Option<String>> {
        let mut lines = Vec::new();
        while let Some(line) = read_line(&mut text, 4, truncate).transpose() {
            let is_error = line.is_err();
            lines.push(line.ok().map(|line| String::from_utf8(line).unwrap()));
            if is_error {
                break;
            }
        }
        lines
    };
    let lines = |texts: &[&str]| -> Vec<Option<String>> {
        texts.iter().map(|text| Some((*text).to_owned())).collect()
    };
    assert_eq!(
        read(b"a\r\n\nabcd\nx", false),
        lines(&["a", "", "abcd", "x"])
    );
    assert_eq!(read(b"abcdefgh\nab", true), lines(&["abcd", "ab"]));
    assert_eq!(read(b"abcde", false), [None]);
    assert_eq!(read(b"", false), []);
}

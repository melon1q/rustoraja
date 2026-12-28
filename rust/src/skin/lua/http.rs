//! スキンからの HTTP の取得

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::net::{IpAddr, Ipv6Addr, ToSocketAddrs};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use mlua::{Lua, MultiValue, Result, Table, Value};
use url::Url;

use super::files::split_lines;
use super::io::failure;
use super::values::{check_int, check_number, check_text, optional};

pub const DEFAULT_MAX_BYTES: usize = 1024 * 1024;
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// 一つのスキンが受け取って持っていられる大きさ
const MAX_RETAINED_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_TIMEOUT_MS: i32 = 1000;
const MAX_TIMEOUT_MS: i32 = 5000;
const MAX_REQUESTS: usize = 16;
const QUEUE_LENGTH: usize = 32;
const WORKERS: usize = 2;
const MAX_REDIRECTS: usize = 3;

pub fn timeout(millis: i32) -> Duration {
    Duration::from_millis(millis.clamp(1, MAX_TIMEOUT_MS) as u64)
}

pub fn checked_limit(bytes: f64) -> io::Result<usize> {
    if bytes.fract() == 0.0 && (1.0..=MAX_BYTES as f64).contains(&bytes) {
        Ok(bytes as usize)
    } else {
        let message = format!("HTTP max_bytes must be between 1 and {MAX_BYTES}");
        Err(io::Error::other(message))
    }
}

pub struct Reply {
    pub status: u16,
    location: Option<String>,
    pub body: Vec<u8>,
}

/// 本文は、成功したときだけ読む
fn get(url: &Url, timeout: Duration, max_bytes: usize, follows: bool) -> io::Result<Reply> {
    if !matches!(url.scheme(), "http" | "https") {
        let message = format!("unsupported scheme: {}", url.scheme());
        return Err(io::Error::other(message));
    }
    // 行き先を確かめて一つずつ辿るときは、プロキシも通さない
    let mut config = ureq::Agent::config_builder();
    if !follows {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config
        .timeout_connect(Some(timeout))
        .timeout_recv_response(Some(timeout))
        .timeout_recv_body(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(if follows { 20 } else { 0 })
        .max_redirects_will_error(false)
        .build()
        .into();
    let response = agent.get(url.as_str()).call();
    let response = response.map_err(ureq::Error::into_io)?;
    let status = response.status().as_u16();
    let location = response.headers().get("location");
    let location = location.and_then(|value| value.to_str().ok());
    let location = location.map(str::to_owned);
    let mut body = Vec::new();
    if (200..300).contains(&status) {
        let reader = response.into_body().into_reader();
        reader.take(max_bytes as u64 + 1).read_to_end(&mut body)?;
        if body.len() > max_bytes {
            let message = format!("HTTP response too large: limit={max_bytes}");
            return Err(io::Error::other(message));
        }
    }
    Ok(Reply {
        status,
        location,
        body,
    })
}

/// リダイレクトを辿って読む。状態が成功でなければ失敗にする
pub fn fetch(url: &str, timeout: Duration, max_bytes: usize) -> io::Result<Vec<u8>> {
    let reply = fetch_any(url, timeout, max_bytes)?;
    if reply.status >= 400 {
        return Err(io::Error::other(format!("HTTP status {}", reply.status)));
    }
    Ok(reply.body)
}

pub fn fetch_any(url: &str, timeout: Duration, max_bytes: usize) -> io::Result<Reply> {
    let url = Url::parse(url).map_err(io::Error::other)?;
    get(&url, timeout, max_bytes, true)
}

pub fn body_text(body: &[u8]) -> String {
    String::from_utf8_lossy(body).into_owned()
}

/// 認証情報のない HTTP/HTTPS の絶対 URL
pub fn validate_url(text: &str) -> io::Result<Url> {
    if text.encode_utf16().count() > 2048 {
        return Err(io::Error::other("Invalid HTTP URL length"));
    }
    let url = Url::parse(text).map_err(io::Error::other)?;
    let is_valid = matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.port() != Some(0);
    is_valid.then_some(url).ok_or_else(|| {
        io::Error::other("Only absolute HTTP/HTTPS URLs without credentials are allowed")
    })
}

/// インターネットで使われるアドレスか。家庭内などのアドレスには接続させない
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [a, b, c, _] = address.octets();
            !(a == 0 || a == 10 || a == 127 || a >= 224)
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 169 && b == 254)
                && !(a == 172 && (16..=31).contains(&b))
                && !(a == 192 && (b == 0 || b == 168))
                && !(a == 198 && matches!(b, 18 | 19 | 51))
                && !(a == 203 && b == 0 && c == 113)
        }
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(address) => is_public(IpAddr::V4(address)),
            None => is_public_v6(address),
        },
    }
}

/// グローバルユニキャストのうち、移行用と文書用を除いたもの
fn is_public_v6(address: Ipv6Addr) -> bool {
    let [a, b, ..] = address.segments();
    a & 0xe000 == 0x2000 && a != 0x2002 && !(a == 0x2001 && (b < 0x200 || b == 0x0db8))
}

fn check_destination(url: &Url) -> io::Result<()> {
    let host = url.host_str().unwrap_or_default();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(80);
    for address in (host, port).to_socket_addrs()? {
        if !is_public(address.ip()) {
            return Err(io::Error::other("Non-public HTTP destination denied"));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Outcome {
    status_code: u16,
    body: Vec<u8>,
    /// 成功なら `None`
    error: Option<String>,
}

impl Outcome {
    fn failed(error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            ..Self::default()
        }
    }
}

type CheckDestination = fn(&Url) -> io::Result<()>;

fn download(job: &Job) -> io::Result<Outcome> {
    let mut url = validate_url(&job.url)?;
    for redirects in 0..=MAX_REDIRECTS {
        if job.is_cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("HTTP request cancelled"));
        }
        (job.check)(&url)?;
        let reply = get(&url, job.timeout, job.max_bytes, false)?;
        if matches!(reply.status, 301 | 302 | 303 | 307 | 308) {
            let location = reply.location.filter(|_| redirects < MAX_REDIRECTS);
            let location =
                location.ok_or_else(|| io::Error::other("Invalid or excessive HTTP redirects"))?;
            let next = url.join(&location).map_err(io::Error::other)?;
            let next = validate_url(next.as_str())?;
            if url.scheme() == "https" && next.scheme() != "https" {
                return Err(io::Error::other("HTTPS downgrade denied"));
            }
            url = next;
            continue;
        }
        let is_successful = (200..300).contains(&reply.status);
        return Ok(Outcome {
            status_code: reply.status,
            body: reply.body,
            error: (!is_successful).then(|| format!("HTTP status {}", reply.status)),
        });
    }
    Err(io::Error::other("Too many HTTP redirects"))
}

struct Job {
    url: String,
    timeout: Duration,
    max_bytes: usize,
    check: CheckDestination,
    is_cancelled: AtomicBool,
    outcome: Mutex<Option<Outcome>>,
    /// 受け取ってよい大きさの予約
    reserved: AtomicUsize,
}

fn workers() -> &'static SyncSender<Arc<Job>> {
    static QUEUE: OnceLock<SyncSender<Arc<Job>>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel(QUEUE_LENGTH);
        let receiver = Arc::new(Mutex::new(receiver));
        for _ in 0..WORKERS {
            let receiver = Arc::clone(&receiver);
            let worker = thread::Builder::new().name("Skin HTTP".to_owned());
            if let Err(error) = worker.spawn(move || work(&receiver)) {
                log::warn!("スキンの HTTP を始められません : {error}");
            }
        }
        sender
    })
}

fn work(queue: &Mutex<Receiver<Arc<Job>>>) {
    loop {
        let Ok(job) = queue.lock().unwrap().recv() else {
            return;
        };
        let outcome = download(&job).unwrap_or_else(|error| Outcome::failed(error.to_string()));
        let size = outcome.body.len();
        job.reserved.store(size, Ordering::Relaxed);
        *job.outcome.lock().unwrap() = Some(outcome);
    }
}

struct Pending {
    job: Arc<Job>,
    deadline: Instant,
}

/// スキンが頼んだ取得。スキンが無くなると、まだ終わっていないものは取り消す
struct Requests {
    jobs: BTreeMap<i32, Pending>,
    /// 取り消したが、まだ動いているかもしれないもの
    cancelled: Vec<Arc<Job>>,
    next_id: i32,
    check: CheckDestination,
}

impl Requests {
    fn new(check: CheckDestination) -> Self {
        Self {
            jobs: BTreeMap::new(),
            cancelled: Vec::new(),
            next_id: 0,
            check,
        }
    }

    fn reserved(&mut self) -> usize {
        self.cancelled.retain(|job| Arc::strong_count(job) > 1);
        let jobs = self.jobs.values().map(|pending| &pending.job);
        let jobs = jobs.chain(&self.cancelled);
        jobs.map(|job| job.reserved.load(Ordering::Relaxed)).sum()
    }

    fn submit(&mut self, url: &str, timeout_ms: i32, max_bytes: usize) -> io::Result<i32> {
        if self.jobs.len() >= MAX_REQUESTS {
            return Err(io::Error::other(
                "HTTP request limit reached or skin disposed",
            ));
        }
        validate_url(url)?;
        if self.reserved() + max_bytes > MAX_RETAINED_BYTES {
            return Err(io::Error::other(format!(
                "HTTP retained response capacity exceeded: limit={MAX_RETAINED_BYTES}"
            )));
        }
        let timeout = timeout(timeout_ms);
        let job = Arc::new(Job {
            url: url.to_owned(),
            timeout,
            max_bytes,
            check: self.check,
            is_cancelled: AtomicBool::new(false),
            outcome: Mutex::new(None),
            reserved: AtomicUsize::new(max_bytes),
        });
        if workers().try_send(Arc::clone(&job)).is_err() {
            return Err(io::Error::other("HTTP queue full"));
        }
        loop {
            self.next_id = self.next_id.checked_add(1).unwrap_or(1);
            if !self.jobs.contains_key(&self.next_id) {
                break;
            }
        }
        let deadline = Instant::now() + timeout;
        self.jobs.insert(self.next_id, Pending { job, deadline });
        Ok(self.next_id)
    }

    fn stop(&mut self, job: Arc<Job>) {
        job.is_cancelled.store(true, Ordering::Relaxed);
        self.cancelled.push(job);
    }

    /// まだ終わっていなければ `None`。終わったものは一度だけ返す
    fn poll(&mut self, id: i32) -> Option<Outcome> {
        let Some(pending) = self.jobs.get(&id) else {
            return Some(Outcome::failed("Unknown or consumed HTTP request"));
        };
        let outcome = pending.job.outcome.lock().unwrap().take();
        let is_late = Instant::now() >= pending.deadline;
        if outcome.is_none() && !is_late {
            return None;
        }
        let pending = self.jobs.remove(&id)?;
        if outcome.is_none() {
            self.stop(pending.job);
        }
        Some(outcome.unwrap_or_else(|| Outcome::failed("HTTP request timed out")))
    }

    fn cancel(&mut self, id: i32) -> bool {
        let pending = self.jobs.remove(&id);
        let is_known = pending.is_some();
        if let Some(pending) = pending {
            self.stop(pending.job);
        }
        is_known
    }
}

impl Drop for Requests {
    fn drop(&mut self) {
        for pending in self.jobs.values() {
            pending.job.is_cancelled.store(true, Ordering::Relaxed);
        }
    }
}

fn get_lines(url: &Value, timeout_ms: &Value, max_bytes: &Value) -> Result<io::Result<String>> {
    let url = check_text(url)?;
    let timeout = timeout(optional(timeout_ms, DEFAULT_TIMEOUT_MS, check_int)?);
    let max_bytes = optional(max_bytes, DEFAULT_MAX_BYTES as f64, check_number)?;
    let body = checked_limit(max_bytes).and_then(|limit| fetch(&url, timeout, limit));
    Ok(body.map(|body| body_text(&body)))
}

/// `is_enabled` でなければ、非同期の取得はいつも失敗する
pub fn export(lua: &Lua, table: &Table, is_enabled: bool) -> Result<()> {
    use mlua::IntoLuaMulti;

    type Arguments = (Value, Value, Value);
    let lines =
        |lua: &Lua, (url, timeout, limit): Arguments| match get_lines(&url, &timeout, &limit)? {
            Ok(text) => (lua.create_sequence_from(split_lines(&text))?, true).into_lua_multi(lua),
            Err(error) => failure(lua, &error.to_string()),
        };
    table.set("http_get_lines", lua.create_function(lines)?)?;
    let text =
        |lua: &Lua, (url, timeout, limit): Arguments| match get_lines(&url, &timeout, &limit)? {
            Ok(text) => (split_lines(&text).join("\n"), true).into_lua_multi(lua),
            Err(error) => failure(lua, &error.to_string()),
        };
    table.set("http_get", lua.create_function(text)?)?;

    let requests = Rc::new(RefCell::new(Requests::new(check_destination)));
    let jobs = Rc::clone(&requests);
    let submit = move |lua: &Lua, (url, timeout, limit): Arguments| -> Result<MultiValue> {
        if !is_enabled {
            return failure(lua, "HTTP disabled");
        }
        let submit = || -> std::result::Result<i32, String> {
            let text = |error: mlua::Error| error.to_string();
            let url = check_text(&url).map_err(text)?;
            let timeout = optional(&timeout, DEFAULT_TIMEOUT_MS, check_int).map_err(text)?;
            let limit = optional(&limit, DEFAULT_MAX_BYTES as f64, check_number).map_err(text)?;
            let limit = checked_limit(limit).map_err(|error| error.to_string())?;
            let id = jobs.borrow_mut().submit(&url, timeout, limit);
            id.map_err(|error| error.to_string())
        };
        match submit() {
            Ok(id) => id.into_lua_multi(lua),
            Err(error) => failure(lua, &error),
        }
    };
    table.set("http_get_async", lua.create_function(submit)?)?;
    let jobs = Rc::clone(&requests);
    let poll = move |lua: &Lua, id: Value| {
        let id = check_int(&id)?;
        let outcome = if is_enabled {
            jobs.borrow_mut().poll(id)
        } else {
            Some(Outcome::failed("HTTP disabled"))
        };
        let status = match &outcome {
            None => "pending",
            Some(Outcome { error: None, .. }) => "completed",
            Some(_) => "failed",
        };
        let outcome = outcome.unwrap_or_default();
        let response = lua.create_table()?;
        response.set("status", status)?;
        response.set("status_code", outcome.status_code)?;
        response.set("error", outcome.error.unwrap_or_default())?;
        let lines = lua.create_sequence_from(split_lines(&body_text(&outcome.body)))?;
        response.set("lines", lines)?;
        Ok(response)
    };
    table.set("http_poll", lua.create_function(poll)?)?;
    let cancel = move |_: &Lua, id: Value| {
        let id = check_int(&id)?;
        Ok(is_enabled && requests.borrow_mut().cancel(id))
    };
    table.set("http_cancel", lua.create_function(cancel)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Write;
    use std::net::TcpListener;

    /// 要求ごとに決まった返事をするサーバー
    fn serve(replies: Vec<String>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        address
    }

    fn ok(body: &str) -> String {
        let length = body.len();
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}")
    }

    fn wait(requests: &mut Requests, id: i32) -> Outcome {
        loop {
            if let Some(outcome) = requests.poll(id) {
                return outcome;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn asynchronous_requests() {
        let redirect =
            "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let url = serve(vec![
            redirect.to_owned(),
            ok("a\r\nb"),
            ok("too long"),
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
        ]);
        let mut requests = Requests::new(|_| Ok(()));
        let id = requests.submit(&url, 5000, 100).unwrap();
        let outcome = wait(&mut requests, id);
        assert_eq!((outcome.status_code, outcome.error), (200, None));
        assert_eq!(outcome.body, b"a\r\nb");
        assert!(requests.poll(id).unwrap().error.is_some());

        let id = requests.submit(&url, 5000, 3).unwrap();
        let error = wait(&mut requests, id).error.unwrap();
        assert!(error.contains("too large"), "{error}");
        let id = requests.submit(&url, 5000, 3).unwrap();
        let outcome = wait(&mut requests, id);
        assert_eq!(outcome.error.as_deref(), Some("HTTP status 404"));
        assert_eq!(requests.reserved(), 0);
    }

    #[test]
    fn limits() {
        let mut requests = Requests::new(check_destination);
        for url in ["file:///a", "http://u:p@a.com/", "ftp://a.com", "x"] {
            assert!(requests.submit(url, 1, 1).is_err(), "{url}");
        }
        let id = requests.submit("http://127.0.0.1:1/", 5000, 1).unwrap();
        let error = wait(&mut requests, id).error.unwrap();
        assert_eq!(error, "Non-public HTTP destination denied");
        assert!(!requests.cancel(id));
        assert!(checked_limit(0.0).is_err() && checked_limit(1.5).is_err());
        assert_eq!(checked_limit(8.0).unwrap(), 8);
    }

    #[test]
    fn public_addresses() {
        for (address, expected) in [
            ("8.8.8.8", true),
            ("10.0.0.1", false),
            ("100.64.0.1", false),
            ("169.254.1.1", false),
            ("172.32.0.1", true),
            ("192.168.0.1", false),
            ("198.51.100.1", false),
            ("203.0.113.1", false),
            ("::1", false),
            ("::ffff:127.0.0.1", false),
            ("2001:db8::1", false),
            ("2002::1", false),
            ("2606:4700::1", true),
            ("fe80::1", false),
        ] {
            assert_eq!(is_public(address.parse().unwrap()), expected, "{address}");
        }
    }
}

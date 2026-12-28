//! IR connections in another process: restarts, timeouts and requests whose outcome is unknown.
//!
//! This program is its own worker. With `BEATORAJA_CLASSPATH` (the classes of the Java original and
//! of its tests) the same checks also run with a Java worker.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, process, thread};

use beatoraja::ir::ir_worker::serve;
use beatoraja::ir::{
    IrAccount, IrChartData, IrConnection, IrCourseData, IrError, IrFavoriteUpdate, IrPlayerData,
    IrResult, IrReview, IrReviewState, IrScoreData, IrTableData, IsolatedIrConnection,
};

const WORKER: &str = "--ir-worker";

/// Writes its calls to a file, and breaks in the way that `mode` says.
struct Worker {
    events: PathBuf,
    mode: String,
    reviews: bool,
    logged_in: Mutex<bool>,
    favorite: Mutex<i32>,
}

impl Worker {
    fn event(&self, text: &str) {
        let mut options = OpenOptions::new();
        let file = options.create(true).append(true).open(&self.events);
        let line = format!("{text}\n");
        file.unwrap().write_all(line.as_bytes()).unwrap();
    }

    fn when_logged_in<T>(&self, value: T) -> IrResult<T> {
        let logged_in = *self.logged_in.lock().unwrap();
        logged_in
            .then_some(value)
            .ok_or_else(|| IrError::failed("not logged in"))
    }

    fn submission(&self, method: &str) -> IrResult<()> {
        self.event(method);
        match self.mode.as_str() {
            "accept-hang" => pause(),
            "negative-response" => return Err(IrError::failed("Read timed out")),
            _ => {}
        }
        self.when_logged_in(())
    }
}

fn pause() {
    thread::sleep(Duration::from_secs(60));
}

impl IrConnection for Worker {
    fn register(&self, _: &IrAccount) -> IrResult<IrPlayerData> {
        Err(IrError::not_supported())
    }

    fn login(&self, account: &IrAccount) -> IrResult<IrPlayerData> {
        self.event(&format!("login:{}", account.id.as_deref().unwrap()));
        let logins = count(&self.events, |line| line.starts_with("login:"));
        if self.mode == "fail-reauth" && logins > 1 {
            return Err(IrError::failed("fixture authentication rejected"));
        }
        *self.logged_in.lock().unwrap() = true;
        Ok(IrPlayerData {
            id: account.id.clone(),
            ..IrPlayerData::default()
        })
    }

    fn rivals(&self) -> IrResult<Vec<IrPlayerData>> {
        self.event("rivals");
        match self.mode.as_str() {
            "crash" | "fail-reauth" => process::exit(7),
            "timeout" => pause(),
            _ => {}
        }
        self.when_logged_in(Vec::new())
    }

    fn table_data(&self) -> IrResult<Vec<IrTableData>> {
        self.event("tables");
        self.when_logged_in(Vec::new())
    }

    fn play_data(
        &self,
        _: Option<&IrPlayerData>,
        _: Option<&IrChartData>,
    ) -> IrResult<Vec<IrScoreData>> {
        self.when_logged_in(Vec::new())
    }

    fn course_play_data(
        &self,
        _: Option<&IrPlayerData>,
        _: &IrCourseData,
    ) -> IrResult<Vec<IrScoreData>> {
        self.when_logged_in(Vec::new())
    }

    fn send_play_data(&self, _: &IrChartData, _: &IrScoreData) -> IrResult<()> {
        self.submission("send")
    }

    fn review(&self, sha256: &str, ln_mode: i32) -> IrResult<Option<IrReviewState>> {
        if !self.reviews {
            return Err(IrReviewState::unsupported());
        }
        let favorite = *self.favorite.lock().unwrap();
        Ok(Some(IrReviewState::new(sha256, ln_mode, favorite)?))
    }

    fn set_review(&self, review: &IrReview) -> IrResult<Option<IrReviewState>> {
        if !self.reviews {
            return Err(IrReview::unsupported());
        }
        if let Some(update) = review.favorite() {
            let mut favorite = self.favorite.lock().unwrap();
            *favorite &= !update.flag();
            if update.selected() {
                *favorite |= update.flag();
            }
            let ln_mode = review.ln_mode().unwrap();
            return Ok(Some(IrReviewState::new(
                review.sha256(),
                ln_mode,
                *favorite,
            )?));
        }
        let or_null = |text: Option<String>| text.unwrap_or_else(|| "null".into());
        let sha256 = review.sha256();
        let level = or_null(review.level().map(|level| format!("{level:?}")));
        let comment = or_null(review.comment().map(str::to_owned));
        let ln_mode = or_null(review.ln_mode().map(|mode| mode.to_string()));
        self.submission(&format!("review:{sha256}:{level}:{comment}:null:{ln_mode}"))?;
        Ok(None)
    }

    fn send_course_play_data(&self, _: &IrCourseData, _: &IrScoreData) -> IrResult<()> {
        self.submission("course-send")
    }

    fn song_url(&self, chart: &IrChartData) -> Option<String> {
        Some(format!("http://example.com/{}", chart.title))
    }

    fn course_url(&self, _: &IrCourseData) -> Option<String> {
        None
    }

    fn player_url(&self, _: &IrPlayerData) -> Option<String> {
        None
    }
}

fn run_worker(events: PathBuf, mode: &str) {
    match mode {
        "no-read" => return pause(),
        "malformed" => {
            io::stdin().read_line(&mut String::new()).unwrap();
            println!("{{broken-json");
            return pause();
        }
        _ => {}
    }
    let worker = Worker {
        events,
        reviews: mode.starts_with("review-"),
        mode: mode.trim_start_matches("review-").into(),
        logged_in: Mutex::default(),
        favorite: Mutex::default(),
    };
    serve(&worker, io::stdin().lock(), io::stdout().lock()).unwrap();
}

fn count(events: &Path, condition: impl Fn(&str) -> bool) -> usize {
    let text = fs::read_to_string(events).unwrap_or_default();
    text.lines().filter(|line| condition(line)).count()
}

fn wait_for(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(5));
    }
}

fn account(id: &str) -> IrAccount {
    IrAccount {
        id: Some(id.into()),
        password: Some("fixture-secret".into()),
        name: Some("fixture".into()),
    }
}

struct Fixture {
    root: tempfile::TempDir,
    processes: Arc<Mutex<Vec<u32>>>,
    connection: IsolatedIrConnection,
}

/// The classes of the Java original, if its worker is used
type Java<'a> = Option<&'a str>;

fn start(java: Java, root: &Path, mode: &str) -> io::Result<Child> {
    let mut command = match java {
        Some(classpath) => {
            let mut command = Command::new("java");
            let class = "bms.player.beatoraja.ir.RecoveryIRConnection";
            command.args(["-cp", classpath, class]);
            command.arg(root.join("events")).arg(mode);
            command.stderr(Stdio::null());
            command
        }
        None => {
            let mut command = Command::new(env::current_exe()?);
            command.arg(WORKER).arg(root.join("events")).arg(mode);
            command
        }
    };
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
}

impl Fixture {
    fn new(java: Java, mode: &str) -> Self {
        Self::with_start(java, mode, || ())
    }

    fn with_start(java: Java, mode: &str, on_start: impl Fn() + Send + Sync + 'static) -> Self {
        let root = tempfile::tempdir().unwrap();
        let processes = Arc::<Mutex<Vec<u32>>>::default();
        let (started, directory, mode) =
            (processes.clone(), root.path().to_owned(), mode.to_owned());
        // A JVM needs more time to start
        let timeout = Duration::from_secs(if java.is_some() { 5 } else { 1 });
        let java = java.map(str::to_owned);
        let connection = IsolatedIrConnection::new("Recovery fixture", move || {
            on_start();
            let process = start(java.as_deref(), &directory, &mode)?;
            started.lock().unwrap().push(process.id());
            Ok(process)
        });
        Self {
            root,
            processes,
            connection: connection.with_timeout(timeout),
        }
    }

    fn login(&self) {
        self.connection.login(&account("user-a")).unwrap();
    }

    fn count(&self, name: &str) -> usize {
        count(&self.root.path().join("events"), |line| line == name)
    }

    fn started(&self) -> usize {
        self.processes.lock().unwrap().len()
    }

    /// Ends the first worker while no request is running.
    fn kill_worker(&self) {
        let id = self.processes.lock().unwrap()[0].to_string();
        let mut command = if cfg!(windows) {
            let mut command = Command::new("taskkill");
            command.args(["/F", "/PID", &id]);
            command
        } else {
            let mut command = Command::new("kill");
            command.args(["-9", &id]);
            command
        };
        assert!(command.stdout(Stdio::null()).status().unwrap().success());
        thread::sleep(Duration::from_millis(200));
    }

    fn send(&self) -> IrResult<()> {
        let (chart, score) = (IrChartData::default(), IrScoreData::default());
        self.connection.send_play_data(&chart, &score)
    }

    fn send_course(&self) -> IrResult<()> {
        let (course, score) = (IrCourseData::default(), IrScoreData::default());
        self.connection.send_course_play_data(&course, &score)
    }
}

fn is_unknown<T>(result: &IrResult<T>) -> bool {
    matches!(result, Err(IrError::OutcomeUnknown(_)))
}

fn login_is_restored_after_a_fault(java: Java) {
    for fault in ["crash", "timeout"] {
        let f = Fixture::new(java, fault);
        f.login();
        assert!(f.connection.rivals().is_err());
        f.connection.table_data().unwrap();
        assert_eq!(f.count("login:user-a"), 2);
        assert_eq!((f.count("rivals"), f.count("tables")), (1, 1));
        let sync = f.connection.play_data_since(None, 0).unwrap();
        assert_eq!(sync.score_revision, -1);
    }
    let f = Fixture::new(java, "normal");
    f.login();
    f.kill_worker();
    f.send().unwrap();
    assert_eq!((f.count("login:user-a"), f.count("send")), (2, 1));
}

fn only_the_latest_account_is_restored(java: Java) {
    let f = Fixture::new(java, "normal");
    f.login();
    f.connection.login(&account("user-b")).unwrap();
    f.kill_worker();
    f.connection.table_data().unwrap();
    assert_eq!((f.count("login:user-b"), f.count("login:user-a")), (2, 1));

    let f = Fixture::new(java, "fail-reauth");
    f.login();
    assert!(f.connection.rivals().is_err());
    let result = f.send();
    assert!(result.is_err() && !is_unknown(&result), "{result:?}");
    assert_eq!(f.count("send"), 0);
    assert!(f.connection.table_data().is_err());
    assert_eq!(f.count("tables"), 0);
}

fn submissions_are_never_sent_again(java: Java) {
    let f = Fixture::new(java, "accept-hang");
    f.login();
    assert!(is_unknown(&f.send()));
    f.connection.table_data().unwrap();
    assert_eq!((f.count("send"), f.count("login:user-a")), (1, 2));

    let f = Fixture::new(java, "negative-response");
    f.login();
    assert!(is_unknown(&f.send()));
    assert!(is_unknown(&f.send_course()));

    let f = Fixture::new(java, "malformed");
    assert!(is_unknown(&f.send()));
}

fn close_does_not_wait_for_a_request(java: Java) {
    let f = Fixture::new(java, "timeout");
    let f = Fixture {
        connection: f.connection.with_timeout(Duration::from_secs(20)),
        ..f
    };
    f.login();
    thread::scope(|scope| {
        let waiting = scope.spawn(|| f.connection.rivals());
        wait_for(|| f.count("rivals") > 0);
        let start = Instant::now();
        f.connection.close();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(waiting.join().unwrap().is_err());
    });
    assert!(f.connection.login(&account("other")).is_err());
    assert_eq!(f.started(), 1);
}

fn a_blocked_write_times_out(java: Java) {
    let f = Fixture::new(java, "no-read");
    let start = Instant::now();
    let version = "x".repeat(4 * 1024 * 1024);
    assert!(f.connection.version_info(&version).is_err());
    assert!(start.elapsed() < Duration::from_secs(15));
}

fn requests_of_several_threads_are_not_mixed(java: Java) {
    let f = Fixture::new(java, "normal");
    f.login();
    thread::scope(|scope| {
        for i in 0..12 {
            let f = &f;
            scope.spawn(move || {
                if i % 2 == 0 {
                    f.connection.rivals().map(drop).unwrap();
                } else {
                    f.connection.table_data().map(drop).unwrap();
                }
            });
        }
    });
    assert_eq!((f.count("login:user-a"), f.started()), (1, 1));
    assert_eq!((f.count("rivals"), f.count("tables")), (6, 6));
}

fn close_during_the_start_of_a_worker(java: Java) {
    let (entered, on_enter) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (entered, released) = (Mutex::new(entered), Mutex::new(released));
    let f = Fixture::with_start(java, "normal", move || {
        entered.lock().unwrap().send(()).unwrap();
        released.lock().unwrap().recv().unwrap();
    });
    thread::scope(|scope| {
        let login = scope.spawn(|| f.connection.login(&account("user-a")));
        on_enter.recv().unwrap();
        f.connection.close();
        release.send(()).unwrap();
        assert!(login.join().unwrap().is_err());
    });
}

fn reviews(java: Java) {
    let sha256 = "a".repeat(64);
    let level = |level, comment: Option<&str>, ln_mode| {
        IrReview::new(
            &sha256,
            Some(level),
            comment.map(str::to_owned),
            None,
            ln_mode,
        )
        .unwrap()
    };
    let favorite = |selected| {
        let update = IrFavoriteUpdate::new(16, selected).unwrap();
        IrReview::new(&sha256, None, None, Some(update), Some(2)).unwrap()
    };
    let f = Fixture::new(java, "normal");
    assert!(
        f.connection
            .set_review(&level(12.5, None, Some(2)))
            .is_err()
    );
    assert!(f.connection.review(&sha256, 2).is_err());
    assert_eq!(f.started(), 0, "a review needs a login first");
    f.login();
    assert_eq!(
        f.connection.review(&sha256, 2),
        Err(IrReviewState::unsupported())
    );
    let result = f.connection.set_review(&level(12.5, None, Some(2)));
    assert_eq!(result, Err(IrReview::unsupported()));
    f.send().unwrap();

    let f = Fixture::new(java, "review-normal");
    f.login();
    f.kill_worker();
    f.connection
        .set_review(&level(12.5, None, Some(2)))
        .unwrap();
    assert_eq!(f.count("login:user-a"), 2);
    assert_eq!(f.count(&format!("review:{sha256}:12.5:null:null:2")), 1);
    let state = |result: IrResult<Option<IrReviewState>>| result.unwrap().unwrap().favorite();
    assert_eq!(state(f.connection.set_review(&favorite(true))), 16);
    assert_eq!(state(f.connection.review(&sha256, 2)), 16);
    assert_eq!(state(f.connection.set_review(&favorite(false))), 0);
    assert_eq!(state(f.connection.review(&sha256, 2)), 0);
    f.connection
        .set_review(&level(0.0, Some(""), None))
        .unwrap();
    assert_eq!(f.count(&format!("review:{sha256}:0.0::null:null")), 1);

    let f = Fixture::new(java, "review-accept-hang");
    f.login();
    let result = f.connection.set_review(&level(12.5, None, Some(2)));
    assert!(is_unknown(&result));
    f.connection.table_data().unwrap();
    assert_eq!(f.count(&format!("review:{sha256}:12.5:null:null:2")), 1);
}

fn optional_calls_do_not_restart_the_worker(java: Java) {
    let f = Fixture::new(java, "normal");
    let illegal = f.connection.illegal_songs().unwrap_err();
    assert_eq!(illegal.message(), "Not supported");
    let chart = IrChartData {
        title: "曲".into(),
        ..IrChartData::default()
    };
    let url = java.is_none().then(|| "http://example.com/曲".to_owned());
    assert_eq!(f.connection.song_url(&chart), url);
    f.login();
    assert_eq!(f.started(), 1);
}

fn main() {
    let arguments: Vec<_> = env::args().skip(1).collect();
    if let [option, events, mode] = &arguments[..]
        && option == WORKER
    {
        return run_worker(events.into(), mode);
    }
    let classpath = env::var("BEATORAJA_CLASSPATH").ok();
    type Test = fn(Java);
    let mut tests: Vec<(&str, Test)> = Vec::new();
    macro_rules! tests {
        ($($name:ident),* $(,)?) => { $(tests.push((stringify!($name), $name));)* };
    }
    tests!(
        login_is_restored_after_a_fault,
        only_the_latest_account_is_restored,
        submissions_are_never_sent_again,
        close_does_not_wait_for_a_request,
        a_blocked_write_times_out,
        requests_of_several_threads_are_not_mixed,
        close_during_the_start_of_a_worker,
        reviews,
        optional_calls_do_not_restart_the_worker,
    );
    let filters: Vec<_> = arguments.iter().filter(|a| !a.starts_with('-')).collect();
    tests.retain(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(*f)));
    let run = |worker: &str, java: Java| {
        let mut failed = false;
        for (name, test) in &tests {
            let passed = std::panic::catch_unwind(|| test(java)).is_ok();
            println!(
                "test {name} ({worker}) ... {}",
                if passed { "ok" } else { "FAILED" }
            );
            failed |= !passed;
        }
        failed
    };
    let mut failed = run("rust", None);
    if let Some(classpath) = &classpath {
        failed |= run("java", Some(classpath));
    }
    process::exit(i32::from(failed));
}

//! Discord に、遊んでいる曲を表示する。Discord のクライアントとローカルのソケットで通信する

use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::main_state::StateRef;
use crate::{MainContext, MainStateType};

/// DISCORD APPLICATION ID (https://discord.com/developers/applications)
const APPLICATION_ID: &str = "876968973126746182";
const RETRY_INTERVAL: Duration = Duration::from_secs(15);
const SOCKETS: usize = 10;
const MAX_FRAME: u32 = 64 * 1024;

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;

/// 表示する内容
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub state: String,
    pub details: String,
    /// 始めた時刻(秒)
    pub start: u64,
}

impl Activity {
    /// 画面に入ったときの表示。設定の画面では変えない
    pub fn of(state: StateRef) -> Option<Self> {
        Self::for_screen(state.main, state.kind())
    }

    fn for_screen(main: &MainContext, kind: MainStateType) -> Option<Self> {
        let state = match kind {
            MainStateType::MusicSelect => "In Music Select Menu",
            MainStateType::Decide => "Decide Screen",
            MainStateType::Result => "Result Screen",
            MainStateType::CourseResult => "Course Result Screen",
            MainStateType::Play => {
                let song = main.resource.song.as_ref()?;
                let state = format!("Playing: {}Keys", song.mode);
                let details = format!("{} / {}", song.full_title(), song.artist);
                return Some(Self::new(state, details));
            }
            MainStateType::Config | MainStateType::SkinConfig => return None,
        };
        Some(Self::new(state.into(), String::new()))
    }

    fn new(state: String, details: String) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            state,
            details,
            start: now.unwrap_or_default().as_secs(),
        }
    }

    fn to_json(&self) -> Value {
        let mut activity = json!({
            "timestamps": { "start": self.start },
            "assets": { "large_image": "bms" },
        });
        // Discord は空の文字列を受け付けない
        for (key, text) in [("state", &self.state), ("details", &self.details)] {
            if !text.is_empty() {
                activity[key] = text.chars().take(128).collect::<String>().into();
            }
        }
        activity
    }
}

trait Stream: Read + Write + Send {}

impl<T: Read + Write + Send> Stream for T {}

#[cfg(unix)]
fn connect() -> io::Result<Box<dyn Stream>> {
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    let variables = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"];
    let directory = variables.into_iter().find_map(std::env::var_os);
    let directory = directory.map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    for index in 0..SOCKETS {
        if let Ok(stream) = UnixStream::connect(directory.join(format!("discord-ipc-{index}"))) {
            let timeout = Some(Duration::from_secs(5));
            stream.set_read_timeout(timeout)?;
            stream.set_write_timeout(timeout)?;
            return Ok(Box::new(stream));
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(not(unix))]
fn connect() -> io::Result<Box<dyn Stream>> {
    let options = |index| {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\.\pipe\discord-ipc-{index}"))
    };
    let pipe = (0..SOCKETS).find_map(|index| options(index).ok());
    Ok(Box::new(pipe.ok_or(io::ErrorKind::NotFound)?))
}

/// 送って、答えを待つ
fn exchange(stream: &mut dyn Stream, kind: u32, message: &Value) -> io::Result<Value> {
    let text = message.to_string();
    let mut frame = Vec::with_capacity(8 + text.len());
    frame.extend_from_slice(&kind.to_le_bytes());
    frame.extend_from_slice(&(text.len() as u32).to_le_bytes());
    frame.extend_from_slice(text.as_bytes());
    stream.write_all(&frame)?;
    let mut word = [0; 4];
    stream.read_exact(&mut word)?;
    let kind = u32::from_le_bytes(word);
    stream.read_exact(&mut word)?;
    let length = u32::from_le_bytes(word);
    if kind != FRAME || length > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut answer = vec![0; length as usize];
    stream.read_exact(&mut answer)?;
    Ok(serde_json::from_slice(&answer)?)
}

fn open() -> io::Result<Box<dyn Stream>> {
    let mut stream = connect()?;
    let hello = json!({ "v": 1, "client_id": APPLICATION_ID });
    exchange(&mut *stream, HANDSHAKE, &hello)?;
    log::info!("Discord RPC Ready!");
    Ok(stream)
}

fn set_activity(stream: &mut dyn Stream, activity: &Activity, nonce: u64) -> io::Result<()> {
    let arguments = json!({ "pid": std::process::id(), "activity": activity.to_json() });
    let nonce = nonce.to_string();
    let request = json!({ "cmd": "SET_ACTIVITY", "args": arguments, "nonce": nonce });
    exchange(stream, FRAME, &request)?;
    Ok(())
}

/// Discord がなければ、起動するまで待つ
fn run(activities: &Receiver<Activity>) {
    use std::sync::mpsc::RecvTimeoutError;
    let mut stream = None;
    let mut waiting: Option<Activity> = None;
    let mut retry_at = Instant::now();
    let mut nonce = 0;
    loop {
        let received = match waiting {
            Some(_) => activities.recv_timeout(retry_at.saturating_duration_since(Instant::now())),
            None => activities
                .recv()
                .map_err(|_| RecvTimeoutError::Disconnected),
        };
        match received {
            Ok(activity) => waiting = Some(activity),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // 最後の画面だけを送る
        waiting = activities.try_iter().last().or(waiting);
        if stream.is_none() && Instant::now() >= retry_at {
            stream = open().ok();
        }
        if let (Some(connected), Some(activity)) = (&mut stream, &waiting) {
            nonce += 1;
            match set_activity(&mut **connected, activity, nonce) {
                Ok(()) => waiting = None,
                Err(_) => stream = None,
            }
        }
        if stream.is_none() && Instant::now() >= retry_at {
            retry_at = Instant::now() + RETRY_INTERVAL;
        }
    }
}

/// 別のスレッドで Discord に送る。ゲームを終えると表示は消える
#[derive(Debug)]
pub struct DiscordPresence(Sender<Activity>);

impl DiscordPresence {
    pub fn start() -> io::Result<Self> {
        let (sender, activities) = channel();
        thread::Builder::new()
            .name("RPC-Callback-Handler".into())
            .spawn(move || run(&activities))?;
        Ok(Self(sender))
    }

    pub fn update(&self, activity: Activity) {
        // The thread lives as long as this value.
        let _ = self.0.send(activity);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    fn read(stream: &mut UnixStream) -> (u32, Value) {
        let mut head = [0; 8];
        stream.read_exact(&mut head).unwrap();
        let word = |index: usize| u32::from_le_bytes(head[index..index + 4].try_into().unwrap());
        let mut body = vec![0; word(4) as usize];
        stream.read_exact(&mut body).unwrap();
        (word(0), serde_json::from_slice(&body).unwrap())
    }

    #[test]
    fn sends_framed_activities() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let discord = thread::spawn(move || {
            let request = read(&mut server);
            let answer = br#"{"evt":null}"#;
            server.write_all(&FRAME.to_le_bytes()).unwrap();
            server
                .write_all(&(answer.len() as u32).to_le_bytes())
                .unwrap();
            server.write_all(answer).unwrap();
            request
        });
        let activity = Activity {
            state: "Decide Screen".into(),
            details: String::new(),
            start: 5,
        };
        set_activity(&mut client, &activity, 1).unwrap();
        let (kind, request) = discord.join().unwrap();
        assert_eq!((kind, &request["cmd"]), (FRAME, &json!("SET_ACTIVITY")));
        let expected = json!({
            "timestamps": { "start": 5 },
            "assets": { "large_image": "bms" },
            "state": "Decide Screen",
        });
        assert_eq!(request["args"]["activity"], expected);
    }
}

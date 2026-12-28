use std::collections::HashMap;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::ObsTransport;
use crate::Config;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long one [`ObsWebSocket::poll`] waits for a message
const POLL_TIME: Duration = Duration::from_millis(10);
const MAX_MESSAGE: usize = 1024 * 1024;
const MAX_PENDING: usize = 128;
const MAX_RETRY_SECONDS: u64 = 15;

/// What happened on the connection
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Ready,
    Lost,
    Event(String, Value),
    Response(u64, Result<Value, String>),
}

/// OBS WebSocket 5.x with bounded requests, used by one thread
pub struct ObsWebSocket {
    host: String,
    port: u16,
    password: String,
    /// Interval of pings; a connection without any answer until the next one is lost
    ping_interval: Duration,
    connection: Option<Connection>,
    is_ready: bool,
    sequence: u64,
    pending: HashMap<u64, Instant>,
    retry_at: Instant,
    retry_seconds: u64,
    incoming: Vec<Incoming>,
}

struct Connection {
    socket: WebSocket<TcpStream>,
    /// The end of the handshake until ready, then the next ping
    deadline: Instant,
    has_answered: bool,
}

pub fn authentication(password: &str, salt: &str, challenge: &str) -> String {
    let hash = |first: &str, second: &str| {
        BASE64_STANDARD.encode(
            Sha256::new()
                .chain_update(first)
                .chain_update(second)
                .finalize(),
        )
    };
    hash(&hash(password, salt), challenge)
}

fn is_waiting(error: &tungstenite::Error) -> bool {
    matches!(error, tungstenite::Error::Io(error)
        if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

impl ObsWebSocket {
    pub fn new(config: &Config, ping_interval: Duration) -> Self {
        Self {
            host: config.obs_ws_host.clone(),
            port: u16::try_from(config.obs_ws_port).unwrap_or(0),
            password: config.obs_ws_pass.clone(),
            ping_interval,
            connection: None,
            is_ready: false,
            sequence: 0,
            pending: HashMap::new(),
            retry_at: Instant::now(),
            retry_seconds: 1,
            incoming: Vec::new(),
        }
    }

    fn connect(&self) -> io::Result<Connection> {
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        let mut result = Err(io::ErrorKind::AddrNotAvailable.into());
        for address in (host, self.port).to_socket_addrs()? {
            result = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT);
            if result.is_ok() {
                break;
            }
        }
        let stream = result?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(CONNECT_TIMEOUT))?;
        stream.set_write_timeout(Some(CONNECT_TIMEOUT))?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let url = format!("ws://{}:{}/", self.host, self.port);
        let (socket, _) = tungstenite::client::client_with_config(url, stream, Some(config))
            .map_err(|error| io::Error::other(error.to_string()))?;
        socket.get_ref().set_read_timeout(Some(POLL_TIME))?;
        Ok(Connection {
            socket,
            deadline: Instant::now() + HANDSHAKE_TIMEOUT,
            has_answered: true,
        })
    }

    fn lose(&mut self) {
        self.connection = None;
        self.is_ready = false;
        self.pending.clear();
        self.incoming.push(Incoming::Lost);
        self.retry_at = Instant::now() + Duration::from_secs(self.retry_seconds);
        self.retry_seconds = (self.retry_seconds * 2).min(MAX_RETRY_SECONDS);
        log::info!("OBS: Disconnected; retrying");
    }

    /// Connects or waits a short time for a message, and returns what happened.
    pub fn poll(&mut self) -> Vec<Incoming> {
        if self.connection.is_none() && Instant::now() >= self.retry_at {
            log::info!("OBS: Connecting");
            match self.connect() {
                Ok(connection) => self.connection = Some(connection),
                Err(_) => self.lose(),
            }
        }
        match &mut self.connection {
            Some(connection) => match connection.socket.read() {
                Ok(message) => {
                    connection.has_answered = true;
                    if let Message::Text(text) = message
                        && self.receive(&text).is_none()
                    {
                        self.lose();
                    }
                }
                Err(error) if is_waiting(&error) => {}
                Err(_) => self.lose(),
            },
            None => std::thread::sleep(POLL_TIME),
        }
        self.check_deadlines();
        std::mem::take(&mut self.incoming)
    }

    fn check_deadlines(&mut self) {
        let now = Instant::now();
        let expired = self.pending.extract_if(|_, deadline| *deadline <= now);
        self.incoming.extend(
            expired.map(|(id, _)| Incoming::Response(id, Err("OBS request timed out".into()))),
        );
        let Some(connection) = &mut self.connection else {
            return;
        };
        if connection.deadline > now {
            return;
        }
        // The end of a connection may go unreported, so OBS is asked for a sign of life. A slow
        // OBS request does not matter: pings are answered independently.
        let is_alive = self.is_ready && std::mem::take(&mut connection.has_answered);
        connection.deadline = now + self.ping_interval;
        if !is_alive
            || connection
                .socket
                .send(Message::Ping(Default::default()))
                .is_err()
        {
            self.lose();
        }
    }

    /// `None` if the message is malformed or cannot be answered
    fn receive(&mut self, message: &str) -> Option<()> {
        let packet: Value = serde_json::from_str(message).ok()?;
        let data = &packet["d"];
        match packet["op"].as_i64()? {
            0 => {
                let mut identify = json!({ "rpcVersion": 1, "eventSubscriptions": 65 });
                let authorization = data.as_object()?.get("authentication");
                if let Some(values) = authorization {
                    let text = |key: &str| values[key].as_str();
                    let answer = authentication(&self.password, text("salt")?, text("challenge")?);
                    identify["authentication"] = answer.into();
                }
                self.send(&json!({ "op": 1, "d": identify }))?;
            }
            2 if !self.is_ready => {
                self.is_ready = true;
                self.retry_seconds = 1;
                log::info!("OBS: Connected");
                self.incoming.push(Incoming::Ready);
                self.connection.as_mut()?.deadline = Instant::now();
            }
            5 if self.is_ready => {
                let kind = data["eventType"].as_str()?.to_owned();
                let event = Incoming::Event(kind, data["eventData"].clone());
                self.incoming.push(event);
            }
            7 => {
                let id: u64 = data["requestId"].as_str()?.parse().ok()?;
                let status = &data["requestStatus"];
                let is_success = status["result"].as_bool()?;
                if self.pending.remove(&id).is_some() {
                    let response = &data["responseData"];
                    let response = if !is_success {
                        let code = status["code"].as_i64().unwrap_or(0);
                        Err(format!("OBS request rejected ({code})"))
                    } else if response.is_object() {
                        Ok(response.clone())
                    } else {
                        Ok(json!({}))
                    };
                    self.incoming.push(Incoming::Response(id, response));
                }
            }
            _ => {}
        }
        Some(())
    }

    fn send(&mut self, packet: &Value) -> Option<()> {
        let socket = &mut self.connection.as_mut()?.socket;
        socket.send(Message::Text(packet.to_string().into())).ok()
    }
}

impl ObsTransport for ObsWebSocket {
    fn is_ready(&self) -> bool {
        self.is_ready
    }

    fn request(&mut self, kind: &str, data: Value) -> Option<u64> {
        if !self.is_ready || self.pending.len() >= MAX_PENDING {
            return None;
        }
        self.sequence += 1;
        let id = self.sequence;
        let request = json!({
            "requestType": kind,
            "requestId": id.to_string(),
            "requestData": data,
        });
        // The next poll notices a broken connection.
        self.send(&json!({ "op": 6, "d": request }))?;
        self.pending.insert(id, Instant::now() + REQUEST_TIMEOUT);
        Some(id)
    }
}

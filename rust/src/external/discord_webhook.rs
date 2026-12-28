//! スクリーンショットを Discord に投稿する Webhook の設定値

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use ureq::Agent;

use super::screen_shot::{clear_type_name, rank_type_name};
use crate::java_text::{is_blank, is_whitespace, utf16_len};
use crate::main_state::StateRef;
use crate::skin::property::string;
use crate::skin::skin_property::{STRING_FULLTITLE, STRING_TABLE_LEVEL};
use crate::uri::Uri;
use crate::{ClearType, Config, ScoreData, ScoreDataProperty};

pub const OFF: i32 = 0;
pub const IMAGE: i32 = 1;
pub const SCORE_CARD: i32 = 2;
pub const MAX_DESTINATIONS: usize = 128;

const HOSTS: [&str; 4] = [
    "discord.com",
    "discordapp.com",
    "ptb.discord.com",
    "canary.discord.com",
];

const ATTACHMENT: &str = "screenshot.png";
const MAX_QUEUED_UPLOADS: usize = 4;

type Upload = Box<dyn FnOnce() + Send>;

static UPLOADS: LazyLock<Mutex<Option<SyncSender<Upload>>>> = LazyLock::new(|| {
    let (sender, receiver) = sync_channel::<Upload>(MAX_QUEUED_UPLOADS);
    let thread = thread::Builder::new()
        .name("Discord webhook".into())
        .spawn(move || receiver.into_iter().for_each(|upload| upload()));
    Mutex::new(thread.is_ok().then_some(sender))
});

/// 投稿の内容。次の曲や IR の更新で変わる前に、描画スレッドでまとめる
#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    destinations: Vec<String>,
    payload: String,
}

impl Post {
    pub fn capture(state: StateRef) -> Option<Self> {
        let config = &state.main.config;
        if !matches!(config.webhook_option, IMAGE | SCORE_CARD) {
            return None;
        }
        let urls = config.webhook_url.iter().take(MAX_DESTINATIONS);
        let mut destinations = Vec::new();
        for url in urls.filter_map(|url| normalize_url(url)) {
            if !destinations.contains(&url) {
                destinations.push(url);
            }
        }
        if destinations.is_empty() {
            return None;
        }
        let card = (config.webhook_option == SCORE_CARD).then(|| score_card(state));
        Some(Self {
            destinations,
            payload: payload(config, card.flatten()).to_string(),
        })
    }

    /// 保存した画像を、別のスレッドで投稿する
    pub fn send(self, image: PathBuf) {
        let uploads = UPLOADS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(uploads) = &*uploads else {
            return;
        };
        let upload = Box::new(move || self.upload(&image));
        if let Err(TrySendError::Full(_)) = uploads.try_send(upload) {
            log::warn!("Discord webhook upload queue is full");
        }
    }

    fn upload(&self, image: &Path) {
        let image = match fs::read(image) {
            Ok(image) => image,
            Err(error) => {
                log::warn!("Discord webhook post failed ({})", error.kind());
                return;
            }
        };
        let agent: Agent = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(15)))
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .build()
            .into();
        for destination in &self.destinations {
            // Request URIs and server responses may contain the webhook token.
            match post(&agent, destination, &self.payload, &image) {
                Ok(200..300) => {}
                Ok(status) => log::warn!("Discord webhook post failed (HTTP {status})"),
                Err(kind) => log::warn!("Discord webhook post failed ({kind})"),
            }
        }
    }
}

fn post(
    agent: &Agent,
    destination: &str,
    payload: &str,
    image: &[u8],
) -> Result<u16, io::ErrorKind> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let boundary = format!("beatoraja-{:x}", time.unwrap_or_default().as_nanos());
    let body = multipart(&boundary, payload, image);
    let separator = if destination.contains('?') { '&' } else { '?' };
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let response = agent
        .post(format!("{destination}{separator}wait=true"))
        .header("Content-Type", content_type)
        .send(&body[..]);
    match response {
        Ok(response) => Ok(response.status().as_u16()),
        Err(error) => Err(error.into_io().kind()),
    }
}

fn multipart(boundary: &str, payload: &str, image: &[u8]) -> Vec<u8> {
    let part = format!("--{boundary}\r\nContent-Disposition: form-data; ");
    let mut body = format!(
        "{part}name=\"payload_json\"\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n\
         {payload}\r\n{part}name=\"files[0]\"; filename=\"{ATTACHMENT}\"\r\n\
         Content-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(image);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn payload(config: &Config, card: Option<Value>) -> Value {
    let mut payload = json!({
        "allowed_mentions": { "parse": [] },
        "attachments": [{ "id": 0, "filename": ATTACHMENT }],
    });
    let name = &config.webhook_name;
    if !is_blank(name) && utf16_len(name) <= 80 {
        payload["username"] = name.trim_matches(is_whitespace).into();
    }
    let avatar = normalize_avatar(&config.webhook_avatar);
    if !avatar.is_empty() {
        payload["avatar_url"] = avatar.into();
    }
    if let Some(card) = card {
        payload["embeds"] = json!([card]);
    }
    payload
}

fn score_card(state: StateRef) -> Option<Value> {
    let result = state.screen.result()?;
    let is_music = state.music_result().is_some();
    let resource = &state.main.resource;
    let score = if is_music {
        resource.score.as_ref()
    } else {
        resource.course_score.as_ref()
    }?;
    let text = |id| string::by_id(id).map_or_else(String::new, |text| text(state));
    let title = format!("{} {}", text(STRING_TABLE_LEVEL), text(STRING_FULLTITLE));
    let title: String = title
        .trim_matches(is_whitespace)
        .chars()
        .take(256)
        .collect();
    let title = if title.is_empty() {
        "beatoraja"
    } else {
        &title
    };
    let mut property = ScoreDataProperty::new();
    property.update(Some(score), score.notes as usize);
    let rule = if is_music {
        resource
            .primary_scoring_selection()
            .effective
            .display_name()
    } else {
        "beatoraja"
    };
    let ranking = result.ranking();
    let ranks = ranking.map_or([0; 3], |ranking| {
        let total = ranking.total_player() as i32;
        [ranking.rank, total, ranking.previous_rank]
    });
    let rank = rank_type_name(&property);
    let description = description(score, result.old_score(), rank, ranks);
    Some(json!({
        "title": title,
        "description": format!("**Scoring Rule:** {rule}\n{description}"),
        "image": { "url": format!("attachment://{ATTACHMENT}") },
    }))
}

fn bad_poor(score: &ScoreData) -> i32 {
    (3..6).map(|judge| score.judge_count(judge)).sum()
}

/// `ranks` は IR の順位、人数、前回の順位
fn description(score: &ScoreData, old: &ScoreData, rank: &str, ranks: [i32; 3]) -> String {
    let has_previous = old.clear != ClearType::NoPlay.id();
    let compare = |current: i32, previous: i32| match has_previous {
        true => format!(" ({:+})", current - previous),
        false => String::new(),
    };
    let (points, maximum) = (score.rule_score(), score.rule_max_score());
    let rate = match maximum {
        1.. => format!(" ({:.2}%)", f64::from(points) * 100.0 / f64::from(maximum)),
        _ => String::new(),
    };
    let is_native = score.native_score >= 0;
    let points_text = if is_native {
        format!("**Score:** {points}/{maximum}")
    } else {
        format!("**EX Score:** {points}")
    };
    let mut text = format!(
        "**Clear:** {}\n**DJ Level:** {rank}{rate}\n{points_text}{}\n**BAD/POOR:** {}{}",
        clear_type_name(score.clear),
        compare(points, old.rule_score()),
        bad_poor(score),
        compare(bad_poor(score), bad_poor(old)),
    );
    let [rank, total, old_rank] = ranks;
    if rank > 0 && total > 0 {
        text += &format!("\n**IR Rank (beatoraja):** {rank}/{total}");
        if old_rank > 0 {
            text += &format!(" ({:+})", rank - old_rank);
        }
    }
    text
}

/// Webhook の URL を `https://discord.com/api/webhooks/...` の形にする。Webhook でなければ `None`
pub fn normalize_url(value: &str) -> Option<String> {
    let uri = https_uri(value)?;
    let host = uri.host?.to_ascii_lowercase();
    if !HOSTS.contains(&host.as_str())
        || !matches!(uri.port, None | Some(443))
        || uri.fragment.is_some()
    {
        return None;
    }
    let path = uri.path.strip_prefix("/api")?;
    let start = path.find("/webhooks/")?;
    let webhook = &path[start..];
    if !is_api_version(&path[..start]) || !is_webhook(webhook) {
        return None;
    }
    let thread = match uri.query {
        Some(query) => {
            let id = query.strip_prefix("thread_id=")?;
            if !is_id(id) {
                return None;
            }
            format!("?{query}")
        }
        None => String::new(),
    };
    Some(format!("https://discord.com/api{webhook}{thread}"))
}

/// `/v10` など。省略してもよい
fn is_api_version(version: &str) -> bool {
    version.is_empty()
        || version.strip_prefix("/v").is_some_and(|number| {
            (1..=2).contains(&number.len()) && number.bytes().all(|c| c.is_ascii_digit())
        })
}

/// `/webhooks/{id}/{token}`
fn is_webhook(path: &str) -> bool {
    let Some((id, token)) = path["/webhooks/".len()..].split_once('/') else {
        return false;
    };
    let is_token = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-');
    is_id(id) && (1..=256).contains(&token.len()) && token.bytes().all(is_token)
}

fn is_id(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit())
}

/// The webhook ID of a normalized URL, without its token
pub fn destination_name(url: &str) -> String {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut segments = path.split('/').skip_while(|segment| *segment != "webhooks");
    let id = segments.nth(1).unwrap_or("Webhook");
    if query.is_empty() {
        id.into()
    } else {
        format!("{id}?{query}")
    }
}

/// アイコンの URL。https の URL でなければ空
pub fn normalize_avatar(value: &str) -> String {
    https_uri(value)
        .map(|uri| uri.to_ascii())
        .unwrap_or_default()
}

fn https_uri(value: &str) -> Option<Uri<'_>> {
    if utf16_len(value) > 4096 {
        return None;
    }
    let uri = Uri::parse(value.trim_matches(is_whitespace))?;
    let is_https = uri.scheme?.eq_ignore_ascii_case("https");
    (is_https && uri.host.is_some() && uri.user_info.is_none()).then_some(uri)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_do_not_show_the_token() {
        let name = |url: &str| destination_name(&normalize_url(url).unwrap());
        let url = "https://discord.com/api/webhooks/123/secret-token";
        assert_eq!(name(url), "123");
        assert_eq!(name(&format!("{url}?thread_id=45")), "123?thread_id=45");
        assert_eq!(destination_name("https://example.com/secret"), "Webhook");
    }

    #[test]
    fn normalizes_webhook_urls() {
        let normalized = "https://discord.com/api/webhooks/12/to-K_en";
        for url in [
            "https://discord.com/api/webhooks/12/to-K_en",
            " HTTPS://PTB.discord.com:443/api/v10/webhooks/12/to-K_en\n",
            "https://discordapp.com:/api/v9/webhooks/12/to-K_en",
        ] {
            assert_eq!(normalize_url(url).as_deref(), Some(normalized), "{url}");
        }
        assert_eq!(
            normalize_url("https://discord.com/api/webhooks/1/a?thread_id=5").as_deref(),
            Some("https://discord.com/api/webhooks/1/a?thread_id=5")
        );
        for url in [
            "",
            "http://discord.com/api/webhooks/12/a",
            "https://example.com/api/webhooks/12/a",
            "https://discord.com:444/api/webhooks/12/a",
            "https://me@discord.com/api/webhooks/12/a",
            "https://discord.com/api/webhooks/12/a#x",
            "https://discord.com/api/webhooks/12/a/",
            "https://discord.com/api/webhooks/12a/a",
            "https://discord.com/api/v100/webhooks/12/a",
            "https://discord.com/api/x/webhooks/12/a",
            "https://discord.com/api/webhooks/12/",
            "https://discord.com/api/webhooks/12/a?wait=true",
        ] {
            assert_eq!(normalize_url(url), None, "{url}");
        }
    }

    #[test]
    fn posts_the_payload_and_the_image() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut lines, mut length) = (Vec::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                lines.push(line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let answer = "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
            stream.write_all(answer.as_bytes()).unwrap();
            (lines.concat(), String::from_utf8(body).unwrap())
        });
        let url = format!("http://{address}/hook?thread_id=5");
        let agent = Agent::new_with_defaults();
        assert_eq!(post(&agent, &url, "{}", b"PNG"), Ok(204));
        let (head, body) = server.join().unwrap();
        assert!(head.starts_with("POST /hook?thread_id=5&wait=true HTTP/1.1"));
        let boundary = head.split("boundary=").nth(1).unwrap().lines().next();
        let boundary = boundary.unwrap();
        let parts: Vec<_> = body.split(&format!("--{boundary}")).collect();
        assert_eq!(parts.len(), 4);
        assert!(parts[1].ends_with("\r\n\r\n{}\r\n"));
        assert!(parts[2].contains("name=\"files[0]\"; filename=\"screenshot.png\""));
        assert!(parts[2].ends_with("\r\n\r\nPNG\r\n"));
    }

    #[test]
    fn describes_a_score() {
        let mut score = ScoreData::default();
        score.clear = ClearType::Hard.id();
        score.notes = 100;
        score.early[0] = 80;
        score.late[1] = 10;
        score.early[3] = 3;
        score.late[4] = 2;
        let old = ScoreData::default();
        assert_eq!(
            description(&score, &old, "AA", [0; 3]),
            "**Clear:** HARD CLEAR\n**DJ Level:** AA (85.00%)\n**EX Score:** 170\n**BAD/POOR:** 5"
        );
        let mut old = score.clone();
        old.early[0] = 90;
        old.early[3] = 1;
        let text = description(&score, &old, "AA", [3, 20, 5]);
        assert!(text.contains("**EX Score:** 170 (-20)\n**BAD/POOR:** 5 (+2)\n"));
        assert!(text.ends_with("**IR Rank (beatoraja):** 3/20 (-2)"));
    }

    #[test]
    fn normalizes_avatars() {
        let url = "https://example.com/a b.png";
        assert_eq!(normalize_avatar(url), "");
        assert_eq!(normalize_avatar("ftp://example.com/a.png"), "");
        assert_eq!(
            normalize_avatar(" https://example.com/絵.png?x=1#y "),
            "https://example.com/%E7%B5%B5.png?x=1#y"
        );
    }
}

//! スクリーンショットを Discord に投稿する Webhook の設定値

use crate::java_text::{is_whitespace, utf16_len};
use crate::uri::Uri;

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

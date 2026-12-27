//! `java.net.URI` と同じ規則の URI の分解

use std::net::Ipv6Addr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Uri<'a> {
    text: &'a str,
    pub scheme: Option<&'a str>,
    pub user_info: Option<&'a str>,
    /// サーバー形式でない authority の場合は `None`
    pub host: Option<&'a str>,
    pub port: Option<u32>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

const MARK: &str = "-_.!~*'()";

impl<'a> Uri<'a> {
    /// 階層形式の URI を分解する。使えない文字があれば `None`
    pub fn parse(text: &'a str) -> Option<Self> {
        let (rest, fragment) = split(text, '#');
        let scheme = rest
            .find([':', '/', '?'])
            .filter(|&end| rest[end..].starts_with(':'));
        let (scheme, rest) = match scheme {
            Some(end) => (Some(&rest[..end]), &rest[end + 1..]),
            None => (None, rest),
        };
        if scheme.is_some_and(|scheme| !is_scheme(scheme)) || (scheme.is_some() && rest.is_empty())
        {
            return None;
        }
        let (rest, query) = split(rest, '?');
        let (authority, path) = match rest.strip_prefix("//") {
            Some(rest) => {
                let end = rest.find('/').unwrap_or(rest.len());
                (Some(&rest[..end]), &rest[end..])
            }
            None => (None, rest),
        };
        let uric = ";/?:@&=+$,[]";
        if !is_legal(path, "/;:@&=+$,")
            || !query.is_none_or(|query| is_legal(query, uric))
            || !fragment.is_none_or(|fragment| is_legal(fragment, uric))
        {
            return None;
        }
        let mut uri = Self {
            text,
            scheme,
            user_info: None,
            host: None,
            port: None,
            path,
            query,
            fragment,
        };
        if let Some(authority) = authority
            && !uri.parse_server(authority)
            && !is_legal(authority, ";:@&=+$,")
        {
            return None;
        }
        Some(uri)
    }

    /// `[user@]host[:port]`
    fn parse_server(&mut self, authority: &'a str) -> bool {
        let (user_info, server) = match authority.split_once('@') {
            Some((user_info, server)) => (Some(user_info), server),
            None => (None, authority),
        };
        let host_end = match server.starts_with('[') {
            true => server.find(']').map(|end| end + 1),
            false => Some(server.find(':').unwrap_or(server.len())),
        };
        let Some((host, port)) = host_end.map(|end| server.split_at(end)) else {
            return false;
        };
        let port = match port.strip_prefix(':') {
            None if !port.is_empty() => return false,
            None | Some("") => None,
            Some(port) => match port.parse::<i32>() {
                Ok(number) if port.bytes().all(|c| c.is_ascii_digit()) => Some(number as u32),
                _ => return false,
            },
        };
        let valid_user = user_info.is_none_or(|user| is_legal(user, ";:&=+$,"));
        if !valid_user || !is_host(host) {
            return false;
        }
        self.user_info = user_info;
        self.host = Some(host);
        self.port = port;
        true
    }

    /// ASCII 以外の文字を `%XX` にする
    pub fn to_ascii(self) -> String {
        percent_encode_non_ascii(self.text)
    }
}

pub(crate) fn percent_encode_non_ascii(text: &str) -> String {
    let mut encoded = String::new();
    for c in text.chars() {
        if c.is_ascii() {
            encoded.push(c);
        } else {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    encoded
}

fn split(text: &str, separator: char) -> (&str, Option<&str>) {
    match text.split_once(separator) {
        Some((text, rest)) => (text, Some(rest)),
        None => (text, None),
    }
}

fn is_scheme(scheme: &str) -> bool {
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
}

fn is_legal(text: &str, reserved: &str) -> bool {
    let mut rest = text.char_indices();
    while let Some((i, c)) = rest.next() {
        let legal = match c {
            '%' => {
                let digits = text.get(i + 1..i + 3).unwrap_or_default();
                rest.nth(1);
                digits.len() == 2 && digits.bytes().all(|c| c.is_ascii_hexdigit())
            }
            _ if c.is_ascii() => {
                c.is_ascii_alphanumeric() || MARK.contains(c) || reserved.contains(c)
            }
            _ => !c.is_control() && !c.is_whitespace(),
        };
        if !legal {
            return false;
        }
    }
    true
}

fn is_host(host: &str) -> bool {
    if let Some(address) = host.strip_prefix('[') {
        let address = address.trim_end_matches(']');
        let address = address
            .split_once('%')
            .map_or(address, |(address, _)| address);
        return address.parse::<Ipv6Addr>().is_ok();
    }
    let labels: Vec<_> = host.strip_suffix('.').unwrap_or(host).split('.').collect();
    let is_byte = |label: &&str| {
        (1..=3).contains(&label.len())
            && label.bytes().all(|c| c.is_ascii_digit())
            && label.parse::<u8>().is_ok()
    };
    if labels.len() == 4 && !host.ends_with('.') && labels.iter().all(is_byte) {
        return true;
    }
    let is_label = |label: &&str| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    };
    labels.iter().all(is_label)
        && labels
            .last()
            .is_some_and(|label| label.starts_with(|c: char| c.is_ascii_alphabetic()))
}

use serde_json::{Map, Value};

use crate::is_hex_hash;
use crate::java_text::utf16_len;
use crate::song::SongData;

const MAX_HINT_LENGTH: usize = 4096;
const MAX_PARENT_HASHES: usize = 64;

/// ダウンローダーへ送る1件の要求(`download` メソッドの params)
///
/// 譜面はハッシュで指定する。その他は本体が難易度表から得ている情報で、ダウンローダーは無視してもよい
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRequest {
    sha256: Option<String>,
    md5: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    table: Option<String>,
    url: Option<String>,
    append_url: Option<String>,
    ipfs: Option<String>,
    append_ipfs: Option<String>,
    parent_md5: Vec<String>,
}

/// 小文字16進のハッシュ
fn normalize_hash(hash: &str, length: usize) -> Option<String> {
    let hash = hash.trim_matches(|c| c <= ' ');
    (hash.len() == length && is_hex_hash(hash)).then(|| hash.to_ascii_lowercase())
}

/// 制御文字を除いた値。空・長すぎる値は使わない(JSON の1行に収めるため)
fn hint(text: &str) -> Option<String> {
    let text = Some(text).filter(|text| utf16_len(text) <= MAX_HINT_LENGTH)?;
    let cleaned = text.replace(|c: char| c.is_ascii_control(), "");
    (!cleaned.trim().is_empty()).then_some(cleaned)
}

impl DownloadRequest {
    /// 楽曲から要求を作る。有効なハッシュがなければ `None`
    ///
    /// `table_url`: 楽曲を選んだ難易度表のURL
    pub fn new(song: &SongData, table_url: Option<&str>) -> Option<Self> {
        let sha256 = normalize_hash(song.sha256(), 64);
        let md5 = normalize_hash(&song.md5, 32);
        if sha256.is_none() && md5.is_none() {
            return None;
        }
        let optional = |text: &Option<String>| hint(text.as_deref()?);
        let parents = song.org_md5.iter().flatten();
        let parents = parents.filter_map(|hash| normalize_hash(hash, 32));
        Some(Self {
            sha256,
            md5,
            title: hint(&song.title),
            artist: hint(&song.artist),
            table: table_url.and_then(hint),
            url: optional(&song.url),
            append_url: optional(&song.appendurl),
            ipfs: optional(&song.ipfs),
            append_ipfs: optional(&song.appendipfs),
            parent_md5: parents.take(MAX_PARENT_HASHES).collect(),
        })
    }

    pub fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }

    pub fn md5(&self) -> Option<&str> {
        self.md5.as_deref()
    }

    /// 楽曲が同じか(どちらかのハッシュが一致するか)
    pub fn is_same_chart(&self, other: &Self) -> bool {
        let same = |a: &Option<String>, b: &Option<String>| a.is_some() && a == b;
        same(&self.sha256, &other.sha256) || same(&self.md5, &other.md5)
    }

    pub fn is_for_song(&self, song: &SongData) -> bool {
        let same = |hash: Option<&str>, other: &str| {
            hash.is_some_and(|hash| hash.eq_ignore_ascii_case(other))
        };
        same(self.sha256(), song.sha256()) || same(self.md5(), &song.md5)
    }

    /// 表示名
    pub fn display_name(&self) -> &str {
        let hash = || self.sha256().or(self.md5()).unwrap_or_default();
        let title = self.title.as_deref();
        title.unwrap_or_else(|| &hash()[..12])
    }

    pub(super) fn to_params(&self) -> Value {
        let object = |members: &[(&str, &Option<String>)]| -> Map<String, Value> {
            let members = members.iter();
            let present = |&(name, value): &(&str, &Option<String>)| {
                let value = value.as_deref()?;
                Some((name.to_owned(), value.into()))
            };
            members.filter_map(present).collect()
        };
        let mut params = object(&[("sha256", &self.sha256), ("md5", &self.md5)]);
        let mut hints = object(&[
            ("title", &self.title),
            ("artist", &self.artist),
            ("table", &self.table),
            ("url", &self.url),
            ("appendUrl", &self.append_url),
            ("ipfs", &self.ipfs),
            ("appendIpfs", &self.append_ipfs),
        ]);
        if !self.parent_md5.is_empty() {
            hints.insert("parentMd5".into(), self.parent_md5.clone().into());
        }
        if !hints.is_empty() {
            params.insert("hints".into(), hints.into());
        }
        params.into()
    }
}

#[test]
fn hints_are_cleaned() {
    let mut song = SongData::default();
    song.md5 = format!(" {}\n", "AB".repeat(16));
    song.title = "a\tb".into();
    song.artist = " \n".into();
    song.url = Some("x".repeat(4097));
    song.org_md5 = Some(vec!["bad".into(), "0".repeat(32)]);
    let request = DownloadRequest::new(&song, Some("table")).unwrap();
    let expected = serde_json::json!({
        "md5": "ab".repeat(16),
        "hints": {"title": "ab", "table": "table", "parentMd5": ["0".repeat(32)]},
    });
    assert_eq!(request.to_params(), expected);
    song.title.clear();
    let unnamed = DownloadRequest::new(&song, None).unwrap();
    assert_eq!(unnamed.display_name(), "abababababab");
    song.md5 = "x".into();
    assert_eq!(DownloadRequest::new(&song, None), None);
}

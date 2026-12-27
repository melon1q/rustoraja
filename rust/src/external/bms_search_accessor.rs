use std::io::{self, Read};

use log::{error, info, warn};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::song::{SongData, song_resource};
use crate::table_data_accessor::TableAccessor;
use crate::{TableData, TableFolder, Validatable, gdx_json};

const API: &str = "https://api.bmssearch.net/v1/bmses";
const NAME: &str = "BMS Search";

/// BMS Search の新着譜面。難易度表として扱う
#[derive(Debug, Clone, Copy, Default)]
pub struct BmsSearchAccessor;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Element {
    id: String,
    title: String,
    genre: String,
    artist: String,
    downloads: Vec<Option<Download>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Download {
    url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Pattern {
    file: Option<PatternFile>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PatternFile {
    #[serde(rename = "hashMd5")]
    hash_md5: String,
}

type Items<T> = Option<Vec<Option<T>>>;

fn http(url: &str) -> io::Result<Vec<u8>> {
    let url = Url::parse(url).map_err(io::Error::other)?;
    let mut content = Vec::new();
    song_resource::http_get(&url)?.read_to_end(&mut content)?;
    Ok(content)
}

fn parse<T: DeserializeOwned>(content: &[u8]) -> io::Result<Items<T>> {
    gdx_json::from_str(&String::from_utf8_lossy(content)).map_err(io::Error::other)
}

impl BmsSearchAccessor {
    /// 新着譜面を取得する。一覧を取れなかったとき、曲が 1 つも取れなかったときは `None` を返し、保存済みの一覧を残す。
    /// 一部の曲の取得に失敗したときは、その曲を除いた一覧を返す。
    /// Returns `None`, keeping the saved table, when nothing usable was fetched; a song that fails is left out.
    pub fn read_with(fetch: impl Fn(&str) -> io::Result<Vec<u8>>) -> Option<TableData> {
        let url = format!("{API}/search?orderBy=PUBLISHED&orderDirection=DESC&limit=20");
        let elements = fetch(&url).and_then(|content| parse::<Element>(&content));
        let elements = elements
            .inspect_err(|error| error!("BMS Search更新中の例外:{error}"))
            .ok()??;
        let mut songs = Vec::new();
        let mut failures = 0;
        for element in elements.into_iter().flatten() {
            let mut song = SongData::default();
            song.title = element.title;
            song.artist = element.artist;
            song.genre = element.genre;
            let download = element.downloads.into_iter().next().flatten();
            song.url = download.and_then(|download| download.url);
            // MD5取得処理
            let url = format!("{API}/{}/patterns?limit=1", element.id);
            match fetch(&url).and_then(|content| parse::<Pattern>(&content)) {
                Ok(patterns) => {
                    let pattern = patterns.into_iter().flatten().next().flatten();
                    let file = pattern.and_then(|pattern| pattern.file);
                    song.md5 = file.map(|file| file.hash_md5).unwrap_or_default();
                }
                Err(error) => {
                    failures += 1;
                    let title = &song.title;
                    warn!("BMS Searchの譜面情報を取得できません: {title} : {error}");
                    continue;
                }
            }
            // ハッシュのない曲は難易度表として使えない。 / A song without a hash cannot be listed.
            if song.validate() {
                songs.push(song);
            }
        }
        if songs.is_empty() {
            warn!("BMS Searchから曲を取得できませんでした。保存済みの一覧を使います");
            return None;
        }
        if failures > 0 {
            info!("BMS Search取得完了 ({failures}曲は取得失敗)");
        } else {
            info!("BMS Search取得完了");
        }
        let folder = TableFolder {
            name: "New".into(),
            songs,
        };
        Some(TableData {
            name: NAME.into(),
            folders: vec![folder],
            ..TableData::default()
        })
    }
}

impl TableAccessor for BmsSearchAccessor {
    fn name(&self) -> &str {
        NAME
    }

    fn read(&self) -> Option<TableData> {
        Self::read_with(http)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `failing_songs` の番目の曲は取得できない
    fn songs(search: &str, failing_songs: &[&str]) -> Option<usize> {
        let table = BmsSearchAccessor::read_with(|url| {
            if url.contains("/search") {
                return Ok(search.as_bytes().to_vec());
            }
            let id = url.split('/').nth(5).unwrap();
            if failing_songs.contains(&id) {
                return Err(io::Error::other("HTTP 500"));
            }
            let md5 = format!("0123456789abcdef0123456789abcde{id}");
            Ok(format!(r#"[{{"file":{{"hashMd5":"{md5}"}}}}]"#).into_bytes())
        })?;
        assert_eq!(table.name, NAME);
        assert_eq!(table.folders.len(), 1);
        Some(table.folders[0].songs.len())
    }

    #[test]
    fn songs_that_cannot_be_fetched_are_left_out() {
        let search = r#"[{"id":"1","title":"A"},{"id":"2","title":"B"},{"id":"3","title":"C"}]"#;
        assert_eq!(songs(search, &[]), Some(3));
        assert_eq!(songs(search, &["2"]), Some(2));
        assert_eq!(songs(search, &["1", "2", "3"]), None);
        assert_eq!(songs("null", &[]), None);
        assert_eq!(songs("not json [", &[]), None);
    }
}

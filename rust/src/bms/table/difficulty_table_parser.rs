use std::collections::HashMap;
use std::io::{self, Read};
use std::{fmt, fs};

use log::{info, warn};
use serde_json::{Map, Value};
use url::Url;

use super::difficulty_table::{NotText, to_text};
use super::{Course, CourseTrophy, DifficultyTable, DifficultyTableElement};
use crate::java_text::utf16_len;
use crate::song::song_resource;

/// 表の読み込みエラー
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableError {
    /// 読めない、または形式が違う。複数のデータの1つだけなら飛ばす
    Unreadable(String),
    /// 文字列のはずの値が違う型
    NotText(&'static str),
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(message) => f.write_str(message),
            Self::NotText(name) => write!(f, "{name} is not a text"),
        }
    }
}

impl std::error::Error for TableError {}

fn unreadable(message: impl fmt::Display) -> TableError {
    TableError::Unreadable(message.to_string())
}

impl From<io::Error> for TableError {
    fn from(error: io::Error) -> Self {
        unreadable(error)
    }
}

impl From<NotText> for TableError {
    fn from(NotText(name): NotText) -> Self {
        Self::NotText(name)
    }
}

fn parse_url(url: &str) -> Result<Url, TableError> {
    Url::parse(url).map_err(|error| unreadable(format!("{error}: {url}")))
}

fn absolute_url(source: &str, path: &str) -> Result<Url, TableError> {
    if source.is_empty() {
        return parse_url(path);
    }
    let joined = parse_url(source)?.join(path);
    joined.map_err(|error| unreadable(format!("{error}: {path}")))
}

fn read(url: &Url) -> Result<Vec<u8>, TableError> {
    if url.scheme() == "file" {
        let path = url
            .to_file_path()
            .map_err(|()| unreadable(format!("not a local file: {url}")))?;
        return Ok(fs::read(path)?);
    }
    let mut bytes = Vec::new();
    song_resource::http_get(url)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Jackson は最初の値だけを読み、その後ろは見ない
fn read_json(url: &Url) -> Result<Value, TableError> {
    let bytes = read(url)?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let mut values = serde_json::Deserializer::from_slice(bytes).into_iter();
    match values.next() {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(unreadable(error)),
        None => Err(unreadable("empty document")),
    }
}

/// `name="value"` または `name='value'` の値
fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let bytes = line.as_bytes();
    let skip_space = |mut at: usize| {
        while bytes.get(at).copied().is_some_and(is_space) {
            at += 1;
        }
        at
    };
    (0..bytes.len()).find_map(|start| {
        if start > 0 && !is_space(bytes[start - 1]) {
            return None;
        }
        let end = start + name.len();
        if !bytes.get(start..end)?.eq_ignore_ascii_case(name.as_bytes()) {
            return None;
        }
        let equals = skip_space(end);
        if bytes.get(equals) != Some(&b'=') {
            return None;
        }
        let open = skip_space(equals + 1);
        let quote = *bytes.get(open).filter(|c| matches!(c, b'"' | b'\''))?;
        let length = line[open + 1..].find(quote as char)?;
        Some(&line[open + 1..open + 1 + length])
    })
}

/// meta タグの `attribute` が `value` のときの content
fn meta_content<'a>(line: &'a str, value: &str, attribute_name: &str) -> Option<&'a str> {
    if !line.to_lowercase().contains("<meta") {
        return None;
    }
    let found = attribute(line, attribute_name)?;
    if !found.eq_ignore_ascii_case(value) {
        return None;
    }
    attribute(line, "content")
}

/// 難易度表を読む。`table` には表のページ (`source_url`) かヘッダー (`head_url`) の URL を入れておく
pub fn decode(table: &mut DifficultyTable) -> Result<(), TableError> {
    let source = table.source_url.clone();
    let mut head = None;
    if source.is_empty() {
        head = Some(table.head_url.clone());
    } else {
        let page = read(&parse_url(&source)?)?;
        let page = String::from_utf8_lossy(&page);
        for line in page.split(['\n', '\r']) {
            if let Some(url) = meta_content(line, "bmstable", "name") {
                head = Some(url.to_owned());
            }
        }
    }
    if let Some(head) = head {
        decode_json_table(table, &absolute_url(&source, &head)?)?;
        table.source_url = source;
    }
    Ok(())
}

/// ヘッダーとデータを読む。複数のデータがあれば、後の表から重複を除いてまとめる
pub fn decode_json_table(table: &mut DifficultyTable, head: &Url) -> Result<(), TableError> {
    decode_header(table, head)?;
    let mut levels: Vec<String> = Vec::new();
    let mut elements: Vec<DifficultyTableElement> = Vec::new();
    let mut read_any = false;
    let data_urls = table.data_urls.clone();
    for data_url in &data_urls {
        if data_url.trim().is_empty() {
            warn!("難易度表のデータURLが不正です。");
            continue;
        }
        let merge = table.merge_configurations.get(data_url);
        let mut data = DifficultyTable::default();
        let base = if table.source_url.is_empty() {
            Ok(table.head_url.clone())
        } else {
            absolute_url(&table.source_url, &table.head_url).map(String::from)
        };
        let url = base.and_then(|base| absolute_url(&base, data_url));
        match url.and_then(|url| decode_data(&mut data, &url)) {
            Err(TableError::Unreadable(error)) => {
                warn!("難易度表のデータを読めません: {data_url} - {error}");
                continue;
            }
            result => result?,
        }
        read_any = true;
        levels.extend(data.level_description());
        for element in data.sorted_elements()? {
            let level = merge.and_then(|merge| merge.get(&element.level));
            if level.is_some_and(String::is_empty) {
                continue;
            }
            let mut known = false;
            for other in &elements {
                let same = |a: Option<&str>, b: Option<&str>| {
                    a.is_some_and(|hash| utf16_len(hash) > 10 && Some(hash) == b)
                };
                known |=
                    same(element.md5()?, other.md5()?) || same(element.sha256()?, other.sha256()?);
            }
            if !known {
                let mut element = element.clone();
                if let Some(level) = level {
                    element.level.clone_from(level);
                }
                elements.push(element);
            }
        }
    }
    if read_any {
        if table.level_description().is_empty() {
            table.set_level_description(levels);
        }
        table.elements = elements;
    }
    Ok(())
}

fn string_list(value: Option<&Value>) -> Option<Vec<String>> {
    let values = value?.as_array()?.iter();
    Some(
        values
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    )
}

/// ヘッダーを読む
pub fn decode_header(table: &mut DifficultyTable, url: &Url) -> Result<(), TableError> {
    let mut header = match read_json(url)? {
        Value::Object(header) => header,
        Value::Null => Map::new(),
        _ => return Err(unreadable("unexpected JSON value")),
    };
    let is_text = |name| header.get(name).is_some_and(Value::is_string);
    if !is_text("name") || !is_text("symbol") {
        let message = "ヘッダ部の情報が不足しています";
        return Err(unreadable(message));
    }
    if !is_text("mode") {
        header.remove("mode");
    }
    table.data_urls = match header.get("data_url") {
        Some(Value::String(url)) => vec![url.clone()],
        value => string_list(value).unwrap_or_default(),
    };
    table.merge_configurations.clear();
    if let Some(Value::Array(rules)) = header.get("data_rule") {
        for (url, rule) in table.data_urls.iter().zip(rules) {
            let Value::Object(rule) = rule else { continue };
            let rule = rule
                .iter()
                .filter_map(|(from, to)| Some((from.clone(), to.as_str()?.to_owned())));
            let rule: HashMap<_, _> = rule.collect();
            table.merge_configurations.insert(url.clone(), rule);
        }
    }
    let list = |name| header.get(name).and_then(Value::as_array);
    table.courses = if let Some(courses) = list("course").filter(|courses| !courses.is_empty()) {
        if courses[0].is_array() {
            let groups = courses.iter().filter_map(Value::as_array);
            groups
                .map(|courses| parse_courses(courses, false))
                .collect()
        } else {
            vec![parse_courses(courses, false)]
        }
    } else if let Some(grades) = list("grade") {
        vec![parse_courses(grades, true)]
    } else {
        Vec::new()
    };
    table.values = header;
    table.head_url = url.to_string();
    Ok(())
}

fn parse_courses(courses: &[Value], grade: bool) -> Vec<Course> {
    let courses = courses.iter().filter_map(Value::as_object);
    courses.map(|course| parse_course(course, grade)).collect()
}

fn parse_course(values: &Map<String, Value>, grade: bool) -> Course {
    let text = |name| Some(values.get(name)?.as_str()?.to_owned());
    let mut course = Course {
        name: text("name").unwrap_or_else(|| "新規段位".into()),
        style: text("style").unwrap_or_default(),
        ..Course::default()
    };
    let list = |name| values.get(name).and_then(Value::as_array);
    course.charts = match list("charts").filter(|_| !grade) {
        Some(charts) => {
            let charts = charts.iter().filter_map(Value::as_object).cloned();
            charts.map(DifficultyTableElement::new).collect()
        }
        None => {
            let hashes = list("md5").into_iter().flatten();
            let hashes = hashes.filter(|hash| hash.is_string()).cloned();
            let chart = |hash| Map::from_iter([("md5".to_owned(), hash)]);
            hashes
                .map(|hash| DifficultyTableElement::new(chart(hash)))
                .collect()
        }
    };
    if grade {
        course.constraint = vec!["grade_mirror".into(), "gauge_lr2".into()];
        return course;
    }
    course.constraint = string_list(values.get("constraint")).unwrap_or_default();
    let trophies = list("trophy").into_iter().flatten();
    let trophy = |values: &Map<String, Value>| {
        let text = |name| Some(values.get(name)?.as_str()?.to_owned());
        let number = |name| values.get(name).and_then(Value::as_f64);
        CourseTrophy {
            name: text("name").unwrap_or_else(|| "新規トロフィー".into()),
            style: text("style").unwrap_or_default(),
            missrate: number("missrate").unwrap_or(100.0),
            scorerate: number("scorerate").unwrap_or_default(),
        }
    };
    course.trophy = trophies.filter_map(Value::as_object).map(trophy).collect();
    course
}

fn decode_data(table: &mut DifficultyTable, url: &Url) -> Result<(), TableError> {
    info!("難易度表データ読み込み: {url}");
    let Value::Array(rows) = read_json(url)? else {
        let message = "データ部の情報が不足しています";
        return Err(unreadable(message));
    };
    let mut levels = Vec::new();
    for row in rows {
        let row = match row {
            Value::Object(row) => row,
            Value::Null => Map::new(),
            _ => return Err(unreadable("unexpected JSON value")),
        };
        let has = |name: &str, length| {
            let value = row.get(name).filter(|value| !value.is_null());
            value.is_some_and(|value| utf16_len(&to_text(value)) > length)
        };
        let is_text = |name| {
            row.get(name)
                .is_none_or(|value| value.is_null() || value.is_string())
        };
        if !["title", "mode", "md5", "sha256"].into_iter().all(is_text) {
            warn!("難易度表の譜面データが不正です。");
            continue;
        }
        let level = row.get("level").filter(|level| !level.is_null());
        if level.is_none() || !(has("md5", 24) || has("sha256", 24)) {
            info!("難易度表の譜面データが不足しています: {row:?}");
            continue;
        }
        let element = DifficultyTableElement::new(row);
        if !levels.contains(&element.level) {
            levels.push(element.level.clone());
        }
        table.elements.push(element);
    }
    if table.level_description().is_empty() {
        table.set_level_description(levels);
    }
    Ok(())
}

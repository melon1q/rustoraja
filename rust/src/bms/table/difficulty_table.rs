use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::java_text;

/// 難易度表
#[derive(Debug, Clone, Default)]
pub struct DifficultyTable {
    pub values: Map<String, Value>,
    pub source_url: String,
    pub head_url: String,
    pub data_urls: Vec<String>,
    /// 複数の表をまとめるときの、データの URL ごとのレベルの置き換え
    pub merge_configurations: HashMap<String, HashMap<String, String>>,
    pub elements: Vec<DifficultyTableElement>,
    pub courses: Vec<Vec<Course>>,
}

/// 難易度表の1譜面
#[derive(Debug, Clone, Default)]
pub struct DifficultyTableElement {
    pub values: Map<String, Value>,
    pub level: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CourseTrophy {
    pub name: String,
    pub style: String,
    pub missrate: f64,
    pub scorerate: f64,
}

/// 難易度表のコース
#[derive(Debug, Clone, Default)]
pub struct Course {
    pub name: String,
    pub style: String,
    pub charts: Vec<DifficultyTableElement>,
    pub constraint: Vec<String>,
    pub trophy: Vec<CourseTrophy>,
}

/// 値が文字列でない場合、Java 版は表の読み込みを中止する
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotText(pub &'static str);

fn text<'a>(
    values: &'a Map<String, Value>,
    name: &'static str,
) -> Result<Option<&'a str>, NotText> {
    match values.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(NotText(name)),
    }
}

/// Java の `toString` と同じ表記
pub(super) fn to_text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(text) => text.clone(),
        Value::Number(number) if number.is_f64() => {
            java_text::double_to_string(number.as_f64().unwrap_or_default())
        }
        Value::Bool(_) | Value::Number(_) => value.to_string(),
        Value::Array(values) => {
            let values: Vec<_> = values.iter().map(to_text).collect();
            format!("[{}]", values.join(", "))
        }
        Value::Object(values) => {
            let values = values
                .iter()
                .map(|(name, value)| format!("{name}={}", to_text(value)));
            format!("{{{}}}", values.collect::<Vec<_>>().join(", "))
        }
    }
}

impl DifficultyTable {
    pub fn name(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "name")
    }

    /// タグ。指定がなければ表の記号
    pub fn tag(&self) -> Result<Option<&str>, NotText> {
        let name = if self.values.contains_key("tag") {
            "tag"
        } else {
            "symbol"
        };
        text(&self.values, name)
    }

    pub fn mode(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "mode")
    }

    /// レベルの並び順
    pub fn level_description(&self) -> Vec<String> {
        let Some(Value::Array(levels)) = self.values.get("level_order") else {
            return Vec::new();
        };
        let text = |level: &Value| match level {
            Value::Null => String::new(),
            level => to_text(level),
        };
        levels.iter().map(text).collect()
    }

    pub fn set_level_description(&mut self, levels: Vec<String>) {
        self.values.insert("level_order".into(), levels.into());
    }

    /// レベル、タイトルの順に並べた譜面
    pub fn sorted_elements(&self) -> Result<Vec<&DifficultyTableElement>, NotText> {
        let levels = self.level_description();
        let mut elements = Vec::with_capacity(self.elements.len());
        for element in &self.elements {
            // 一覧にないレベルが先になる
            let level = levels.iter().position(|level| *level == element.level);
            let title = element.title()?.unwrap_or_default();
            elements.push((level, title, element));
        }
        elements.sort_by(|a, b| {
            let titles = || java_text::compare_ignore_case(a.1, b.1);
            a.0.cmp(&b.0).then_with(titles)
        });
        Ok(elements
            .into_iter()
            .map(|(_, _, element)| element)
            .collect())
    }
}

impl DifficultyTableElement {
    pub(super) fn new(values: Map<String, Value>) -> Self {
        let level = match values.get("level") {
            None | Some(Value::Null) => String::new(),
            Some(level) => to_text(level),
        };
        Self { values, level }
    }

    pub fn title(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "title")
    }

    pub fn artist(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "artist")
    }

    pub fn md5(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "md5")
    }

    pub fn sha256(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "sha256")
    }

    pub fn mode(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "mode")
    }

    pub fn url(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "url")
    }

    pub fn ipfs(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "ipfs")
    }

    /// 差分の URL
    pub fn append_url(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "url_diff")
    }

    pub fn append_ipfs(&self) -> Result<Option<&str>, NotText> {
        text(&self.values, "ipfs_diff")
    }

    /// 差分の元になった譜面の MD5
    pub fn parent_hashes(&self) -> Option<Vec<String>> {
        match self.values.get("org_md5")? {
            Value::String(hash) => Some(vec![hash.clone()]),
            Value::Array(hashes) => {
                let hashes = hashes.iter().filter_map(Value::as_str).map(str::to_owned);
                Some(hashes.collect())
            }
            _ => None,
        }
    }
}

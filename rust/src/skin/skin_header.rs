use std::path::PathBuf;

use super::skin_config::{Property, SkinOffset};
use super::skin_property::OPTION_RANDOM_VALUE;
use super::{SkinType, skin_customization, skin_files};
use crate::Resolution;
use crate::java_random::JavaRandom;

/// スキンの種類
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SkinFormat {
    #[default]
    Lr2,
    Beatoraja,
}

/// 選択可能なオプション
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomOption {
    pub name: String,
    /// 各オプションの番号と名前
    pub items: Vec<(i32, String)>,
    /// デフォルトオプション名
    pub default: Option<String>,
    selected: Option<usize>,
}

impl CustomOption {
    pub fn new(
        name: impl Into<String>,
        items: Vec<(i32, String)>,
        default: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            items,
            default,
            selected: None,
        }
    }

    pub fn default_option(&self) -> i32 {
        let is_default = |(_, name): &&(i32, String)| Some(name) == self.default.as_ref();
        let item = self.items.iter().find(is_default).or(self.items.first());
        item.map_or(OPTION_RANDOM_VALUE, |(id, _)| *id)
    }

    pub fn selected_option(&self) -> i32 {
        let item = self.selected.and_then(|index| self.items.get(index));
        item.map_or(OPTION_RANDOM_VALUE, |(id, _)| *id)
    }

    fn select(&mut self, id: i32) {
        let index = self.items.iter().rposition(|(other, _)| *other == id);
        self.selected = index.or(self.selected);
    }
}

/// 選択可能なファイル
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomFile {
    pub name: String,
    /// `*` を含むファイルパス
    pub path: String,
    /// デフォルトファイル名
    pub default: Option<String>,
    pub selected: Option<String>,
}

/// 選択可能なオフセット
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomOffset {
    pub name: String,
    pub id: i32,
    /// `x`、`y`、`w`、`h`、`r`、`a` の変更を許可するか
    pub editable: [bool; 6],
    pub offset: Option<SkinOffset>,
}

impl CustomOffset {
    pub fn new(name: impl Into<String>, id: i32, editable: [bool; 6]) -> Self {
        Self {
            name: name.into(),
            id,
            editable,
            offset: None,
        }
    }
}

/// スキン設定画面で編集する数値オプション
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomNumber {
    pub name: String,
    pub min: i32,
    pub max: i32,
    /// デフォルト値(min-maxに収めた値)
    pub default: i32,
    pub value: i32,
}

impl CustomNumber {
    pub fn new(name: impl Into<String>, min: i32, max: i32, default: i32) -> Self {
        let (min, max) = (min.min(max), min.max(max));
        let default = default.clamp(min, max);
        Self {
            name: name.into(),
            min,
            max,
            default,
            value: default,
        }
    }

    pub fn clamp(&self, value: i32) -> i32 {
        value.clamp(self.min, self.max)
    }
}

/// カテゴリーに入るもの。ヘッダーの一覧の中の番号
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomItem {
    Option(usize),
    File(usize),
    Offset(usize),
    Number(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomCategory {
    pub name: String,
    pub items: Vec<CustomItem>,
}

/// スキンのヘッダ情報
#[derive(Debug, Clone, Default)]
pub struct SkinHeader {
    pub format: SkinFormat,
    pub path: PathBuf,
    pub skin_type: Option<SkinType>,
    pub name: String,
    pub author: String,
    pub options: Vec<CustomOption>,
    pub files: Vec<CustomFile>,
    pub offsets: Vec<CustomOffset>,
    pub numbers: Vec<CustomNumber>,
    pub categories: Vec<CustomCategory>,
    pub resolution: Resolution,
    source_resolution: Option<Resolution>,
    destination_resolution: Option<Resolution>,
}

fn pick<'a, T>(random: &mut JavaRandom, items: &'a [T]) -> Option<&'a T> {
    items.get((random.next_double() * items.len() as f64) as usize)
}

impl SkinHeader {
    /// スキンを作ったときの大きさ
    pub fn source_resolution(&self) -> Resolution {
        self.source_resolution.unwrap_or(self.resolution)
    }

    /// 表示する大きさ
    pub fn destination_resolution(&self) -> Resolution {
        self.destination_resolution.unwrap_or(self.resolution)
    }

    pub fn set_resolutions(&mut self, source: Resolution, destination: Resolution) {
        self.source_resolution = Some(source);
        self.destination_resolution = Some(destination);
    }

    /// 選んだオプションの番号
    pub fn enabled_options(&self) -> Vec<i32> {
        self.options
            .iter()
            .map(CustomOption::selected_option)
            .collect()
    }

    /// 保存した設定に合わせて項目を選ぶ。必ず使う設定が使えなくなっていれば、その理由を返す
    pub fn apply(&mut self, property: &Property) -> Result<(), String> {
        let selection = property.required_selection.as_ref();
        let required = skin_customization::resolve_required_files(self, selection)?;
        let mut random = JavaRandom::from_entropy();
        for custom in &mut self.options {
            let mut id = custom.default_option();
            let mut stored = property.option.iter();
            if let Some(stored) = stored.find(|stored| stored.name.as_ref() == Some(&custom.name)) {
                id = if stored.value != OPTION_RANDOM_VALUE {
                    stored.value
                } else {
                    pick(&mut random, &custom.items).map_or(id, |(id, _)| *id)
                };
            }
            custom.select(id);
        }
        for custom in &mut self.files {
            if let Some(name) = required.get(&custom.name) {
                custom.selected = Some(name.clone());
                continue;
            }
            for stored in &property.file {
                let Some(path) = &stored.path else {
                    continue;
                };
                if stored.name.as_ref() != Some(&custom.name) {
                    continue;
                }
                if path != skin_customization::RANDOM_FILE {
                    custom.selected = Some(path.clone());
                } else if let Some(file) = skin_files::random_file(&custom.path) {
                    let name = file
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    custom.selected = name.or(custom.selected.take());
                }
            }
        }
        for custom in &mut self.offsets {
            let mut stored = property.offset.iter();
            let stored = stored.find(|stored| stored.name.as_ref() == Some(&custom.name));
            custom.offset = Some(stored.cloned().unwrap_or_else(|| SkinOffset {
                name: Some(custom.name.clone()),
                ..SkinOffset::default()
            }));
        }
        for custom in &mut self.numbers {
            let mut stored = property.number.iter();
            let stored = stored.find(|stored| stored.name.as_ref() == Some(&custom.name));
            custom.value = stored.map_or(custom.default, |stored| {
                stored.value.clamp(custom.min, custom.max)
            });
        }
        Ok(())
    }
}

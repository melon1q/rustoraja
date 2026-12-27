use serde::{Deserialize, Serialize};

use super::SkinType;
use crate::config::is_usable_path;
use crate::validatable::{Validatable, remove_invalid_elements};

/// スキンコンフィグ
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinConfig {
    pub path: Option<String>,
    pub properties: Property,
}

impl SkinConfig {
    /// デフォルトスキンの設定。スキンの種類がないか、デフォルトがなければパスは `None`
    pub fn default_for(skin_type_id: i32) -> Self {
        let path = SkinType::from_id(skin_type_id).and_then(default_path);
        Self {
            path: path.map(Into::into),
            ..Self::default()
        }
    }
}

impl Validatable for SkinConfig {
    fn validate(&mut self) -> bool {
        self.path.as_deref().is_some_and(is_usable_path) && self.properties.validate()
    }
}

/// デフォルトスキンのパス
pub fn default_path(skin: SkinType) -> Option<&'static str> {
    Some(match skin {
        SkinType::Play7Keys => "skin/default/play/play7.luaskin",
        SkinType::Play5Keys => "skin/default/play5.json",
        SkinType::Play14Keys => "skin/default/play14.json",
        SkinType::Play10Keys => "skin/default/play10.json",
        SkinType::Play9Keys => "skin/default/play9.json",
        SkinType::MusicSelect => "skin/default/select.json",
        SkinType::Decide => "skin/default/decide/decide.luaskin",
        SkinType::Result => "skin/default/result/result.luaskin",
        SkinType::CourseResult => "skin/default/graderesult.json",
        SkinType::Play24Keys => "skin/default/play24.json",
        SkinType::Play24KeysDouble => "skin/default/play24double.json",
        SkinType::KeyConfig => "skin/default/keyconfig/keyconfig.luaskin",
        SkinType::SkinSelect => "skin/default/skinselect/skinselect.luaskin",
        _ => return None,
    })
}

/// スキンの各種設定項目
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Property {
    /// 設定項目名-数値のセット
    pub option: Vec<SkinOption>,
    /// 設定項目名-ファイルパスのセット
    pub file: Vec<SkinFilePath>,
    /// 設定項目名-オフセットのセット
    pub offset: Vec<SkinOffset>,
    /// 設定項目名-カスタム数値のセット
    pub number: Vec<SkinNumber>,
    notes_offset_center: i32,
    note_adjustment: Option<Vec<i32>>,
    pending_selection: Option<Selection>,
    #[serde(skip)]
    pub required_selection: Option<Selection>,
}

impl Property {
    /// `selection` を反映した設定。元の設定は変えない
    pub fn candidate_for(&self, selection: Option<&Selection>) -> Self {
        let mut candidate = Self {
            pending_selection: None,
            required_selection: selection.cloned(),
            ..self.clone()
        };
        candidate.set_note_adjustment(self.note_adjustment.as_deref());
        if let Some(selection) = selection {
            merge(&mut candidate.option, &selection.options, |o| &o.name);
            merge(&mut candidate.file, &selection.files, |f| &f.name);
        }
        candidate
    }

    pub fn pending_selection(&self) -> Option<&Selection> {
        self.pending_selection.as_ref()
    }

    pub fn set_pending_selection(&mut self, selection: Option<Selection>) {
        self.pending_selection =
            selection.and_then(|mut selection| selection.validate().then_some(selection));
    }

    pub fn note_adjustment(&self) -> [i32; 4] {
        let values = self.note_adjustment.as_deref().unwrap_or_default();
        values.try_into().unwrap_or_default()
    }

    pub fn has_legacy_note_adjustment(&self) -> bool {
        self.note_adjustment.is_some()
    }

    /// 4つの値がすべて0なら、設定なしとして扱う
    pub fn set_note_adjustment(&mut self, values: Option<&[i32]>) {
        self.note_adjustment = values
            .filter(|values| values.len() == 4 && values.iter().any(|&value| value != 0))
            .map(|values| {
                values
                    .iter()
                    .map(|value| value.clamp(&-256, &256))
                    .copied()
                    .collect()
            });
    }

    /// 0 follows the skin; 2/5/8 anchor note resizing at bottom/center/top.
    pub fn notes_offset_center(&self) -> i32 {
        self.notes_offset_center
    }

    pub fn set_notes_offset_center(&mut self, center: i32) {
        self.notes_offset_center = match center {
            2 | 5 | 8 => center,
            _ => 0,
        };
    }
}

/// 同じ名前の項目を置き換え、残りを後ろに加える
fn merge<T: Clone>(saved: &mut Vec<T>, changes: &[T], name: impl Fn(&T) -> &Option<String>) {
    let mut merged: Vec<T> = Vec::new();
    for item in std::mem::take(saved).iter().chain(changes) {
        match merged.iter_mut().find(|other| name(other) == name(item)) {
            Some(other) => *other = item.clone(),
            None => merged.push(item.clone()),
        }
    }
    *saved = merged;
}

impl Validatable for Property {
    fn validate(&mut self) -> bool {
        self.set_notes_offset_center(self.notes_offset_center);
        let note_adjustment = self.note_adjustment.take();
        self.set_note_adjustment(note_adjustment.as_deref());
        let pending_selection = self.pending_selection.take();
        self.set_pending_selection(pending_selection);
        retain_valid(&mut self.option);
        retain_valid(&mut self.file);
        retain_valid(&mut self.offset);
        retain_valid(&mut self.number);
        true
    }
}

fn retain_valid<T: Validatable>(elements: &mut Vec<T>) {
    *elements = remove_invalid_elements(std::mem::take(elements).into_iter().map(Some));
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Selection {
    pub options: Vec<SkinOption>,
    pub files: Vec<SkinFilePath>,
}

impl Validatable for Selection {
    fn validate(&mut self) -> bool {
        retain_valid(&mut self.options);
        retain_valid(&mut self.files);
        !self.options.is_empty() || !self.files.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinOption {
    pub name: Option<String>,
    pub value: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinFilePath {
    pub name: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinOffset {
    pub name: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub r: i32,
    pub a: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinNumber {
    pub name: Option<String>,
    pub value: i32,
}

fn has_name(name: &Option<String>) -> bool {
    name.as_ref().is_some_and(|name| !name.is_empty())
}

impl Validatable for SkinOption {
    fn validate(&mut self) -> bool {
        has_name(&self.name)
    }
}

impl Validatable for SkinFilePath {
    fn validate(&mut self) -> bool {
        let named = self
            .name
            .as_deref()
            .is_some_and(|name| !crate::java_text::is_blank(name));
        named && self.path.as_deref().is_some_and(is_usable_path)
    }
}

impl Validatable for SkinOffset {
    fn validate(&mut self) -> bool {
        has_name(&self.name)
    }
}

impl Validatable for SkinNumber {
    fn validate(&mut self) -> bool {
        has_name(&self.name)
    }
}

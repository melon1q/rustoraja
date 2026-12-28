//! スキン設定画面で変えられる、スキンの項目

use std::fs;
use std::path::Path;

use crate::skin::SkinHeader;
use crate::skin::skin_config::{Property, SkinFilePath, SkinNumber, SkinOffset, SkinOption};
use crate::skin::skin_customization::{RANDOM_FILE, matches_glob};
use crate::skin::skin_header::{CustomFile, CustomNumber, CustomOffset, CustomOption};
use crate::skin::skin_property::OPTION_RANDOM_VALUE;

const RANDOM: &str = "Random";
/// オフセットの値の範囲
const OFFSET_LIMIT: i32 = 9999;
const OFFSET_NAMES: [&str; 6] = ["x", "y", "w", "h", "r", "a"];

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// 選択肢の番号と名前。最後はランダム
    Option(Vec<(i32, String)>),
    /// 選べるファイル。最後はランダム
    File(Vec<String>),
    /// [`OFFSET_NAMES`] の番号
    Offset(usize),
    Number {
        min: i32,
        max: i32,
    },
}

/// 変えられる項目
#[derive(Debug, Clone, PartialEq)]
pub struct SkinItem {
    name: String,
    kind: Kind,
    /// 選択肢の番号か、設定する数値
    value: i32,
}

fn is_named(stored: &Option<String>, name: &str) -> bool {
    stored.as_deref() == Some(name)
}

/// 名前の付いた設定。なければ加える
fn entry<'a, T: Default>(
    stored: &'a mut Vec<T>,
    name: &str,
    name_of: impl Fn(&mut T) -> &mut Option<String>,
) -> &'a mut T {
    let index = { stored.iter_mut() }.position(|item| is_named(name_of(item), name));
    let index = index.unwrap_or_else(|| {
        let mut item = T::default();
        *name_of(&mut item) = Some(name.into());
        stored.push(item);
        stored.len() - 1
    });
    &mut stored[index]
}

fn offset_value(offset: &mut SkinOffset, index: usize) -> &mut i32 {
    match index {
        0 => &mut offset.x,
        1 => &mut offset.y,
        2 => &mut offset.w,
        3 => &mut offset.h,
        4 => &mut offset.r,
        _ => &mut offset.a,
    }
}

fn option_item(custom: &CustomOption, property: &mut Property) -> Option<SkinItem> {
    let (first, _) = custom.items.first()?;
    let stored = { property.option.iter() }
        .find(|option: &&SkinOption| is_named(&option.name, &custom.name))
        .map(|option| option.value);
    let selected = stored.and_then(|value| match value {
        OPTION_RANDOM_VALUE => Some(custom.items.len()),
        value => custom.items.iter().position(|(id, _)| *id == value),
    });
    let selected = selected.unwrap_or_else(|| {
        let mut items = custom.items.iter();
        let default = items.position(|(_, name)| Some(name) == custom.default.as_ref());
        let id = default.map_or(*first, |index| custom.items[index].0);
        entry(&mut property.option, &custom.name, |option| {
            &mut option.name
        })
        .value = id;
        default.unwrap_or(0)
    });
    let mut choices = custom.items.clone();
    choices.push((OPTION_RANDOM_VALUE, RANDOM.into()));
    Some(SkinItem {
        name: custom.name.clone(),
        kind: Kind::Option(choices),
        value: selected as i32,
    })
}

/// 設定できるファイルの指定。`|` で挟んだ部分は除く
fn file_pattern(path: &str) -> (&str, String) {
    let slash = path.rfind('/');
    let directory = slash.map_or(".", |slash| &path[..slash.max(1)]);
    let start = slash.map_or(0, |slash| slash + 1);
    let name = match (path.find('|'), path.rfind('|')) {
        (Some(first), Some(last)) if start <= first => {
            format!("{}{}", &path[start..first], &path[last + 1..])
        }
        _ => path[start..].replace('|', ""),
    };
    (directory, name)
}

/// 選べるものの名前。フォルダを選ぶ項目もある。フォルダを読めなければ `None`
fn file_names(directory: &str, pattern: &str) -> Option<Vec<String>> {
    let pattern: Vec<_> = pattern.to_lowercase().chars().collect();
    let entries = fs::read_dir(Path::new(directory)).ok()?;
    let names = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<_> = names
        .filter(|name| {
            let name: Vec<_> = name.to_lowercase().chars().collect();
            matches_glob(&pattern, &name)
        })
        .collect();
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    Some(names)
}

fn stem(name: &str) -> &str {
    name.rfind('.').map_or(name, |dot| &name[..dot])
}

fn file_item(custom: &CustomFile, property: &mut Property) -> Option<SkinItem> {
    let (directory, pattern) = file_pattern(&custom.path);
    let mut names = file_names(directory, &pattern)?;
    names.push(RANDOM_FILE.into());
    let find = |name: &str| names.iter().position(|other| other == name);

    let stored = { property.file.iter() }
        .find(|file: &&SkinFilePath| is_named(&file.name, &custom.name))
        .and_then(|file| file.path.as_deref());
    let selected = stored.and_then(|stored| {
        // 古いスキンの設定には、`*` より前を除いた名前が残っている
        find(stored).or_else(|| find(&format!("{}{stored}", &pattern[..pattern.rfind('*')?])))
    });
    let default = || {
        let default = custom.default.as_ref()?.to_lowercase();
        let is_default =
            |name: &String| name.to_lowercase() == default || stem(name).to_lowercase() == default;
        names.iter().position(is_default)
    };
    let selected = selected.or_else(default).unwrap_or(0);
    entry(&mut property.file, &custom.name, |file| &mut file.name).path =
        Some(names[selected].clone());
    Some(SkinItem {
        name: custom.name.clone(),
        kind: Kind::File(names),
        value: selected as i32,
    })
}

fn offset_items(custom: &CustomOffset, property: &mut Property) -> impl Iterator<Item = SkinItem> {
    let offset = entry(&mut property.offset, &custom.name, |offset| {
        &mut offset.name
    });
    let mut items = Vec::new();
    for index in (0..OFFSET_NAMES.len()).filter(|&index| custom.editable[index]) {
        items.push(SkinItem {
            name: custom.name.clone(),
            kind: Kind::Offset(index),
            value: *offset_value(offset, index),
        });
    }
    items.into_iter()
}

fn number_item(custom: &CustomNumber, property: &mut Property) -> SkinItem {
    let stored = { property.number.iter() }
        .find(|number: &&SkinNumber| is_named(&number.name, &custom.name))
        .map(|number| custom.clamp(number.value));
    let value = stored.unwrap_or_else(|| {
        let number = entry(&mut property.number, &custom.name, |number| {
            &mut number.name
        });
        number.value = custom.default;
        custom.default
    });
    SkinItem {
        name: custom.name.clone(),
        kind: Kind::Number {
            min: custom.min,
            max: custom.max,
        },
        value,
    }
}

/// スキンの全ての項目。保存していない項目には、既定の値を保存する
pub fn items(header: &SkinHeader, property: &mut Property) -> Vec<SkinItem> {
    let mut items = Vec::new();
    for option in &header.options {
        items.extend(option_item(option, property));
    }
    for file in &header.files {
        items.extend(file_item(file, property));
    }
    for offset in &header.offsets {
        items.extend(offset_items(offset, property));
    }
    for number in &header.numbers {
        items.push(number_item(number, property));
    }
    items
}

impl SkinItem {
    pub fn category_name(&self) -> String {
        match self.kind {
            Kind::Offset(index) => format!("{} - {}", self.name, OFFSET_NAMES[index]),
            _ => self.name.clone(),
        }
    }

    pub fn display_value(&self) -> String {
        match &self.kind {
            Kind::Option(choices) => choices[self.value as usize].1.clone(),
            Kind::File(names) => stem(&names[self.value as usize]).into(),
            Kind::Offset(_) | Kind::Number { .. } => self.value.to_string(),
        }
    }

    /// 次か前の値にして保存する。端の次は反対の端
    pub fn change(&mut self, direction: i32, property: &mut Property) {
        let (min, max) = match &self.kind {
            Kind::Option(choices) => (0, choices.len() as i32 - 1),
            Kind::File(names) => (0, names.len() as i32 - 1),
            Kind::Offset(_) => (-OFFSET_LIMIT, OFFSET_LIMIT),
            &Kind::Number { min, max } => (min, max),
        };
        self.value = match direction >= 0 {
            true if self.value < max => self.value + 1,
            true => min,
            false if self.value > min => self.value - 1,
            false => max,
        };
        let (name, value) = (&*self.name, self.value);
        match &self.kind {
            Kind::Option(choices) => {
                entry(&mut property.option, name, |option| &mut option.name).value =
                    choices[value as usize].0;
            }
            Kind::File(names) => {
                entry(&mut property.file, name, |file| &mut file.name).path =
                    Some(names[value as usize].clone());
            }
            Kind::Offset(index) => {
                let offset = entry(&mut property.offset, name, |offset| &mut offset.name);
                *offset_value(offset, *index) = value;
            }
            Kind::Number { .. } => {
                entry(&mut property.number, name, |number| &mut number.name).value = value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_patterns() {
        let pattern = |path| {
            let (directory, name) = file_pattern(path);
            (directory.to_owned(), name)
        };
        let expected = |directory: &str, name: &str| (directory.to_owned(), name.to_owned());
        assert_eq!(pattern("skin/a/*.png"), expected("skin/a", "*.png"));
        assert_eq!(pattern("skin/a/*|x|.png"), expected("skin/a", "*.png"));
        assert_eq!(pattern("skin/a/bg|x|"), expected("skin/a", "bg"));
        assert_eq!(pattern("*.png"), expected(".", "*.png"));
    }

    #[test]
    fn files_are_resolved() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["BG-Found.PNG", "bg-z.png", "other.png"] {
            fs::write(directory.path().join(name), "").unwrap();
        }
        fs::create_dir(directory.path().join("bg-dir.png")).unwrap();
        let file = |default: &str| CustomFile {
            name: "Background".into(),
            path: format!("{}/bg-*.png", directory.path().display()).replace('\\', "/"),
            default: Some(default.into()),
            selected: None,
        };
        let select = |stored: Option<&str>, default: &str| {
            let mut property = Property::default();
            property.file = stored
                .map(|path| SkinFilePath {
                    name: Some("Background".into()),
                    path: Some(path.into()),
                })
                .into_iter()
                .collect();
            let item = file_item(&file(default), &mut property).unwrap();
            (item.display_value(), property.file[0].path.clone().unwrap())
        };
        let found = ("BG-Found".to_owned(), "BG-Found.PNG".to_owned());
        assert_eq!(select(Some("BG-Found.PNG"), ""), found);
        assert_eq!(select(Some("deleted.png"), "bg-found"), found);
        assert_eq!(
            select(Some("z.png"), "bg-found"),
            ("bg-z".into(), "bg-z.png".into()),
            "settings of older versions lack the part before the wildcard"
        );
        assert_eq!(
            select(Some("Random"), "bg-found"),
            ("Random".into(), "Random".into())
        );
        assert_eq!(
            select(None, "missing"),
            ("bg-dir".into(), "bg-dir.png".into()),
            "folders can be chosen as well"
        );

        let mut missing = file("");
        missing.path = format!("{}/none/*", directory.path().display());
        assert_eq!(file_item(&missing, &mut Property::default()), None);
    }
}

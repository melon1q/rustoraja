//! スキンの設定で選べるファイル

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::skin_config::Selection;
use super::skin_header::{CustomFile, SkinHeader};
use super::skin_property::OPTION_RANDOM_VALUE;
use crate::graphics::Picture;
use crate::java_random::JavaRandom;

/// 毎回違うファイルを使う設定
pub const RANDOM_FILE: &str = "Random";

fn directory(file: &CustomFile) -> &Path {
    match file.path.rfind('/') {
        Some(slash) => Path::new(&file.path[..slash.max(1)]),
        None => Path::new("."),
    }
}

/// `*` は任意の文字列、`?` は任意の一文字
pub(crate) fn matches_glob(pattern: &[char], name: &[char]) -> bool {
    match (pattern.split_first(), name.split_first()) {
        (None, None) => true,
        (Some(('*', rest)), _) => {
            matches_glob(rest, name) || !name.is_empty() && matches_glob(pattern, &name[1..])
        }
        (Some((expected, pattern)), Some((actual, name))) => {
            (*expected == '?' || expected == actual) && matches_glob(pattern, name)
        }
        _ => false,
    }
}

/// 選べるファイルの名前
pub fn file_choices(file: &CustomFile) -> Vec<String> {
    let glob = file.path[file.path.rfind('/').map_or(0, |slash| slash + 1)..].replace('|', "");
    let globs =
        [glob.to_lowercase(), glob.to_uppercase()].map(|glob| glob.chars().collect::<Vec<_>>());
    if glob.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(directory(file)) else {
        return Vec::new();
    };
    let files = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
    let names = files.filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<_> = names
        .filter(|name| {
            let characters: Vec<_> = name.chars().collect();
            name != RANDOM_FILE && globs.iter().any(|glob| matches_glob(glob, &characters))
        })
        .collect();
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    names
}

/// 最初に選んでおくファイル
pub fn default_file<'a>(file: &CustomFile, choices: &'a [String]) -> Option<&'a String> {
    let is_default = |name: &&String| {
        let stem = name.rfind('.').map(|dot| &name[..dot]);
        let is_same = |name: &str| {
            let default = file.default.as_ref();
            default.is_some_and(|default| name.to_lowercase() == default.to_lowercase())
        };
        is_same(name) || stem.is_some_and(is_same)
    };
    choices.iter().find(is_default).or(choices.first())
}

fn is_picture(name: &str) -> bool {
    const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "bmp", "gif", "webp", "tga", "cim"];
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase());
    extension.is_some_and(|extension| EXTENSIONS.contains(&&*extension))
}

/// 変えた項目がまだ選べるか確かめて、使うファイルを決める
pub fn resolve_required_files(
    header: &SkinHeader,
    selection: Option<&Selection>,
) -> Result<HashMap<String, String>, String> {
    let mut resolved = HashMap::new();
    let Some(selection) = selection else {
        return Ok(resolved);
    };
    for change in &selection.options {
        let name = change.name.as_deref().unwrap_or_default();
        let is_allowed = header.options.iter().any(|option| {
            let mut items = option.items.iter();
            option.name == name
                && (change.value == OPTION_RANDOM_VALUE && !option.items.is_empty()
                    || items.any(|(id, _)| *id == change.value))
        });
        if !is_allowed {
            return Err(format!("Skin option no longer available: {name}"));
        }
    }
    for change in &selection.files {
        let name = change.name.as_deref().unwrap_or_default();
        let selected = change.path.as_deref().unwrap_or_default();
        let Some(file) = header.files.iter().find(|file| file.name == name) else {
            return Err(format!("Skin file option no longer available: {name}"));
        };
        let choices = file_choices(file);
        let random = (JavaRandom::from_entropy().next_double() * choices.len() as f64) as usize;
        let random = choices.get(random).filter(|_| selected == RANDOM_FILE);
        let Some(choice) = random.or_else(|| choices.iter().find(|choice| *choice == selected))
        else {
            return Err(format!(
                "Skin file no longer available: {name} / {selected}"
            ));
        };
        let path = directory(file).join(choice);
        if fs::File::open(&path).is_err() {
            return Err(format!("Skin file is not readable: {}", path.display()));
        }
        if is_picture(choice) && Picture::load_file(&path).is_none() {
            return Err(format!(
                "Skin image could not be decoded: {}",
                path.display()
            ));
        }
        resolved.insert(name.to_owned(), choice.clone());
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::skin_config::{Property, SkinFilePath, SkinOption};
    use crate::skin::skin_header::CustomOption;

    #[test]
    fn choices_are_checked_before_they_are_used() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["b.png", "A.PNG", "c.txt", "Random"] {
            fs::write(directory.path().join(name), "not a picture").unwrap();
        }
        let path = |glob: &str| format!("{}/{glob}", directory.path().display());
        let file = |glob: &str, default: &str| CustomFile {
            name: glob.into(),
            path: path(glob),
            default: Some(default.into()),
            selected: None,
        };
        let pictures = file("*.png", "B");
        let choices = file_choices(&pictures);
        assert_eq!(choices, ["A.PNG", "b.png"]);
        assert_eq!(default_file(&pictures, &choices), Some(&"b.png".to_owned()));
        assert_eq!(
            default_file(&file("*", "x"), &choices),
            Some(&"A.PNG".to_owned())
        );

        let items = vec![(900, "Off".to_owned()), (901, "On".to_owned())];
        let mut header = SkinHeader::default();
        header.options = vec![CustomOption::new("option", items, Some("On".into()))];
        header.files = vec![pictures, file("*.txt", "")];
        let property = |option: i32, file: &str, path: &str| {
            Property::default().candidate_for(Some(&Selection {
                options: vec![SkinOption {
                    name: Some("option".into()),
                    value: option,
                }],
                files: vec![SkinFilePath {
                    name: Some(file.into()),
                    path: Some(path.into()),
                }],
            }))
        };
        let mut error = |option, file, path| header.apply(&property(option, file, path)).err();
        assert!(
            error(5, "*.txt", "c.txt")
                .unwrap()
                .contains("option no longer")
        );
        assert!(
            error(900, "*.txt", "d.txt")
                .unwrap()
                .contains("file no longer")
        );
        assert!(
            error(900, "*.png", "b.png")
                .unwrap()
                .contains("not be decoded")
        );
        assert_eq!(error(-1, "*.txt", "Random"), None);
        assert_eq!(header.files[1].selected.as_deref(), Some("c.txt"));
        // -1 はどれかを選ぶ
        assert!([[900], [901]].contains(&header.enabled_options()[..].try_into().unwrap()));
    }
}

//! 使えるスキンの一覧と、スキンごとの設定の履歴

use std::fs;
use std::path::{Path, PathBuf};

use crate::skin::skin_header::SkinFormat;
use crate::skin::{self, SkinConfig, SkinHeader, SkinType};
use crate::{PlaySide, PlayerConfig, java_path};

fn find_skins(path: &Path, found: &mut Vec<PathBuf>) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            find_skins(&path, found);
        }
    } else if metadata.is_file()
        && let Some(extension) = path.extension()
        && ["lr2skin", "luaskin", "json"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    {
        found.push(path.into());
    }
}

/// LR2 の 7KEYS と 14KEYS のスキンを、5KEYS と 10KEYS でも使えるようにしたもの
fn for_fewer_keys(header: &SkinHeader) -> Option<SkinHeader> {
    let (kind, keys, suffix) = match header.skin_type? {
        SkinType::Play7Keys => (SkinType::Play5Keys, "7key", " (7KEYS) "),
        SkinType::Play14Keys => (SkinType::Play10Keys, "14key", " (14KEYS) "),
        SkinType::Play7KeysBattle => (SkinType::Play5KeysBattle, "7key", " (7KEYS BATTLE) "),
        _ => return None,
    };
    let mut header = (header.format == SkinFormat::Lr2).then(|| header.clone())?;
    if !header.name.to_lowercase().contains(keys) {
        header.name.push_str(suffix);
    }
    header.skin_type = Some(kind);
    Some(header)
}

/// 種類の画面で使えるスキンか
pub fn supports(header: &SkinHeader, kind: SkinType) -> bool {
    let fewer = || for_fewer_keys(header).and_then(|header| header.skin_type);
    header.skin_type == Some(kind) || fewer() == Some(kind)
}

/// ファイルのスキン。使える種類が複数あれば、それぞれを返す。読めなければ空
pub fn load_file(path: &Path, root: &str) -> Vec<SkinHeader> {
    let Some(header) = skin::load_header(path, root) else {
        log::warn!("スキンのヘッダーを読めません: {}", path.display());
        return Vec::new();
    };
    let fewer = for_fewer_keys(&header);
    [header].into_iter().chain(fewer).collect()
}

/// 読めるスキンの一覧。壊れたスキンは除く
pub fn load_headers(root: &str) -> Vec<SkinHeader> {
    let mut paths = Vec::new();
    find_skins(Path::new(root), &mut paths);
    paths
        .iter()
        .flat_map(|path| load_file(path, root))
        .collect()
}

pub fn is_same_path(first: Option<&str>, second: Option<&str>) -> bool {
    let normalize = |path| java_path::normalize(&java_path::absolute(Path::new(path)));
    match (first, second) {
        (Some(first), Some(second)) => first == second || normalize(first) == normalize(second),
        _ => false,
    }
}

/// 別のスキンに替えても元に戻せるように、今の設定を残す
pub fn save_history(player: &mut PlayerConfig, kind: SkinType, side: PlaySide) {
    let config = player.skin_config(kind, side);
    let Some(config) = config.filter(|config| config.path.is_some()) else {
        return;
    };
    let config = config.clone();
    let mut history = player.skin_history(side).to_vec();
    let mut saved = history.iter_mut();
    match saved.find(|saved| is_same_path(saved.path.as_deref(), config.path.as_deref())) {
        Some(saved) => *saved = config,
        None => history.push(config),
    }
    player.set_skin_history(side, history);
}

/// スキンの設定。前に使ったことがあれば、そのときの設定に戻す
pub fn restore(player: &PlayerConfig, side: PlaySide, path: &str) -> SkinConfig {
    let mut config = SkinConfig {
        path: Some(path.into()),
        ..SkinConfig::default()
    };
    let mut history = player.skin_history(side).iter();
    if let Some(saved) = history.find(|saved| is_same_path(saved.path.as_deref(), Some(path))) {
        config.properties = saved.properties.candidate_for(None);
        let pending = saved.properties.pending_selection().cloned();
        config.properties.set_pending_selection(pending);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::skin_config::SkinNumber;

    #[test]
    fn settings_return_with_the_skin() {
        let mut player = PlayerConfig::default();
        let (kind, side) = (SkinType::Result, PlaySide::P1);
        let number = SkinNumber {
            name: Some("Size".into()),
            value: 7,
        };
        let mut config = restore(&player, side, "skin/a.json");
        assert!(config.properties.number.is_empty());
        config.properties.number.push(number.clone());
        player.set_skin_config(kind, side, Some(config));
        save_history(&mut player, kind, side);
        save_history(&mut player, kind, side);
        let saved = player.skin_history(side).iter();
        let saved = saved.filter(|saved| saved.path.as_deref() == Some("skin/a.json"));
        assert_eq!(saved.count(), 1);
        let other = restore(&player, side, "skin/b.json");
        assert!(other.properties.number.is_empty());
        let absolute = std::path::absolute("skin/a.json").unwrap();
        let config = restore(&player, side, &absolute.to_string_lossy());
        assert_eq!(config.properties.number, [number]);
    }
}

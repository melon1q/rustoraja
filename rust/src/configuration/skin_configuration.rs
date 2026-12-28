use std::fs;
use std::path::{Path, PathBuf};

use super::skin_item::{SkinItem, items};
use crate::input::keyboard::{ControlKey, KeyboardShortcut};
use crate::java_path;
use crate::main_context::Request;
use crate::main_state::{Screen, SkinConfigView};
use crate::skin::skin_header::SkinFormat;
use crate::skin::skin_property_mapper::{skin_customize_index, skin_select_type};
use crate::skin::{self, SkinConfig, SkinHeader, SkinType};
use crate::{MainContext, MainStateType, PlaySide, ScoreData, ScoreDataProperty};

/// スキン設定画面
///
/// 選んでいるスキンの見本はまだ描かない
#[derive(Default)]
pub struct SkinConfiguration {
    score: ScoreDataProperty,
    /// 選んでいる種類。スキンを読み込むまでは `None`
    kind: Option<SkinType>,
    side: PlaySide,
    /// 全てのスキン
    all: Vec<SkinHeader>,
    /// 選んでいる種類のスキンの、[`Self::all`] での番号
    available: Vec<usize>,
    /// 選んでいるスキンの、[`Self::available`] での番号
    selected: Option<usize>,
    items: Vec<SkinItem>,
    /// 最初に見せる項目
    offset: usize,
    max_offset: usize,
}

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

/// 読めるスキンの一覧。壊れたスキンは除く
fn load_headers(root: &str) -> Vec<SkinHeader> {
    let mut paths = Vec::new();
    find_skins(Path::new(root), &mut paths);
    let mut headers = Vec::new();
    for path in paths {
        let Some(header) = skin::load_header(&path, root) else {
            log::warn!("スキンのヘッダーを読めません: {}", path.display());
            continue;
        };
        let fewer = for_fewer_keys(&header);
        headers.push(header);
        headers.extend(fewer);
    }
    headers
}

fn is_same_path(first: Option<&str>, second: Option<&str>) -> bool {
    let normalize = |path| java_path::normalize(&java_path::absolute(Path::new(path)));
    match (first, second) {
        (Some(first), Some(second)) => first == second || normalize(first) == normalize(second),
        _ => false,
    }
}

impl SkinConfiguration {
    pub fn new() -> Self {
        Self::default()
    }

    /// 選んでいるスキン
    pub fn header(&self) -> Option<&SkinHeader> {
        Some(&self.all[*self.available.get(self.selected?)?])
    }

    /// 編集している側
    pub fn side(&self) -> PlaySide {
        self.side
    }

    fn config<'a>(&self, main: &'a mut MainContext) -> Option<&'a mut SkinConfig> {
        main.player.skin_config(self.kind?, self.side)
    }

    /// 別のスキンに替えても元に戻せるように、今の設定を残す
    fn save_history(&self, main: &mut MainContext) {
        let Some(config) = self.config(main).filter(|config| config.path.is_some()) else {
            return;
        };
        let config = config.clone();
        let mut history = main.player.skin_history(self.side).to_vec();
        let mut saved = history.iter_mut();
        match saved.find(|saved| is_same_path(saved.path.as_deref(), config.path.as_deref())) {
            Some(saved) => *saved = config,
            None => history.push(config),
        }
        main.player.set_skin_history(self.side, history);
    }

    fn change_skin_type(&mut self, main: &mut MainContext, kind: SkinType, side: PlaySide) {
        self.save_history(main);
        self.kind = Some(kind);
        self.side = if main.player.is_independent_play_sides() && PlaySide::supports_skin(kind) {
            side
        } else {
            PlaySide::P1
        };
        self.available = (0..self.all.len())
            .filter(|&index| self.all[index].skin_type == Some(kind))
            .collect();
        let path = self.config(main).and_then(|config| config.path.clone());
        // ランチャーで選んだスキンのパスは絶対パスになっている
        let selected = path.filter(|path| !path.is_empty()).and_then(|path| {
            let mut skins = self.available.iter();
            skins.rposition(|&index| is_same_path(self.all[index].path.to_str(), Some(&path)))
        });
        self.select_skin(main, selected);
    }

    fn select_skin(&mut self, main: &mut MainContext, index: Option<usize>) {
        self.selected = index;
        self.offset = 0;
        self.items = match (self.header(), self.config(main)) {
            (Some(header), Some(config)) => items(header, &mut config.properties),
            _ => Vec::new(),
        };
        let skin = main.skin.configuration.as_ref();
        let visible = skin.map_or(0, |skin| skin.property_count);
        self.max_offset = self.items.len().saturating_sub(visible);
    }

    fn change_item(&mut self, main: &mut MainContext, index: usize, direction: i32) {
        if let Some(config) =
            { self.kind }.and_then(|kind| main.player.skin_config(kind, self.side))
            && let Some(item) = self.items.get_mut(self.offset + index)
        {
            item.change(direction, &mut config.properties);
        }
    }
}

impl SkinConfigView for SkinConfiguration {
    fn skin_type(&self) -> SkinType {
        self.kind.unwrap_or(SkinType::Play7Keys)
    }

    fn category_name(&self, index: usize) -> String {
        let item = self.items.get(self.offset + index);
        item.map_or_else(String::new, SkinItem::category_name)
    }

    fn display_value(&self, index: usize) -> String {
        let item = self.items.get(self.offset + index);
        item.map_or_else(String::new, SkinItem::display_value)
    }

    fn skin_select_position(&self) -> f32 {
        if self.max_offset == 0 {
            0.0
        } else {
            self.offset as f32 / self.max_offset as f32
        }
    }

    fn set_skin_select_position(&mut self, position: f32) {
        if (0.0..=1.0).contains(&position) {
            self.offset = (self.max_offset as f32 * position) as usize;
        }
    }

    fn selected_skin(&self) -> Option<(&str, &str)> {
        { self.header() }.map(|header| (header.name.as_str(), header.author.as_str()))
    }

    fn change_skin(&mut self, main: &mut MainContext, direction: i32) {
        let Some(kind) = self.kind else {
            return;
        };
        let count = self.available.len();
        if count == 0 {
            log::warn!("利用可能なスキンがありません");
            return;
        }
        self.save_history(main);
        let step = if direction >= 0 { 1 } else { count - 1 };
        let index = self.selected.map_or(0, |index| (index + step) % count);
        let path = self.all[self.available[index]].path.to_string_lossy();
        let mut config = SkinConfig {
            path: Some(path.into_owned()),
            ..SkinConfig::default()
        };
        // 前に使ったことがあれば、そのときの設定に戻す
        let mut history = main.player.skin_history(self.side).iter();
        let saved =
            history.find(|saved| is_same_path(saved.path.as_deref(), config.path.as_deref()));
        if let Some(saved) = saved {
            config.properties = saved.properties.candidate_for(None);
            let pending = saved.properties.pending_selection().cloned();
            config.properties.set_pending_selection(pending);
        }
        main.player.set_skin_config(kind, self.side, Some(config));
        self.select_skin(main, Some(index));
    }

    fn restart_preview(&mut self, _main: &mut MainContext) {}

    fn toggle_preview_pause(&mut self, _main: &mut MainContext) {}

    fn seek_preview(&mut self, _main: &mut MainContext, _offset_ms: i64) {}

    fn change_preview_scenario(&mut self, _main: &mut MainContext, _direction: i32) {}
}

impl Screen for SkinConfiguration {
    fn kind(&self) -> MainStateType {
        MainStateType::SkinConfig
    }

    fn score(&self) -> &ScoreDataProperty {
        &self.score
    }

    fn score_data(&self) -> Option<&ScoreData> {
        None
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        Some(SkinType::SkinSelect)
    }

    fn skin_config(&self) -> Option<&dyn SkinConfigView> {
        Some(self)
    }

    fn skin_config_mut(&mut self) -> Option<&mut dyn SkinConfigView> {
        Some(self)
    }

    fn execute_event(&mut self, main: &mut MainContext, id: i32, arg1: i32, _arg2: i32) {
        if let Some(index) = skin_customize_index(id) {
            self.change_item(main, index, arg1);
        } else if let Some(kind) = skin_select_type(id) {
            self.change_skin_type(main, kind, self.side);
        }
    }

    /// スキンは画面に入るたびに探す
    fn create(&mut self, main: &mut MainContext) {
        *self = Self {
            side: self.side,
            all: load_headers(&main.config.skinpath),
            ..Self::default()
        };
    }

    fn prepare(&mut self, main: &mut MainContext) {
        let skin = main.skin.configuration.as_ref();
        let kind = skin.and_then(|skin| SkinType::from_id(skin.default_category));
        self.change_skin_type(main, kind.unwrap_or(SkinType::Play7Keys), self.side);
    }

    fn render(&mut self, main: &mut MainContext) {
        if main.input.take_control_press(ControlKey::Escape) {
            main.save_config();
            main.request(Request::ChangeState(MainStateType::MusicSelect));
        }
    }

    fn input(&mut self, main: &mut MainContext) {
        if let Some(kind) = self.kind
            && main.player.is_independent_play_sides()
            && PlaySide::supports_skin(kind)
            && main.input.shortcuts.take(KeyboardShortcut::SwitchSkinSide)
        {
            self.change_skin_type(main, kind, self.side.other());
        }
        let scroll = -main.input.vertical_scroll();
        if scroll != 0 {
            main.input.reset_scroll();
            let offset = self.offset.saturating_add_signed(scroll as isize);
            self.offset = offset.min(self.max_offset);
        }
    }
}

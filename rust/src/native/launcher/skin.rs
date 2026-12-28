use std::path::Path;

use beatoraja::configuration::skin_catalog::{self, is_same_path};
use beatoraja::configuration::skin_item::{SkinItem, grouped_items};
use beatoraja::skin::skin_header::SkinFormat;
use beatoraja::skin::skin_property::OFFSET_NOTES_1P;
use beatoraja::skin::{SkinConfig, SkinHeader, SkinType};
use beatoraja::{PlaySide, PlayerConfig};

use super::Launcher;
use super::job::{Job, finished};
use super::ui::{NOTE, Ui, WARNING};

pub struct SkinPage {
    scan: Option<Job<Vec<SkinHeader>>>,
    headers: Vec<SkinHeader>,
    kind: SkinType,
    side: PlaySide,
    /// The number of the selected skin in `headers`
    selected: Option<usize>,
    groups: Vec<(String, Vec<SkinItem>)>,
    error: &'static str,
}

fn notes_offset(header: &SkinHeader) -> bool {
    let mut offsets = header.offsets.iter();
    { header.skin_type }.is_some_and(|kind| kind.mode().is_some())
        && offsets.any(|offset| offset.id == OFFSET_NOTES_1P)
}

impl SkinPage {
    pub fn new(root: &str) -> Self {
        let root = root.to_owned();
        Self {
            scan: Some(Job::start(move || skin_catalog::load_headers(&root))),
            headers: Vec::new(),
            kind: SkinType::Play7Keys,
            side: PlaySide::P1,
            selected: None,
            groups: Vec::new(),
            error: "",
        }
    }

    pub fn is_ready(&self) -> bool {
        self.scan.is_none()
    }

    pub fn update(&mut self, player: &mut PlayerConfig) {
        if let Some(headers) = finished(&mut self.scan) {
            self.headers = headers.unwrap_or_default();
            self.refresh(player);
        }
    }

    /// Follows the settings of the player after they were changed elsewhere.
    pub fn refresh(&mut self, player: &mut PlayerConfig) {
        if !player.is_independent_play_sides() || !PlaySide::supports_skin(self.kind) {
            self.side = PlaySide::P1;
        }
        let config = player.skin_config(self.kind, self.side);
        let path = config.as_ref().and_then(|config| config.path.as_deref());
        let is_used = |header: &SkinHeader| {
            header.skin_type == Some(self.kind) && is_same_path(header.path.to_str(), path)
        };
        self.selected = self.headers.iter().rposition(is_used);
        self.groups = match (self.selected, config) {
            (Some(index), Some(config)) => {
                grouped_items(&self.headers[index], &mut config.properties)
            }
            _ => Vec::new(),
        };
    }

    pub fn save_history(&self, player: &mut PlayerConfig) {
        skin_catalog::save_history(player, self.kind, self.side);
    }

    fn use_skin(&mut self, player: &mut PlayerConfig, path: &str) {
        self.save_history(player);
        let config = skin_catalog::restore(player, self.side, path);
        player.set_skin_config(self.kind, self.side, Some(config));
        self.refresh(player);
    }

    /// Uses a file that may be outside of the skin folder.
    fn open(&mut self, player: &mut PlayerConfig, path: &Path, root: &str) {
        let is_listed = |header: &SkinHeader| {
            header.skin_type == Some(self.kind) && is_same_path(header.path.to_str(), path.to_str())
        };
        if !self.headers.iter().any(is_listed) {
            let headers = skin_catalog::load_file(path, root);
            if headers.is_empty() {
                self.error = "Could not read this skin";
                return;
            }
            if !headers.iter().any(is_listed) {
                self.error = "This skin is for another skin type";
                return;
            }
            self.headers.extend(headers);
        }
        self.error = "";
        self.use_skin(player, &path.to_string_lossy());
    }
}

impl Launcher {
    pub(super) fn skin_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Skin");
        let (page, player) = (&mut self.skins, &mut self.player);
        if !page.is_ready() {
            ui.note("Looking for skins…", NOTE);
            return;
        }
        let mut slots = Vec::new();
        for kind in SkinType::ALL {
            slots.push(((kind, PlaySide::P1), kind.name().to_owned()));
            if player.is_independent_play_sides() && PlaySide::supports_skin(kind) {
                slots.push(((kind, PlaySide::P2), format!("{} (2P)", kind.name())));
            }
        }
        let slots: Vec<_> = slots.iter().map(|(slot, name)| (*slot, &**name)).collect();
        let mut slot = (page.kind, page.side);
        if ui.choice("Category", &mut slot, &slots) {
            page.save_history(player);
            (page.kind, page.side) = slot;
            page.error = "";
            page.refresh(player);
        }

        let available = page.headers.iter().enumerate();
        let available = available.filter(|(_, header)| header.skin_type == Some(page.kind));
        let (indices, names): (Vec<_>, Vec<_>) = available
            .map(|(index, header)| {
                let suffix = match header.format {
                    SkinFormat::Lr2 => " (LR2 Skin)",
                    SkinFormat::Beatoraja => "",
                };
                (index, format!("{}{suffix}", header.name))
            })
            .unzip();
        let current = page
            .selected
            .and_then(|selected| indices.iter().position(|&it| it == selected));
        if let Some(index) = ui.select("Skin", current, &names) {
            let path = page.headers[indices[index]]
                .path
                .to_string_lossy()
                .into_owned();
            page.error = "";
            page.use_skin(player, &path);
        }
        let path = player.skin_config(page.kind, page.side);
        let path = path.and_then(|config| config.path.clone());
        ui.show("File", path.as_deref().unwrap_or("—"));
        match ui.buttons(&[("Open skin file…", true), ("Default skin", true)]) {
            Some(0) => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Skin", &["lr2skin", "json", "luaskin"])
                    .pick_file()
                {
                    page.open(player, &path, &self.config.skinpath);
                }
            }
            Some(_) => {
                page.save_history(player);
                let config = SkinConfig::default_for(page.kind.id());
                player.set_skin_config(page.kind, page.side, Some(config));
                page.error = "";
                page.refresh(player);
            }
            None => {}
        }
        if !page.error.is_empty() {
            ui.note(page.error, WARNING);
        }

        let Some(header) = page.selected.map(|index| &page.headers[index]) else {
            if path.is_some_and(|path| !path.is_empty()) {
                ui.note(
                    "This skin is not among the skins found for the category.",
                    WARNING,
                );
            }
            return;
        };
        if !header.author.is_empty() {
            ui.show("Author", &header.author);
        }
        let Some(config) = player.skin_config(page.kind, page.side) else {
            return;
        };
        let property = &mut config.properties;
        if notes_offset(header) {
            let mut center = property.notes_offset_center();
            let centers = [
                (0, "Skin default"),
                (2, "2 (Bottom)"),
                (5, "5 (Center)"),
                (8, "8 (Top)"),
            ];
            if ui.choice("Notes Offset Center", &mut center, &centers) {
                property.set_notes_offset_center(center);
            }
        }
        for (group, (name, items)) in page.groups.iter_mut().enumerate() {
            if name.is_empty() {
                ui.space(8.0);
            } else {
                ui.heading(name);
            }
            for (index, item) in items.iter_mut().enumerate() {
                ui.scope = format!("skin {group}.{index}");
                let label = item.category_name();
                let value = item.value();
                let next = if let Some(choices) = item.choices() {
                    let index = ui.select(&label, Some(value as usize), &choices);
                    index.map(|index| index as i32)
                } else {
                    let (first, last) = item.range();
                    let mut next = value;
                    ui.int(&label, &mut next, first..=last, 1).then_some(next)
                };
                if let Some(next) = next {
                    item.set(next, property);
                }
            }
        }
    }
}

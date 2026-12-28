//! プレイ中に、スキンの位置と設定を調整する。描き方と操作の受け取りは画面を持つ側が決める

use std::path::Path;

use super::{SkinJudge, SkinNote};
use crate::configuration::skin_catalog::{self, is_same_path};
use crate::main_state::{PlayState, PlayView, Screen, StateRef};
use crate::skin::object::{Placement, SkinObject};
use crate::skin::skin_config::{Property, Selection, SkinFilePath, SkinOffset, SkinOption};
use crate::skin::skin_customization::{RANDOM_FILE, default_file, file_choices};
use crate::skin::skin_header::CustomOffset;
use crate::skin::skin_property::{OFFSET_ALL, OFFSET_NOTES_1P, OPTION_RANDOM_VALUE, TIMER_PLAY};
use crate::skin::{self, Skin, SkinConfig, SkinHeader, SkinType, skin_loader};
use crate::{BmsPlayerMode, MainContext, Mode, PlaySide, PlayerConfig, Validatable};

/// 位置の調整の範囲
const LIMIT: i32 = 9999;

pub const AXES: [&str; 4] = ["X", "Y", "Width", "Height"];

/// 調整できるプレイか
pub fn allows(mode: BmsPlayerMode) -> bool {
    matches!(mode.mode, Mode::Practice | Mode::Autoplay)
}

/// 調整できる画面か。設定されたスキンではなく、デフォルトのスキンで代用していれば調整できない
pub fn can_adjust(main: &MainContext, screen: &dyn Screen) -> bool {
    let skin = main.skin.play.as_ref();
    screen.play().is_some()
        && main.resource.play_mode.is_some_and(allows)
        && skin.is_some_and(|skin| skin.settings.is_some())
}

/// 画面を続けたままスキンを読み直せるか。練習を始める前だけ
pub fn can_preview(main: &MainContext, screen: &dyn Screen) -> bool {
    let is_waiting = |play: &dyn PlayView| play.state() == PlayState::Practice;
    { main.resource.play_mode }.is_some_and(|mode| mode.mode == Mode::Practice)
        && screen.play().is_some_and(is_waiting)
        && !main.timer.is_on(TIMER_PLAY)
        && can_adjust(main, screen)
        && !main.skin.is_editing_text
}

fn is_named(name: &Option<String>, other: &str) -> bool {
    name.as_deref() == Some(other)
}

/// 定義が一つだけなら、それを返す
fn definition(header: &SkinHeader, id: i32) -> Option<&CustomOffset> {
    let mut matches = header.offsets.iter().filter(|offset| offset.id == id);
    matches.next().filter(|_| matches.next().is_none())
}

fn uses(placement: &Placement, id: i32) -> bool {
    placement.offset_ids().contains(&id)
}

fn as_note(object: &dyn SkinObject) -> Option<&SkinNote> {
    (object as &dyn std::any::Any).downcast_ref()
}

fn values(offset: &SkinOffset) -> [i32; 4] {
    [offset.x, offset.y, offset.w, offset.h]
}

fn with_values(name: &str, original: &SkinOffset, [x, y, w, h]: [i32; 4]) -> SkinOffset {
    SkinOffset {
        name: Some(name.into()),
        x,
        y,
        w,
        h,
        ..original.clone()
    }
}

fn store(property: &mut Property, value: SkinOffset) {
    property.offset.retain(|offset| offset.name != value.name);
    property.offset.push(value);
}

/// 以前のノートだけの調整を、同じ表示になるときだけ、スキンの定義したオフセットに移す
pub fn migrate_legacy(skin: &mut Skin, property: &mut Property, path: &str) -> bool {
    // Lua と JSON のスキンは、読み込み中の計算にもオフセットを使うことがある
    if !property.has_legacy_note_adjustment() || !path.to_lowercase().ends_with(".lr2skin") {
        return false;
    }
    let Some((name, editable)) = definition(&skin.header, OFFSET_NOTES_1P)
        .map(|definition| (definition.name.clone(), definition.editable))
    else {
        return false;
    };
    let Some(stored) = skin.offsets.get(&OFFSET_NOTES_1P) else {
        return false;
    };
    let delta = property.note_adjustment();
    let mut merged = values(stored);
    for (axis, delta) in delta
        .into_iter()
        .enumerate()
        .filter(|(_, delta)| *delta != 0)
    {
        merged[axis] = merged[axis].saturating_add(delta);
        if !editable[axis] || !(-LIMIT..=LIMIT).contains(&merged[axis]) {
            return false;
        }
    }
    let mut has_notes = false;
    for object in skin.objects() {
        let placement = object.placement();
        if let Some(note) = as_note(&**object) {
            has_notes = true;
            // 他のオフセットも大きさを変えるなら、以前の下限が効かなかったとは言えない
            if placement.offset_ids() != [OFFSET_NOTES_1P]
                || !(1..=9).contains(&placement.offset_center())
                || !note.can_migrate_size((delta[2], delta[3]), (merged[2], merged[3]))
            {
                return false;
            }
        } else if uses(placement, OFFSET_NOTES_1P) {
            return false;
        } else if let Some(judge) = (&**object as &dyn std::any::Any).downcast_ref::<SkinJudge>() {
            let images = judge.images.iter().flatten().map(SkinObject::placement);
            let counts = judge.counts.iter().flatten().map(SkinObject::placement);
            if images.chain(counts).any(|part| uses(part, OFFSET_NOTES_1P)) {
                return false;
            }
        }
    }
    if !has_notes {
        return false;
    }
    let value = with_values(&name, stored, merged);
    store(property, value.clone());
    skin.offsets.insert(OFFSET_NOTES_1P, value);
    property.set_note_adjustment(None);
    true
}

/// 描画に使っている値を、直接変える調整
#[derive(Debug, Clone)]
pub struct OffsetEdit {
    id: i32,
    pub name: String,
    editable: [bool; 6],
    values: [i32; 4],
    stored: SkinOffset,
    /// 調整を始める前に描画に使っていた値
    original: [f32; 4],
}

impl OffsetEdit {
    fn all(main: &MainContext, skin: &Skin) -> Vec<Self> {
        let edit = |id: i32| {
            let definition = definition(&skin.header, id)?;
            let stored = skin.offsets.get(&id)?;
            let live = main.offsets.get(id as usize)?;
            let is_used = match id {
                OFFSET_NOTES_1P => { skin.objects().iter() }
                    .any(|object| as_note(&**object).is_some() && uses(object.placement(), id)),
                _ => skin.header.skin_type.is_some_and(SkinType::is_play),
            };
            is_used.then(|| Self {
                id,
                name: definition.name.clone(),
                editable: definition.editable,
                values: values(stored),
                stored: stored.clone(),
                original: [live.x, live.y, live.w, live.h],
            })
        };
        let ids = [OFFSET_NOTES_1P, OFFSET_ALL];
        ids.into_iter().filter_map(edit).collect()
    }

    /// 変えられる [`AXES`] の番号と、今の値
    pub fn axes(&self) -> impl Iterator<Item = (usize, i32)> + '_ {
        let axes = self.values.into_iter().enumerate();
        axes.filter(|&(axis, _)| self.editable[axis])
    }

    fn set_live(&self, main: &mut MainContext, [x, y, w, h]: [f32; 4]) {
        let live = &mut main.offsets[self.id as usize];
        (live.x, live.y, live.w, live.h) = (x, y, w, h);
    }

    fn change(&mut self, main: &mut MainContext, axis: usize, delta: i32) {
        if !self.editable[axis] {
            return;
        }
        self.values[axis] = self.values[axis].saturating_add(delta).clamp(-LIMIT, LIMIT);
        let mut live = { &main.offsets[self.id as usize] }.clone();
        let live_values = [&mut live.x, &mut live.y, &mut live.w, &mut live.h];
        *live_values[axis] = self.values[axis] as f32;
        self.set_live(main, [live.x, live.y, live.w, live.h]);
    }

    /// 変えていなければ `None`
    fn changed(&self) -> Option<SkinOffset> {
        let is_changed = self.values != values(&self.stored);
        is_changed.then(|| with_values(&self.name, &self.stored, self.values))
    }
}

enum ChoiceKind {
    /// 選択肢の番号
    Option(Vec<i32>),
    File,
}

/// 次に読み込むときに使う設定。オプションかファイル
pub struct Choice {
    pub name: String,
    labels: Vec<String>,
    /// 保存した値がもう選べなければ `None`
    selected: Option<usize>,
    kind: ChoiceKind,
}

impl Choice {
    pub fn value(&self) -> &str {
        self.selected.map_or("-", |index| &self.labels[index])
    }

    fn step(&mut self, direction: i32) -> usize {
        let count = self.labels.len();
        let next = match (self.selected, direction > 0) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
        };
        self.selected = Some(next);
        next
    }
}

/// 同じ名前のものを置き換える。なければ最後に加える
fn put<T>(items: &mut Vec<T>, item: T, name: impl Fn(&T) -> &Option<String>) {
    match items.iter_mut().find(|other| name(other) == name(&item)) {
        Some(other) => *other = item,
        None => items.push(item),
    }
}

/// 調整中の状態。閉じるときは必ず [`SkinAdjustment::finish`] を呼ぶ
pub struct SkinAdjustment {
    /// スキンの設定の場所
    kind: SkinType,
    side: PlaySide,
    pub offsets: Vec<OffsetEdit>,
    pub choices: Vec<Choice>,
    /// 選び直したか、前に選んでまだ使っていない設定
    selection: Selection,
    current_name: String,
    current_path: String,
    /// 同じ種類の他のスキン。最初に選ぶときに探す
    others: Option<Vec<SkinHeader>>,
    /// 0 は今のスキン。1 からは `others`
    selected: usize,
    pub can_preview: bool,
    /// 以前のノートの調整が残っていて、反映していない
    pub has_legacy_adjustment: bool,
    pub status: &'static str,
}

fn skin_label(header: &SkinHeader) -> String {
    if !crate::java_text::is_blank(&header.name) {
        return header.name.clone();
    }
    let name = header.path.file_name();
    name.map_or("Current skin".into(), |name| name.to_string_lossy().into())
}

fn choices(header: &SkinHeader, property: &Property, selection: &Selection) -> Vec<Choice> {
    let mut choices = Vec::new();
    for custom in header
        .options
        .iter()
        .filter(|custom| !custom.items.is_empty())
    {
        let mut stored = selection.options.iter().chain(&property.option);
        let stored = stored.find(|option| is_named(&option.name, &custom.name));
        let current = stored.map_or(custom.default_option(), |option| option.value);
        let (mut ids, mut labels): (Vec<_>, Vec<_>) = custom.items.iter().cloned().unzip();
        ids.push(OPTION_RANDOM_VALUE);
        labels.push("Random".into());
        choices.push(Choice {
            name: custom.name.clone(),
            labels,
            selected: ids.iter().rposition(|&id| id == current),
            kind: ChoiceKind::Option(ids),
        });
    }
    for custom in &header.files {
        let mut labels = file_choices(custom);
        if labels.is_empty() {
            continue;
        }
        let mut stored = selection.files.iter().chain(&property.file);
        let stored = stored.find(|file| is_named(&file.name, &custom.name));
        let current = match stored {
            Some(file) => file.path.clone(),
            None => default_file(custom, &labels).cloned(),
        };
        labels.push(RANDOM_FILE.into());
        choices.push(Choice {
            name: custom.name.clone(),
            selected: labels
                .iter()
                .position(|label| Some(label) == current.as_ref()),
            labels,
            kind: ChoiceKind::File,
        });
    }
    choices
}

impl SkinAdjustment {
    /// 調整できない画面なら `None`
    pub fn open(main: &mut MainContext, screen: &dyn Screen, skin: &Skin) -> Option<Self> {
        if !can_adjust(main, screen) {
            return None;
        }
        let (kind, side) = main.skin.play.as_ref()?.settings?;
        let config = main.player.skin_config(kind, side)?.clone();
        let property = &config.properties;
        let selection = property.pending_selection().cloned().unwrap_or_default();
        let adjustment = Self {
            kind,
            side,
            offsets: OffsetEdit::all(main, skin),
            choices: choices(&skin.header, property, &selection),
            selection,
            current_name: skin_label(&skin.header),
            current_path: config.path.unwrap_or_default(),
            others: None,
            selected: 0,
            can_preview: can_preview(main, screen),
            has_legacy_adjustment: property.has_legacy_note_adjustment(),
            status: "",
        };
        hold_input(main, true);
        Some(adjustment)
    }

    /// 選んでいる他のスキン。今のスキンなら `None`
    fn other(&self) -> Option<&SkinHeader> {
        self.others.as_ref()?.get(self.selected.checked_sub(1)?)
    }

    pub fn is_current_skin(&self) -> bool {
        self.other().is_none()
    }

    pub fn skin_name(&self) -> String {
        self.other().map_or(self.current_name.clone(), skin_label)
    }

    pub fn step_skin(&mut self, main: &MainContext, direction: i32) {
        let others = self.others.get_or_insert_with(|| {
            let mut headers = skin_catalog::load_headers(&main.config.skinpath);
            headers.retain(|header| {
                header.skin_type == Some(self.kind)
                    && !is_same_path(header.path.to_str(), Some(&self.current_path))
            });
            headers.sort_by_cached_key(|it| (it.name.to_lowercase(), it.path.clone()));
            headers
        });
        let count = others.len() + 1;
        let step = if direction > 0 { 1 } else { count - 1 };
        self.selected = (self.selected + step) % count;
        self.status = match (count, self.selected) {
            (1, _) => "No other compatible skins.",
            (_, 0) => "",
            _ => "Using this skin's saved settings.",
        };
    }

    /// 位置を変える。すぐに表示に反映する
    pub fn change_offset(
        &mut self,
        main: &mut MainContext,
        skin: &mut Skin,
        index: usize,
        axis: usize,
        delta: i32,
    ) {
        if let Some(offset) = self.offsets.get_mut(index) {
            offset.change(main, axis, delta);
            skin.reset_transform();
        }
    }

    /// オプションかファイルを選び直す。次に読み込むときに反映する
    pub fn step_choice(&mut self, index: usize, direction: i32) {
        let Some(choice) = self.choices.get_mut(index) else {
            return;
        };
        let selected = choice.step(direction);
        let name = Some(choice.name.clone());
        match &choice.kind {
            ChoiceKind::Option(ids) => {
                let value = ids[selected];
                let option = SkinOption { name, value };
                put(&mut self.selection.options, option, |option| &option.name);
            }
            ChoiceKind::File => {
                let path = Some(choice.labels[selected].clone());
                let file = SkinFilePath { name, path };
                put(&mut self.selection.files, file, |file| &file.name);
            }
        }
    }

    /// 閉じる。保存しなければ、位置を調整する前に戻す。画面を離れた後なら `skin` は要らない
    pub fn finish(self, main: &mut MainContext, mut skin: Option<&mut Skin>, is_saved: bool) {
        hold_input(main, false);
        if !is_saved {
            for offset in &self.offsets {
                offset.set_live(main, offset.original);
            }
            if let Some(skin) = skin {
                skin.reset_transform();
            }
            return;
        }
        let Some(config) = main.player.skin_config(self.kind, self.side) else {
            return;
        };
        for offset in &self.offsets {
            if let Some(value) = offset.changed() {
                store(&mut config.properties, value.clone());
                if let Some(skin) = &mut skin {
                    skin.offsets.insert(offset.id, value);
                }
            }
        }
        config
            .properties
            .set_pending_selection(Some(self.selection));
        main.player.write(&main.config.playerpath);
    }

    /// 今の調整をすべて反映した設定。保存した設定は変えない
    fn draft(&self, property: &Property) -> Property {
        let mut draft = property.candidate_for(Some(&self.selection));
        for value in self.offsets.iter().filter_map(OffsetEdit::changed) {
            store(&mut draft, value);
        }
        draft
    }

    /// 今の調整か、選んだスキンを読み込み、設定を保存して入れ替える。`true` なら調整は終わっていて、
    /// [`Self::finish`] は呼ばない。失敗すれば今のスキンを使い続ける
    pub fn preview(
        &mut self,
        main: &mut MainContext,
        screen: &mut dyn Screen,
        skin: &mut Skin,
    ) -> bool {
        let is_replaced = self.replace(main, screen, skin).is_some();
        if is_replaced {
            hold_input(main, false);
            main.player.write(&main.config.playerpath);
        } else {
            self.status = "Preview failed. Previous skin kept.";
        }
        is_replaced
    }

    fn replace(
        &self,
        main: &mut MainContext,
        screen: &mut dyn Screen,
        skin: &mut Skin,
    ) -> Option<()> {
        let (kind, side) = (self.kind, self.side);
        // BATTLE のスキンを他の種類で代用しているときは、設定の場所が違うので読み直せない
        if !can_preview(main, screen) || screen.skin_type(main) != Some(kind) {
            return None;
        }
        let configured = main.player.skin_config(kind, side)?.clone();
        let mut candidate = match self.other() {
            Some(other) => {
                let path = other.path.to_string_lossy();
                let mut config = skin_catalog::restore(&main.player, side, &path);
                let pending = config.properties.pending_selection().cloned();
                config.properties = config.properties.candidate_for(pending.as_ref());
                config
            }
            None => SkinConfig {
                path: configured.path.clone(),
                properties: self.draft(&configured.properties),
            },
        };
        if !candidate.validate() {
            return None;
        }
        let path = Path::new(candidate.path.as_deref()?);
        let state = StateRef { main, screen };
        let loaded = skin::load(path, kind, &candidate.properties, state);
        let loaded = loaded.filter(|loaded| {
            self.is_current_skin() || skin_catalog::supports(&loaded.header, kind)
        });
        let Some(mut loaded) = loaded else {
            log::warn!("Practice skin preview could not load: {}", path.display());
            return None;
        };
        let play = loaded.state.play.as_mut()?;
        play.settings = Some((kind, side));
        let note_expansion_rate = play.note_expansion_rate;
        for id in skin.offsets.keys() {
            if !loaded.offsets.contains_key(id)
                && let Some(offset) = usize::try_from(*id)
                    .ok()
                    .and_then(|id| main.offsets.get_mut(id))
            {
                *offset = Default::default();
            }
        }
        skin_loader::start(&mut loaded, main, screen);
        *skin = loaded;
        if let Some(play) = screen.play_mut() {
            play.skin_replaced(note_expansion_rate);
        }
        // 読み込みを厳しくする `required_selection` は残さない
        let saved = if self.is_current_skin() {
            let mut saved = configured;
            let draft = candidate.properties;
            saved.properties.option = draft.option;
            saved.properties.file = draft.file;
            saved.properties.offset = draft.offset;
            saved.properties.number = draft.number;
            saved.properties.set_pending_selection(None);
            saved
        } else {
            candidate.properties = candidate.properties.candidate_for(None);
            remember(&mut main.player, side, &candidate, configured);
            candidate
        };
        main.player.set_skin_config(kind, side, Some(saved));
        Some(())
    }
}

/// 調整している間は、プレイに入力を渡さない
fn hold_input(main: &mut MainContext, is_held: bool) {
    main.input.keys.set_overlay(is_held);
    main.devices.is_overlay = is_held;
    if !is_held {
        // 閉じるのに使ったキーで、プレイも終わらせない
        let keys = &main.devices.keys;
        main.input.suppress_held_controls(|key| keys.contains(&key));
    }
}

/// 使ったスキンの設定を、履歴の先頭に置く。履歴は後ろから捨てられる
fn remember(
    player: &mut PlayerConfig,
    side: PlaySide,
    selected: &SkinConfig,
    previous: SkinConfig,
) {
    let is_new = |old: &&SkinConfig| {
        let is_same = |new: &SkinConfig| is_same_path(old.path.as_deref(), new.path.as_deref());
        !is_same(selected) && !is_same(&previous)
    };
    let rest: Vec<_> = { player.skin_history(side).iter() }
        .filter(is_new)
        .cloned()
        .collect();
    let history = [selected.clone(), previous]
        .into_iter()
        .chain(rest)
        .collect();
    player.set_skin_history(side, history);
}

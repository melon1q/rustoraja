use std::sync::Arc;

use super::bar::{Bar, BarKind, DirectoryKind};
use super::{BarManager, BarScroll};
use crate::main_state::{SelectView, StateMut, StateRef};
use crate::select::SkinDistributionGraph;
use crate::skin::object::{
    Canvas, DestinationEntry, Placement, SkinImage, SkinNumber, SkinObject, placed,
};
use crate::skin::text::SkinText;
use crate::song::SongData;

/// 新規として扱う時間(秒)
const NEW_DURATION: i64 = 3600 * 24;
const TROPHIES: [&str; 3] = ["bronzemedal", "silvermedal", "goldmedal"];

/// 選曲画面が曲の一覧を描くために見せるもの
pub struct BarList<'a> {
    pub bars: &'a BarManager,
    pub scroll: &'a BarScroll,
}

/// 楽曲バー描画用スキンオブジェクト。バーの中のものの描画位置は、バーの相対座標
#[derive(Default)]
pub struct SkinBar {
    placement: Placement,
    /// 選択時の画像
    pub selected: Vec<Option<SkinImage>>,
    /// 非選択時の画像
    pub unselected: Vec<Option<SkinImage>>,
    /// カーソルが合っているバーの番号
    pub center: usize,
    /// クリック可能なバーの番号
    pub clickable: Vec<usize>,
    /// バーの位置を画像の上端で数えるか
    pub is_top_based: bool,
    pub trophies: [Option<SkinImage>; TROPHIES.len()],
    /// 0:通常 1:新規 2:SongBar(通常) 3:SongBar(新規) 4:FolderBar(通常) 5:FolderBar(新規) 6:TableBar or HashBar
    /// 7:GradeBar(曲所持) 8:(SongBar or GradeBar)(曲未所持) 9:CommandBar or ContainerBar 10:SearchWordBar
    /// 2以降で定義されてなければ0か1を用いる
    pub texts: [Option<SkinText>; Self::TEXTS],
    /// 難易度ごとのレベル
    pub levels: [Option<SkinNumber>; Self::LEVELS],
    /// 0:LN 1:RANDOM 2:MINE 3:CN 4:HCN
    pub labels: [Option<SkinImage>; Self::LABELS],
    pub graph: Option<SkinDistributionGraph>,
    pub lamps: [Option<SkinImage>; Self::LAMPS],
    /// ライバルランプ表示時のプレイヤーランプ画像
    pub player_lamps: [Option<SkinImage>; Self::LAMPS],
    /// ライバルランプ表示時のライバルランプ画像
    pub rival_lamps: [Option<SkinImage>; Self::LAMPS],
    slots: Vec<Option<Slot>>,
}

/// 画面上のバー
struct Slot {
    bar: Arc<Bar>,
    position: (f32, f32),
    /// 画像の番号
    kind: i32,
    /// 文字の番号
    text: usize,
}

/// 0:曲 1:フォルダ 2:難易度表など 3:コース 4:持っていない曲 5:コマンド 6:検索
fn bar_kind(bar: &Bar) -> i32 {
    let or_missing = |exists, kind| if exists { kind } else { 4 };
    match &bar.kind {
        BarKind::Song(song) => or_missing(song.exists_song(), 0),
        BarKind::Grade(grade) => or_missing(grade.exists_all_songs(), 3),
        BarKind::RandomCourse(course) => or_missing(course.exists_all_songs(), 2),
        BarKind::Executable(_) => 2,
        BarKind::Directory(directory) => match &directory.kind {
            DirectoryKind::Folder { .. } => 1,
            DirectoryKind::Table(_) | DirectoryKind::Hash { .. } => 2,
            DirectoryKind::Command { .. } | DirectoryKind::Container { .. } => 5,
            DirectoryKind::Search(_) => 6,
            DirectoryKind::SameFolder { .. } => -1,
        },
    }
}

fn features(bar: &Bar) -> i32 {
    match &bar.kind {
        BarKind::Song(song) if song.exists_song() => song.song().feature,
        BarKind::Grade(grade) if grade.exists_all_songs() => {
            let songs = grade.songs().iter().flatten();
            songs.fold(0, |features, song| features | song.feature)
        }
        _ => 0,
    }
}

/// 表示するロングノートの種類
fn long_note_label(features: i32, lnmode: i32) -> Option<usize> {
    let has = |feature| features & feature != 0;
    let kinds = [
        (SongData::FEATURE_UNDEFINEDLN, lnmode),
        (SongData::FEATURE_LONGNOTE, 0),
        (SongData::FEATURE_CHARGENOTE, 1),
        (SongData::FEATURE_HELLCHARGENOTE, 2),
    ];
    let kinds = kinds.into_iter().filter(|(feature, _)| has(*feature));
    let kind = kinds.map(|(_, kind)| kind).max()?;
    [0, 3, 4].get(usize::try_from(kind).ok()?).copied()
}

fn is_kept(object: &mut Option<impl SkinObject>) {
    object.take_if(|object| !object.validate());
}

impl SkinBar {
    /// バーの数
    pub const BARS: usize = 60;
    pub const TEXTS: usize = 11;
    pub const LEVELS: usize = 7;
    pub const LABELS: usize = 5;
    pub const LAMPS: usize = 11;

    pub fn new() -> Self {
        let mut placement = Placement::default();
        placement.add_destination(DestinationEntry {
            color: [255, 255, 255, 0],
            ..DestinationEntry::default()
        });
        Self {
            placement,
            ..Self::default()
        }
    }

    fn image(&self, index: usize) -> Option<&SkinImage> {
        let images = if index == self.center {
            &self.selected
        } else {
            &self.unselected
        };
        images.get(index)?.as_ref()
    }

    fn images_mut(&mut self) -> impl Iterator<Item = &mut Option<SkinImage>> {
        let bars = self.selected.iter_mut().chain(&mut self.unselected);
        let lamps = self.lamps.iter_mut().chain(&mut self.player_lamps);
        let lamps = lamps.chain(&mut self.rival_lamps);
        bars.chain(lamps)
            .chain(&mut self.trophies)
            .chain(&mut self.labels)
    }

    fn slot(&self, index: usize, select: &dyn SelectView, now: i64) -> Option<Slot> {
        let image = self.image(index)?.placement();
        if !image.is_visible {
            return None;
        }
        let BarList { bars, scroll } = select.bar_list();
        let region = image.region;
        let (mut dx, mut dy) = (0.0, 0.0);
        if let Some(rate) = scroll.offset(now) {
            let next = if scroll.is_forward() {
                Some(index + 1)
            } else {
                index.checked_sub(1)
            };
            let next = next
                .and_then(|next| self.image(next))
                .map(SkinImage::placement);
            if let Some(next) = next.filter(|next| next.is_visible) {
                dx = (next.region.x - region.x) * rate.clamp(-1.0, 1.0);
                dy = (next.region.y - region.y) * rate;
            }
        }
        let height = if self.is_top_based {
            region.height
        } else {
            0.0
        };
        let position = ((region.x + dx).trunc(), (region.y + dy + height).trunc());
        let count = bars.bars().len();
        let bar = (bars.selected_index() + count * 100 + index)
            .checked_sub(self.center)
            .and_then(|index| bars.bars().get(index.checked_rem(count)?))?;
        // Barの種類によってテキストを変える
        // SongBarかFolderBarの場合は新規かどうかでさらに変える
        let kind = bar_kind(bar);
        let added = match &bar.kind {
            BarKind::Song(song) if kind == 0 => Some(song.song().adddate),
            BarKind::Directory(directory) if kind == 1 => {
                Some(directory.folder().map_or(0, |folder| folder.adddate))
            }
            _ => None,
        };
        let is_new = added.is_some_and(|added| now / 1000 <= i64::from(added) + NEW_DURATION);
        let text = match kind {
            0 | 1 => 2 + kind as usize * 2 + usize::from(is_new),
            _ => usize::try_from(kind + 4).unwrap_or(0),
        };
        let is_defined = self.texts.get(text).is_some_and(Option::is_some);
        let text = if is_defined { text } else { is_new.into() };
        Some(Slot {
            bar: bar.clone(),
            position,
            kind,
            text,
        })
    }

    fn draw_bars(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let time = state.main.timer.now_time();
        let center = self.center;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let images = if index == center {
                &mut self.selected
            } else {
                &mut self.unselected
            };
            let Some(image) = images.get_mut(index).and_then(Option::as_mut) else {
                continue;
            };
            let Some(bar) = slot.as_ref().filter(|_| image.placement().is_visible) else {
                *slot = None;
                continue;
            };
            let region = image.placement().region;
            let height = if self.is_top_based {
                region.height
            } else {
                0.0
            };
            let (x, y) = bar.position;
            let offset = (x - region.x, y - region.y - height);
            image.prepare_index(time, state.as_ref(), Some(bar.kind), offset);
            image.draw(canvas, state);
            image.placement_mut().region = region;
            if bar.kind == -1 {
                *slot = None;
            }
        }
    }

    fn draw_contents(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let time = state.main.timer.now_time();
        let slots = || self.slots.iter().flatten();
        for slot in slots() {
            // folder graph
            if let (Some(directory), Some(graph)) = (slot.bar.directory(), &self.graph)
                && graph.placement().is_visible
            {
                graph.draw_directory(canvas, directory, slot.position);
            }
        }
        for slot in slots() {
            if let Some(text) = &self.texts[slot.text] {
                text.draw_text(canvas, &slot.bar.title(), slot.position);
            }
        }
        for slot in slots() {
            let score = slot.bar.score();
            let grade = slot.bar.grade();
            let trophy = grade.and_then(|grade| grade.trophy(score.as_deref()));
            let name = trophy.and_then(|trophy| trophy.name.as_deref());
            let index = TROPHIES.iter().position(|trophy| Some(*trophy) == name);
            if let Some(image) = index.and_then(|index| self.trophies[index].as_ref()) {
                image.draw_at(canvas, slot.position.0, slot.position.1);
            }
        }
        let select = state.screen.select();
        let has_rival = select.is_some_and(|select| select.rival().is_some());
        for slot in slots() {
            let (x, y) = slot.position;
            let find = |images: &'_ [Option<SkinImage>; Self::LAMPS], is_player| {
                let index = usize::try_from(slot.bar.lamp(is_player)).ok()?;
                images.get(index)?.as_ref().map(|image| {
                    image.draw_at(canvas, x, y);
                })
            };
            let mut find = find;
            // Keep the player's lamp even when a rival cannot be compared or one image bank is absent.
            let (preferred, other) = if has_rival {
                (&self.player_lamps, &self.lamps)
            } else {
                (&self.lamps, &self.player_lamps)
            };
            find(preferred, true).or_else(|| find(other, true));
            let can_compare = |select: &dyn SelectView| {
                has_rival && select.can_compare_rival_with(state.main, &slot.bar)
            };
            if select.is_some_and(can_compare) {
                find(&self.rival_lamps, false);
            }
        }
        for slot in self.slots.iter().flatten() {
            let Some(song) = slot.bar.song().filter(|song| song.exists_song()) else {
                continue;
            };
            let song = song.song();
            let difficulty = usize::try_from(song.difficulty).unwrap_or(0);
            let index = if difficulty < Self::LEVELS {
                difficulty
            } else {
                0
            };
            if let Some(level) = &mut self.levels[index] {
                level.prepare_value(time, state.as_ref(), Some(song.level), slot.position);
                level.draw(canvas, state);
            }
        }
        for slot in self.slots.iter().flatten() {
            let mut draw = |index: usize| {
                let label = self.labels[index].as_ref();
                label.map(|label| label.draw_at(canvas, slot.position.0, slot.position.1))
            };
            let features = features(&slot.bar);
            if let Some(label) = long_note_label(features, state.main.player.lnmode) {
                draw(label).or_else(|| draw(0));
            }
            if features & SongData::FEATURE_MINENOTE != 0 {
                draw(2);
            }
            if features & SongData::FEATURE_RANDOM != 0 {
                draw(1);
            }
        }
    }
}

impl SkinObject for SkinBar {
    placed!();

    fn validate(&mut self) -> bool {
        self.images_mut().for_each(is_kept);
        self.texts.iter_mut().for_each(is_kept);
        !self.placement.destinations().is_empty()
    }

    fn set_scale(&mut self, x: f32, y: f32) {
        for level in self.levels.iter_mut().flatten() {
            level.set_scale(x, y);
        }
    }

    fn prepare(&mut self, time: i64, state: StateRef) {
        let Some(select) = state.screen.select() else {
            self.placement.is_visible = false;
            return;
        };
        self.placement.prepare(time, state, (0.0, 0.0));
        let images = self.images_mut().flatten();
        images.for_each(|image| image.prepare(time, state));
        for text in self.texts.iter_mut().flatten() {
            text.prepare(time, state);
        }
        for level in self.levels.iter_mut().flatten() {
            level.prepare(time, state);
        }
        if let Some(graph) = &mut self.graph {
            graph.prepare(time, state);
        }
        let slots = 0..Self::BARS;
        let slots = slots.map(|index| self.slot(index, select, state.main.now));
        self.slots = slots.collect();
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        self.draw_bars(canvas, state);
        self.draw_contents(canvas, state);
    }

    fn mouse_pressed(&mut self, state: &mut StateMut, button: i32, x: i32, y: i32) -> bool {
        let Some(select) = state.screen.select_mut() else {
            return false;
        };
        // クリックで開いたパネルの裏にある曲バーは操作させない
        if select.click_panel() != 0 {
            return false;
        }
        let (x, y) = (x as f32, y as f32);
        let bar = self.clickable.iter().find_map(|&index| {
            let placement = self.image(index)?.placement();
            let is_hit = placement.is_visible && placement.region.contains(x, y);
            let bars = select.bar_list().bars;
            let count = bars.bars().len();
            let index = bars.selected_index() + count * 100 + index;
            let index = index.checked_sub(self.center)?.checked_rem(count)?;
            is_hit.then(|| bars.bars()[index].clone())
        });
        match bar {
            Some(bar) if button == 0 => select.open_bar(state.main, &bar),
            Some(_) => select.close_folder(state.main),
            None => return false,
        }
        true
    }
}

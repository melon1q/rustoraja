use std::any::Any;

use super::{Blend, Canvas, Paint, Rotation, StretchType};
use crate::graphics::{Color, Rectangle, Shader, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::skin::property::{BooleanProperty, Event, TimerProperty};
use crate::skin::skin_property::OFFSET_MAX;

/// 回転と伸縮の中心。添字はテンキーの配置で、0 は中央
const CENTERS: [(f32, f32); 10] = [
    (0.5, 0.5),
    (0.0, 0.0),
    (0.5, 0.0),
    (1.0, 0.0),
    (0.0, 0.5),
    (0.5, 0.5),
    (1.0, 0.5),
    (0.0, 1.0),
    (0.5, 1.0),
    (1.0, 1.0),
];

/// 1 から 9 以外は中央
pub fn offset_center(center: i32) -> (f32, f32) {
    CENTERS[offset_center_index(center)]
}

fn offset_center_index(center: i32) -> usize {
    usize::try_from(center)
        .ok()
        .filter(|center| *center < CENTERS.len())
        .unwrap_or(0)
}

/// 位置、大きさ、角度(`r`)、不透明度(`a`)の調整
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SkinOffset {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub a: f32,
}

/// ある時間での描画先
#[derive(Debug, Clone, PartialEq)]
pub struct Destination {
    pub time: i64,
    pub region: Rectangle,
    pub clip: Option<Rectangle>,
    pub acceleration: i32,
    pub color: Color,
    pub angle: i32,
}

/// スキンに書かれた一行分の描画先
#[derive(Clone)]
pub struct DestinationEntry {
    pub time: i64,
    pub area: Rectangle,
    /// 次の描画先への動き方。1: 加速、2: 減速、3: 動かない
    pub acceleration: i32,
    /// 赤、緑、青、不透明度(0-255)
    pub color: [i32; 4],
    /// 2: 加算、9: 反転
    pub blend: i32,
    /// 0 以外は拡大・縮小するときに隣の画素と混ぜる
    pub filter: i32,
    pub angle: i32,
    /// 回転の中心
    pub center: i32,
    /// 繰り返しを始める時間。-1 なら最後まで行くと消える
    pub loop_time: i32,
    pub timer: Option<TimerProperty>,
}

impl Default for DestinationEntry {
    fn default() -> Self {
        Self {
            time: 0,
            area: Rectangle::default(),
            acceleration: 0,
            color: [255; 4],
            blend: 0,
            filter: 0,
            angle: 0,
            center: 0,
            loop_time: 0,
            timer: None,
        }
    }
}

/// 描画条件
#[derive(Debug, Clone, Default)]
pub struct Conditions {
    /// スキンの設定で決まるもの。負の番号は逆の条件
    pub options: Vec<i32>,
    pub properties: Vec<BooleanProperty>,
}

impl Conditions {
    pub fn from_ids(ids: &[i32]) -> Self {
        let mut conditions = Self::default();
        for (index, &id) in ids.iter().enumerate() {
            if id == 0 || ids[..index].contains(&id) {
                continue;
            }
            match BooleanProperty::from_id(id) {
                Some(property) => conditions.properties.push(property),
                None => conditions.options.push(id),
            }
        }
        conditions
    }

    pub fn is_empty(&self) -> bool {
        self.options.is_empty() && self.properties.is_empty()
    }
}

impl From<BooleanProperty> for Conditions {
    fn from(property: BooleanProperty) -> Self {
        Self {
            options: Vec::new(),
            properties: vec![property],
        }
    }
}

/// クリックした位置とイベントに渡す値の関係
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClickType {
    /// 通常(plus only)
    #[default]
    Plus,
    /// 通常(minus only)
    Minus,
    /// 左右分割(左=minus,右=plus)
    Horizontal,
    /// 上下分割(下=minus,上=plus)
    Vertical,
}

impl ClickType {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::Plus),
            1 => Some(Self::Minus),
            2 => Some(Self::Horizontal),
            3 => Some(Self::Vertical),
            _ => None,
        }
    }
}

/// クリックで起こす操作
#[derive(Clone)]
pub struct Click {
    pub event: Event,
    /// 知らない番号のクリックは無視する
    pub kind: Option<ClickType>,
}

impl Click {
    /// `None` ならクリックを受け取らない
    fn argument(&self, area: Rectangle, button: i32, x: i32, y: i32) -> Option<i32> {
        const BUTTONS: [i32; 5] = [1, -1, 1, 1, -1];
        let kind = self.kind?;
        let (x, y) = (x as f32, y as f32);
        if !area.contains(x, y) {
            return None;
        }
        let button = usize::try_from(button).ok();
        let step = button
            .and_then(|button| BUTTONS.get(button))
            .copied()
            .unwrap_or(0);
        let side = |is_plus: bool| if is_plus { 1 } else { -1 };
        Some(match kind {
            ClickType::Plus => step,
            ClickType::Minus => -step,
            ClickType::Horizontal => side(x >= area.x + area.width / 2.0),
            ClickType::Vertical => side(y >= area.y + area.height / 2.0),
        })
    }
}

/// 描画先の間の位置
#[derive(Clone, Copy)]
struct Position {
    index: usize,
    /// 次の描画先に近づいた割合。0 なら動かない
    rate: f32,
    is_between: bool,
}

/// 描画先と、その時間変化、条件、クリックの設定
#[derive(Default)]
pub struct Placement {
    destinations: Vec<Destination>,
    pub timer: Option<TimerProperty>,
    loop_time: i32,
    pub blend: i32,
    pub filter: i32,
    pub shader: Shader,
    center: i32,
    acceleration: i32,
    pub click: Option<Click>,
    pub conditions: Conditions,
    /// マウスがこの範囲(位置からの相対)にあるときだけ描く
    pub mouse_area: Option<Rectangle>,
    /// クリック・マウスオーバーが有効なパネル(LR2の panel 欄)。無ければ常に有効、0 はパネルが開いていないときだけ
    pub panel: Option<i32>,
    pub stretch: StretchType,
    offset_ids: Vec<i32>,
    /// 今の位置の調整。[`offset_ids`](Self::offset_ids) と同じ順
    pub offsets: Vec<SkinOffset>,
    /// 他のオブジェクトの中の位置
    pub is_relative: bool,
    offset_center: usize,
    // 以下は `prepare` の結果
    pub is_visible: bool,
    pub region: Rectangle,
    pub clip: Option<Rectangle>,
    pub color: Color,
    pub angle: i32,
}

fn interpolate(from: f32, to: f32, rate: f32) -> f32 {
    from + (to - from) * rate
}

fn interpolate_area(from: Rectangle, to: Rectangle, rate: f32) -> Rectangle {
    Rectangle::new(
        interpolate(from.x, to.x, rate),
        interpolate(from.y, to.y, rate),
        interpolate(from.width, to.width, rate),
        interpolate(from.height, to.height, rate),
    )
}

impl Placement {
    pub fn add_destination(&mut self, entry: DestinationEntry) {
        let [red, green, blue, alpha] = entry.color.map(|value| value as f32 / 255.0);
        let destination = Destination {
            time: entry.time,
            region: entry.area,
            clip: None,
            acceleration: entry.acceleration,
            color: Color::new(red, green, blue, alpha).clamped(),
            angle: entry.angle,
        };
        let set_once = |value: &mut i32, new| {
            if *value == 0 {
                *value = new;
            }
        };
        set_once(&mut self.acceleration, entry.acceleration);
        set_once(&mut self.blend, entry.blend);
        set_once(&mut self.filter, entry.filter);
        set_once(&mut self.loop_time, entry.loop_time);
        if (0..10).contains(&entry.center) {
            set_once(&mut self.center, entry.center);
        }
        if self.timer.is_none() {
            self.timer = entry.timer;
        }
        let index = self
            .destinations
            .partition_point(|other| other.time <= entry.time);
        self.destinations.insert(index, destination);
    }

    /// 最初に設定したものを使う
    pub fn set_conditions(&mut self, conditions: Conditions) {
        if self.conditions.is_empty() {
            self.conditions = conditions;
        }
    }

    pub fn set_clip(&mut self, time: i64, clip: Rectangle) {
        let mut destinations = self.destinations.iter_mut();
        if let Some(destination) = destinations.find(|destination| destination.time == time) {
            destination.clip = Some(clip);
        }
    }

    pub fn destinations(&self) -> &[Destination] {
        &self.destinations
    }

    pub fn loop_time(&self) -> i32 {
        self.loop_time
    }

    /// 回転の中心の番号
    pub fn center(&self) -> i32 {
        self.center
    }

    pub fn acceleration(&self) -> i32 {
        self.acceleration
    }

    pub fn offset_ids(&self) -> &[i32] {
        &self.offset_ids
    }

    /// 最初に設定したものを使う
    pub fn set_offset_ids(&mut self, ids: &[i32]) {
        if !self.offset_ids.is_empty() {
            return;
        }
        for &id in ids {
            if (1..=OFFSET_MAX).contains(&id) && !self.offset_ids.contains(&id) {
                self.offset_ids.push(id);
            }
        }
    }

    pub fn offset_center(&self) -> i32 {
        self.offset_center as i32
    }

    /// 位置の調整で大きさを変えるときの中心。テンキーの配置で、0 は従来の動作
    pub fn set_offset_center(&mut self, center: i32) {
        self.offset_center = offset_center_index(center);
    }

    pub fn set_stretch(&mut self, id: i32) {
        self.stretch = StretchType::from_id(id).unwrap_or(self.stretch);
    }

    /// 現在のパネルでクリック・マウスオーバーが有効か
    pub fn is_panel_active(&self, state: StateRef) -> bool {
        self.panel
            .is_none_or(|panel| panel == state.screen.panel_state())
    }

    /// 描画先の時間。表示しないなら `None`
    fn local_time(&self, time: i64, state: StateRef) -> Option<i64> {
        let time = match &self.timer {
            Some(timer) => time - timer.millis(state)?,
            None => time,
        };
        let (first, last) = (
            self.destinations.first()?.time,
            self.destinations.last()?.time,
        );
        let loop_time = i64::from(self.loop_time);
        let time = if loop_time == -1 {
            if time > last { -1 } else { time }
        } else if last > 0 && time > loop_time {
            if last == loop_time {
                loop_time
            } else {
                (time - loop_time) % (last - loop_time) + loop_time
            }
        } else {
            time
        };
        (first <= time).then_some(time)
    }

    fn position(&self, time: i64) -> Position {
        let still = |index| Position {
            index,
            rate: 0.0,
            is_between: false,
        };
        let last = self.destinations.len() - 1;
        if time == self.destinations[last].time {
            return still(last);
        }
        let mut pairs = self.destinations.windows(2).enumerate().rev();
        let current = pairs.find(|(_, pair)| pair[0].time <= time && pair[1].time > time);
        let Some((index, pair)) = current else {
            return still(0);
        };
        let rate = (time - pair[0].time) as f32 / (pair[1].time - pair[0].time) as f32;
        let is_between = rate != 0.0;
        let rate = match self.acceleration {
            1 => rate * rate,
            2 => 1.0 - (rate - 1.0) * (rate - 1.0),
            3 => 0.0,
            _ => rate,
        };
        Position {
            index,
            rate,
            is_between,
        }
    }

    /// 描画先の値。動いている途中なら次の値と混ぜる
    fn value<T>(
        &self,
        at: Position,
        get: impl Fn(&Destination) -> T,
        mix: impl Fn(T, T, f32) -> T,
    ) -> T {
        let current = get(&self.destinations[at.index]);
        if at.rate == 0.0 {
            return current;
        }
        mix(current, get(&self.destinations[at.index + 1]), at.rate)
    }

    fn apply_offsets(&self, mut area: Rectangle) -> Rectangle {
        let center = CENTERS[self.offset_center];
        for offset in &self.offsets {
            if !self.is_relative {
                area.x += offset.x - offset.w * center.0;
                area.y += offset.y - offset.h * center.1;
            } else if self.offset_center != 0 {
                // 位置は親に従うが、大きさの基準は自分で決められる
                area.x -= offset.w * center.0;
                area.y -= offset.h * center.1;
            }
            area.width += offset.w;
            area.height += offset.h;
        }
        area
    }

    /// 時間に応じた位置、色、角度を決める。`offset` は親の位置
    pub fn prepare(&mut self, time: i64, state: StateRef, offset: (f32, f32)) {
        self.is_visible = false;
        if { &self.conditions.properties }
            .iter()
            .any(|condition| !condition.get(state))
        {
            return;
        }
        let Some(time) = self.local_time(time, state) else {
            return;
        };
        self.offsets.clear();
        let offsets = self.offset_ids.iter();
        let offsets = offsets.filter_map(|&id| state.main.offsets.get(usize::try_from(id).ok()?));
        self.offsets.extend(offsets.copied());
        let at = self.position(time);

        let region = self.value(at, |destination| destination.region, interpolate_area);
        self.region = self.apply_offsets(region);
        self.region.x += offset.0;
        self.region.y += offset.1;
        self.clip = self.value(
            at,
            |destination| destination.clip,
            |from, to, rate| {
                let from = from?;
                Some(to.map_or(from, |to| interpolate_area(from, to, rate)))
            },
        );
        self.clip = self.clip.map(|clip| {
            let mut clip = self.apply_offsets(clip);
            clip.x += offset.0;
            clip.y += offset.1;
            clip
        });
        self.clip = self
            .clip
            .filter(|clip| clip.width > 0.0 && clip.height > 0.0);
        if let Some(area) = self.mouse_area {
            let (x, y) = state.main.mouse;
            let is_over = area.contains(x as f32 - self.region.x, y as f32 - self.region.y);
            if !is_over || !self.is_panel_active(state) {
                return;
            }
        }
        self.color = self.value(
            at,
            |destination| destination.color,
            |from, to, rate| {
                Color::new(
                    interpolate(from.r, to.r, rate),
                    interpolate(from.g, to.g, rate),
                    interpolate(from.b, to.b, rate),
                    interpolate(from.a, to.a, rate),
                )
            },
        );
        // 色が変わっている途中は、不透明度を調整しない
        let first = &self.destinations[0].color;
        let is_color_fixed = { &self.destinations }
            .iter()
            .all(|other| other.color == *first);
        if is_color_fixed || !at.is_between {
            for offset in &self.offsets {
                self.color.a = (self.color.a + offset.a / 255.0).clamp(0.0, 1.0);
            }
        }
        self.angle = self.value(
            at,
            |destination| destination.angle,
            |from, to, rate| (from as f32 + (to - from) as f32 * rate) as i32,
        );
        for offset in &self.offsets {
            self.angle = (self.angle as f32 + offset.r) as i32;
        }
        self.is_visible = true;
    }

    pub fn paint(&self) -> Paint {
        Paint {
            color: self.color,
            blend: Blend::from_id(self.blend),
            shader: self.shader,
            outline: None,
        }
    }

    pub fn draw(&self, canvas: &mut dyn Canvas, image: &TextureRegion) {
        self.draw_at(canvas, image, self.region);
    }

    pub fn draw_at(&self, canvas: &mut dyn Canvas, image: &TextureRegion, area: Rectangle) {
        self.draw_with(canvas, image, area, self.color, self.angle);
    }

    pub fn draw_with(
        &self,
        canvas: &mut dyn Canvas,
        image: &TextureRegion,
        mut area: Rectangle,
        color: Color,
        angle: i32,
    ) {
        if color.a == 0.0 {
            return;
        }
        let mut image = image.clone();
        self.stretch.apply(&mut area, &mut image);
        let is_resized = area.width != image.width as f32 || area.height != image.height as f32;
        let shader = match self.shader {
            Shader::Normal if self.filter != 0 && is_resized => Shader::Bilinear,
            shader => shader,
        };
        let paint = Paint {
            color,
            shader,
            ..self.paint()
        };
        let rotation = (angle != 0).then(|| Rotation {
            center: CENTERS[self.center as usize],
            angle: angle as f32,
        });
        canvas.draw(&image, nudged(area), rotation, &paint);
    }

    /// 引き伸ばし方と角度を使わずに描く
    pub fn draw_plain(
        &self,
        canvas: &mut dyn Canvas,
        image: &TextureRegion,
        area: Rectangle,
        color: Color,
    ) {
        let paint = Paint {
            color,
            shader: Shader::Normal,
            ..self.paint()
        };
        canvas.draw(image, nudged(area), None, &paint);
    }

    /// クリックを受け取ったか
    pub fn press(&self, state: &mut StateMut, button: i32, x: i32, y: i32) -> bool {
        let Some(click) = &self.click else {
            return false;
        };
        let Some(argument) = click.argument(self.region, button, x, y) else {
            return false;
        };
        click.event.exec(state, argument, 0);
        true
    }
}

/// 座標が .5 のときに画像がずれる環境がある
pub fn nudged(area: Rectangle) -> Rectangle {
    Rectangle::new(area.x + 0.01, area.y + 0.01, area.width, area.height)
}

/// スキンの部品
pub trait SkinObject: Any {
    fn placement(&self) -> &Placement;
    fn placement_mut(&mut self) -> &mut Placement;

    /// 描画先か画像がなければ `false`。スキンから取り除く
    fn validate(&mut self) -> bool {
        !self.placement().destinations.is_empty()
    }

    /// スキンの元の大きさからの比率
    fn set_scale(&mut self, _x: f32, _y: f32) {}

    /// リソースをあらかじめロードしておく
    fn load(&mut self) {}

    /// 表示する内容を決める
    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement_mut().prepare(time, state, (0.0, 0.0));
    }

    /// 最後に [`prepare`](Self::prepare) した内容を描く
    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut);

    /// クリックを受け取ったか
    fn mouse_pressed(&mut self, state: &mut StateMut, button: i32, x: i32, y: i32) -> bool {
        self.placement().press(state, button, x, y)
    }

    /// 押したまま動かして値を変えられるか
    fn is_draggable(&self) -> bool {
        false
    }
}

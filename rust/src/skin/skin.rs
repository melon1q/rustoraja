use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;

use super::custom_objects::{CustomEvent, CustomTimer};
use super::object::{Canvas, DestinationEntry, SkinObject, SkinOffset};
use super::property::TimerProperty;
use super::skin_config::SkinOffset as OffsetSetting;
use super::skin_property::OFFSET_ALL;
use super::skin_property_mapper::is_custom_event_id;
use super::{SkinHeader, SkinType};
use crate::graphics::Rectangle;
use crate::main_context::SkinState;
use crate::main_state::{StateMut, StateRef};

type Action = Box<dyn FnOnce(&mut StateMut)>;

/// スキンの値を読んでいる間に頼まれた操作。読み終えてから実行する
#[derive(Default)]
pub struct SkinCalls {
    actions: RefCell<Vec<Action>>,
    /// スキンが定義したイベントの番号と引数
    events: RefCell<Vec<(i32, i32, i32)>>,
}

impl SkinCalls {
    /// イベントが互いに呼び合うとき、一度に続ける回数
    const LIMIT: usize = 1000;

    pub fn defer(&self, action: impl FnOnce(&mut StateMut) + 'static) {
        self.actions.borrow_mut().push(Box::new(action));
    }

    /// スキンが定義していない番号なら `false`
    pub fn execute_event(&self, id: i32, arg1: i32, arg2: i32) -> bool {
        let is_custom = is_custom_event_id(id);
        if is_custom {
            self.events.borrow_mut().push((id, arg1, arg2));
        }
        is_custom
    }
}

/// スキン
pub struct Skin {
    pub header: SkinHeader,
    /// 表示する大きさ
    pub width: f32,
    pub height: f32,
    /// 元データからの比率
    pub scale: (f32, f32),
    objects: Vec<Box<dyn SkinObject>>,
    /// 画面から見えるスキンの設定
    pub state: SkinState,
    /// オプションの番号と、選ばれているか
    pub options: BTreeMap<i32, bool>,
    pub offsets: BTreeMap<i32, OffsetSetting>,
    events: BTreeMap<i32, CustomEvent>,
    timers: BTreeMap<i32, CustomTimer>,
    /// 重なったオブジェクトすべてに、定義順にクリックを伝えるか。`false` なら一番手前のものだけに伝える
    pub clicks_overlapping_objects: bool,
    /// 表示内容を決め直す間隔(マイクロ秒)
    prepare_interval: i64,
    next_prepare_time: i64,
    /// 全体の位置と大きさ(%)の調整
    transform: Option<SkinOffset>,
}

impl Skin {
    pub fn new(header: SkinHeader) -> Self {
        let (source, destination) = (header.source_resolution(), header.destination_resolution());
        let (width, height) = (destination.width() as f32, destination.height() as f32);
        let scale = (
            width / source.width() as f32,
            height / source.height() as f32,
        );
        Self {
            header,
            width,
            height,
            scale,
            objects: Vec::new(),
            state: SkinState {
                scene: 3_600_000 * 24,
                source_size: (source.width() as f32, source.height() as f32),
                ..SkinState::default()
            },
            options: BTreeMap::new(),
            offsets: BTreeMap::new(),
            events: BTreeMap::new(),
            timers: BTreeMap::new(),
            clicks_overlapping_objects: false,
            prepare_interval: 1,
            next_prepare_time: -1,
            transform: None,
        }
    }

    pub fn add(&mut self, mut object: impl SkinObject) {
        object.set_scale(self.scale.0, self.scale.1);
        self.objects.push(Box::new(object));
    }

    pub fn add_boxed(&mut self, mut object: Box<dyn SkinObject>) {
        object.set_scale(self.scale.0, self.scale.1);
        self.objects.push(object);
    }

    pub fn objects(&self) -> &[Box<dyn SkinObject>] {
        &self.objects
    }

    /// 指定した種類の部品
    pub fn objects_mut(&mut self) -> &mut [Box<dyn SkinObject>] {
        &mut self.objects
    }

    pub fn objects_of<T: SkinObject>(&mut self) -> impl Iterator<Item = &mut T> {
        let objects = self.objects.iter_mut();
        objects.filter_map(|object| (&mut **object as &mut dyn Any).downcast_mut())
    }

    pub fn scaled(&self, area: Rectangle) -> Rectangle {
        let (x, y) = self.scale;
        Rectangle::new(area.x * x, area.y * y, area.width * x, area.height * y)
    }

    /// スキンの元の大きさでの描画先を加える
    pub fn add_destination(&self, object: &mut dyn SkinObject, mut entry: DestinationEntry) {
        object.set_scale(self.scale.0, self.scale.1);
        entry.area = self.scaled(entry.area);
        object.placement_mut().add_destination(entry);
    }

    pub fn add_event(&mut self, event: CustomEvent) {
        self.events.insert(event.id, event);
    }

    pub fn add_timer(&mut self, timer: CustomTimer) {
        self.timers.insert(timer.id, timer);
    }

    /// 条件が決まっていて描かないか
    fn is_never_shown(&self, object: &mut dyn SkinObject, state: StateRef) -> bool {
        if !object.validate() {
            return true;
        }
        let conditions = &mut object.placement_mut().conditions;
        let mut is_shown = true;
        conditions.properties.retain(|property| {
            let is_static = property.is_static(state);
            is_shown &= !is_static || property.get(state);
            !is_static
        });
        is_shown &= conditions
            .options
            .drain(..)
            .all(|option| self.options.get(&option.abs()) == Some(&(option > 0)));
        !is_shown
    }

    /// 画面を始める前に、描かない部品を取り除き、画像などを用意する。位置の調整も画面に反映する
    pub fn prepare(&mut self, state: &mut StateMut) {
        for (&id, setting) in &self.offsets {
            let index = usize::try_from(id).ok();
            if let Some(offset) = index.and_then(|index| state.main.offsets.get_mut(index)) {
                *offset = SkinOffset {
                    x: setting.x as f32,
                    y: setting.y as f32,
                    w: setting.w as f32,
                    h: setting.h as f32,
                    r: setting.r as f32,
                    a: setting.a as f32,
                };
            }
        }
        let is_active = |timer: &CustomTimer| (timer.id, timer.function.is_some());
        let timers = self.timers.values().map(is_active);
        state.main.timer.set_custom_timers(timers);
        let mut objects = std::mem::take(&mut self.objects);
        let count = objects.len();
        objects.retain_mut(|object| !self.is_never_shown(&mut **object, state.as_ref()));
        let removed = count - objects.len();
        log::info!("描画されないことが確定しているSkinObject削除 : {removed} / {count}");
        self.objects = objects;
        self.options.clear();
        for object in &mut self.objects {
            object.load();
        }
        let rate = i64::from(state.main.config.prepare_frame_per_second);
        self.prepare_interval = if rate > 0 { 1_000_000 / rate } else { 1 };
        self.next_prepare_time = -1;
        self.run_calls(state);
    }

    /// 表示する内容を決め直す
    pub fn prepare_objects(&mut self, state: &mut StateMut) {
        let now = state.main.timer.now_micro_time();
        if self.next_prepare_time > now {
            return;
        }
        let time = state.main.timer.now_time();
        for object in &mut self.objects {
            object.prepare(time, state.as_ref());
        }
        let interval = self.prepare_interval.max(1);
        self.next_prepare_time += ((now - self.next_prepare_time) / interval + 1) * interval;
        self.run_calls(state);
    }

    pub fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        self.prepare_objects(state);
        for object in &mut self.objects {
            if !object.placement().is_visible {
                continue;
            }
            let Some(clip) = object.placement().clip else {
                object.draw(canvas, state);
                continue;
            };
            if canvas.push_clip(clip) {
                object.draw(canvas, state);
                canvas.pop_clip();
            }
        }
        self.run_calls(state);
    }

    /// 全体の位置と拡大率の調整。最初に描いたときの値を使い続ける
    pub fn transform(&mut self, state: StateRef) -> SkinOffset {
        let (width, height) = (self.width, self.height);
        *self.transform.get_or_insert_with(|| {
            let kind = state
                .screen
                .play()
                .and_then(|_| state.screen.skin_type(state.main));
            let is_supported = kind.is_some_and(SkinType::is_play);
            let offset = state.main.offsets.get(OFFSET_ALL as usize).copied();
            let offset = offset.filter(|_| is_supported).unwrap_or_default();
            SkinOffset {
                x: width * offset.x / 100.0,
                y: height * offset.y / 100.0,
                w: (offset.w + 100.0) / 100.0,
                h: (offset.h + 100.0) / 100.0,
                ..SkinOffset::default()
            }
        })
    }

    /// 次に描くときに、全体の位置と拡大率を決め直す
    pub fn reset_transform(&mut self) {
        self.transform = None;
    }

    /// 頼まれた操作を実行する
    fn run_calls(&mut self, state: &mut StateMut) {
        for _ in 0..SkinCalls::LIMIT {
            let calls = &state.main.skin_calls;
            let actions = std::mem::take(&mut *calls.actions.borrow_mut());
            let events = std::mem::take(&mut *calls.events.borrow_mut());
            if actions.is_empty() && events.is_empty() {
                return;
            }
            for action in actions {
                action(state);
            }
            for (id, arg1, arg2) in events {
                if let Some(event) = self.events.get_mut(&id) {
                    event.execute(state, arg1, arg2);
                }
            }
        }
        log::warn!("スキンのイベントが終わりません");
    }

    /// ユーザー定義のオブジェクトを1フレームに1回ずつ更新する。
    /// タイマー、イベントの順で、それぞれ ID が小さい順
    pub fn update_custom_objects(&mut self, state: &mut StateMut) {
        for timer in self.timers.values() {
            if let Some(function) = &timer.function {
                let time = function.micros(state.as_ref());
                state.main.timer.update_custom_timer(timer.id, time);
            }
        }
        for event in self.events.values_mut() {
            event.update(state);
        }
        self.run_calls(state);
    }

    /// タイマーを最初からやり直す(スキンプレビューのループ用)
    pub fn reset_timers(&mut self, state: &mut StateMut) {
        state.main.timer.stop_custom_timers();
        self.events.values_mut().for_each(CustomEvent::reset);
        self.next_prepare_time = -1;
    }

    pub fn mouse_pressed(&mut self, state: &mut StateMut, button: i32, x: i32, y: i32) {
        let mut is_hit = false;
        let mut press = |object: &mut Box<dyn SkinObject>| {
            let placement = object.placement();
            placement.is_visible
                && placement.is_panel_active(state.as_ref())
                && object.mouse_pressed(state, button, x, y)
        };
        if self.clicks_overlapping_objects {
            for object in &mut self.objects {
                is_hit |= press(object);
            }
        } else {
            is_hit = self.objects.iter_mut().rev().any(&mut press);
        }
        if !is_hit {
            let is_on_timer = |id| self.is_on_timer(id, x, y);
            state
                .screen
                .mouse_pressed_outside(state.main, button, &is_on_timer);
        }
        self.run_calls(state);
    }

    pub fn mouse_dragged(&mut self, state: &mut StateMut, button: i32, x: i32, y: i32) {
        for object in self.objects.iter_mut().rev() {
            let placement = object.placement();
            if object.is_draggable()
                && placement.is_visible
                && placement.is_panel_active(state.as_ref())
                && object.mouse_pressed(state, button, x, y)
            {
                break;
            }
        }
        self.run_calls(state);
    }

    /// 指定座標に、指定タイマーで描画されているオブジェクトがあるか(LR2パネルの範囲判定用)
    fn is_on_timer(&self, id: i32, x: i32, y: i32) -> bool {
        self.objects.iter().any(|object| {
            let placement = object.placement();
            placement.is_visible
                && matches!(placement.timer, Some(TimerProperty::Id(timer)) if timer == id)
                && placement.region.contains(x as f32, y as f32)
        })
    }
}

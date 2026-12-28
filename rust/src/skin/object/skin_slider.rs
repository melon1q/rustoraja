use super::{Canvas, Frame, Placement, SkinObject, SkinSource};
use crate::graphics::Rectangle;
use crate::main_state::{StateMut, StateRef};
use crate::skin::property::{FloatProperty, Writer};

/// スライダーが動く向き
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Right,
    Down,
    Left,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Up, Self::Right, Self::Down, Self::Left];

    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(id).ok()?).copied()
    }
}

/// スキンオブジェクト:スライダー
pub struct SkinSlider {
    placement: Placement,
    source: SkinSource,
    /// 知らない向きなら動かない
    pub direction: Option<Direction>,
    /// slider移動範囲
    pub range: i32,
    value: Option<FloatProperty>,
    /// 値を変えられなければ `None`
    writer: Option<Writer<f32>>,
    current: Frame,
    current_value: f32,
}

impl SkinSlider {
    pub fn new(
        source: SkinSource,
        direction: i32,
        range: i32,
        value: Option<FloatProperty>,
        writer: Option<Writer<f32>>,
    ) -> Self {
        Self {
            placement: Placement::default(),
            source,
            direction: Direction::from_id(direction),
            range,
            value,
            writer,
            current: None,
            current_value: 0.0,
        }
    }

    /// クリックした位置の値。範囲の外なら `None`
    fn value_at(&self, x: f32, y: f32) -> Option<f32> {
        let area = self.placement.region;
        let range = self.range as f32;
        let is_in_width = area.x <= x && area.x + area.width >= x;
        let is_in_height = area.y <= y && area.y + area.height >= y;
        let (is_inside, position, start, end) = match self.direction? {
            Direction::Up => (is_in_width, y, area.y, area.y + range),
            Direction::Right => (is_in_height, x, area.x, area.x + range),
            Direction::Down => (is_in_width, y, area.y, area.y - range),
            Direction::Left => (is_in_height, x, area.x, area.x - range),
        };
        let is_in_range = start.min(end) <= position && position <= start.max(end) && range >= 0.0;
        if !is_inside || !is_in_range {
            return None;
        }
        Some(if (position - start).abs() < 1.0 {
            0.0
        } else if (position - end).abs() < 1.0 {
            1.0
        } else {
            (position - start).abs() / range
        })
    }
}

impl SkinObject for SkinSlider {
    fn placement(&self) -> &Placement {
        &self.placement
    }

    fn placement_mut(&mut self) -> &mut Placement {
        &mut self.placement
    }

    fn validate(&mut self) -> bool {
        self.source.is_valid() && !self.placement.destinations().is_empty()
    }

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        if !self.placement.is_visible {
            return;
        }
        self.current = self.source.image(time, state);
        self.placement.is_visible = self.current.is_some();
        self.current_value = self
            .value
            .as_ref()
            .and_then(|value| value(state))
            .unwrap_or(0.0);
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        let Some(image) = &self.current else {
            return;
        };
        let distance = self.current_value * self.range as f32;
        let (x, y) = match self.direction {
            Some(Direction::Up) => (0.0, distance),
            Some(Direction::Right) => (distance, 0.0),
            Some(Direction::Down) => (0.0, -distance),
            Some(Direction::Left) => (-distance, 0.0),
            None => (0.0, 0.0),
        };
        let region = self.placement.region;
        let area = Rectangle {
            x: region.x + x,
            y: region.y + y,
            ..region
        };
        self.placement.draw_at(canvas, image, area);
    }

    fn mouse_pressed(&mut self, state: &mut StateMut, _button: i32, x: i32, y: i32) -> bool {
        let Some(writer) = &self.writer else {
            return false;
        };
        let Some(value) = self.value_at(x as f32, y as f32) else {
            return false;
        };
        writer(state, value);
        true
    }

    fn is_draggable(&self) -> bool {
        true
    }
}

use super::{Canvas, Frame, Placement, SkinObject, SkinSource};
use crate::graphics::TextureRegion;
use crate::main_state::{StateMut, StateRef};
use crate::skin::property::FloatProperty;

/// スキンオブジェクト:グラフ
pub struct SkinGraph {
    placement: Placement,
    source: SkinSource,
    value: Option<FloatProperty>,
    /// 上に伸びるか。そうでなければ右に伸びる
    pub is_vertical: bool,
    current: Frame,
    current_value: f32,
}

impl SkinGraph {
    /// `direction`: 1 なら縦、それ以外は横
    pub fn new(source: SkinSource, value: Option<FloatProperty>, direction: i32) -> Self {
        Self {
            placement: Placement::default(),
            source,
            value,
            is_vertical: direction == 1,
            current: None,
            current_value: 0.0,
        }
    }
}

impl SkinObject for SkinGraph {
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
        let (value, mut area) = (self.current_value, self.placement.region);
        let shown = if self.is_vertical {
            let height = (image.height as f32 * value) as i32;
            area.height *= value;
            TextureRegion {
                y: image.y + image.height - height,
                height,
                ..image.clone()
            }
        } else {
            area.width *= value;
            TextureRegion {
                width: (image.width as f32 * value) as i32,
                ..image.clone()
            }
        };
        self.placement.draw_at(canvas, &shown, area);
    }
}

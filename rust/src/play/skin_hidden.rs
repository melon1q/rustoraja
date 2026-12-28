use crate::graphics::Rectangle;
use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{Animation, Canvas, Frame, Placement, SkinObject, placed};
use crate::skin::skin_property::OFFSET_LIFT;

/// HIDDEN とリフトのカバー。判定線より下は描かない
pub struct SkinHidden {
    placement: Placement,
    images: Animation<Frame>,
    /// 消失ラインのy座標(スキン設定値) この座標以下の部分はトリミングする。`None` ならトリミングしない
    pub disappear_line: Option<f32>,
    /// 消失ラインのy座標とリフトを連動させるかどうか
    pub is_linked_to_lift: bool,
    /// 消失ラインのy座標(計算用)
    line: Option<f32>,
    current: Frame,
}

impl SkinHidden {
    pub fn new(images: Animation<Frame>) -> Self {
        Self {
            placement: Placement::default(),
            images,
            disappear_line: None,
            is_linked_to_lift: true,
            line: None,
            current: None,
        }
    }

    /// 負の値ならトリミングしない
    pub fn set_disappear_line(&mut self, line: f32) {
        self.disappear_line = (line >= 0.0).then_some(line);
    }
}

impl SkinObject for SkinHidden {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        let lift = state.main.offsets.get(OFFSET_LIFT as usize);
        let lift = lift.map_or(0.0, |offset| offset.y);
        let lift = if self.is_linked_to_lift { lift } else { 0.0 };
        self.line = self.disappear_line.map(|line| line + lift);
        self.current = self.images.frame(time, state).cloned().flatten();
        self.placement.is_visible &= self.current.is_some();
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        let Some(image) = &self.current else {
            return;
        };
        let region = self.placement.region;
        let top = region.y + region.height;
        let Some(line) = self.line.filter(|line| region.y < *line) else {
            // 画像加工処理が必要ない場合
            if self.line.is_none_or(|line| top > line) {
                self.placement.draw(canvas, image);
            }
            return;
        };
        // 描画領域と消失ラインが重なっている場合
        let visible = Rectangle::new(region.x, line, region.width, top - line);
        if top > line && canvas.push_clip(visible) {
            self.placement.draw(canvas, image);
            canvas.pop_clip();
        }
    }
}

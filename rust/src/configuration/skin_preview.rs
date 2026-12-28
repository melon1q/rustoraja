use crate::main_state::StateMut;
use crate::skin::object::{Canvas, Placement, SkinObject, placed};

/// スキン設定画面で、選んでいるスキンを縮めて見せる範囲
///
/// クリックは受け取らない。中身は画面が描く
#[derive(Default)]
pub struct SkinPreview {
    placement: Placement,
}

impl SkinObject for SkinPreview {
    placed!();

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        state
            .screen
            .draw_preview(state.main, canvas, &self.placement);
    }
}

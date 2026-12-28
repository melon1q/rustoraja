use super::{Canvas, Frame, Placement, SkinObject, SkinSource};
use crate::graphics::{Rectangle, Shader, TextureRegion};
use crate::main_state::{StateMut, StateRef};
use crate::skin::property::IntegerProperty;

/// スキンイメージ。値で画像を選べる
pub struct SkinImage {
    placement: Placement,
    /// 描けないものは `None`
    sources: Vec<Option<SkinSource>>,
    /// 画像の番号。無ければ最初の画像
    index: Option<IntegerProperty>,
    current: Frame,
}

impl From<SkinSource> for SkinImage {
    fn from(source: SkinSource) -> Self {
        Self::new(vec![Some(source)], None)
    }
}

impl SkinImage {
    pub fn new(sources: Vec<Option<SkinSource>>, index: Option<IntegerProperty>) -> Self {
        let mut placement = Placement::default();
        if matches!(sources.first(), Some(Some(source)) if source.is_movie()) {
            placement.shader = Shader::Ffmpeg;
        }
        Self {
            placement,
            sources,
            index,
            current: None,
        }
    }

    /// 番号を指定した画像
    pub fn image(&mut self, index: usize, time: i64, state: StateRef) -> Frame {
        self.sources.get_mut(index)?.as_mut()?.image(time, state)
    }

    /// 最後に準備した画像
    pub fn current(&self) -> Option<&TextureRegion> {
        self.current.as_ref()
    }

    pub fn prepare_at(&mut self, time: i64, state: StateRef, offset: (f32, f32)) {
        let index = self.index.as_ref().map_or(Some(0), |index| index(state));
        self.prepare_index(time, state, index, offset);
    }

    /// 画像の番号を直接決める。`None` か負なら描かない
    pub fn prepare_index(
        &mut self,
        time: i64,
        state: StateRef,
        index: Option<i32>,
        offset: (f32, f32),
    ) {
        let Some(index) = index.and_then(|index| usize::try_from(index).ok()) else {
            self.placement.is_visible = false;
            return;
        };
        self.placement.prepare(time, state, offset);
        let index = if index < self.sources.len() { index } else { 0 };
        self.current = self.image(index, time, state);
        self.placement.is_visible &= self.current.is_some();
    }

    /// 準備した位置から動かして描く
    pub fn draw_at(&self, canvas: &mut dyn Canvas, x: f32, y: f32) {
        if let (Some(image), true) = (&self.current, self.placement.is_visible) {
            let region = self.placement.region;
            let area = Rectangle {
                x: region.x + x,
                y: region.y + y,
                ..region
            };
            self.placement.draw_at(canvas, image, area);
        }
    }
}

impl SkinObject for SkinImage {
    fn placement(&self) -> &Placement {
        &self.placement
    }

    fn placement_mut(&mut self) -> &mut Placement {
        &mut self.placement
    }

    fn validate(&mut self) -> bool {
        for source in &mut self.sources {
            source.take_if(|source| !source.is_valid());
        }
        self.sources.iter().any(Option::is_some) && !self.placement.destinations().is_empty()
    }

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.prepare_at(time, state, (0.0, 0.0));
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        self.draw_at(canvas, 0.0, 0.0);
    }
}

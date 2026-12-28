use super::number_images::NumberImages;
use super::{Align, Animation, Canvas, Digits, FloatFormatter, Placement, SkinObject, SkinOffset};
use crate::main_state::{StateMut, StateRef};
use crate::skin::property::FloatProperty;

/// 小数点数字オブジェクト
pub struct SkinFloat {
    placement: Placement,
    /// プラス値用イメージ
    images: Animation<Digits>,
    /// マイナス値用イメージ
    minus_images: Option<Animation<Digits>>,
    value: Option<FloatProperty>,
    formatter: FloatFormatter,
    /// 値の倍数
    pub gain: f32,
    shown: NumberImages,
}

impl SkinFloat {
    pub fn new(
        images: Animation<Digits>,
        minus_images: Option<Animation<Digits>>,
        value: Option<FloatProperty>,
        formatter: FloatFormatter,
        gain: f32,
        space: i32,
        align: Align,
    ) -> Self {
        Self {
            placement: Placement::default(),
            images,
            minus_images,
            value,
            formatter,
            gain,
            shown: NumberImages::new(align, space),
        }
    }

    /// 現在表示中の数値の幅
    pub fn length(&self) -> f32 {
        self.shown.length
    }

    /// 桁ごとの位置と大きさの調整
    pub fn set_digit_offsets(&mut self, offsets: Vec<SkinOffset>) {
        self.shown.offsets = offsets;
    }

    /// 値を直接決める。`None` なら描かない
    pub fn prepare_value(
        &mut self,
        time: i64,
        state: StateRef,
        value: Option<f32>,
        offset: (f32, f32),
    ) {
        /// 値がないことを表していた値
        const NONE: [f32; 2] = [f32::from_bits(1), f32::MAX];
        self.shown.length = 0.0;
        self.placement.is_visible = false;
        let value = value
            .filter(|value| !NONE.contains(value))
            .map(|value| value * self.gain);
        let Some(value) = value.filter(|value| value.is_finite() && !NONE.contains(value)) else {
            return;
        };
        if self.formatter.is_empty() {
            return;
        }
        let images = self.minus_images.as_ref().filter(|_| value < 0.0);
        let Some(digits) = images.unwrap_or(&self.images).frame(time, state).cloned() else {
            return;
        };
        self.placement.prepare(time, state, offset);
        if !self.placement.is_visible {
            return;
        }
        let shown = self.formatter.calculate(f64::from(value.abs()));
        let indices: Vec<_> = shown[1..]
            .iter()
            .map(|&digit| usize::try_from(digit).ok())
            .collect();
        if !self.shown.set(&digits, &indices) {
            self.placement.is_visible = false;
            return;
        }
        let blanks = indices.iter().filter(|index| index.is_none()).count();
        self.shown.arrange(self.placement.region, blanks);
    }
}

impl SkinObject for SkinFloat {
    fn placement(&self) -> &Placement {
        &self.placement
    }

    fn placement_mut(&mut self) -> &mut Placement {
        &mut self.placement
    }

    fn set_scale(&mut self, x: f32, _y: f32) {
        self.shown.space_scale = x;
    }

    fn prepare(&mut self, time: i64, state: StateRef) {
        let value = self.value.as_ref().and_then(|value| value(state));
        self.prepare_value(time, state, value, (0.0, 0.0));
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        self.shown.draw(canvas, &self.placement, 1.0);
    }
}

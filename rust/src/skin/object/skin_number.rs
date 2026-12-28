use super::number_images::NumberImages;
use super::{Align, Animation, Canvas, Digits, Placement, SkinObject, SkinOffset};
use crate::main_state::{StateMut, StateRef};
use crate::skin::property::IntegerProperty;

const REVERSE_ZERO: usize = 10;
const SIGN: usize = 11;

/// 数字オブジェクト
pub struct SkinNumber {
    placement: Placement,
    /// プラス値用イメージ
    images: Animation<Digits>,
    /// マイナス値用イメージ
    minus_images: Option<Animation<Digits>>,
    value: Option<IntegerProperty>,
    /// 表示桁数
    pub digits: usize,
    /// 1: 0 で埋める、2: 裏ゼロで埋める
    pub zero_padding: i32,
    shown: NumberImages,
}

impl SkinNumber {
    pub fn new(
        images: Animation<Digits>,
        minus_images: Option<Animation<Digits>>,
        value: Option<IntegerProperty>,
        digits: usize,
        zero_padding: i32,
        space: i32,
        align: Align,
    ) -> Self {
        Self {
            placement: Placement::default(),
            images,
            minus_images,
            value,
            digits,
            zero_padding,
            shown: NumberImages::new(align, space),
        }
    }

    pub fn align(&self) -> Align {
        self.shown.align
    }

    /// 現在表示中の数値の幅
    pub fn length(&self) -> f32 {
        self.shown.length
    }

    /// 桁ごとの位置と大きさの調整
    pub fn set_digit_offsets(&mut self, offsets: Vec<SkinOffset>) {
        self.shown.offsets = offsets;
    }

    fn padding(&self) -> Option<usize> {
        match self.zero_padding {
            2 => Some(REVERSE_ZERO),
            1 => Some(0),
            _ => None,
        }
    }

    /// 桁ごとの画像の番号
    fn indices(&self, value: i32, digits: &Digits) -> Vec<Option<usize>> {
        let has_sign = self.minus_images.is_some();
        let mut value = value.wrapping_abs();
        let mut indices = vec![None; self.digits];
        let exists = |index: Option<usize>| {
            index.is_some_and(|index| digits.get(index).is_some_and(Option::is_some))
        };
        for place in (0..self.digits).rev() {
            let is_last = place + 1 == self.digits;
            indices[place] = if has_sign && self.zero_padding > 0 && place == 0 {
                Some(SIGN)
            } else if value > 0 || is_last {
                usize::try_from(value % 10).ok()
            } else if has_sign && self.zero_padding > 0 {
                Some(if self.zero_padding == 2 {
                    REVERSE_ZERO
                } else {
                    0
                })
            } else {
                // 一番上の桁の前に符号を付ける
                self.padding().or_else(|| {
                    let next = indices[place + 1];
                    (has_sign && next != Some(SIGN) && exists(next)).then_some(SIGN)
                })
            };
            value /= 10;
        }
        indices
    }

    pub fn prepare_at(&mut self, time: i64, state: StateRef, offset: (f32, f32)) {
        let value = self.value.as_ref().and_then(|value| value(state));
        self.prepare_value(time, state, value, offset);
    }

    /// 値を直接決める。`None` なら描かない
    pub fn prepare_value(
        &mut self,
        time: i64,
        state: StateRef,
        value: Option<i32>,
        offset: (f32, f32),
    ) {
        self.shown.length = 0.0;
        self.placement.is_visible = false;
        let Some(value) = value.filter(|value| ![i32::MIN, i32::MAX].contains(value)) else {
            return;
        };
        let images = self.minus_images.as_ref().filter(|_| value < 0);
        let Some(digits) = images.unwrap_or(&self.images).frame(time, state).cloned() else {
            return;
        };
        self.placement.prepare(time, state, offset);
        if !self.placement.is_visible {
            return;
        }
        let indices = self.indices(value, &digits);
        if !self.shown.set(&digits, &indices) {
            self.placement.is_visible = false;
            return;
        }
        let blanks = self
            .shown
            .images
            .iter()
            .filter(|image| image.is_none())
            .count();
        self.shown.arrange(self.placement.region, blanks);
    }
}

impl SkinObject for SkinNumber {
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
        self.prepare_at(time, state, (0.0, 0.0));
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        self.shown.draw(canvas, &self.placement, -1.0);
    }
}

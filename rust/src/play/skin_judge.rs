use crate::main_state::{StateMut, StateRef};
use crate::skin::object::{
    Canvas, DestinationEntry, Placement, SkinImage, SkinNumber, SkinObject, placed,
};

/// 判定の種類。最後はゲージが最大のときの PGREAT
const KINDS: usize = 7;
const MAX_PGREAT: usize = 6;

/// 判定オブジェクト
pub struct SkinJudge {
    placement: Placement,
    /// 文字イメージ
    pub images: [Option<SkinImage>; KINDS],
    /// 数字イメージ
    pub counts: [Option<SkinNumber>; KINDS],
    /// 判定表示の番号
    pub region: usize,
    /// コンボの幅の半分だけ文字を左に寄せるか
    shift: bool,
    scale: (f32, f32),
    current: Option<usize>,
    current_count: Option<usize>,
}

impl SkinJudge {
    pub fn new(region: usize, shift: bool) -> Self {
        let mut placement = Placement::default();
        placement.add_destination(DestinationEntry {
            color: [255, 255, 255, 0],
            ..DestinationEntry::default()
        });
        Self {
            placement,
            images: Default::default(),
            counts: Default::default(),
            region,
            shift,
            scale: (1.0, 1.0),
            current: None,
            current_count: None,
        }
    }

    pub fn image(&self, index: usize) -> Option<&SkinImage> {
        self.images.get(index)?.as_ref()
    }

    pub fn image_mut(&mut self, index: usize) -> Option<&mut SkinImage> {
        self.images.get_mut(index)?.as_mut()
    }

    pub fn set_image(&mut self, index: usize, image: SkinImage) {
        if let Some(slot) = self.images.get_mut(index) {
            *slot = Some(image);
        }
    }

    pub fn count(&self, index: usize) -> Option<&SkinNumber> {
        self.counts.get(index)?.as_ref()
    }

    pub fn count_mut(&mut self, index: usize) -> Option<&mut SkinNumber> {
        self.counts.get_mut(index)?.as_mut()
    }

    pub fn set_count(&mut self, index: usize, mut count: SkinNumber) {
        if let Some(slot) = self.counts.get_mut(index) {
            count.set_scale(self.scale.0, self.scale.1);
            *slot = Some(count);
        }
    }
}

impl SkinObject for SkinJudge {
    placed!();

    fn set_scale(&mut self, x: f32, y: f32) {
        self.scale = (x, y);
        for count in self.counts.iter_mut().flatten() {
            count.set_scale(x, y);
        }
    }

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.is_visible = false;
        (self.current, self.current_count) = (None, None);
        let Some(parts) = state.screen.play().and_then(|play| play.parts()) else {
            return;
        };
        let judgement = parts.judge.region_judgement(self.region);
        let Some(judge) = judgement.judge.checked_sub(1) else {
            return;
        };
        self.placement.prepare(time, state, (0.0, 0.0));
        let is_max = judge == 0 && parts.gauge(self.region.min(1)).gauge().is_max();
        let image = if is_max && self.images[MAX_PGREAT].is_some() {
            MAX_PGREAT
        } else {
            judge
        };
        let count = if is_max && self.counts[MAX_PGREAT].is_some() {
            MAX_PGREAT
        } else {
            judge
        };
        self.current = Some(image);
        let Some(Some(image)) = self.images.get_mut(image) else {
            self.placement.is_visible = false;
            return;
        };
        image.prepare(time, state);
        if !image.placement().is_visible {
            self.placement.is_visible = false;
            return;
        }
        if judge < 3
            && let Some(number) = &mut self.counts[count]
        {
            let region = &mut image.placement_mut().region;
            number.prepare_value(time, state, Some(judgement.combo), (region.x, region.y));
            if self.shift {
                region.x += -number.length() / 2.0;
            }
            self.current_count = Some(count);
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let count = self.current_count.and_then(|index| self.count_mut(index));
        if let Some(count) = count.filter(|count| count.placement().is_visible) {
            count.draw(canvas, state);
        }
        if let Some(image) = self.current.and_then(|index| self.image_mut(index)) {
            image.draw(canvas, state);
        }
    }
}

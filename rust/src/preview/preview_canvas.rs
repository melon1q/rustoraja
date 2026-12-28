use crate::graphics::{Rectangle, Shader, TextureRegion};
use crate::skin::object::{Canvas, Paint, Placement, Rotation, SkinOffset};

/// スキンの座標で描いたものを、別のスキンの中の範囲に縮めて描く
pub(super) struct PreviewCanvas<'a> {
    target: &'a mut dyn Canvas,
    area: Rectangle,
    scale: (f32, f32),
    alpha: f32,
    /// スキン全体の位置と大きさの調整
    transform: SkinOffset,
}

impl<'a> PreviewCanvas<'a> {
    pub fn new(target: &'a mut dyn Canvas, placement: &Placement, size: (f32, f32)) -> Self {
        let area = placement.region;
        Self {
            target,
            area,
            scale: (area.width / size.0, area.height / size.1),
            alpha: placement.color.a,
            transform: SkinOffset {
                w: 1.0,
                h: 1.0,
                ..SkinOffset::default()
            },
        }
    }

    /// スキン全体の位置と大きさの調整を掛けて描く
    pub fn with_transform(&mut self, transform: SkinOffset, draw: impl FnOnce(&mut Self)) {
        let previous = std::mem::replace(&mut self.transform, transform);
        draw(self);
        self.transform = previous;
    }

    fn target_area(&self, area: Rectangle) -> Rectangle {
        let transform = &self.transform;
        Rectangle::new(
            self.area.x + (transform.x + area.x * transform.w) * self.scale.0,
            self.area.y + (transform.y + area.y * transform.h) * self.scale.1,
            area.width * transform.w * self.scale.0,
            area.height * transform.h * self.scale.1,
        )
    }
}

impl Canvas for PreviewCanvas<'_> {
    fn draw(
        &mut self,
        image: &TextureRegion,
        area: Rectangle,
        rotation: Option<Rotation>,
        paint: &Paint,
    ) {
        let mut paint = *paint;
        paint.color.a *= self.alpha;
        // 縮めて描くので、補間しないと線や文字が欠ける
        if paint.shader == Shader::Normal {
            paint.shader = Shader::Linear;
        }
        let area = self.target_area(area);
        self.target.draw(image, area, rotation, &paint);
    }

    fn push_clip(&mut self, area: Rectangle) -> bool {
        self.target.push_clip(self.target_area(area))
    }

    fn pop_clip(&mut self) {
        self.target.pop_clip();
    }
}

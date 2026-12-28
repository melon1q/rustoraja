use crate::graphics::{Rectangle, TextureRegion};

/// 画像の伸縮方法。番号はスキンに書く値
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum StretchType {
    /// 描画先の範囲に合わせて伸縮する
    #[default]
    Stretch,
    /// アスペクト比を保ちつつ描画先の範囲に収まるように伸縮する
    KeepAspectRatioFitInner,
    /// アスペクト比を保ちつつ描画先の範囲全体を覆うように伸縮する
    KeepAspectRatioFitOuter,
    KeepAspectRatioFitOuterTrimmed,
    /// アスペクト比を保ちつつ描画先の横幅に合わせて伸縮する
    KeepAspectRatioFitWidth,
    KeepAspectRatioFitWidthTrimmed,
    /// アスペクト比を保ちつつ描画先の縦幅に合わせて伸縮する
    KeepAspectRatioFitHeight,
    KeepAspectRatioFitHeightTrimmed,
    /// 描画先に収まらない場合にはアスペクト比を保ちつつ縮小する
    KeepAspectRatioNoExpanding,
    /// 伸縮しない（中央に合わせる）
    NoResize,
    NoResizeTrimmed,
}

/// 伸縮する一方向。横か縦
struct Axis<'a> {
    start: &'a mut f32,
    size: &'a mut f32,
    image_start: &'a mut i32,
    image_size: &'a mut i32,
}

impl Axis<'_> {
    /// 中央を保って大きさを変える
    fn fit(self, size: f32) {
        let center = *self.start + *self.size * 0.5;
        *self.size = size;
        *self.start = center - size * 0.5;
    }

    /// はみ出す分は画像の端を切る
    fn fit_trimmed(self, scale: f32) {
        let size = scale * *self.image_size as f32;
        if *self.size < size {
            let center = *self.image_start as f32 + *self.image_size as f32 * 0.5;
            let visible = *self.size / scale;
            *self.image_start = (center - visible * 0.5) as i32;
            *self.image_size = visible as i32;
        } else {
            self.fit(size);
        }
    }
}

fn horizontal<'a>(area: &'a mut Rectangle, image: &'a mut TextureRegion) -> Axis<'a> {
    Axis {
        start: &mut area.x,
        size: &mut area.width,
        image_start: &mut image.x,
        image_size: &mut image.width,
    }
}

fn vertical<'a>(area: &'a mut Rectangle, image: &'a mut TextureRegion) -> Axis<'a> {
    Axis {
        start: &mut area.y,
        size: &mut area.height,
        image_start: &mut image.y,
        image_size: &mut image.height,
    }
}

impl StretchType {
    pub const ALL: [Self; 11] = [
        Self::Stretch,
        Self::KeepAspectRatioFitInner,
        Self::KeepAspectRatioFitOuter,
        Self::KeepAspectRatioFitOuterTrimmed,
        Self::KeepAspectRatioFitWidth,
        Self::KeepAspectRatioFitWidthTrimmed,
        Self::KeepAspectRatioFitHeight,
        Self::KeepAspectRatioFitHeightTrimmed,
        Self::KeepAspectRatioNoExpanding,
        Self::NoResize,
        Self::NoResizeTrimmed,
    ];

    pub fn id(self) -> i32 {
        self as i32
    }

    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(id).ok()?).copied()
    }

    /// 描画する範囲と、画像の使う部分を変える
    pub fn apply(self, area: &mut Rectangle, image: &mut TextureRegion) {
        let (width, height) = (image.width as f32, image.height as f32);
        let (scale_x, scale_y) = (area.width / width, area.height / height);
        match self {
            Self::Stretch => {}
            Self::KeepAspectRatioFitInner if scale_x <= scale_y => {
                vertical(area, image).fit(height * scale_x);
            }
            Self::KeepAspectRatioFitInner => horizontal(area, image).fit(width * scale_y),
            Self::KeepAspectRatioFitOuter if scale_x >= scale_y => {
                vertical(area, image).fit(height * scale_x);
            }
            Self::KeepAspectRatioFitOuter => horizontal(area, image).fit(width * scale_y),
            Self::KeepAspectRatioFitOuterTrimmed if scale_x >= scale_y => {
                vertical(area, image).fit_trimmed(scale_x);
            }
            Self::KeepAspectRatioFitOuterTrimmed => horizontal(area, image).fit_trimmed(scale_y),
            Self::KeepAspectRatioFitWidth => {
                let size = height * area.width / width;
                vertical(area, image).fit(size);
            }
            Self::KeepAspectRatioFitWidthTrimmed => vertical(area, image).fit_trimmed(scale_x),
            Self::KeepAspectRatioFitHeight => {
                let size = width * area.height / height;
                horizontal(area, image).fit(size);
            }
            Self::KeepAspectRatioFitHeightTrimmed => horizontal(area, image).fit_trimmed(scale_y),
            Self::KeepAspectRatioNoExpanding => {
                let scale = scale_x.min(scale_y).min(1.0);
                horizontal(area, image).fit(width * scale);
                vertical(area, image).fit(height * scale);
            }
            Self::NoResize => {
                horizontal(area, image).fit(width);
                vertical(area, image).fit(height);
            }
            Self::NoResizeTrimmed => {
                horizontal(area, image).fit_trimmed(1.0);
                vertical(area, image).fit_trimmed(1.0);
            }
        }
    }
}

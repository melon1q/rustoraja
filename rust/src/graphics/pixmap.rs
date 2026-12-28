use super::Color;

/// RGBA8888 の画像。左上から並ぶ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixmap {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

fn blend(source: [u8; 4], target: [u8; 4]) -> [u8; 4] {
    let [source_alpha, target_alpha] = [source[3], target[3]].map(u32::from);
    if source_alpha == 0 {
        return target;
    }
    let target_alpha = target_alpha - target_alpha * source_alpha / 255;
    let alpha = target_alpha + source_alpha;
    let channel = |index: usize| {
        let [source, target] = [source[index], target[index]].map(u32::from);
        ((target * target_alpha + source * source_alpha) / alpha) as u8
    };
    [channel(0), channel(1), channel(2), alpha as u8]
}

impl Pixmap {
    /// 透明な画像
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    /// 大きさが合わなければ `None`
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        (pixels.len() == width as usize * height as usize * 4).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        self.offset(x, y).map_or([0; 4], |offset| {
            [0, 1, 2, 3].map(|channel| self.pixels[offset + channel])
        })
    }

    fn offset(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        (x < self.width && y < self.height)
            .then(|| (y as usize * self.width as usize + x as usize) * 4)
    }

    /// 重ねずに置き換える。範囲外なら何もしない
    pub fn set_pixel(&mut self, x: i32, y: i32, color: [u8; 4]) {
        if let Some(offset) = self.offset(x, y) {
            self.pixels[offset..offset + 4].copy_from_slice(&color);
        }
    }

    pub fn fill(&mut self, color: Color) {
        let color = color.to_rgba8();
        self.pixels.as_chunks_mut().0.fill(color);
    }

    /// 左上を `(x, y)` に置いて重ねる
    pub fn draw(&mut self, image: &Self, x: i32, y: i32) {
        for (source_y, target_y) in (0..image.height as i32).zip(y..) {
            for (source_x, target_x) in (0..image.width as i32).zip(x..) {
                let source = image.pixel(source_x, source_y);
                let color = blend(source, self.pixel(target_x, target_y));
                self.set_pixel(target_x, target_y, color);
            }
        }
    }

    fn blend_pixel(&mut self, x: i32, y: i32, color: [u8; 4]) {
        self.set_pixel(x, y, blend(color, self.pixel(x, y)));
    }

    /// 元の画像に重ねる。横は両端の列を含めて塗るので、幅 0 でも左隣の列まで2列になる
    pub fn fill_rectangle(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color) {
        let color = color.to_rgba8();
        let last = x.saturating_add(width).saturating_sub(1);
        if last < 0 || x >= self.width as i32 {
            return;
        }
        let x = x.max(0);
        let (x, last) = (x.min(last), x.max(last));
        let right = last.saturating_add(1).min(self.width as i32);
        let bottom = y.saturating_add(height).min(self.height as i32);
        for y in y.max(0)..bottom {
            for x in x..right {
                self.blend_pixel(x, y, color);
            }
        }
    }

    /// 両端を含む直線
    pub fn draw_line(&mut self, x1: i32, y1: i32, x2: i32, y2: i32, color: Color) {
        let color = color.to_rgba8();
        let (mut x, mut y) = (x1, y1);
        let (dx, dy) = ((x2 - x1).abs(), -(y2 - y1).abs());
        let (step_x, step_y) = ((x2 - x1).signum(), (y2 - y1).signum());
        let mut error = dx + dy;
        loop {
            self.blend_pixel(x, y, color);
            if x == x2 && y == y2 {
                break;
            }
            let doubled = error * 2;
            if doubled >= dy {
                error += dy;
                x += step_x;
            }
            if doubled <= dx {
                error += dx;
                y += step_y;
            }
        }
    }

    /// 枠線。角は2回重なる
    pub fn draw_rectangle(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color) {
        self.fill_rectangle(x, y, width, 1, color);
        self.fill_rectangle(x, y + height - 1, width, 1, color);
        self.fill_rectangle(x, y, 1, height, color);
        self.fill_rectangle(x + width - 1, y, 1, height, color);
    }

    /// 上の辺が水平で、`x` を頂点として下を向いた三角形
    pub fn fill_pointer(&mut self, x: i32, height: i32, half_width: i32, color: Color) {
        if height == 0 || half_width == 0 {
            return;
        }
        let slope = half_width as f32 / height as f32;
        for y in 0..=height {
            let half = slope * (height - y) as f32;
            let left = (f64::from(x as f32) + (f64::from(-half) + 0.5)) as i32;
            let right = (f64::from(x as f32) + (f64::from(half) + 0.5)) as i32;
            self.fill_rectangle(left, y, right - left + 1, 1, color);
        }
    }
}

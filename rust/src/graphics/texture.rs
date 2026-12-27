use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::Pixmap;

/// 描画に使う画像。変わらないので、内容が変わるときは新しく作る。
///
/// 複製しても同じ画像を指す。描画する側は [`id`](Self::id) ごとに一度だけ GPU に送ればよい
#[derive(Debug, Clone)]
pub struct Texture(Arc<Data>);

#[derive(Debug)]
struct Data {
    id: u64,
    pixmap: Arc<Pixmap>,
}

impl PartialEq for Texture {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl Eq for Texture {}

impl Texture {
    pub fn new(pixmap: impl Into<Arc<Pixmap>>) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self(Arc::new(Data {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            pixmap: pixmap.into(),
        }))
    }

    pub fn id(&self) -> u64 {
        self.0.id
    }

    pub fn pixmap(&self) -> &Arc<Pixmap> {
        &self.0.pixmap
    }

    pub fn width(&self) -> i32 {
        self.0.pixmap.width() as i32
    }

    pub fn height(&self) -> i32 {
        self.0.pixmap.height() as i32
    }

    /// 他に使っているものがないか
    pub fn is_unshared(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

/// 画像の一部。座標は左上から
#[derive(Debug, Clone, PartialEq)]
pub struct TextureRegion {
    pub texture: Texture,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl From<Texture> for TextureRegion {
    fn from(texture: Texture) -> Self {
        let (width, height) = (texture.width(), texture.height());
        Self::new(texture, 0, 0, width, height)
    }
}

impl TextureRegion {
    pub fn new(texture: Texture, x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            texture,
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_pixmap(pixmap: Pixmap) -> Self {
        Texture::new(pixmap).into()
    }

    /// 左、上、右、下の順のテクスチャ座標
    pub fn uv(&self) -> [f32; 4] {
        let (width, height) = (self.texture.width() as f32, self.texture.height() as f32);
        [
            self.x as f32 / width,
            self.y as f32 / height,
            (self.x + self.width) as f32 / width,
            (self.y + self.height) as f32 / height,
        ]
    }
}

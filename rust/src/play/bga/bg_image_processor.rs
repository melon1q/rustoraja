use std::sync::Arc;

use crate::ResourcePool;
use crate::graphics::{Picture, Pixmap, Texture};
use crate::song::SongResource;

/// これより小さい画像は、この大きさの中央上に置く
const MINIMUM_SIZE: u32 = 256;

/// BGIリソース管理用クラス
pub struct BgImageProcessor {
    /// BGIリソース
    pictures: Vec<Option<Arc<Pixmap>>>,
    /// BGA画像キャッシュ。添字はIDをキャッシュの大きさで割った余り
    textures: Vec<Option<(usize, Texture)>>,
    cache: ResourcePool<String, Arc<Pixmap>>,
}

impl BgImageProcessor {
    /// `size`: BGA画像キャッシュの大きさ
    pub fn new(size: usize, max_generation: i32) -> Self {
        Self {
            pictures: Vec::new(),
            textures: vec![None; size],
            cache: ResourcePool::new(max_generation),
        }
    }

    pub fn put(&mut self, id: usize, resource: &SongResource) {
        let pixmap = self.cache.get(&resource.cache_key(), || {
            let pixmap = Picture::load(resource)?.pixmap;
            Some(fit(pixmap))
        });
        if id >= self.pictures.len() {
            self.pictures.resize(id + 1, None);
        }
        self.pictures[id] = pixmap;
    }

    pub fn clear(&mut self) {
        self.pictures.clear();
    }

    pub fn dispose_old(&mut self) {
        self.cache.take_old();
    }

    pub fn has_picture(&self, id: usize) -> bool {
        matches!(self.pictures.get(id), Some(Some(_)))
    }

    /// BGAの初期データをあらかじめキャッシュする。先に使うものを優先する
    pub fn prepare(&mut self, ids: impl IntoIterator<Item = usize>) {
        self.textures.fill(None);
        let mut count = 0;
        for id in ids {
            let slot = id % self.textures.len();
            if self.textures[slot].is_none() && self.has_picture(id) {
                self.texture(id);
                count += 1;
            }
        }
        log::info!("BGAデータの事前Texture化 - BGAデータ数:{count}");
    }

    pub fn texture(&mut self, id: usize) -> Option<Texture> {
        let slot = id % self.textures.len();
        if let Some((cached, texture)) = &self.textures[slot]
            && *cached == id
        {
            return Some(texture.clone());
        }
        let pixmap = self.pictures.get(id)?.clone()?;
        let texture = Texture::new(pixmap);
        self.textures[slot] = Some((id, texture.clone()));
        Some(texture)
    }
}

fn fit(pixmap: Arc<Pixmap>) -> Arc<Pixmap> {
    if pixmap.width().max(pixmap.height()) > MINIMUM_SIZE {
        return pixmap;
    }
    let mut fitted = Pixmap::new(MINIMUM_SIZE, MINIMUM_SIZE);
    fitted.draw(&pixmap, ((MINIMUM_SIZE - pixmap.width()) / 2) as i32, 0);
    Arc::new(fitted)
}

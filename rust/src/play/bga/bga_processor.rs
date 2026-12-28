use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use super::BgImageProcessor;
use crate::bms::model::{BmsModel, Layer, LayerEventType};
use crate::graphics::{Color, Pixmap, Shader, Texture};
use crate::song::{DirectoryLookup, SongResource, resource_resolver};
use crate::video::video_format;
use crate::{Config, ResourcePool};

/// 事前にGPUへ送る画像の数
const TEXTURE_CACHE_SIZE: usize = 256;

static BLANK: LazyLock<Texture> = LazyLock::new(|| {
    let mut pixmap = Pixmap::new(1, 1);
    pixmap.fill(Color::BLACK);
    Texture::new(pixmap)
});

/// BGA動画。時刻はミリ秒
pub trait Movie: Send {
    fn frame(&mut self, time: i64) -> Option<Texture>;
    fn play(&mut self, time: i64, is_looped: bool);
    fn stop(&mut self);
}

type SharedMovie = Arc<Mutex<Box<dyn Movie>>>;
/// 動画を開く。対応していない環境では常に失敗する
pub type MovieLoader = Arc<dyn Fn(&SongResource) -> io::Result<Box<dyn Movie>> + Send + Sync>;

/// 描画する画像。`shader` は動画かレイヤーかで変わる
#[derive(Debug, Clone)]
pub struct BgaFrame {
    pub texture: Texture,
    pub shader: Shader,
    /// 縦横比に関係なく領域全体に描く(何も無いときの黒)
    pub fills: bool,
}

impl BgaFrame {
    fn blank() -> Self {
        Self {
            texture: BLANK.clone(),
            shader: Shader::Normal,
            fills: true,
        }
    }
}

/// BGAの切り替え。`-1` は変更なし、`-2` は停止
#[derive(Debug, Clone)]
struct BgaChange {
    time: i32,
    bga: i32,
    layer: i32,
    miss_layer: Option<Layer>,
}

/// 再生中の画像。`is_continued` は一度描いた後 `true` で、動画を頭から再生し直さない
#[derive(Debug, Clone, Copy, Default)]
struct Playing {
    id: Option<usize>,
    is_continued: bool,
}

impl Playing {
    fn change(&mut self, id: i32) {
        match id {
            -2 => *self = Self::default(),
            _ => {
                if let Ok(id) = usize::try_from(id) {
                    self.id = Some(id);
                    self.is_continued = false;
                }
            }
        }
    }
}

/// BGAリソース管理、描画用クラス
pub struct BgaProcessor {
    misslayer_duration: i64,
    progress: f32,
    movies: HashMap<usize, SharedMovie>,
    movie_pool: ResourcePool<String, SharedMovie>,
    movie_loader: MovieLoader,
    images: BgImageProcessor,
    changes: Option<Vec<BgaChange>>,
    position: usize,
    time: i64,
    bga: Playing,
    layer: Playing,
    /// 現在のミスレイヤー
    miss_layer: Option<Layer>,
    /// ミスレイヤー表示開始時間。0 は表示しない
    miss_layer_time: i64,
    is_aborted: Arc<AtomicBool>,
}

impl BgaProcessor {
    pub fn movie_loader(&self) -> MovieLoader {
        self.movie_loader.clone()
    }

    pub fn new(config: &Config, movie_loader: Option<MovieLoader>) -> Self {
        let max_generation = config.song_resource_gen.max(1);
        Self {
            misslayer_duration: 0,
            progress: 0.0,
            movies: HashMap::new(),
            movie_pool: ResourcePool::new(max_generation),
            movie_loader: movie_loader
                .unwrap_or_else(|| Arc::new(|_| Err(io::ErrorKind::Unsupported.into()))),
            images: BgImageProcessor::new(TEXTURE_CACHE_SIZE, max_generation),
            changes: None,
            position: 0,
            time: 0,
            bga: Playing::default(),
            layer: Playing::default(),
            miss_layer: None,
            miss_layer_time: 0,
            is_aborted: Arc::default(),
        }
    }

    /// 読み込みを止める合図。[`set_model`](Self::set_model) の最中に他のスレッドから立てる
    pub fn abort_flag(&self) -> Arc<AtomicBool> {
        self.is_aborted.clone()
    }

    /// 読み込みの進み具合(0.0 - 1.0)
    pub fn progress(&self) -> f32 {
        self.progress
    }

    /// BGAを読み込む。`None` で空にする
    pub fn set_model(&mut self, model: Option<(&BmsModel, &SongResource)>) {
        self.progress = 0.0;
        self.is_aborted.store(false, Ordering::Relaxed);
        self.images.clear();
        self.reset_playing();
        let mut changes = Vec::new();
        let mut count = 0;
        if let Some((model, chart)) = model {
            for line in &model.timelines {
                if line.bga == -1 && line.layer == -1 && line.event_layer.is_empty() {
                    continue;
                }
                let misses = line.event_layer.iter().rev();
                changes.push(BgaChange {
                    time: line.time(),
                    bga: line.bga,
                    layer: line.layer,
                    miss_layer: misses
                        .clone()
                        .find(|layer| layer.event.event_type == LayerEventType::Miss)
                        .cloned(),
                });
            }
            self.movies.clear();
            let directory = chart.parent();
            let lookup = DirectoryLookup::new(directory.clone());
            for name in &model.bga_list {
                if self.is_aborted.load(Ordering::Relaxed) {
                    break;
                }
                let resource = resource_resolver::resolve_bga(name, &lookup)
                    .and_then(|name| name.map(|name| directory.resolve(&name)).transpose())
                    .unwrap_or_else(|error| {
                        log::warn!("{error}");
                        None
                    });
                if let Some(resource) = resource {
                    self.load(count, &resource);
                }
                self.progress += 1.0 / model.bga_list.len() as f32;
                count += 1;
            }
        }
        self.changes = Some(changes);
        self.dispose_old();
        log::info!("BGAファイル読み込み完了。BGA数:{count}");
        self.progress = 1.0;
    }

    fn load(&mut self, id: usize, resource: &SongResource) {
        let name = resource.name().to_lowercase();
        let is_movie = video_format::EXTENSIONS
            .iter()
            .any(|extension| name.ends_with(extension));
        if is_movie {
            let movie = self.movie_pool.get(&resource.cache_key(), || {
                (self.movie_loader)(resource)
                    .inspect_err(|error| log::warn!("BGAファイル読み込み失敗。{error}"))
                    .ok()
                    .map(|movie| Arc::new(Mutex::new(movie)))
            });
            if let Some(movie) = movie {
                self.movies.insert(id, movie);
                return;
            }
        }
        self.images.put(id, resource);
    }

    /// 使われなくなった画像と動画を手放す
    pub fn dispose_old(&mut self) {
        self.images.dispose_old();
        self.movie_pool.take_old();
    }

    /// BGAの初期データをあらかじめキャッシュする
    pub fn prepare(&mut self) {
        self.position = 0;
        if let Some(changes) = &self.changes {
            let ids = changes.iter().flat_map(|change| [change.bga, change.layer]);
            let ids: Vec<_> = ids.filter_map(|id| usize::try_from(id).ok()).collect();
            self.images.prepare(ids);
        }
        self.stop();
        self.reset_playing();
        self.time = 0;
    }

    fn reset_playing(&mut self) {
        self.bga = Playing::default();
        self.layer = Playing::default();
        self.miss_layer = None;
        self.miss_layer_time = 0;
    }

    fn movie_frame(&self, movie: &SharedMovie, is_continued: bool) -> Option<Texture> {
        let mut movie = movie.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_continued {
            movie.play(self.time, false);
        }
        movie.frame(self.time)
    }

    fn picture(&mut self, playing: Playing, shader: Shader) -> Option<BgaFrame> {
        let id = playing.id.filter(|_| self.progress == 1.0)?;
        let (texture, shader) = match self.movies.get(&id) {
            Some(movie) => (
                self.movie_frame(movie, playing.is_continued)?,
                Shader::Ffmpeg,
            ),
            None => (self.images.texture(id)?, shader),
        };
        Some(BgaFrame {
            texture,
            shader,
            fills: false,
        })
    }

    /// `time` までのBGAの切り替えを反映する
    pub fn prepare_bga(&mut self, time: i64) {
        let Some(changes) = self.changes.as_ref().filter(|_| time >= 0) else {
            self.time = -1;
            return;
        };
        for change in changes[self.position..]
            .iter()
            .take_while(|change| i64::from(change.time) <= time)
        {
            if i64::from(change.time) > self.time {
                self.bga.change(change.bga);
                self.layer.change(change.layer);
                if let Some(layer) = &change.miss_layer {
                    self.miss_layer = Some(layer.clone());
                }
            } else {
                self.position += 1;
            }
        }
        self.time = time;
    }

    fn miss_picture(&self) -> Option<Option<usize>> {
        let elapsed = self.time - self.miss_layer_time;
        let layer = self.miss_layer.as_ref()?;
        if self.miss_layer_time == 0 || !(0..self.misslayer_duration).contains(&elapsed) {
            return None;
        }
        let sequence = &layer.sequence[0];
        let index = (sequence.len() as i64 - 1) * elapsed / self.misslayer_duration;
        let id = sequence[index as usize].id;
        Some(id.and_then(|id| usize::try_from(id).ok()))
    }

    /// 現在の時刻に描く画像。奥から順に並ぶ
    pub fn frames(&mut self) -> Vec<BgaFrame> {
        if self.time < 0 || self.changes.is_none() {
            return vec![BgaFrame::blank()];
        }
        // ミスレイヤー表示
        if let Some(id) = self.miss_picture() {
            let miss = Playing {
                id,
                is_continued: true,
            };
            let picture = self.picture(miss, Shader::Linear);
            return picture
                .map(|frame| BgaFrame {
                    shader: Shader::Linear,
                    ..frame
                })
                .into_iter()
                .collect();
        }
        let bga = self.picture(self.bga, Shader::Linear);
        self.bga.is_continued = true;
        let layer = self.picture(self.layer, Shader::Layer);
        self.layer.is_continued = true;
        let mut frames = vec![bga.unwrap_or_else(BgaFrame::blank)];
        frames.extend(layer);
        frames
    }

    /// ミスレイヤーの開始時間を設定する。`duration` はミスレイヤーの表示時間
    pub fn set_miss_layer_time(&mut self, time: i64, duration: i32) {
        self.miss_layer_time = time;
        self.misslayer_duration = duration.into();
    }

    pub fn stop(&mut self) {
        for movie in self.movies.values() {
            movie.lock().unwrap_or_else(PoisonError::into_inner).stop();
        }
    }
}

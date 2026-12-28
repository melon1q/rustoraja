use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use super::bar::{Bar, SongBar};
use crate::Config;
use crate::graphics::{Picture, Pixmap};
use crate::resource_pool::ResourcePool;
use crate::song::{SongResource, resource_resolver};

type PixmapPool = ResourcePool<String, Arc<Pixmap>>;

const OFFSETS: [isize; 5] = [0, 1, -1, 2, -2];

#[derive(Default)]
struct State {
    /// 画像を読むバー。選択中のものが先
    window: Arc<Vec<Arc<Bar>>>,
    is_pending: bool,
    is_closed: bool,
    is_changed: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    banners: PixmapPool,
    stagefiles: PixmapPool,
}

/// 選択中の曲と前後の曲の、バナーとステージファイル。
/// One worker owns both pools for one visit to music select.
pub struct SelectionImages(Arc<Shared>);

fn clear(bar: &Bar) {
    if let Some(song) = bar.song() {
        song.set_banner(None);
        song.set_stagefile(None);
    }
}

fn is_same<T>(a: &Option<Arc<T>>, b: &Arc<T>) -> bool {
    a.as_ref().is_some_and(|a| Arc::ptr_eq(a, b))
}

impl SelectionImages {
    pub fn start(config: &Config) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
            banners: ResourcePool::new(config.banner_pixmap_gen),
            stagefiles: ResourcePool::new(config.stagefile_pixmap_gen),
        });
        let worker = shared.clone();
        thread::spawn(move || worker.run());
        Self(shared)
    }

    /// 選択中のバーが変わったとき、その前後の画像を読み始める
    pub fn request(&self, bars: &[Arc<Bar>], center: usize) {
        let count = bars.len() as isize;
        let mut window: Vec<Arc<Bar>> = Vec::new();
        for offset in OFFSETS.into_iter().take(bars.len()) {
            let bar = &bars[(center as isize + offset).rem_euclid(count) as usize];
            if bar.song().is_some_and(SongBar::exists_song) {
                window.push(bar.clone());
            }
        }
        let mut state = self.0.state();
        for bar in state.window.iter() {
            if !window.iter().any(|next| Arc::ptr_eq(next, bar)) {
                clear(bar);
            }
        }
        state.window = Arc::new(window);
        state.is_pending = true;
        self.0.wake.notify_all();
    }

    /// 前に呼んだときより後に、画像を読んだか
    pub fn take_change(&self) -> bool {
        std::mem::take(&mut self.0.state().is_changed)
    }
}

impl Drop for SelectionImages {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.is_closed = true;
        for bar in std::mem::take(&mut state.window).iter() {
            clear(bar);
        }
        self.0.wake.notify_all();
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self) {
        loop {
            let mut state = self.state();
            while !state.is_closed && !state.is_pending {
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if state.is_closed {
                return;
            }
            state.is_pending = false;
            let batch = state.window.clone();
            drop(state);

            let songs = batch.iter().filter_map(|bar| bar.song());
            for song in songs {
                if !self.load(&batch, song, true) || !self.load(&batch, song, false) {
                    break;
                }
            }
            // Evict even when scrolling cancelled the pass. Shared images stay alive.
            let window = self.state().window.clone();
            let songs = || window.iter().filter_map(|bar| bar.song());
            self.banners
                .take_all_but(|pixmap| songs().any(|song| is_same(&song.banner(), pixmap)));
            self.stagefiles
                .take_all_but(|pixmap| songs().any(|song| is_same(&song.stagefile(), pixmap)));
        }
    }

    /// 別の曲を選んでいれば `false`
    fn load(&self, batch: &Arc<Vec<Arc<Bar>>>, bar: &SongBar, is_banner: bool) -> bool {
        if !Arc::ptr_eq(&self.state().window, batch) {
            return false;
        }
        let loaded = if is_banner {
            bar.banner()
        } else {
            bar.stagefile()
        };
        let song = bar.song();
        let name = if is_banner {
            &song.banner
        } else {
            &song.stagefile
        };
        let Some(path) = song.path().filter(|_| loaded.is_none() && !name.is_empty()) else {
            return true;
        };
        let directory = SongResource::from(std::path::Path::new(path)).parent();
        let image = resource_resolver::resolve_file(&directory, name);
        let image = image.and_then(|image| Ok(image.exists()?.then_some(image)));
        let image = match image {
            Ok(Some(image)) => image,
            Ok(None) => return true,
            Err(error) => {
                log::warn!("選曲画像の読み込み失敗 : {name} : {error}");
                return true;
            }
        };
        let pool = if is_banner {
            &self.banners
        } else {
            &self.stagefiles
        };
        let pixmap = pool.get(&image.cache_key(), || {
            Picture::load(&image).map(|picture| picture.pixmap)
        });
        let mut state = self.state();
        if !Arc::ptr_eq(&state.window, batch) {
            return false;
        }
        if is_banner {
            bar.set_banner(pixmap);
        } else {
            bar.set_stagefile(pixmap);
        }
        state.is_changed = true;
        true
    }
}

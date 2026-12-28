use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use crate::audio::AudioDriver;
use crate::bms::model::BmsModel;
use crate::graphics::{Picture, Pixmap, Texture, TextureRegion};
use crate::play::bga::{BgaProcessor, MovieLoader};
use crate::song::{SongResource, resource_resolver, song_utils};
use crate::{BmsPlayerMode, Config, Mode};

/// 選曲中の画像。同じ画像を選び続けている間は作り直さない
#[derive(Debug, Clone, Default)]
struct SelectedPicture {
    pixmap: Option<Arc<Pixmap>>,
    region: Option<TextureRegion>,
}

impl SelectedPicture {
    fn set(&mut self, pixmap: Option<Arc<Pixmap>>) {
        let is_same = match (&self.pixmap, &pixmap) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => self.region.is_none(),
            _ => false,
        };
        if !is_same {
            self.region = pixmap.clone().map(region);
            self.pixmap = pixmap;
        }
    }
}

fn region(pixmap: Arc<Pixmap>) -> TextureRegion {
    let texture = Texture::new(pixmap);
    let (width, height) = (texture.width(), texture.height());
    TextureRegion::new(texture, 0, 0, width, height)
}

/// BMSの音源、BGAリソースを管理するクラス
pub struct BmsResource {
    audio: Arc<dyn AudioDriver>,
    audio_loaders: VecDeque<JoinHandle<()>>,
    movie_loader: MovieLoader,
    bga: Arc<Mutex<BgaProcessor>>,
    bga_aborted: Arc<AtomicBool>,
    is_bga_on: Arc<AtomicBool>,
    bga_loaders: VecDeque<JoinHandle<()>>,
    /// backbmp
    pub backbmp: Option<TextureRegion>,
    stagefile: SelectedPicture,
    banner: SelectedPicture,
}

impl BmsResource {
    /// 動画を開くもの
    pub fn movie_loader(&self) -> &MovieLoader {
        &self.movie_loader
    }

    pub fn new(audio: Arc<dyn AudioDriver>, bga: BgaProcessor) -> Self {
        Self {
            movie_loader: bga.movie_loader(),
            audio,
            audio_loaders: VecDeque::new(),
            bga_aborted: bga.abort_flag(),
            bga: Arc::new(Mutex::new(bga)),
            is_bga_on: Arc::default(),
            bga_loaders: VecDeque::new(),
            backbmp: None,
            stagefile: SelectedPicture::default(),
            banner: SelectedPicture::default(),
        }
    }

    pub fn audio(&self) -> &Arc<dyn AudioDriver> {
        &self.audio
    }

    /// 読み込み中は待たされる。描画の前に [`media_load_finished`](Self::media_load_finished) を確認する
    pub fn bga(&self) -> MutexGuard<'_, BgaProcessor> {
        self.bga.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_bga_on(&self) -> bool {
        self.is_bga_on.load(Ordering::Relaxed)
    }

    pub fn set_bga_on(&self, is_on: bool) {
        self.is_bga_on.store(is_on, Ordering::Relaxed);
    }

    /// 音源とBGAの読み込みの進み具合(0.0 - 1.0)
    pub fn progress(&self) -> f32 {
        let audio = self.audio.progress();
        if self.is_bga_on() {
            let bga = self.bga.try_lock().map_or(0.0, |bga| bga.progress());
            (bga + audio) / 2.0
        } else {
            audio
        }
    }

    /// 譜面の画像を読み、音源とBGAの読み込みを始める
    pub fn set_bms_file(
        &mut self,
        model: &Arc<BmsModel>,
        chart: &SongResource,
        config: &Config,
        mode: BmsPlayerMode,
    ) {
        let picture = |name: &str| {
            let resource = resource_resolver::resolve_file(&chart.parent(), name)
                .inspect_err(|error| log::warn!("{error}"))
                .ok()?;
            Picture::load(&resource).map(|picture| picture.pixmap)
        };
        self.stagefile = SelectedPicture {
            pixmap: None,
            region: picture(&model.stagefile).map(region),
        };
        self.backbmp = picture(&model.backbmp).map(region);

        self.audio_loaders.retain(|loader| !loader.is_finished());
        self.bga_loaders.retain(|loader| !loader.is_finished());
        // Audio, BGAともキャッシュがあるため、何があっても全リロードする
        if !song_utils::illegal_songs().is_empty() {
            return;
        }
        let plays_automatically = matches!(mode.mode, Mode::Autoplay | Mode::Replay);
        let uses_bga =
            config.bga == Config::BGA_ON || (config.bga == Config::BGA_AUTO && plays_automatically);

        self.bga_aborted.store(true, Ordering::Relaxed);
        let (bga, is_on) = (self.bga.clone(), self.is_bga_on.clone());
        let (bga_model, resource) = (uses_bga.then(|| model.clone()), chart.clone());
        self.bga_loaders.push_back(thread::spawn(move || {
            let mut bga = bga.lock().unwrap_or_else(PoisonError::into_inner);
            bga.set_model(bga_model.as_deref().map(|model| (model, &resource)));
            is_on.store(bga_model.is_some(), Ordering::Relaxed);
        }));

        let (audio, model, directory) = (self.audio.clone(), model.clone(), chart.parent());
        self.audio_loaders.push_back(thread::spawn(move || {
            audio.abort();
            audio.set_model(&model, &directory, 1.0);
        }));
    }

    /// BMSの音源、BGAデータの読み込みが終わっているか
    pub fn media_load_finished(&self) -> bool {
        let loaders = [self.audio_loaders.back(), self.bga_loaders.back()];
        loaders.into_iter().flatten().all(JoinHandle::is_finished)
    }

    pub fn stagefile(&self) -> Option<&TextureRegion> {
        self.stagefile.region.as_ref()
    }

    pub fn set_stagefile(&mut self, pixmap: Option<Arc<Pixmap>>) {
        self.stagefile.set(pixmap);
    }

    pub fn banner(&self) -> Option<&TextureRegion> {
        self.banner.region.as_ref()
    }

    pub fn set_banner(&mut self, pixmap: Option<Arc<Pixmap>>) {
        self.banner.set(pixmap);
    }

    pub fn dispose(&mut self) {
        self.audio.dispose();
        self.bga_aborted.store(true, Ordering::Relaxed);
        self.stagefile = SelectedPicture::default();
        self.backbmp = None;
    }
}

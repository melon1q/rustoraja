use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use super::{Bar, read, write};
use crate::graphics::Pixmap;
use crate::song::SongData;

/// 楽曲バー
#[derive(Debug)]
pub struct SongBar {
    /// 譜面情報などを読み込むと、新しいものに置き換わる
    song: RwLock<Arc<SongData>>,
    images: RwLock<Images>,
}

#[derive(Debug, Clone, Default)]
struct Images {
    banner: Option<Arc<Pixmap>>,
    stagefile: Option<Arc<Pixmap>>,
}

impl SongBar {
    pub fn new(song: impl Into<Arc<SongData>>) -> Self {
        Self {
            song: RwLock::new(song.into()),
            images: RwLock::default(),
        }
    }

    pub fn song(&self) -> Arc<SongData> {
        read(&self.song).clone()
    }

    pub fn update_song(&self, update: impl FnOnce(&mut SongData)) {
        update(Arc::make_mut(&mut write(&self.song)));
    }

    /// 楽曲のファイルがあるか
    pub fn exists_song(&self) -> bool {
        read(&self.song).path().is_some()
    }

    pub fn banner(&self) -> Option<Arc<Pixmap>> {
        read(&self.images).banner.clone()
    }

    pub fn set_banner(&self, banner: Option<Arc<Pixmap>>) {
        write(&self.images).banner = banner;
    }

    pub fn stagefile(&self) -> Option<Arc<Pixmap>> {
        read(&self.images).stagefile.clone()
    }

    pub fn set_stagefile(&self, stagefile: Option<Arc<Pixmap>>) {
        write(&self.images).stagefile = stagefile;
    }
}

/// 楽曲データをバーに変換する。同じ譜面は最初のものだけを使い、順序は逆になる
pub fn song_bars(songs: Vec<SongData>) -> Vec<Arc<Bar>> {
    let mut hashes = HashSet::new();
    let mut songs: Vec<_> = songs
        .into_iter()
        .filter(|song| hashes.insert(song.sha256().to_owned()))
        .collect();
    songs.reverse();
    songs
        .into_iter()
        .map(|song| SongBar::new(song).into())
        .collect()
}

fn matches(song: &SongData, element: &SongData) -> bool {
    (!element.md5.is_empty() && element.md5 == song.md5)
        || (!element.sha256().is_empty() && element.sha256() == song.sha256())
}

/// `elements` の順にバーを並べる。`songs` にないものは、ファイルのないバーになる
pub fn song_bars_of(mut songs: Vec<SongData>, elements: &[SongData]) -> Vec<Arc<Bar>> {
    let bars = elements.iter().map(|element| {
        let song = songs.iter_mut().find(|song| matches(song, element));
        let song = match song {
            Some(song) => {
                song.merge(element);
                song.clone()
            }
            None => {
                let mut element = element.clone();
                element.paths.clear();
                element
            }
        };
        SongBar::new(song).into()
    });
    bars.collect()
}

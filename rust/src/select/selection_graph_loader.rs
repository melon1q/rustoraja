use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use super::bar::Bar;
use crate::player_resource::ResourceEnvironment;
use crate::song::{SelectionGraph, SongData, SongInformation};
use crate::{MainContext, PlayerResource};

/// 選択中の曲のノーツグラフを読む。The currently selected song alone borrows the decoded graph.
pub struct SelectionGraphLoader {
    bar: Arc<Bar>,
    is_cancelled: Arc<AtomicBool>,
    loaded: Option<Receiver<SelectionGraph>>,
}

impl SelectionGraphLoader {
    /// 曲のないバーなら `None`
    pub fn start(bar: Arc<Bar>, main: &MainContext) -> Option<Self> {
        let path = PathBuf::from(bar.song()?.song().path()?);
        let is_cancelled = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let flag = is_cancelled.clone();
        let (config, player) = (main.config.clone(), main.player.clone());
        let library = main.library.clone();
        thread::spawn(move || {
            let is_cancelled = || flag.load(Ordering::Relaxed);
            if is_cancelled() {
                return;
            }
            let environment = ResourceEnvironment {
                config: &config,
                player: &player,
                library: &library,
            };
            let model = PlayerResource::load_model(environment, &path, player.lnmode);
            let Some(model) = model.filter(|_| !is_cancelled()) else {
                return;
            };
            let information = SongInformation::new(&model).ok();
            let model = Arc::new(model);
            // 別の曲を選んでいれば届かない
            let _ = sender.send(SelectionGraph { model, information });
        });
        Some(Self {
            bar,
            is_cancelled,
            loaded: Some(receiver),
        })
    }

    pub fn is_for(&self, bar: Option<&Arc<Bar>>) -> bool {
        bar.is_some_and(|bar| Arc::ptr_eq(bar, &self.bar))
    }

    /// 読み終わっていれば、曲に反映する
    pub fn update(&mut self) {
        let Some(loaded) = &self.loaded else { return };
        match loaded.try_recv() {
            Ok(graph) => {
                self.set_graph(Some(graph));
                self.loaded = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.loaded = None,
        }
    }

    fn set_graph(&self, graph: Option<SelectionGraph>) {
        if let Some(song) = self.bar.song() {
            song.update_song(|song: &mut SongData| song.selection_graph = graph);
        }
    }
}

impl Drop for SelectionGraphLoader {
    fn drop(&mut self) {
        self.is_cancelled.store(true, Ordering::Relaxed);
        if self.loaded.is_none() {
            self.set_graph(None);
        }
    }
}

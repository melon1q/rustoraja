//! The select music and the previews of songs, with a driver that only tracks what is playing.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use beatoraja::Config;
use beatoraja::config::SongPreview;
use beatoraja::select::{PreviewMusicProcessor, SelectionPreview};
use beatoraja::song::SongData;

use crate::tracked_audio::{TrackedAudio, wait};
use crate::zip::write_zip;

fn song(chart: &Path, preview: &str) -> Arc<SongData> {
    let mut song = SongData::default();
    song.set_path(chart.display().to_string());
    song.preview = preview.into();
    Arc::new(song)
}

struct Fixture {
    audio: Arc<TrackedAudio>,
    preview: PreviewMusicProcessor,
    config: Config,
    root: tempfile::TempDir,
}

impl Fixture {
    fn new(files: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        for file in files {
            let file = root.path().join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        let audio = Arc::new(TrackedAudio::default());
        Self {
            preview: PreviewMusicProcessor::new(audio.clone()).unwrap(),
            audio,
            config: Config::default(),
            root,
        }
    }

    fn enter(&mut self) {
        let music = Some(Path::new("bgm/select.wav"));
        self.preview.enter(&self.config, music);
    }

    fn select(&mut self, chart: &str, name: &str) {
        let song = song(&self.root.path().join(chart), name);
        self.preview.selection_changed(&self.config, Some(&song));
    }
}

#[test]
fn leaving_stops_the_select_music_and_the_preview() {
    let mut it = Fixture::new(&["a/exact.wav"]);
    it.preview.leave();
    it.select("a/a.bms", "exact.wav");
    for has_song in [true, true, false] {
        it.enter();
        if has_song {
            it.select("a/a.bms", "exact.wav");
            it.audio.wait_for(&["exact.wav", "select.wav"]);
            assert_eq!(it.audio.volume("select.wav"), 0.0);
        } else {
            it.audio.wait_for(&["select.wav"]);
        }
        it.preview.leave();
        it.audio.wait_for(&[]);
    }
    // Coming back at once keeps a single select music.
    for _ in 0..20 {
        it.enter();
        it.preview.leave();
    }
    it.enter();
    std::thread::sleep(Duration::from_millis(100));
    it.audio.wait_for(&["select.wav"]);
    let Fixture { audio, preview, .. } = it;
    drop(preview);
    audio.wait_for(&[]);
}

#[test]
fn charts_of_one_folder_share_a_preview() {
    let files = ["set/exact.wav", "set/exact.ogg", "set/wav/preview.wav"];
    for mode in [SongPreview::Loop, SongPreview::Once] {
        let mut it = Fixture::new(&files);
        it.config.song_preview = mode;
        it.enter();
        it.select("set/a.bms", "exact.wav");
        it.audio.wait_for_calls(&["play exact.wav"]);
        let is_looped = it.audio.is_looped.load(Ordering::SeqCst);
        assert_eq!(is_looped, mode == SongPreview::Loop);
        for chart in ["set/b.bms", "set/a.bms", "set/c.bms"] {
            it.select(chart, "exact.wav");
            std::thread::sleep(Duration::from_millis(500));
            assert!(it.audio.take_calls().is_empty(), "{chart} continues");
        }
        if mode == SongPreview::Once {
            it.audio.playing.lock().unwrap().remove("exact.wav");
            it.audio.wait_for_calls(&["stop exact.wav"]);
            assert_eq!(
                it.audio.volume("select.wav"),
                it.config.audio.systemvolume,
                "back to the select music"
            );
            it.select("set/a.bms", "exact.wav");
            std::thread::sleep(Duration::from_millis(600));
            assert!(it.audio.take_calls().is_empty(), "it does not restart");
        }
        it.select("set/other.bms", "exact.ogg");
        match mode {
            SongPreview::Once => it.audio.wait_for_calls(&["play exact.ogg"]),
            _ => it
                .audio
                .wait_for_calls(&["stop exact.wav", "play exact.ogg"]),
        }
        it.select("set/none.bms", "");
        std::thread::sleep(Duration::from_millis(500));
        assert!(it.audio.take_calls().is_empty(), "no preview keeps it");
        it.select("set/wav/d.bms", "preview.wav");
        it.audio
            .wait_for_calls(&["stop exact.ogg", "play preview.wav"]);
        it.select("set/a.bms", "exact.wav");
        it.audio
            .wait_for_calls(&["stop preview.wav", "play exact.wav"]);
    }
}

#[test]
fn only_the_last_selection_is_played() {
    let mut it = Fixture::new(&["a/a.wav", "b/b.wav", "c/c.wav"]);
    it.enter();
    for name in ["a", "b", "c"] {
        it.select(&format!("{name}/x.bms"), &format!("{name}.wav"));
        std::thread::sleep(Duration::from_millis(100));
    }
    it.audio.wait_for_calls(&["play c.wav"]);
    // The volume follows the settings, although the selection stays.
    it.config.audio.systemvolume = 0.25;
    it.select("c/x.bms", "c.wav");
    wait("the volume", || it.audio.volume("c.wav") == 0.25);
    assert_eq!(it.audio.volume("select.wav"), 0.0);
    // A folder ends the preview.
    it.preview.selection_changed(&it.config, None);
    it.audio.wait_for_calls(&["stop c.wav"]);
    wait("the select music", || it.audio.volume("select.wav") == 0.25);
    it.config.song_preview = SongPreview::None;
    it.select("a/x.bms", "a.wav");
    std::thread::sleep(Duration::from_millis(500));
    assert!(it.audio.take_calls().is_empty());
}

#[test]
fn previews_are_found_in_folders_and_archives() {
    let names = [
        "set/ogg/preview.ogg",
        "set/order/preview.flac",
        "set/order/preview.ogg",
        "set/sounds.v1/preview space.ogg",
    ];
    let mut it = Fixture::new(&names);
    let zip = it.root.path().join("song.zip");
    let entries: Vec<_> = names.into_iter().chain(["set/chart.bms"]).collect();
    let entries: Vec<_> = entries.iter().map(|&name| (name, &b""[..])).collect();
    write_zip(&zip, &entries);
    let archived = beatoraja::song::archive::virtual_path(&zip, "set/chart.bms", None).unwrap();
    let local = it.root.path().join("set/chart.bms");
    it.enter();
    for chart in [local, archived] {
        for (requested, expected) in [
            ("ogg/preview.wav", "preview.ogg"),
            ("order/preview.wav", "preview.flac"),
            ("sounds.v1/preview space.wav", "preview space.ogg"),
        ] {
            let song = song(&chart, requested);
            it.preview.selection_changed(&it.config, Some(&song));
            it.audio.wait_for_calls(&[&format!("play {expected}")]);
            it.preview.selection_changed(&it.config, None);
            it.audio.wait_for_calls(&[&format!("stop {expected}")]);
        }
        let song = song(&chart, "missing.wav");
        it.preview.selection_changed(&it.config, Some(&song));
        std::thread::sleep(Duration::from_millis(500));
        assert!(it.audio.take_calls().is_empty(), "{}", chart.display());
    }
}

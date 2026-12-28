//! The select music and the previews of songs, with a driver that only tracks what is playing.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use beatoraja::Config;
use beatoraja::audio::{AudioBus, AudioDriver, KeySound, SoundFile};
use beatoraja::bms::model::BmsModel;
use beatoraja::config::SongPreview;
use beatoraja::select::{PreviewMusicProcessor, SelectionPreview};
use beatoraja::song::{SongData, SongResource};

use crate::world::wait;

/// How often every file is playing and its volume.
#[derive(Default)]
pub struct TrackedAudio {
    playing: Mutex<BTreeMap<String, (usize, f32)>>,
    calls: Mutex<Vec<String>>,
    is_looped: AtomicBool,
}

fn name(file: &SoundFile) -> String {
    match file {
        SoundFile::Path(path) => Path::new(path).file_name().unwrap().display().to_string(),
        SoundFile::Resource(resource) => resource.name(),
    }
}

impl TrackedAudio {
    pub fn playing(&self) -> Vec<(String, usize)> {
        let playing = self.playing.lock().unwrap();
        let playing = playing.iter();
        playing.map(|(name, it)| (name.clone(), it.0)).collect()
    }

    pub fn wait_for(&self, expected: &[&str]) {
        wait(&format!("{expected:?}"), || {
            let playing = self.playing();
            playing.iter().map(|(name, _)| name).eq(expected)
        });
        assert!(self.playing().iter().all(|(_, count)| *count == 1));
    }

    fn volume(&self, name: &str) -> f32 {
        self.playing.lock().unwrap()[name].1
    }

    /// The previews started and stopped since the last call.
    fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn wait_for_calls(&self, expected: &[&str]) {
        let mut calls = Vec::new();
        wait(&format!("{expected:?}"), || {
            calls.extend(self.take_calls());
            calls.len() >= expected.len()
        });
        assert_eq!(calls, expected);
    }
}

impl AudioDriver for TrackedAudio {
    fn play_file(&self, file: &SoundFile, volume: f32, is_looped: bool) {
        let name = name(file);
        if name != "select.wav" {
            self.calls.lock().unwrap().push(format!("play {name}"));
            self.is_looped.store(is_looped, Ordering::SeqCst);
        }
        let mut playing = self.playing.lock().unwrap();
        let entry = playing.entry(name).or_default();
        *entry = (entry.0 + 1, volume);
    }
    fn set_file_volume(&self, file: &SoundFile, volume: f32) {
        if let Some(entry) = self.playing.lock().unwrap().get_mut(&name(file)) {
            entry.1 = volume;
        }
    }
    fn is_file_playing(&self, file: &SoundFile) -> bool {
        self.playing.lock().unwrap().contains_key(&name(file))
    }
    fn stop_file(&self, file: &SoundFile) {
        let name = name(file);
        if name != "select.wav" {
            self.calls.lock().unwrap().push(format!("stop {name}"));
        }
        self.playing.lock().unwrap().remove(&name);
    }
    fn dispose_file(&self, _: &SoundFile) {}
    fn set_model(&self, _: &BmsModel, _: &SongResource, _: f32) {}
    fn set_additional_key_sound(&self, _: usize, _: bool, _: Option<&str>) {}
    fn abort(&self) {}
    fn progress(&self) -> f32 {
        1.0
    }
    fn play_sound(&self, _: KeySound, _: f32, _: i32, _: AudioBus) {}
    fn play_judge(&self, _: usize, _: bool) {}
    fn stop_sound(&self, _: KeySound) {}
    fn stop_all(&self) {}
    fn set_sound_volume(&self, _: KeySound, _: f32) {}
    fn set_global_pitch(&self, _: f32) {}
    fn global_pitch(&self) -> f32 {
        1.0
    }
    fn dispose_old(&self) {}
    fn dispose(&self) {}
}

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

/// A zip file without compression.
fn write_zip(path: &Path, names: &[&str]) {
    let (mut files, mut directory) = (Vec::new(), Vec::new());
    for name in names {
        let offset = files.len() as u32;
        // Version, flags, method, time, date, CRC, sizes and the lengths of the name and the rest
        let mut entry = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0];
        entry.extend([0; 12]);
        entry.extend((name.len() as u16).to_le_bytes());
        entry.extend([0, 0]);
        files.extend(b"PK\x03\x04");
        files.extend(&entry);
        files.extend(name.as_bytes());
        directory.extend(b"PK\x01\x02\x14\x00");
        directory.extend(&entry);
        directory.extend([0; 10]);
        directory.extend(offset.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let count = (names.len() as u16).to_le_bytes();
    let mut file = fs::File::create(path).unwrap();
    file.write_all(&files).unwrap();
    file.write_all(&directory).unwrap();
    file.write_all(b"PK\x05\x06\0\0\0\0").unwrap();
    file.write_all(&[count, count].concat()).unwrap();
    let sizes = [directory.len() as u32, files.len() as u32];
    file.write_all(&sizes.map(u32::to_le_bytes).concat())
        .unwrap();
    file.write_all(&[0, 0]).unwrap();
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

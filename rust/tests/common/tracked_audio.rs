//! An audio driver that only tracks what is playing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use beatoraja::audio::{AudioBus, AudioDriver, KeySound, SoundFile};
use beatoraja::bms::model::BmsModel;
use beatoraja::song::SongResource;

pub fn wait(description: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20), "{description}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// How often every file is playing and its volume.
#[derive(Default)]
pub struct TrackedAudio {
    pub playing: Mutex<BTreeMap<String, (usize, f32)>>,
    calls: Mutex<Vec<String>>,
    /// The previews that were started, with their paths
    pub files: Mutex<Vec<PathBuf>>,
    pub is_looped: AtomicBool,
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

    pub fn volume(&self, name: &str) -> f32 {
        self.playing.lock().unwrap()[name].1
    }

    /// The previews started and stopped since the last call.
    pub fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    pub fn wait_for_calls(&self, expected: &[&str]) {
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
            if let SoundFile::Resource(resource) = file {
                let path = resource.local_path().unwrap_or(Path::new(""));
                self.files.lock().unwrap().push(path.to_owned());
            }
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

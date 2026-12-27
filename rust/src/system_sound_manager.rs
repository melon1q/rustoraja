use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::audio::{self, AudioDriver, SoundFile};
use crate::java_path;
use crate::java_random::JavaRandom;
use crate::preview::preview_guard;

/// システムサウンドの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundType {
    Scratch,
    FolderOpen,
    FolderClose,
    OptionChange,
    OptionOpen,
    OptionClose,
    PlayReady,
    PlayStop,
    ResultClear,
    ResultFail,
    ResultClose,
    CourseClear,
    CourseFail,
    CourseClose,
    GuidesePg,
    GuideseGr,
    GuideseGd,
    GuideseBd,
    GuidesePr,
    GuideseMs,
    Select,
    Decide,
}

impl SoundType {
    pub const ALL: [Self; 22] = [
        Self::Scratch,
        Self::FolderOpen,
        Self::FolderClose,
        Self::OptionChange,
        Self::OptionOpen,
        Self::OptionClose,
        Self::PlayReady,
        Self::PlayStop,
        Self::ResultClear,
        Self::ResultFail,
        Self::ResultClose,
        Self::CourseClear,
        Self::CourseFail,
        Self::CourseClose,
        Self::GuidesePg,
        Self::GuideseGr,
        Self::GuideseGd,
        Self::GuideseBd,
        Self::GuidesePr,
        Self::GuideseMs,
        Self::Select,
        Self::Decide,
    ];

    /// BGMのセットにある音か
    pub const fn is_bgm(self) -> bool {
        matches!(self, Self::Select | Self::Decide)
    }

    /// セットの中のファイル名
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Scratch => "scratch.wav",
            Self::FolderOpen => "f-open.wav",
            Self::FolderClose => "f-close.wav",
            Self::OptionChange => "o-change.wav",
            Self::OptionOpen => "o-open.wav",
            Self::OptionClose => "o-close.wav",
            Self::PlayReady => "playready.wav",
            Self::PlayStop => "playstop.wav",
            Self::ResultClear => "clear.wav",
            Self::ResultFail => "fail.wav",
            Self::ResultClose => "resultclose.wav",
            Self::CourseClear => "course_clear.wav",
            Self::CourseFail => "course_fail.wav",
            Self::CourseClose => "course_close.wav",
            Self::GuidesePg => "guide-pg.wav",
            Self::GuideseGr => "guide-gr.wav",
            Self::GuideseGd => "guide-gd.wav",
            Self::GuideseBd => "guide-bd.wav",
            Self::GuidesePr => "guide-pr.wav",
            Self::GuideseMs => "guide-ms.wav",
            Self::Select => "select.wav",
            Self::Decide => "decide.wav",
        }
    }
}

/// 検出した音のセットから一つを選んで使う
#[derive(Debug, Default)]
struct SoundSets {
    directories: Vec<PathBuf>,
    current: Option<PathBuf>,
}

impl SoundSets {
    /// `name` のあるフォルダを、下のフォルダも含めて全て探す
    fn scan(directory: &str, name: &str) -> Self {
        let mut directories = Vec::new();
        if !directory.is_empty() {
            let directory = java_path::absolute(Path::new(directory));
            scan(&directory, &mut directories, name);
        }
        Self {
            directories,
            current: None,
        }
    }

    fn shuffle(&mut self, random: &mut JavaRandom) {
        if !self.directories.is_empty() {
            let index = (random.next_double() * self.directories.len() as f64) as usize;
            self.current = Some(self.directories[index].clone());
        }
    }
}

fn scan(directory: &Path, found: &mut Vec<PathBuf>, name: &str) {
    let is_directory = |path: &Path| fs::symlink_metadata(path).is_ok_and(|data| data.is_dir());
    if !is_directory(directory) {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        scan(&entry.path(), found, name);
    }
    if !audio::paths(&directory.join(name)).is_empty() {
        found.push(directory.into());
    }
}

/// システムサウンド管理用クラス
#[derive(Debug, Default)]
pub struct SystemSoundManager {
    bgms: SoundSets,
    sounds: SoundSets,
    files: HashMap<SoundType, PathBuf>,
}

impl SystemSoundManager {
    pub fn new(bgm_path: &str, sound_path: &str) -> Self {
        let bgms = SoundSets::scan(bgm_path, "select.wav");
        let sounds = SoundSets::scan(sound_path, "clear.wav");
        log::info!(
            "検出されたBGM Set : {} Sound Set : {}",
            bgms.directories.len(),
            sounds.directories.len()
        );
        Self {
            bgms,
            sounds,
            files: HashMap::new(),
        }
    }

    pub fn bgm_directory(&self) -> Option<&Path> {
        self.bgms.current.as_deref()
    }

    pub fn sound_directory(&self) -> Option<&Path> {
        self.sounds.current.as_deref()
    }

    /// 使うセットを選び直す
    pub fn shuffle(&mut self, random: &mut JavaRandom, audio: &dyn AudioDriver) {
        self.bgms.shuffle(random);
        self.sounds.shuffle(random);
        log::info!(
            "BGM Set : {:?} Sound Set : {:?}",
            self.bgms.current,
            self.sounds.current
        );
        for sound in SoundType::ALL {
            let Some(path) = self.sound_paths(sound).into_iter().next() else {
                continue;
            };
            let old = self.files.insert(sound, path);
            if let Some(old) = old.filter(|old| *old != self.files[&sound]) {
                audio.dispose_file(&SoundFile::from(old.as_path()));
            }
        }
    }

    /// 音の候補のパス。セットに無い音はデフォルトの音を使う
    pub fn sound_paths(&self, sound: SoundType) -> Vec<PathBuf> {
        let sets = if sound.is_bgm() {
            &self.bgms
        } else {
            &self.sounds
        };
        let directories = [sets.current.as_deref(), Some(Path::new("defaultsound"))];
        let paths = directories.into_iter().flatten();
        paths
            .flat_map(|directory| audio::paths(&directory.join(sound.file_name())))
            .collect()
    }

    pub fn sound(&self, sound: SoundType) -> Option<&Path> {
        self.files.get(&sound).map(PathBuf::as_path)
    }

    pub fn play(&self, audio: &dyn AudioDriver, sound: SoundType, volume: f32, is_looped: bool) {
        if preview_guard::blocks("system sound") {
            return;
        }
        if let Some(path) = self.sound(sound) {
            audio.play_file(&SoundFile::from(path), volume, is_looped);
        }
    }

    pub fn stop(&self, audio: &dyn AudioDriver, sound: SoundType) {
        if preview_guard::blocks("system sound") {
            return;
        }
        if let Some(path) = self.sound(sound) {
            audio.stop_file(&SoundFile::from(path));
        }
    }
}

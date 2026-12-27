use std::path::{Path, PathBuf};

use super::{AudioBus, EffectSettings, EqualizerSettings};
use crate::bms::model::{BmsModel, Note, NoteId, Notes};
use crate::song::resource_resolver::{Lookup, sound_candidates};
use crate::song::{DirectoryLookup, SongResource};

/// 効果音の音源ファイル
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundFile {
    /// 指定されたパス。別の拡張子のファイルでもよい
    Path(String),
    Resource(SongResource),
}

impl From<&std::path::Path> for SoundFile {
    fn from(path: &std::path::Path) -> Self {
        Self::Path(path.to_string_lossy().into_owned())
    }
}

impl From<&str> for SoundFile {
    fn from(path: &str) -> Self {
        Self::Path(path.into())
    }
}

impl From<SongResource> for SoundFile {
    fn from(resource: SongResource) -> Self {
        Self::Resource(resource)
    }
}

/// キー音。音源の番号と切り出す範囲(us)。範囲が両方0なら音源全体
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeySound {
    pub wav: i32,
    pub start: i64,
    pub duration: i64,
}

impl From<&Note> for KeySound {
    fn from(note: &Note) -> Self {
        Self {
            wav: note.wav,
            start: note.micro_start_time,
            duration: note.micro_duration,
        }
    }
}

impl KeySound {
    /// ノートの音と、重ねたノートの音
    pub fn of(notes: &Notes, note: NoteId) -> impl Iterator<Item = Self> {
        let layered = notes[note].layered_notes.iter().map(|&id| &notes[id]);
        std::iter::once(&notes[note]).chain(layered).map(Self::from)
    }
}

/// 各種音源再生インターフェイス
pub trait AudioDriver: Send + Sync {
    /// 指定した音源を鳴らす
    fn play_file(&self, file: &SoundFile, volume: f32, is_looped: bool);

    /// 指定した音源のボリュームを設定する。再生中も可能
    fn set_file_volume(&self, file: &SoundFile, volume: f32);

    /// 指定した音源が鳴っているか
    fn is_file_playing(&self, file: &SoundFile) -> bool;

    /// 指定した音源が鳴っている場合は止める
    fn stop_file(&self, file: &SoundFile);

    /// 指定した音源を開放する
    fn dispose_file(&self, file: &SoundFile);

    /// BMSの音源データを読み込む。`directory` はBMS格納ディレクトリ、`stretch_rate` は
    /// タイムストレッチ倍率(0.5 - 2.0, 1.0で無効)
    fn set_model(&self, model: &BmsModel, directory: &SongResource, stretch_rate: f32);

    /// 判定に対応した追加キー音を定義する。`None` の場合は定義しない
    fn set_additional_key_sound(&self, judge: usize, is_fast: bool, path: Option<&str>);

    /// BMSの音源データ読み込みを中止する
    fn abort(&self);

    /// 音源の読み込み状況(0.0 - 1.0)
    fn progress(&self) -> f32;

    /// 指定した音を、指定したバスに送って鳴らす。`pitch` はピッチ変化(-12 - 12)
    fn play_sound(&self, sound: KeySound, volume: f32, pitch: i32, bus: AudioBus);

    /// 指定したノートの音を鳴らす
    fn play_note(&self, notes: &Notes, note: NoteId, volume: f32, pitch: i32) {
        for sound in KeySound::of(notes, note) {
            self.play_sound(sound, volume, pitch, AudioBus::Key);
        }
    }

    /// 判定に対応した追加キー音を鳴らす
    fn play_judge(&self, judge: usize, is_fast: bool);

    /// 指定した音を止める
    fn stop_sound(&self, sound: KeySound);

    /// 指定したノートの音を止める
    fn stop_note(&self, notes: &Notes, note: NoteId) {
        KeySound::of(notes, note).for_each(|sound| self.stop_sound(sound));
    }

    /// 再生されているキー音を全て止める
    fn stop_all(&self);

    /// 指定した音のボリュームを設定する
    fn set_sound_volume(&self, sound: KeySound, volume: f32);

    /// 指定したノートの音のボリュームを設定する
    fn set_note_volume(&self, notes: &Notes, note: NoteId, volume: f32) {
        KeySound::of(notes, note).for_each(|sound| self.set_sound_volume(sound, volume));
    }

    /// 全体のピッチを変更する(0.5 - 2.0)。可能な場合は再生中の音のピッチも変更する
    fn set_global_pitch(&self, pitch: f32);

    /// 全体のピッチを取得する(0.5 - 2.0)
    fn global_pitch(&self) -> f32;

    /// 古い音源リソースを開放する
    fn dispose_old(&self);

    /// 全ての音源を開放し、再生を終える
    fn dispose(&self);

    /// MASTERイコライザーに対応しているか。ソフトウェアミキサーを持つドライバのみ対応する
    fn is_equalizer_supported(&self) -> bool {
        false
    }

    /// MASTERイコライザーの設定を反映する。再生中も可能。非対応ドライバでは何もしない
    fn set_equalizer(&self, _settings: EqualizerSettings) {}

    /// 現在のMASTERイコライザー設定
    fn equalizer(&self) -> EqualizerSettings {
        EqualizerSettings::FLAT
    }

    /// FX(LR2 の FX#0 - FX#2)に対応しているか。ソフトウェアミキサーを持つドライバのみ対応する
    fn is_effect_supported(&self) -> bool {
        false
    }

    /// FXの設定を反映する。再生中も可能。非対応ドライバでは何もしない
    fn set_effects(&self, _settings: EffectSettings) {}

    /// 現在のFX設定
    fn effects(&self) -> EffectSettings {
        EffectSettings::NONE
    }
}

/// 指定されたパスから対応している音源ファイルのパスを全て取得する
pub fn paths(path: &Path) -> Vec<PathBuf> {
    let Some(name) = path.file_name() else {
        return Vec::new();
    };
    let folder = path.parent().unwrap_or(Path::new(""));
    let lookup = DirectoryLookup::new(SongResource::local(folder));
    let mut result = Vec::new();
    for candidate in sound_candidates(&name.to_string_lossy()) {
        if !result.is_empty() {
            let alternate = folder.join(candidate);
            if alternate.exists() {
                result.push(alternate);
            }
        } else if let Ok(Some(found)) = lookup.find(&candidate) {
            result.push(folder.join(found));
        }
        // After an error, try the remaining extensions.
    }
    result
}

/// Finds existing audio resources, including the conventional same-name extension fallback used by
/// BMS #WAV definitions.
pub fn resources(resource: &SongResource) -> Vec<SongResource> {
    let name = resource.name();
    let mut result = Vec::new();
    for candidate in sound_candidates(&name) {
        let found = if candidate == name {
            Ok(resource.clone())
        } else {
            resource.parent().resolve(&candidate)
        };
        match found.and_then(|found| Ok(found.exists()?.then_some(found))) {
            Ok(found) => result.extend(found),
            Err(_) => break,
        }
    }
    if result.is_empty() {
        result.push(resource.clone());
    }
    result
}

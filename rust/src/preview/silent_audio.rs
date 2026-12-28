use crate::audio::{AudioBus, AudioDriver, KeySound, SoundFile};
use crate::bms::model::BmsModel;
use crate::song::SongResource;

/// 何も鳴らさないオーディオ。デモ画面の音の出力先にする
pub struct SilentAudio;

impl AudioDriver for SilentAudio {
    fn play_file(&self, _: &SoundFile, _: f32, _: bool) {}

    fn set_file_volume(&self, _: &SoundFile, _: f32) {}

    fn is_file_playing(&self, _: &SoundFile) -> bool {
        false
    }

    fn stop_file(&self, _: &SoundFile) {}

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

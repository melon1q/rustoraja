//! オーディオ

mod audio_bus;
pub mod audio_diagnostics;
mod audio_driver;
pub mod audio_effect;
mod audio_mixer;
pub mod effect_control;
pub mod effect_parameters;
mod effect_settings;
mod effect_slot;
mod effect_target;
mod effect_type;
mod equalizer;
pub mod equalizer_control;
mod equalizer_settings;
mod flac_decoder;
mod key_sound_driver;
mod mp3_decoder;
mod ogg_decoder;
mod output_limiter;
mod pcm;
pub mod pcm_loader;
mod software_mixer;
#[cfg(test)]
mod test_signal;
pub mod time_stretch_processor;
pub(crate) mod wav_reader;

pub use audio_bus::AudioBus;
pub use audio_driver::{AudioDriver, KeySound, SoundFile, paths, resources};
pub use audio_mixer::{AudioMixer, Playback};
pub use effect_settings::EffectSettings;
pub use effect_slot::EffectSlot;
pub use effect_target::EffectTarget;
pub use effect_type::EffectType;
pub use equalizer::{Equalizer, EqualizerSettingsHandle};
pub use equalizer_settings::EqualizerSettings;
pub use key_sound_driver::{KeySoundDriver, SoundPlayer};
pub use output_limiter::OutputLimiter;
pub use pcm::{Pcm, Samples};
pub use pcm_loader::PcmFormat;
pub use software_mixer::{AudioDevice, SoftwareMixer};

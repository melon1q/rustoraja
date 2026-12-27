use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use log::{info, warn};

use super::audio_diagnostics::{AudioDiagnostics, WriteOutcome};
use super::audio_mixer::Playback;
use super::key_sound_driver::SoundPlayer;
use super::pcm_loader::PcmFormat;
use super::{AudioBus, AudioMixer, KeySoundDriver, Pcm, time_stretch_processor};
use crate::song::SongResource;
use crate::{AudioConfig, Config};

/// 16bitのサンプルを受け取るオーディオデバイス
pub trait AudioDevice: Send {
    fn is_mono(&self) -> bool;

    /// The frames the device buffers
    fn latency(&self) -> usize;

    /// インターリーブされたサンプルを書き込む。書き込めるようになるまで待つ
    fn write_samples(&mut self, samples: &[i16]) -> io::Result<()>;
}

/// ミキサースレッドと共有する状態
struct Shared {
    mixer: AudioMixer,
    global_pitch: AtomicU32,
    is_stopped: AtomicBool,
}

/// オーディオデバイスに書き込むソフトウェアミキサーによる再生
pub struct SoftwareMixer {
    shared: Arc<Shared>,
    format: PcmFormat,
    /// The mixer thread. It drops the device when it ends, never during a write.
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SoftwareMixer {
    /// `open` はサンプリングレートを受け取ってデバイスを開く
    pub fn new<D: AudioDevice + 'static>(
        config: &AudioConfig,
        open: impl FnOnce(i32) -> io::Result<D>,
    ) -> io::Result<Self> {
        let sample_rate = match config.sample_rate {
            rate if rate > 0 => rate,
            _ => 44100,
        };
        let device = open(sample_rate)?;
        let channels = if device.is_mono() { 1 } else { 2 };
        let frames = usize::try_from(config.device_buffer_size)
            .unwrap_or(0)
            .max(1024);
        let sources = usize::try_from(config.device_simultaneous_sources).unwrap_or(0);
        let mixer = AudioMixer::new(sources, channels);
        mixer.set_master_equalizer(config.equalizer_settings());
        mixer.set_effects(config.effect_settings());
        info!(
            "Audio device opened : sampleRate={sample_rate}, channels={channels}, \
             framesPerBuffer={frames}, simultaneousSources={sources}, latency={}",
            device.latency()
        );
        let diagnostics = AudioDiagnostics::create_if_enabled(
            "SoftwareMixer",
            config,
            sample_rate,
            channels,
            frames,
        );
        let shared = Arc::new(Shared {
            mixer,
            global_pitch: AtomicU32::new(1.0f32.to_bits()),
            is_stopped: AtomicBool::new(false),
        });
        let thread = thread::Builder::new().name("Audio mixer".into()).spawn({
            let shared = shared.clone();
            move || shared.run(device, sample_rate as u32, channels, frames, diagnostics)
        })?;
        Ok(Self {
            shared,
            format: PcmFormat {
                channels: channels as i32,
                sample_rate,
            },
            thread: Mutex::new(Some(thread)),
        })
    }

    /// 譜面と効果音の音源を管理するドライバにする
    pub fn into_driver(self, config: &Config) -> KeySoundDriver<Self> {
        KeySoundDriver::new(self, config.song_resource_gen)
    }

    fn put(&self, sound: &Arc<Pcm>, playback: Playback) -> Option<i64> {
        if self.shared.is_stopped.load(Ordering::Relaxed) {
            return None;
        }
        let sound = sound.clone().to_format(self.format);
        self.shared.mixer.put(sound, playback)
    }
}

impl Shared {
    fn global_pitch(&self) -> f32 {
        f32::from_bits(self.global_pitch.load(Ordering::Relaxed))
    }

    fn run(
        &self,
        mut device: impl AudioDevice,
        sample_rate: u32,
        channels: usize,
        frames: usize,
        diagnostics: Option<AudioDiagnostics>,
    ) {
        let mut mixed = vec![0.0f32; frames * channels];
        let mut buffer = vec![0i16; mixed.len()];
        let origin = Instant::now();
        let nanos = || origin.elapsed().as_nanos() as i64;
        while !self.is_stopped.load(Ordering::Relaxed) {
            let started = nanos();
            let pitch = self.global_pitch();
            self.mixer.mix(&mut mixed, pitch, Some(sample_rate));
            for (output, &sample) in buffer.iter_mut().zip(&mixed) {
                *output = to_short(sample);
            }
            if self.is_stopped.load(Ordering::Relaxed) {
                break;
            }
            let write_started = nanos();
            let result = device.write_samples(&buffer);
            if let Some(diagnostics) = &diagnostics {
                let outcome = match result {
                    Ok(()) => WriteOutcome::Returned,
                    Err(_) => WriteOutcome::Failed,
                };
                diagnostics.stream([started, write_started, nanos()], frames, outcome, pitch);
            }
            if let Err(e) = result {
                if !self.is_stopped.load(Ordering::Relaxed) {
                    warn!("Writing to the audio device failed; stopping the mixer : {e}");
                }
                break;
            }
        }
        self.is_stopped.store(true, Ordering::Relaxed);
        self.mixer.close();
    }
}

fn to_short(value: f32) -> i16 {
    if value > 1.0 {
        i16::MAX
    } else if value < -1.0 {
        i16::MIN
    } else {
        (value * f32::from(i16::MAX)) as i16
    }
}

impl SoundPlayer for SoftwareMixer {
    type Sound = Arc<Pcm>;

    fn load_path(&self, path: &Path) -> Option<Arc<Pcm>> {
        Pcm::load_path(path, self.format).map(Arc::new)
    }

    fn load(&self, resource: &SongResource) -> Option<Arc<Pcm>> {
        Pcm::load(resource, self.format).map(Arc::new)
    }

    fn create(&self, pcm: Pcm) -> Option<Arc<Pcm>> {
        Some(Arc::new(pcm).to_format(self.format))
    }

    fn stretch(&self, sound: Arc<Pcm>, rate: f32) -> Arc<Pcm> {
        time_stretch_processor::stretch(&sound, rate)
    }

    fn format(&self) -> PcmFormat {
        self.format
    }

    fn play(&self, sound: &Arc<Pcm>, channel: i32, volume: f32, pitch: f32, bus: AudioBus) {
        let is_looped = false;
        self.put(
            sound,
            Playback {
                channel,
                volume,
                pitch,
                is_looped,
                bus,
            },
        );
    }

    fn play_effect(&self, sound: &Arc<Pcm>, volume: f32, is_looped: bool) -> Option<i64> {
        self.put(
            sound,
            Playback {
                channel: -1,
                volume,
                pitch: 1.0,
                is_looped,
                bus: AudioBus::System,
            },
        )
    }

    fn set_volume_by_id(&self, _sound: &Arc<Pcm>, id: i64, volume: f32) {
        self.shared.mixer.set_volume_by_id(id, volume);
    }

    fn is_playing(&self, sound: &Arc<Pcm>) -> bool {
        self.shared.mixer.is_playing(sound)
    }

    fn stop(&self, sound: &Arc<Pcm>) {
        self.shared.mixer.stop(sound);
    }

    fn stop_channel(&self, sound: &Arc<Pcm>, channel: i32) {
        self.shared.mixer.stop_channel(sound, channel);
    }

    fn set_volume(&self, sound: &Arc<Pcm>, channel: i32, volume: f32) {
        self.shared.mixer.set_volume(sound, channel, volume);
    }

    fn set_global_pitch(&self, pitch: f32) {
        let pitch = pitch.to_bits();
        self.shared.global_pitch.store(pitch, Ordering::Relaxed);
    }

    fn global_pitch(&self) -> f32 {
        self.shared.global_pitch()
    }

    fn mixer(&self) -> Option<&AudioMixer> {
        Some(&self.shared.mixer)
    }

    /// Waits up to a second for the block being written. After that the thread goes on by itself
    /// and frees the device once the write returns.
    fn close(&self) {
        self.shared.is_stopped.store(true, Ordering::Relaxed);
        let mut thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = Instant::now() + Duration::from_secs(1);
        while thread.as_ref().is_some_and(|thread| !thread.is_finished()) {
            if Instant::now() >= deadline {
                warn!("The audio mixer is still stopping; cleanup deferred until it exits");
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        if let Some(thread) = thread.take()
            && thread.join().is_err()
        {
            warn!("The audio mixer failed");
        }
    }
}

impl Drop for SoftwareMixer {
    fn drop(&mut self) {
        self.shared.is_stopped.store(true, Ordering::Relaxed);
    }
}

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{
    AudioBus, EffectSettings, EffectSlot, EffectTarget, Equalizer, EqualizerSettings,
    EqualizerSettingsHandle, OutputLimiter, Pcm,
};

/// 一つの音の再生位置と設定
struct Voice {
    pcm: Arc<Pcm>,
    /// `None` once it has ended or was stopped
    position: Option<usize>,
    fraction: f32,
    volume: f32,
    pitch: f32,
    is_looped: bool,
    id: i64,
    channel: i32,
    bus: AudioBus,
}

#[derive(Default)]
struct Inputs {
    voices: Vec<Option<Voice>>,
    id_count: i64,
    is_closed: bool,
}

/// ミキサースレッドだけが使う状態
struct Output {
    buses: [Vec<f32>; AudioBus::ALL.len()],
    master_equalizer: Equalizer,
    effect_slots: Vec<EffectSlot>,
    limiter: OutputLimiter,
}

/// 各ドライバ共通のソフトウェアミキサー。
///
/// 各入力は [`AudioBus`] ごとのバッファに足し込まれ、最後に全バスを合算して出力する。
/// 処理順: KEY/BG 対象のFX → 全バス合算 → MASTER 対象のFX → MASTERイコライザー → リミッター。
/// FX・EQがすべて無効なら出力はバス合算そのまま(リミッターも通らない)。
pub struct AudioMixer {
    /// 出力チャンネル数(1 or 2)
    channels: usize,
    inputs: Mutex<Inputs>,
    output: Mutex<Output>,
    equalizer: EqualizerSettingsHandle,
    effects: Mutex<EffectSettings>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 音源を再生する設定
#[derive(Clone, Copy, Debug)]
pub struct Playback {
    pub channel: i32,
    pub volume: f32,
    pub pitch: f32,
    pub is_looped: bool,
    pub bus: AudioBus,
}

impl AudioMixer {
    /// # Panics
    ///
    /// Panics if the output is neither mono nor stereo.
    pub fn new(sources: usize, channels: usize) -> Self {
        assert!(
            channels == 1 || channels == 2,
            "Unsupported channel count: {channels}"
        );
        let master_equalizer = Equalizer::new(channels);
        Self {
            channels,
            inputs: Mutex::new(Inputs {
                voices: (0..sources).map(|_| None).collect(),
                ..Inputs::default()
            }),
            equalizer: master_equalizer.settings_handle(),
            effects: Mutex::new(EffectSettings::NONE),
            output: Mutex::new(Output {
                buses: Default::default(),
                master_equalizer,
                effect_slots: (0..EffectSettings::SLOTS)
                    .map(|_| EffectSlot::new(channels))
                    .collect(),
                limiter: OutputLimiter::new(channels),
            }),
        }
    }

    /// 出力チャンネル数
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// 同時に鳴らせる音の数
    pub fn sources(&self) -> usize {
        lock(&self.inputs).voices.len()
    }

    /// MASTERイコライザーの設定を差し替える
    pub fn set_master_equalizer(&self, settings: EqualizerSettings) {
        self.equalizer.set(settings);
    }

    pub fn master_equalizer(&self) -> EqualizerSettings {
        self.equalizer.get()
    }

    /// FXスロットの設定を差し替える
    pub fn set_effects(&self, settings: EffectSettings) {
        *lock(&self.effects) = settings;
    }

    pub fn effects(&self) -> EffectSettings {
        *lock(&self.effects)
    }

    /// 空いている入力に音源を割り当てる。空きがない場合やクローズ済みの場合は `None`
    pub fn put(&self, pcm: Arc<Pcm>, playback: Playback) -> Option<i64> {
        let mut inputs = lock(&self.inputs);
        if inputs.is_closed {
            return None;
        }
        let id = inputs.id_count;
        let is_free = |voice: &Option<Voice>| voice.as_ref().is_none_or(|v| v.position.is_none());
        let position = inputs.voices.iter().position(is_free)?;
        // A sound without a single frame ends at once
        let is_audible = pcm.channels > 0 && pcm.len >= pcm.channels as usize;
        inputs.voices[position] = Some(Voice {
            pcm,
            position: is_audible.then_some(0),
            fraction: 0.0,
            volume: playback.volume,
            pitch: playback.pitch,
            is_looped: playback.is_looped,
            id,
            channel: playback.channel,
            bus: playback.bus,
        });
        inputs.id_count += 1;
        Some(id)
    }

    fn change(&self, matches: impl Fn(&Voice) -> bool, mut change: impl FnMut(&mut Voice)) {
        let mut inputs = lock(&self.inputs);
        let voices = inputs.voices.iter_mut().flatten();
        voices.filter(|v| matches(v)).for_each(&mut change);
    }

    pub fn set_volume_by_id(&self, id: i64, volume: f32) {
        self.change(|v| v.id == id, |v| v.volume = volume);
    }

    pub fn set_volume(&self, pcm: &Arc<Pcm>, channel: i32, volume: f32) {
        self.change(
            |v| Arc::ptr_eq(&v.pcm, pcm) && v.channel == channel,
            |v| v.volume = volume,
        );
    }

    /// Whether the first input that has played the sound still does.
    pub fn is_playing(&self, pcm: &Arc<Pcm>) -> bool {
        let inputs = lock(&self.inputs);
        let mut voices = inputs.voices.iter().flatten();
        voices
            .find(|v| Arc::ptr_eq(&v.pcm, pcm))
            .is_some_and(|v| v.position.is_some())
    }

    pub fn stop(&self, pcm: &Arc<Pcm>) {
        self.change(|v| Arc::ptr_eq(&v.pcm, pcm), |v| v.position = None);
    }

    pub fn stop_channel(&self, pcm: &Arc<Pcm>, channel: i32) {
        self.change(
            |v| Arc::ptr_eq(&v.pcm, pcm) && v.channel == channel,
            |v| v.position = None,
        );
    }

    /// 全入力を解放し、以後の [`Self::put`] を拒否する
    pub fn close(&self) {
        let mut inputs = lock(&self.inputs);
        inputs.is_closed = true;
        inputs.voices.iter_mut().for_each(|voice| *voice = None);
    }

    /// 1バッファ分をミックスし、MASTERエフェクトをかける。
    ///
    /// `out` はインターリーブ出力。`sample_rate` が `None` ならエフェクトをかけない
    pub fn mix(&self, out: &mut [f32], global_pitch: f32, sample_rate: Option<u32>) {
        let output = &mut *lock(&self.output);
        let frames = out.len() / self.channels;
        let length = frames * self.channels;
        for bus in &mut output.buses {
            bus.clear();
            bus.resize(length, 0.0);
        }
        for voice in lock(&self.inputs).voices.iter_mut().flatten() {
            let bus = &mut output.buses[voice.bus as usize];
            voice.mix(bus, self.channels, global_pitch);
        }

        let mut is_processed = false;
        if let Some(sample_rate) = sample_rate {
            let effects = self.effects();
            for (i, slot) in output.effect_slots.iter_mut().enumerate() {
                slot.update(&effects, i, sample_rate);
            }
            for slot in &mut output.effect_slots {
                if slot.is_running() && slot.target() != EffectTarget::Master {
                    let bus = match slot.target() {
                        EffectTarget::Bgm => AudioBus::Bg,
                        _ => AudioBus::Key,
                    };
                    slot.process(&mut output.buses[bus as usize], frames);
                    is_processed = true;
                }
            }
        }
        let [system, key, bg] = &output.buses;
        for (i, sample) in out[..length].iter_mut().enumerate() {
            *sample = system[i] + key[i] + bg[i];
        }
        let Some(sample_rate) = sample_rate else {
            return;
        };
        for slot in &mut output.effect_slots {
            if slot.is_running() && slot.target() == EffectTarget::Master {
                slot.process(out, frames);
                is_processed = true;
            }
        }
        is_processed |= output.master_equalizer.process(out, frames, sample_rate);
        if is_processed || !output.limiter.is_idle() {
            output.limiter.process(out, frames, sample_rate);
        }
    }
}

impl Voice {
    /// 1入力をバスバッファに足し込む
    fn mix(&mut self, bus: &mut [f32], channels: usize, global_pitch: f32) {
        let Some(mut position) = self.position else {
            return;
        };
        let pcm = &*self.pcm;
        let width = pcm.channels as usize;
        let step = global_pitch * self.pitch;
        for frame in bus.chunks_exact_mut(channels) {
            let at = position + pcm.start;
            let left = pcm.samples.scaled(at, self.volume);
            frame[0] += left;
            if let Some(right) = frame.get_mut(1) {
                *right += if width > 1 {
                    pcm.samples.scaled(at + 1, self.volume)
                } else {
                    left
                };
            }
            self.fraction += step;
            let advance = self.fraction as i32;
            if advance > 0 {
                position = position.saturating_add(width.saturating_mul(advance as usize));
                self.fraction -= advance as f32;
            }
            if position.saturating_add(width - 1) >= pcm.len {
                position = 0;
                if !self.is_looped {
                    self.position = None;
                    return;
                }
            }
        }
        self.position = Some(position);
    }
}

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread;

use log::{debug, info, warn};

use super::audio_driver::{self, AudioDriver, KeySound, SoundFile};
use super::pcm_loader::PcmFormat;
use super::{AudioBus, AudioMixer, EffectSettings, EqualizerSettings, Pcm};
use crate::bms::model::BmsModel;
use crate::resource_pool::ResourcePool;
use crate::song::resource_resolver::resolve_sound;
use crate::song::{DirectoryLookup, SongResource};

/// 判定ごとの追加キー音の数
const JUDGES: usize = 6;

/// 音源を実際に鳴らす側。[`KeySoundDriver`] が音源の割り当てを受け持つ
pub trait SoundPlayer: Send + Sync {
    /// 音源データ
    type Sound: Clone + Send + Sync;

    /// パスで指定された音源データを取得する
    fn load_path(&self, path: &Path) -> Option<Self::Sound>;

    /// 音源データを取得する
    fn load(&self, resource: &SongResource) -> Option<Self::Sound>;

    /// PCMから音源データを作る
    fn create(&self, pcm: Pcm) -> Option<Self::Sound>;

    /// 音源の再生速度だけを変える。できない場合はそのまま返す
    fn stretch(&self, sound: Self::Sound, _rate: f32) -> Self::Sound {
        sound
    }

    /// The format sounds are loaded in before they are sliced.
    fn format(&self) -> PcmFormat {
        PcmFormat::default()
    }

    /// 音源データを開放する
    fn release(&self, _sound: Self::Sound) {}

    /// キー音を再生する。`pitch` は 0.5 - 2.0
    fn play(&self, sound: &Self::Sound, channel: i32, volume: f32, pitch: f32, bus: AudioBus);

    /// 効果音を再生し、[`Self::set_volume_by_id`] に渡す番号を返す
    fn play_effect(&self, sound: &Self::Sound, volume: f32, is_looped: bool) -> Option<i64>;

    fn set_volume_by_id(&self, sound: &Self::Sound, id: i64, volume: f32);

    fn is_playing(&self, sound: &Self::Sound) -> bool;

    fn stop(&self, sound: &Self::Sound);

    fn stop_channel(&self, sound: &Self::Sound, channel: i32);

    fn set_volume(&self, sound: &Self::Sound, channel: i32, volume: f32);

    fn set_global_pitch(&self, pitch: f32);

    fn global_pitch(&self) -> f32;

    /// ソフトウェアミキサーを持つ場合、そのミキサー
    fn mixer(&self) -> Option<&AudioMixer> {
        None
    }

    /// 再生を終える
    fn close(&self) {}
}

/// 効果音
struct Effect<S> {
    sound: S,
    /// The last playback, or -1
    id: AtomicI64,
}

type LoadedEffect<S> = Option<Arc<Effect<S>>>;

/// 音切りデータ
struct Slice<S> {
    start: i64,
    duration: i64,
    sound: S,
}

/// 音源一つ分のキー音
struct Wav<S> {
    /// 音切りなし
    whole: Option<S>,
    /// 音切りあり
    slices: Vec<Slice<S>>,
}

impl<S> Default for Wav<S> {
    fn default() -> Self {
        Self {
            whole: None,
            slices: Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct AudioKey {
    resource: String,
    /// Audio start time(us)
    start: i64,
    /// Audio duration(us)
    duration: i64,
    /// Bits of the time stretch rate (1.0 = no stretch)
    stretch_rate: u32,
}

/// 各ドライバに共通の、譜面と効果音の音源の管理
pub struct KeySoundDriver<P: SoundPlayer> {
    pub player: P,
    /// 効果音マップ。読めなかった音源は `None`
    effects: Mutex<HashMap<String, LoadedEffect<P::Sound>>>,
    wavs: RwLock<Vec<Wav<P::Sound>>>,
    additional_key_sounds: Mutex<[[Option<P::Sound>; 2]; JUDGES]>,
    /// キー音読み込み進捗状況
    progress: AtomicUsize,
    sound_count: AtomicUsize,
    /// 譜面のキー音ボリューム
    volume: AtomicU32,
    cache: ResourcePool<AudioKey, P::Sound>,
    /// Whole sounds that only slices are needed of, kept while a chart loads
    sliced: Mutex<HashMap<String, Arc<Pcm>>>,
    /// 譜面の読み込みは一つずつ行う
    loading: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// チャンネル番号。ピッチごとに別の音として扱う
fn channel(wav: i32, pitch: i32) -> i32 {
    wav * 256 + pitch + 128
}

impl<P: SoundPlayer> KeySoundDriver<P> {
    /// `max_generation` は使われなくなった音源を残しておく譜面の数
    pub fn new(player: P, max_generation: i32) -> Self {
        Self {
            player,
            effects: Mutex::default(),
            wavs: RwLock::default(),
            additional_key_sounds: Mutex::default(),
            progress: AtomicUsize::new(0),
            sound_count: AtomicUsize::new(0),
            volume: AtomicU32::new(1.0f32.to_bits()),
            cache: ResourcePool::new(max_generation.max(1)),
            sliced: Mutex::default(),
            loading: Mutex::default(),
        }
    }

    fn key(file: &SoundFile) -> Option<String> {
        match file {
            SoundFile::Path(path) => Some(path.clone()).filter(|path| !path.is_empty()),
            SoundFile::Resource(resource) => Some(resource.cache_key()),
        }
    }

    /// 効果音を、まだなければ読み込んで取得する
    fn effect(&self, file: &SoundFile) -> LoadedEffect<P::Sound> {
        let key = Self::key(file)?;
        if let Some(effect) = lock(&self.effects).get(&key) {
            return effect.clone();
        }
        let sound = match file {
            SoundFile::Path(path) => self.player.load_path(Path::new(path)),
            SoundFile::Resource(resource) => self.player.load(resource),
        };
        let effect = sound.map(|sound| {
            Arc::new(Effect {
                sound,
                id: AtomicI64::new(-1),
            })
        });
        lock(&self.effects).entry(key).or_insert(effect).clone()
    }

    fn loaded_effect(&self, file: &SoundFile) -> LoadedEffect<P::Sound> {
        lock(&self.effects).get(&Self::key(file)?).cloned()?
    }

    fn load_key_sound(
        &self,
        resource: &SongResource,
        sound: KeySound,
        stretch_rate: f32,
    ) -> Option<P::Sound> {
        let key = AudioKey {
            resource: resource.cache_key(),
            start: sound.start,
            duration: sound.duration,
            stretch_rate: stretch_rate.to_bits(),
        };
        self.cache.get(&key, || {
            debug!("音源ファイルを読み込む中：{}", resource.display_path());
            let loaded = if sound.start == 0 && sound.duration == 0 {
                let candidates = audio_driver::resources(resource);
                candidates.iter().find_map(|file| self.player.load(file))
            } else {
                self.load_slice(resource, sound)
            };
            if loaded.is_none() {
                warn!("音源ファイル読み込み失敗：{}", resource.display_path());
            }
            loaded.map(|loaded| match stretch_rate {
                1.0 => loaded,
                rate => self.player.stretch(loaded, rate),
            })
        })
    }

    fn load_slice(&self, resource: &SongResource, sound: KeySound) -> Option<P::Sound> {
        let pcm = {
            let mut sliced = lock(&self.sliced);
            let candidates = audio_driver::resources(resource);
            candidates.iter().find_map(|file| {
                let key = file.cache_key();
                if let Some(pcm) = sliced.get(&key) {
                    return Some(pcm.clone());
                }
                let pcm = Arc::new(Pcm::load(file, self.player.format())?);
                sliced.insert(key, pcm.clone());
                Some(pcm)
            })?
        };
        self.player.create(pcm.slice(sound.start, sound.duration)?)
    }

    /// 一つの音源を使う全てのキー音を読み込む
    fn load_wav(
        &self,
        resource: &SongResource,
        sounds: &[KeySound],
        stretch_rate: f32,
    ) -> Wav<P::Sound> {
        let mut wav = Wav::default();
        for &sound in sounds {
            // 音切りあり・なし両方のデータが必要になるケースがある
            let Some(loaded) = self.load_key_sound(resource, sound, stretch_rate) else {
                break;
            };
            if sound.start == 0 && sound.duration == 0 {
                wav.whole = Some(loaded);
            } else {
                wav.slices.push(Slice {
                    start: sound.start,
                    duration: sound.duration,
                    sound: loaded,
                });
            }
        }
        wav
    }

    /// 音の音源データを取り出す
    fn with_sound(&self, sound: KeySound, action: impl FnOnce(&P::Sound)) {
        let wavs = self.wavs.read().unwrap_or_else(PoisonError::into_inner);
        let Some(wav) = usize::try_from(sound.wav).ok().and_then(|i| wavs.get(i)) else {
            return;
        };
        let loaded = if sound.start == 0 && sound.duration == 0 {
            wav.whole.as_ref()
        } else {
            let mut slices = wav.slices.iter();
            slices
                .find(|slice| slice.start == sound.start && slice.duration == sound.duration)
                .map(|slice| &slice.sound)
        };
        if let Some(loaded) = loaded {
            action(loaded);
        }
    }

    fn sound_count(&self) -> usize {
        self.sound_count.load(Ordering::Relaxed)
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    fn release_old(&self) {
        lock(&self.sliced).clear();
        for sound in self.cache.take_old() {
            self.player.release(sound);
        }
    }
}

/// 譜面で使う音を音源ごとに集める。地雷ノートの音が定義されていない場合、本体側の音を使うかも返す
fn key_sounds(model: &BmsModel) -> (HashMap<i32, Vec<KeySound>>, bool) {
    let mut sounds: HashMap<i32, Vec<KeySound>> = HashMap::new();
    let mut uses_default_sound = false;
    let mut add = |sound: KeySound| {
        if sound.wav >= 0 {
            let sounds = sounds.entry(sound.wav).or_default();
            if !sounds.contains(&sound) {
                sounds.push(sound);
            }
        }
    };
    let notes = &model.notes;
    for timeline in &model.timelines {
        for lane in 0..model.mode().key() {
            if let Some(id) = timeline.note(lane) {
                let is_undefined = notes[id].wav as usize == model.wav_list.len();
                uses_default_sound |= notes[id].is_mine() && is_undefined;
                KeySound::of(notes, id).for_each(&mut add);
            }
            if let Some(id) = timeline.hidden_note(lane) {
                add(KeySound::from(&notes[id]));
            }
        }
        for &id in timeline.background_notes() {
            add(KeySound::from(&notes[id]));
        }
    }
    (sounds, uses_default_sound)
}

impl<P: SoundPlayer> AudioDriver for KeySoundDriver<P> {
    fn play_file(&self, file: &SoundFile, volume: f32, is_looped: bool) {
        if let Some(effect) = self.effect(file) {
            let id = self.player.play_effect(&effect.sound, volume, is_looped);
            effect.id.store(id.unwrap_or(-1), Ordering::Relaxed);
        }
    }

    fn set_file_volume(&self, file: &SoundFile, volume: f32) {
        if let Some(effect) = self.loaded_effect(file) {
            let id = effect.id.load(Ordering::Relaxed);
            self.player.set_volume_by_id(&effect.sound, id, volume);
        }
    }

    fn is_file_playing(&self, file: &SoundFile) -> bool {
        self.loaded_effect(file)
            .is_some_and(|effect| self.player.is_playing(&effect.sound))
    }

    fn stop_file(&self, file: &SoundFile) {
        if let Some(effect) = self.loaded_effect(file) {
            self.player.stop(&effect.sound);
        }
    }

    fn dispose_file(&self, file: &SoundFile) {
        let removed = Self::key(file).and_then(|key| lock(&self.effects).remove(&key));
        if let Some(effect) = removed.flatten() {
            self.player.release(effect.sound.clone());
        }
    }

    fn set_model(&self, model: &BmsModel, directory: &SongResource, stretch_rate: f32) {
        let _loading = lock(&self.loading);
        self.stop_all();
        let stretch_rate = if stretch_rate > 0.0 {
            stretch_rate
        } else {
            1.0
        };
        info!("音源ファイル読み込み開始。");
        self.progress.store(0, Ordering::Relaxed);
        self.sound_count.store(0, Ordering::Relaxed);
        let volume = match model.volwav {
            volume @ 1..200 => volume as f32 / 100.0,
            _ => 1.0,
        };
        self.volume.store(volume.to_bits(), Ordering::Relaxed);

        let wav_count = model.wav_list.len();
        let (sounds, uses_default_sound) = key_sounds(model);
        self.sound_count.store(sounds.len(), Ordering::Relaxed);
        let lookup = DirectoryLookup::new(directory.clone());
        let resource = |wav: usize| -> io::Result<SongResource> {
            let Some(name) = model.wav_list.get(wav) else {
                let path = std::path::absolute("defaultsound/landmine.wav")?;
                return Ok(SongResource::local(&path));
            };
            let resolved = resolve_sound(name, &lookup)?;
            directory.resolve(resolved.as_deref().unwrap_or(name))
        };

        let sounds: Vec<(i32, Vec<KeySound>)> = sounds.into_iter().collect();
        let next = AtomicUsize::new(0);
        let count = wav_count + usize::from(uses_default_sound);
        let loaded = Mutex::new((0..count).map(|_| Wav::default()).collect::<Vec<_>>());
        let load = || {
            while let Some((wav, sounds)) = sounds.get(next.fetch_add(1, Ordering::Relaxed)) {
                if self.progress.load(Ordering::Relaxed) >= self.sound_count() {
                    return;
                }
                let index = *wav as usize;
                if index < count {
                    // 1 つの壊れた音源で、残りの音源の読み込みまで止めない。 / One broken file must not stop the others.
                    match resource(index) {
                        Ok(resource) => {
                            let wav = self.load_wav(&resource, sounds, stretch_rate);
                            lock(&loaded)[index] = wav;
                        }
                        Err(e) => {
                            warn!("音源の読み込みに失敗しました - wav : {wav} : {e}");
                        }
                    }
                }
                self.progress.fetch_add(1, Ordering::Relaxed);
            }
        };
        let threads = thread::available_parallelism().map_or(1, usize::from);
        thread::scope(|scope| {
            for _ in 0..threads.min(sounds.len()) {
                scope.spawn(load);
            }
        });
        let loaded = loaded.into_inner().unwrap_or_else(PoisonError::into_inner);
        *self.wavs.write().unwrap_or_else(PoisonError::into_inner) = loaded;
        info!("音源ファイル読み込み完了。音源数:{count}");

        let previous = self.cache.len();
        self.release_old();
        let size = self.cache.len();
        info!(
            "AudioCache容量 : {size} 開放 : {}",
            previous.saturating_sub(size)
        );
        self.progress.store(self.sound_count(), Ordering::Relaxed);
    }

    fn set_additional_key_sound(&self, judge: usize, is_fast: bool, path: Option<&str>) {
        if judge < JUDGES {
            let effect = path.and_then(|path| self.effect(&path.into()));
            lock(&self.additional_key_sounds)[judge][usize::from(!is_fast)] =
                effect.map(|effect| effect.sound.clone());
        }
    }

    fn abort(&self) {
        self.progress.store(self.sound_count(), Ordering::Relaxed);
    }

    /// NaN until a chart with sounds is loaded, as in the original
    fn progress(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / self.sound_count() as f32
    }

    fn play_sound(&self, sound: KeySound, volume: f32, pitch: i32, bus: AudioBus) {
        let rate = match pitch {
            0 => 1.0,
            pitch => 2f64.powf(f64::from(pitch) / 12.0) as f32,
        };
        self.with_sound(sound, |loaded| {
            let channel = channel(sound.wav, pitch);
            self.player.stop_channel(loaded, channel);
            self.player
                .play(loaded, channel, self.volume() * volume, rate, bus);
        });
    }

    fn play_judge(&self, judge: usize, is_fast: bool) {
        let sounds = lock(&self.additional_key_sounds);
        let Some(judge_sounds) = sounds.get(judge) else {
            return;
        };
        if let Some(sound) = &judge_sounds[usize::from(!is_fast)] {
            let channel = (65536 + judge as i32) * 256;
            self.player.stop_channel(sound, channel);
            self.player
                .play(sound, channel, self.volume(), 1.0, AudioBus::Key);
        }
    }

    fn stop_sound(&self, sound: KeySound) {
        self.with_sound(sound, |loaded| {
            self.player.stop_channel(loaded, channel(sound.wav, 0));
        });
    }

    fn stop_all(&self) {
        let wavs = self.wavs.read().unwrap_or_else(PoisonError::into_inner);
        for wav in &*wavs {
            let slices = wav.slices.iter().map(|slice| &slice.sound);
            for sound in wav.whole.iter().chain(slices) {
                self.player.stop(sound);
            }
        }
    }

    fn set_sound_volume(&self, sound: KeySound, volume: f32) {
        self.with_sound(sound, |loaded| {
            self.player
                .set_volume(loaded, channel(sound.wav, 0), volume);
        });
    }

    fn set_global_pitch(&self, pitch: f32) {
        self.player.set_global_pitch(pitch);
    }

    fn global_pitch(&self) -> f32 {
        self.player.global_pitch()
    }

    fn dispose_old(&self) {
        self.release_old();
    }

    fn dispose(&self) {
        self.player.close();
        for (_, effect) in lock(&self.effects).drain() {
            if let Some(effect) = effect {
                self.player.release(effect.sound.clone());
            }
        }
    }

    fn is_equalizer_supported(&self) -> bool {
        self.player.mixer().is_some()
    }

    fn set_equalizer(&self, settings: EqualizerSettings) {
        if let Some(mixer) = self.player.mixer() {
            mixer.set_master_equalizer(settings);
        }
    }

    fn equalizer(&self) -> EqualizerSettings {
        self.player
            .mixer()
            .map_or(EqualizerSettings::FLAT, AudioMixer::master_equalizer)
    }

    fn is_effect_supported(&self) -> bool {
        self.player.mixer().is_some()
    }

    fn set_effects(&self, settings: EffectSettings) {
        if let Some(mixer) = self.player.mixer() {
            mixer.set_effects(settings);
        }
    }

    fn effects(&self) -> EffectSettings {
        self.player
            .mixer()
            .map_or(EffectSettings::NONE, AudioMixer::effects)
    }
}

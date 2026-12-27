//! The audio driver with a device that only records what it gets.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use beatoraja::audio::{
    AudioBus, AudioDevice, AudioDriver, EqualizerSettings, KeySound, KeySoundDriver, Pcm,
    PcmFormat, Samples, SoftwareMixer, SoundFile, SoundPlayer, pcm_loader,
};
use beatoraja::bms::model::{BmsModel, Mode, Note, TimeLine};
use beatoraja::song::SongResource;
use beatoraja::{AudioConfig, Config};

/// Hands every written block over to the test.
struct Device {
    blocks: SyncSender<Vec<i16>>,
    disposals: Arc<AtomicUsize>,
}

impl AudioDevice for Device {
    fn is_mono(&self) -> bool {
        false
    }

    fn latency(&self) -> usize {
        1024
    }

    fn write_samples(&mut self, samples: &[i16]) -> io::Result<()> {
        self.blocks
            .send(samples.to_vec())
            .map_err(|_| io::Error::other("Write failed"))
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.disposals.fetch_add(1, Ordering::SeqCst);
    }
}

fn open() -> (SoftwareMixer, Receiver<Vec<i16>>, Arc<AtomicUsize>) {
    let (blocks, receiver) = mpsc::sync_channel(0);
    let disposals = Arc::new(AtomicUsize::new(0));
    let device = Device {
        blocks,
        disposals: disposals.clone(),
    };
    let mixer = SoftwareMixer::new(&AudioConfig::default(), |rate| {
        assert_eq!(rate, 44100);
        Ok(device)
    });
    (mixer.unwrap(), receiver, disposals)
}

fn wait_for(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(5), "timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The first block that is not silent. Blocks mixed before are thrown away.
fn next_sound(blocks: &Receiver<Vec<i16>>) -> Vec<i16> {
    (0..10)
        .map(|_| blocks.recv_timeout(Duration::from_secs(5)).unwrap())
        .find(|block| block.iter().any(|&s| s != 0))
        .expect("Nothing is played")
}

fn constant(frames: usize, value: i16) -> Vec<i16> {
    vec![value; frames]
}

fn write_sound(folder: &Path, name: &str, samples: Vec<i16>) {
    let pcm = Pcm::from_samples(1, 44100, Samples::Short(samples.into()));
    fs::write(folder.join(name), pcm.to_wav()).unwrap();
}

#[test]
fn a_failed_device_is_not_opened() {
    let result = SoftwareMixer::new(&AudioConfig::default(), |_| -> io::Result<Device> {
        Err(io::Error::other("Device creation failed"))
    });
    let error = result.err().unwrap();
    assert_eq!(error.to_string(), "Device creation failed");
}

#[test]
fn a_failed_write_ends_the_mixer() {
    let (mixer, blocks, disposals) = open();
    drop(blocks);
    wait_for(|| disposals.load(Ordering::SeqCst) == 1);
    let sound = Arc::new(Pcm::from_floats(2, 44100, vec![0.5; 4]));
    assert_eq!(mixer.play_effect(&sound, 1.0, false), None);
    mixer.close();
    mixer.close();
    assert_eq!(disposals.load(Ordering::SeqCst), 1);
}

#[test]
fn a_busy_device_is_not_freed() {
    let (mixer, blocks, disposals) = open();
    // The device blocks until the next block is received
    blocks.recv().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    mixer.close();
    mixer.close();
    assert_eq!(disposals.load(Ordering::SeqCst), 0);
    blocks.recv().unwrap();
    wait_for(|| disposals.load(Ordering::SeqCst) == 1);
}

#[test]
fn sound_effects_and_settings() {
    let folder = tempfile::tempdir().unwrap();
    write_sound(folder.path(), "effect.wav", constant(50_000, 10_000));
    let (mixer, blocks, _) = open();
    let driver = mixer.into_driver(&Config::default());
    // Another extension is found, too
    let effect = SoundFile::from(folder.path().join("effect.ogg").to_str().unwrap());
    driver.play_file(&effect, 0.5, true);
    let block = next_sound(&blocks);
    assert_eq!(block[..4], [5000; 4]);
    assert!(driver.is_file_playing(&effect));
    driver.set_file_volume(&effect, 1.0);
    let louder = (0..4).any(|_| blocks.recv().unwrap()[0] == 10_000);
    assert!(louder);
    driver.stop_file(&effect);
    assert!(!driver.is_file_playing(&effect));

    let missing = SoundFile::from(folder.path().join("missing.wav").to_str().unwrap());
    driver.play_file(&missing, 1.0, false);
    assert!(!driver.is_file_playing(&missing));
    driver.play_file(&"".into(), 1.0, false);

    assert!(driver.is_equalizer_supported() && driver.is_effect_supported());
    let settings = EqualizerSettings::new(true, &[3.0; 7]);
    driver.set_equalizer(settings);
    assert_eq!(driver.equalizer(), settings);
    drop(blocks);
    driver.dispose();
}

/// A player that writes down what it plays.
#[derive(Default)]
struct Recorder {
    log: Mutex<Vec<String>>,
}

impl Recorder {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.log.lock().unwrap())
    }

    fn add(&self, text: String) {
        self.log.lock().unwrap().push(text);
    }
}

/// The value of all samples and their number
fn describe(pcm: &Pcm) -> String {
    let Samples::Short(samples) = &pcm.samples else {
        panic!("not 16 bit");
    };
    format!("{}x{}", samples[pcm.start], pcm.len)
}

impl SoundPlayer for Recorder {
    type Sound = Arc<Pcm>;

    fn load_path(&self, path: &Path) -> Option<Arc<Pcm>> {
        Pcm::load_path(path, PcmFormat::default()).map(Arc::new)
    }

    fn load(&self, resource: &SongResource) -> Option<Arc<Pcm>> {
        Pcm::load(resource, PcmFormat::default()).map(Arc::new)
    }

    fn create(&self, pcm: Pcm) -> Option<Arc<Pcm>> {
        Some(Arc::new(pcm))
    }

    fn release(&self, sound: Arc<Pcm>) {
        self.add(format!("release {}", describe(&sound)));
    }

    fn play(&self, sound: &Arc<Pcm>, channel: i32, volume: f32, pitch: f32, bus: AudioBus) {
        let sound = describe(sound);
        self.add(format!("play {sound} {channel} {volume} {pitch} {bus:?}"));
    }

    fn play_effect(&self, _: &Arc<Pcm>, _: f32, _: bool) -> Option<i64> {
        None
    }

    fn set_volume_by_id(&self, _: &Arc<Pcm>, _: i64, _: f32) {}

    fn is_playing(&self, _: &Arc<Pcm>) -> bool {
        false
    }

    fn stop(&self, _: &Arc<Pcm>) {}

    fn stop_channel(&self, sound: &Arc<Pcm>, channel: i32) {
        self.add(format!("stop {} {channel}", describe(sound)));
    }

    fn set_volume(&self, sound: &Arc<Pcm>, channel: i32, volume: f32) {
        self.add(format!("volume {} {channel} {volume}", describe(sound)));
    }

    fn set_global_pitch(&self, _: f32) {}

    fn global_pitch(&self) -> f32 {
        1.0
    }
}

fn model(wavs: &[&str], notes: Vec<Note>) -> BmsModel {
    let mut model = BmsModel::new(Mode::Beat7K);
    model.wav_list = wavs.iter().map(|wav| wav.to_string()).collect();
    model.timelines = Vec::new();
    for (i, note) in notes.into_iter().enumerate() {
        let lanes = model.mode().key();
        model
            .timelines
            .push(TimeLine::new(i as f64, i as i64 * 1000, lanes));
        let id = model.notes.add(note);
        model.set_note(i, 0, Some(id));
    }
    model
}

#[test]
fn key_sounds_of_a_chart() {
    let folder = tempfile::tempdir().unwrap();
    write_sound(folder.path(), "a.wav", constant(441, 1));
    write_sound(folder.path(), "B.WAV", constant(4410, 2));
    fs::write(folder.path().join("broken.wav"), "RIFF").unwrap();
    let directory = SongResource::from(folder.path());
    let driver = KeySoundDriver::new(Recorder::default(), 1);

    let wavs = ["a.ogg", "b.wav", "broken.wav", "../missing.wav"];
    let sliced = Note::normal_with_range(1, 10_000, 20_000);
    let mut chart = model(
        &wavs,
        vec![
            Note::normal(0),
            Note::normal(1),
            sliced.clone(),
            Note::normal(2),
            Note::normal(3),
            Note::normal(-2),
        ],
    );
    chart.volwav = 50;
    driver.set_model(&chart, &directory, 1.0);
    assert_eq!(driver.progress(), 1.0);
    assert!(driver.player.take().is_empty());

    driver.play_sound(KeySound::from(&Note::normal(0)), 0.5, 0, AudioBus::Bg);
    let sound = KeySound::from(&sliced);
    driver.play_sound(sound, 1.0, 12, AudioBus::Key);
    driver.set_sound_volume(sound, 0.25);
    driver.stop_sound(KeySound::from(&Note::normal(1)));
    let unknown = Note::normal_with_range(1, 0, 1);
    for note in [Note::normal(2), Note::normal(3), Note::normal(9), unknown] {
        driver.play_sound(KeySound::from(&note), 1.0, 0, AudioBus::Key);
    }
    assert_eq!(
        driver.player.take(),
        [
            "stop 1x441 128",
            "play 1x441 128 0.25 1 Bg",
            "stop 2x882 396",
            "play 2x882 396 0.5 2 Key",
            "volume 2x882 384 0.25",
            "stop 2x4410 384",
        ]
    );

    // Layered notes sound along with their note
    let layered = chart.notes.add(Note::normal(1));
    let note = chart.timelines[0].note(0).unwrap();
    chart.notes.add_layered_note(note, layered);
    driver.play_note(&chart.notes, note, 1.0, 0);
    let played = driver.player.take();
    assert_eq!(played[1], "play 1x441 128 0.5 1 Key");
    assert_eq!(played[3], "play 2x4410 384 0.5 1 Key");

    // The next chart keeps the sounds that it uses, too
    let other = model(&["a.wav"], vec![Note::normal(0)]);
    driver.set_model(&other, &directory, 1.0);
    let mut released = driver.player.take();
    released.sort();
    assert_eq!(released, ["release 2x4410", "release 2x882"]);
    assert_eq!(driver.progress(), 1.0);
}

#[test]
fn judge_sounds() {
    let folder = tempfile::tempdir().unwrap();
    write_sound(folder.path(), "fast.wav", constant(100, 7));
    let driver = KeySoundDriver::new(Recorder::default(), 1);
    let path = folder.path().join("fast.wav");
    driver.set_additional_key_sound(2, true, path.to_str());
    driver.set_additional_key_sound(9, true, path.to_str());
    for judge in 0..10 {
        driver.play_judge(judge, true);
        driver.play_judge(judge, false);
    }
    assert_eq!(
        driver.player.take(),
        ["stop 7x100 16777728", "play 7x100 16777728 1 1 Key"]
    );
    driver.set_additional_key_sound(2, true, None);
    driver.play_judge(2, true);
    assert!(driver.player.take().is_empty());
}

/// Part of `Mp3CompatibilityTest.java`: an MP3 stream in a WAV file, and one without its tag.
#[test]
fn mp3_containers() {
    let path = "../test/resources/audio/mp3/tone-48000-2.mp3";
    let mp3 = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let mut wave = Vec::new();
    wave.extend(b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x55\0\x02\0");
    wave.extend(48000u32.to_le_bytes());
    wave.extend([0, 0, 0, 0, 1, 0, 0, 0]);
    wave.extend(b"data");
    wave.extend((mp3.len() as u32).to_le_bytes());
    wave.extend(&mp3);
    let tag = 10 + mp3[6..10].iter().fold(0, |n, &b| n << 7 | usize::from(b));
    let load = |data: &[u8], name| {
        let pcm = pcm_loader::decode(data, name, PcmFormat::default()).unwrap();
        assert_eq!((pcm.channels, pcm.sample_rate), (2, 48000));
        pcm.to_floats()
    };
    let expected = load(&mp3, "tone.mp3");
    assert!(expected == load(&wave, "tone.wav"));
    assert!(expected == load(&mp3[tag..], "tone.MP3"));
    assert!(pcm_loader::decode(b"nothing", "x.mp3", PcmFormat::default()).is_err());
    assert!(pcm_loader::decode(b"nothing", "x.ogg", PcmFormat::default()).is_err());
    assert!(pcm_loader::decode(b"nothing", "x.flac", PcmFormat::default()).is_err());
    assert!(pcm_loader::decode(b"nothing", "x.txt", PcmFormat::default()).is_err());
}

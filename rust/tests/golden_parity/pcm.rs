//! Loading, converting, mixing and stretching sounds.

use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::audio::{
    AudioBus, AudioMixer, EqualizerSettings, Pcm, PcmFormat, Playback, Samples, pcm_loader,
    time_stretch_processor,
};
use beatoraja::java_random::JavaRandom;

use crate::chart_dump::hash;
use crate::{Line, b, replay};

fn dump_floats(samples: &[f32]) -> String {
    samples.iter().fold(String::new(), |mut text, x| {
        write!(
            text,
            "{:08x}",
            if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() }
        )
        .unwrap();
        text
    })
}

fn describe(pcm: Option<&Pcm>) -> String {
    let Some(pcm) = pcm else {
        return "null".into();
    };
    let (kind, samples) = match &pcm.samples {
        Samples::Byte(data) => ("byte", data.iter().map(|x| format!("{x:02x}")).collect()),
        Samples::Short(data) => ("short", data.iter().map(|x| format!("{x:04x}")).collect()),
        Samples::Float(data) => ("float", dump_floats(data)),
    };
    let (channels, rate, start, len) = (pcm.channels, pcm.sample_rate, pcm.start, pcm.len);
    format!("{kind} {channels} {rate} {start} {len} {}", hash(&samples))
}

/// Builds the same sound as `PcmGolden.sound`.
fn sound(line: &Line) -> Pcm {
    let [kind, channels, rate, start, len, total, zeros, seed] =
        std::array::from_fn(|i| line.arg::<i32>(i + 1));
    let mut random = JavaRandom::new(seed.into());
    let used = total - zeros;
    let samples = match kind {
        0 => {
            let sample = |i| if i < used { random.next_int() as i8 } else { 0 };
            Samples::Byte((0..total).map(sample).collect())
        }
        1 => {
            let sample = |i| {
                if i < used {
                    random.next_int() as i16
                } else {
                    0
                }
            };
            Samples::Short((0..total).map(sample).collect())
        }
        _ => {
            let sample = |i: i32| {
                if i >= used {
                    0.0
                } else if kind == 2 {
                    random.next_float() * 2.0 - 1.0
                } else if i < total / 4 {
                    0.0
                } else {
                    ((i / channels % (100 + i % channels * 31)) - 50).abs() as f32 / 100.0
                }
            };
            Samples::Float((0..total).map(sample).collect())
        }
    };
    Pcm::new(channels, rate, start as usize, len as usize, samples)
}

fn read(name: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let own = root.join("tests").join(name);
    fs::read(&own)
        .or_else(|_| fs::read(root.join("../test").join(name)))
        .unwrap()
}

fn decode(name: &str) -> Pcm {
    pcm_loader::decode(&read(name), name, PcmFormat::default()).unwrap()
}

/// The decoders of lossy formats differ in their last bits, so also in where the silence that is
/// cut off starts.
fn compare_lossy(line: &Line) {
    let name = line.args[0];
    // JLayer computes less exactly than the decoder used here
    let tolerance = if name.ends_with(".mp3") { 12 } else { 2 };
    let pcm = decode(name);
    let expected = [line.arg::<i32>(1), line.arg(2)];
    assert_eq!([pcm.channels, pcm.sample_rate], expected, "{name}");
    let Samples::Short(samples) = &pcm.samples else {
        panic!("{name}");
    };
    let sample = |i| samples.get(i).map_or(0, |&s: &i16| i32::from(s));
    let recorded: Vec<i32> = line.list(4);
    let differences = recorded
        .iter()
        .enumerate()
        .map(|(i, e)| (sample(i * 13) - e).abs());
    let largest = differences.max().unwrap();
    assert!(recorded.iter().any(|x| x.abs() > 1000));
    assert!(largest <= tolerance, "{name}: {largest}");
    let rest = (line.arg(3)..samples.len()).map(|i| sample(i).abs());
    assert!(rest.max().unwrap_or(0) <= tolerance, "{name}");
}

#[test]
fn pcm() {
    let mut sounds: Vec<Arc<Pcm>> = Vec::new();
    let mut mixer = None;
    let golden = include_str!("../golden/pcm.txt");
    replay("pcm", golden, |line: &Line| {
        let result = match line.name {
            "wave" => {
                let data = BASE64_URL_SAFE_NO_PAD
                    .decode(line.args[0].trim_matches('"'))
                    .unwrap();
                let format = PcmFormat {
                    channels: line.arg(1),
                    sample_rate: line.arg(2),
                };
                return Some(describe(
                    pcm_loader::decode(&data, "sound.WAV", format).ok().as_ref(),
                ));
            }
            "flac" => describe(Some(&decode(&format!("resources/audio/{}", line.args[0])))),
            "flac_cut" => {
                let name = line.args[0];
                let data = read(&format!("resources/audio/{name}"));
                let cut = &data[..line.arg(1)];
                b(pcm_loader::decode(cut, name, PcmFormat::default()).is_ok()).to_string()
            }
            "lossy" => {
                compare_lossy(line);
                return None;
            }
            "sound" => {
                sounds.truncate(line.arg(0));
                sounds.push(Arc::new(sound(line)));
                return None;
            }
            "rate" => describe(Some(&sounds[0].change_sample_rate(line.arg(0)))),
            "frequency" => describe(Some(&sounds[0].change_frequency(line.f32(0)))),
            "channels" => describe(Some(&sounds[0].change_channels(line.arg(0)))),
            "slice" => describe(sounds[0].slice(line.arg(0), line.arg(1)).as_ref()),
            "to_wav" => {
                let file = sounds[0].to_wav();
                hash(&file.iter().map(|x| format!("{x:02x}")).collect::<String>())
            }
            "stretch" => {
                let stretched = time_stretch_processor::stretch(&sounds[0], line.f32(0));
                describe(Some(&stretched))
            }
            "mixer" => {
                mixer = Some(AudioMixer::new(line.arg(0), line.arg(1)));
                return None;
            }
            _ => return mix(line, mixer.as_ref().unwrap(), &sounds),
        };
        Some(result)
    });
}

fn mix(line: &Line, mixer: &AudioMixer, sounds: &[Arc<Pcm>]) -> Option<String> {
    match line.name {
        "put" => {
            let playback = Playback {
                channel: line.arg(1),
                volume: line.f32(2),
                pitch: line.f32(3),
                is_looped: line.flag(4),
                bus: AudioBus::ALL[line.arg::<usize>(5)],
            };
            let id = mixer.put(sounds[line.arg::<usize>(0)].clone(), playback);
            return Some(id.unwrap_or(-1).to_string());
        }
        "stop" => mixer.stop(&sounds[line.arg::<usize>(0)]),
        "stop_channel" => mixer.stop_channel(&sounds[line.arg::<usize>(0)], line.arg(1)),
        "volume" => mixer.set_volume(&sounds[line.arg::<usize>(0)], line.arg(1), line.f32(2)),
        "volume_id" => mixer.set_volume_by_id(line.arg(0), line.f32(1)),
        "equalizer" => {
            let settings = EqualizerSettings::new(line.flag(0), &line.f32s(1));
            mixer.set_master_equalizer(settings);
        }
        "mix" => {
            let rate = Some(line.arg(2)).filter(|&rate| rate > 0);
            let channels = mixer.channels();
            let mut out = vec![0.0; line.arg::<usize>(0) * channels];
            mixer.mix(&mut out, line.f32(1), rate);
            let playing: Vec<_> = line.expected.split(' ').collect();
            let sound = playing[2].parse::<usize>().unwrap();
            let is_playing = b(mixer.is_playing(&sounds[sound]));
            return Some(format!("{} {is_playing} {sound}", hash(&dump_floats(&out))));
        }
        name => panic!("{name}"),
    }
    None
}

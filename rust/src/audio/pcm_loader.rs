//! 音源ファイルのデコード

use std::fmt;

use log::warn;

use super::pcm::{Pcm, Samples};
use super::wav_reader::WavReader;
use super::{flac_decoder, mp3_decoder, ogg_decoder};

/// The format a sound is converted to while it is loaded. 0 keeps the one of the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PcmFormat {
    pub channels: i32,
    pub sample_rate: i32,
}

/// Why a sound could not be loaded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcmError(pub(super) String);

impl fmt::Display for PcmError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PcmError {}

/// Little endian samples as a decoder returns them: 8 bit is unsigned, 32 bit is floating point.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RawPcm {
    pub channels: i32,
    pub sample_rate: i32,
    pub bits: i32,
    pub data: Vec<u8>,
}

impl RawPcm {
    /// 16 bit samples
    pub fn shorts(channels: i32, sample_rate: i32, samples: &[i16]) -> Self {
        Self {
            channels,
            sample_rate,
            bits: 16,
            data: samples.iter().flat_map(|s| s.to_le_bytes()).collect(),
        }
    }

    /// 終端の無音データを除外する
    fn trim_end(&mut self, name: &str) -> Result<(), PcmError> {
        let frame = (self.channels * self.bits / 8) as usize;
        let unit = if self.channels > 1 {
            self.bits / 4
        } else {
            self.bits / 8
        };
        let mut bytes = self.data.len();
        bytes -= bytes % unit as usize;
        while bytes > frame && self.data[bytes - frame..bytes].iter().all(|&b| b == 0) {
            bytes -= frame;
        }
        if bytes < frame {
            return Err(PcmError(format!("{name} : 0 samples")));
        }
        self.data.truncate(bytes);
        Ok(())
    }

    fn frames(&self) -> usize {
        self.data.len() / (self.channels * (self.bits / 8)) as usize
    }

    fn read(&self, index: usize) -> f64 {
        let at = index * self.bits as usize / 8;
        let data = &self.data;
        match self.bits {
            8 => f64::from(i32::from(data[at]) - 128),
            16 => f64::from(i16::from_le_bytes([data[at], data[at + 1]])),
            24 => f64::from(i32::from_le_bytes([0, data[at], data[at + 1], data[at + 2]]) >> 8),
            32 => f64::from(f32::from_le_bytes(data[at..at + 4].try_into().unwrap())),
            _ => 0.0,
        }
    }

    fn write(&mut self, sample: f64) {
        match self.bits {
            8 => self
                .data
                .push((sample as i32).saturating_add(128).clamp(0, 255) as u8),
            16 => {
                let value = (sample as i32).clamp(i16::MIN.into(), i16::MAX.into()) as i16;
                self.data.extend(value.to_le_bytes());
            }
            24 => {
                let value = (sample as i32).clamp(-0x80_0000, 0x7f_ffff);
                self.data.extend(&value.to_le_bytes()[..3]);
            }
            32 => self.data.extend((sample as f32).to_le_bytes()),
            bits => self.data.extend((0..bits / 8).map(|_| 0)),
        }
    }

    /// Every channel of the result plays the first channel of the source.
    fn change_channels(&self, channels: i32) -> Self {
        let mut output = Self {
            channels,
            data: Vec::new(),
            ..*self
        };
        for frame in 0..self.frames() {
            let sample = self.read(frame * self.channels as usize);
            (0..channels).for_each(|_| output.write(sample));
        }
        output
    }

    fn change_sample_rate(&self, sample_rate: i32) -> Self {
        let mut output = Self {
            sample_rate,
            data: Vec::new(),
            ..*self
        };
        let (from, to) = (i64::from(self.sample_rate), i64::from(sample_rate));
        let (frames, width) = (self.frames(), self.channels as usize);
        for frame in 0..frames as i64 * to / from {
            let position = (frame * from / to) as usize;
            let modulo = frame * from % to;
            for channel in 0..width {
                let mut sample = self.read(position * width + channel);
                if modulo != 0 && position + 1 < frames {
                    let next = self.read((position + 1) * width + channel);
                    sample = (sample * (to - modulo) as f64 + next * modulo as f64) / to as f64;
                }
                output.write(sample);
            }
        }
        output
    }

    fn into_pcm(self) -> Result<Pcm, PcmError> {
        let data = &self.data;
        let samples = match self.bits {
            8 => Samples::Byte(data.iter().map(|&b| b.wrapping_sub(128) as i8).collect()),
            16 => Samples::Short(
                data.as_chunks()
                    .0
                    .iter()
                    .map(|&bytes| i16::from_le_bytes(bytes))
                    .collect(),
            ),
            24 => Samples::Float(
                data.as_chunks()
                    .0
                    .iter()
                    .map(|&[a, b, c]| i32::from_le_bytes([0, a, b, c]) as f32 / i32::MAX as f32)
                    .collect(),
            ),
            32 => Samples::Float(
                data.as_chunks()
                    .0
                    .iter()
                    .map(|&bytes| f32::from_le_bytes(bytes))
                    .collect(),
            ),
            bits => return Err(PcmError(format!("{bits} bits per samples isn't supported"))),
        };
        if samples.is_empty() {
            return Err(PcmError("0 samples".into()));
        }
        Ok(Pcm::from_samples(self.channels, self.sample_rate, samples))
    }
}

/// WAV、OGG、MP3、FLACのデータをPCMにする。種類はファイル名の拡張子で決める
pub fn decode(data: &[u8], name: &str, format: PcmFormat) -> Result<Pcm, PcmError> {
    let lower_name = name.to_lowercase();
    let raw = if lower_name.ends_with(".wav") {
        decode_wav(data).inspect_err(|e| warn!("WAV処理中の例外 - file : {name} error : {e}"))
    } else if lower_name.ends_with(".ogg") {
        ogg_decoder::decode(data)
    } else if lower_name.ends_with(".mp3") {
        mp3_decoder::decode(data)
    } else if lower_name.ends_with(".flac") {
        flac_decoder::decode(data)
    } else {
        Err(PcmError("unknown extension".into()))
    };
    let mut raw = raw.map_err(|e| PcmError(format!("{name} : can't convert to PCM : {e}")))?;
    if raw.channels <= 0 || raw.bits < 8 || raw.sample_rate <= 0 {
        return Err(PcmError(format!(
            "{name} : invalid format - {} channels, {} bits, {} Hz",
            raw.channels, raw.bits, raw.sample_rate
        )));
    }
    if ![8, 16, 24, 32].contains(&raw.bits) {
        return raw.into_pcm();
    }
    raw.trim_end(name)?;
    if format.channels != 0 && format.channels != raw.channels {
        raw = raw.change_channels(format.channels);
    }
    if format.sample_rate != 0 && format.sample_rate != raw.sample_rate {
        raw = raw.change_sample_rate(format.sample_rate);
    }
    raw.into_pcm()
}

fn decode_wav(data: &[u8]) -> Result<RawPcm, PcmError> {
    let wav = WavReader::new(data)?;
    match wav.format {
        WavReader::FORMAT_PCM | WavReader::FORMAT_FLOAT => {
            let mut data = wav.data.to_vec();
            if wav.bits == 16 && data.is_empty() {
                // As in the original, a frame of silence for a file that ends at its header
                data.resize(wav.length.min(2 * wav.channels as usize), 0);
            } else if wav.bits == 32 && wav.format == WavReader::FORMAT_PCM {
                for sample in data.as_chunks_mut().0 {
                    *sample = (i32::from_le_bytes(*sample) as f32 / 2_147_483_648.0).to_le_bytes();
                }
            }
            Ok(RawPcm {
                channels: wav.channels,
                sample_rate: wav.sample_rate,
                bits: wav.bits,
                data,
            })
        }
        WavReader::FORMAT_MP3 => mp3_decoder::decode(wav.data),
        format => Err(PcmError(format!("unsupported WAV format ID : {format}"))),
    }
}

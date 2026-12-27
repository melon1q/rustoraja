use std::path::Path;
use std::sync::Arc;

use log::warn;

use super::pcm_loader::{self, PcmFormat};
use crate::song::SongResource;

/// A sample as it is kept in memory.
trait Sample: Copy + Default + PartialEq {
    /// The value at `mod / rate` of the way from one sample to the next
    fn interpolate(from: Self, to: Self, rate: i64, modulo: i64) -> Self;
}

impl Sample for i8 {
    fn interpolate(from: Self, to: Self, rate: i64, modulo: i64) -> Self {
        ((i64::from(from) * (rate - modulo) + i64::from(to) * modulo) / rate) as i8
    }
}

impl Sample for i16 {
    fn interpolate(from: Self, to: Self, rate: i64, modulo: i64) -> Self {
        ((i64::from(from) * (rate - modulo) + i64::from(to) * modulo) / rate) as i16
    }
}

impl Sample for f32 {
    fn interpolate(from: Self, to: Self, rate: i64, modulo: i64) -> Self {
        (from * (rate - modulo) as f32 + to * modulo as f32) / rate as f32
    }
}

/// サンプルデータ。スライスしたPCMと共有する
#[derive(Clone, Debug)]
pub enum Samples {
    /// 8bit
    Byte(Arc<[i8]>),
    /// 16bit
    Short(Arc<[i16]>),
    Float(Arc<[f32]>),
}

/// Runs the same code on the samples, whatever their type.
macro_rules! with_samples {
    ($samples:expr, |$data:ident| $body:expr) => {
        match $samples {
            Samples::Byte($data) => $body,
            Samples::Short($data) => $body,
            Samples::Float($data) => $body,
        }
    };
}

impl Samples {
    pub fn len(&self) -> usize {
        with_samples!(self, |data| data.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The sample as the mixer adds it, scaled by a volume.
    pub fn scaled(&self, index: usize, volume: f32) -> f32 {
        match self {
            Self::Byte(data) => f32::from(data[index]) * volume / 128.0,
            Self::Short(data) => f32::from(data[index]) * volume / f32::from(i16::MAX),
            Self::Float(data) => data[index] * volume,
        }
    }

    fn is_silent(&self, index: usize) -> bool {
        fn is_zero<T: Sample>(data: &[T], index: usize) -> bool {
            data[index] == T::default()
        }
        with_samples!(self, |data| is_zero(data, index))
    }

    fn resample(&self, channels: i32, from: i32, to: i32) -> Self {
        match self {
            Self::Byte(data) => Self::Byte(resample(data, channels, from, to)),
            Self::Short(data) => Self::Short(resample(data, channels, from, to)),
            Self::Float(data) => Self::Float(resample(data, channels, from, to)),
        }
    }

    fn change_channels(&self, from: i32, to: i32) -> Self {
        match self {
            Self::Byte(data) => Self::Byte(change_channels(data, from, to)),
            Self::Short(data) => Self::Short(change_channels(data, from, to)),
            Self::Float(data) => Self::Float(change_channels(data, from, to)),
        }
    }
}

fn resample<T: Sample>(source: &[T], channels: i32, from: i32, to: i32) -> Arc<[T]> {
    let (width, from, to) = (channels as usize, i64::from(from), i64::from(to));
    let frames = (source.len() / width) as i64 * to / from;
    let mut result = Vec::with_capacity(frames.max(0) as usize * width);
    for i in 0..frames {
        let position = (i * from / to) as usize * width;
        let modulo = i * from % to;
        for channel in 0..width {
            let sample = source[position + channel];
            result.push(match source.get(position + width + channel) {
                Some(&next) if modulo != 0 => T::interpolate(sample, next, to, modulo),
                _ => sample,
            });
        }
    }
    result.into()
}

/// Every channel of the result plays the first channel of the source.
fn change_channels<T: Sample>(source: &[T], from: i32, to: i32) -> Arc<[T]> {
    let length = source.len() * to as usize / from as usize;
    let mut result = Vec::with_capacity(length);
    for frame in 0..length / to as usize {
        let sample = source[frame * from as usize];
        result.extend(std::iter::repeat_n(sample, to as usize));
    }
    result.resize(length, T::default());
    result.into()
}

/// PCM音源
#[derive(Clone, Debug)]
pub struct Pcm {
    /// チャンネル数
    pub channels: i32,
    /// サンプリングレート(Hz)
    pub sample_rate: i32,
    /// サンプルデータ
    pub samples: Samples,
    /// サンプルデータの開始位置
    pub start: usize,
    /// サンプルデータの長さ
    pub len: usize,
}

impl Pcm {
    pub fn new(
        channels: i32,
        sample_rate: i32,
        start: usize,
        len: usize,
        samples: Samples,
    ) -> Self {
        Self {
            channels,
            sample_rate,
            samples,
            start,
            len,
        }
    }

    /// A sound that uses all of its samples.
    pub fn from_samples(channels: i32, sample_rate: i32, samples: Samples) -> Self {
        Self::new(channels, sample_rate, 0, samples.len(), samples)
    }

    pub fn from_floats(channels: i32, sample_rate: i32, samples: Vec<f32>) -> Self {
        Self::from_samples(channels, sample_rate, Samples::Float(samples.into()))
    }

    /// 音源ファイルを読み込む。`format` を指定するとその形式に変換する。読めない場合は警告を出す
    pub fn load(resource: &SongResource, format: PcmFormat) -> Option<Self> {
        let name = resource.display_path();
        let pcm = resource
            .read()
            .map_err(|e| e.to_string())
            .and_then(|data| pcm_loader::decode(&data, &name, format).map_err(|e| e.to_string()));
        pcm.inspect_err(|e| warn!("音源の読み込みに失敗しました - file : {name} : {e}"))
            .ok()
    }

    /// Loads the first readable file among the ones [`super::paths`] finds.
    pub fn load_path(path: &Path, format: PcmFormat) -> Option<Self> {
        super::paths(path)
            .iter()
            .find_map(|path| Self::load(&SongResource::from(path.as_path()), format))
    }

    /// サンプリングレートを変更したPCMを返す
    pub fn change_sample_rate(&self, rate: i32) -> Self {
        let samples = self.samples.resample(self.channels, self.sample_rate, rate);
        let scale = |value: usize| value as i64 * i64::from(rate) / i64::from(self.sample_rate);
        self.resized(rate, scale(self.start), scale(self.len), samples)
    }

    /// 再生速度を変更したPCMを返す。基準は1.0
    ///
    /// As in the original, the range is also divided by the sample rate, so that hardly anything
    /// of a sound is left. Nothing uses this at the moment.
    pub fn change_frequency(&self, speed: f32) -> Self {
        let rate = (self.sample_rate as f32 / speed) as i32;
        let samples = self.samples.resample(self.channels, self.sample_rate, rate);
        let scale = |value: usize| (value as f32 / speed / self.sample_rate as f32) as i64;
        self.resized(
            self.sample_rate,
            scale(self.start),
            scale(self.len),
            samples,
        )
    }

    fn resized(&self, sample_rate: i32, start: i64, len: i64, samples: Samples) -> Self {
        let width = self.channels as usize;
        let start = (start as usize).min(samples.len().saturating_sub(1)) / width * width;
        let len = (len as usize).min(samples.len() - start) / width * width;
        Self::new(self.channels, sample_rate, start, len, samples)
    }

    /// チャンネル数を変更したPCMを返す
    pub fn change_channels(&self, channels: i32) -> Self {
        let scale = |value: usize| value * channels as usize / self.channels as usize;
        Self::new(
            channels,
            self.sample_rate,
            scale(self.start),
            scale(self.len),
            self.samples.change_channels(self.channels, channels),
        )
    }

    /// チャンネル数とサンプリングレートをそろえたPCMを返す
    pub(crate) fn to_format(self: Arc<Self>, format: PcmFormat) -> Arc<Self> {
        let mut pcm = self;
        if format.channels != 0 && pcm.channels != format.channels {
            pcm = Arc::new(pcm.change_channels(format.channels));
        }
        if format.sample_rate != 0 && pcm.sample_rate != format.sample_rate {
            pcm = Arc::new(pcm.change_sample_rate(format.sample_rate));
        }
        pcm
    }

    /// 開始時間(us)と再生時間(us)でトリミングしたPCMを返す。終端の無音データは除く。
    /// 再生時間が0なら最後まで。何も残らない場合は `None`
    pub fn slice(&self, start_time: i64, duration: i64) -> Option<Self> {
        let (rate, width) = (i64::from(self.sample_rate), i64::from(self.channels));
        let total = self.len as i64 * 1_000_000 / (rate * width);
        let duration = if duration == 0 || start_time.saturating_add(duration) > total {
            (total - start_time).max(0)
        } else {
            duration
        };
        let start = self.start + usize::try_from(start_time * rate / 1_000_000 * width).ok()?;
        let mut length = usize::try_from(duration * rate / 1_000_000 * width).ok()?;
        let width = width as usize;
        while length > width && (0..width).all(|i| self.samples.is_silent(start + length - i - 1)) {
            length -= width;
        }
        let samples = self.samples.clone();
        (length > 0).then(|| Self::new(self.channels, self.sample_rate, start, length, samples))
    }

    /// 16bitのWAVファイルにする。1 を超える値は折り返さず上限で止める。
    /// Values beyond full scale are clamped, not wrapped.
    pub fn to_wav(&self) -> Vec<u8> {
        let length = (self.len * 2) as u32;
        let (channels, rate) = (self.channels as u32, self.sample_rate as u32);
        let mut file = Vec::with_capacity(44 + self.len * 2);
        file.extend(b"RIFF");
        file.extend((length + 36).to_le_bytes());
        file.extend(b"WAVEfmt ");
        file.extend(16u32.to_le_bytes());
        file.extend((1 | (channels << 16)).to_le_bytes());
        file.extend(rate.to_le_bytes());
        file.extend((rate * channels * 2).to_le_bytes());
        file.extend(((channels * 2) | (16 << 16)).to_le_bytes());
        file.extend(b"data");
        file.extend(length.to_le_bytes());
        for i in self.start..self.start + self.len {
            let sample = match &self.samples {
                Samples::Byte(data) => i16::from(data[i]) << 8,
                Samples::Short(data) => data[i],
                Samples::Float(data) => (data[i].clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16,
            };
            file.extend(sample.to_le_bytes());
        }
        file
    }

    /// The samples of the sound between -1 and 1.
    pub fn to_floats(&self) -> Vec<f32> {
        let range = self.start..self.start + self.len;
        match &self.samples {
            Samples::Byte(data) => data[range].iter().map(|&s| f32::from(s) / 128.0).collect(),
            Samples::Short(data) => data[range]
                .iter()
                .map(|&s| f32::from(s) / f32::from(i16::MAX))
                .collect(),
            Samples::Float(data) => data[range].to_vec(),
        }
    }
}

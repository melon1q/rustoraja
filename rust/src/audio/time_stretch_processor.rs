//! オフラインの PCM タイムストレッチ処理(WSOLA)。ピッチを変えずに長さを 1 / rate 倍にする。
//!
//! 全チャンネルに同じつなぎ目を使うので、左右の音がずれたり入れ替わったりしない。
//! 音の頭はそのまま残し、音を途中で切らない。
//!
//! Offline pitch-preserving time stretch (WSOLA): the length becomes 1 / rate.
//! Every channel uses the same splice points, so stereo stays in place; the attack is kept and the
//! sound is never cut short.

use std::sync::Arc;

use super::Pcm;
use crate::java_math::round_half_up;

/// つなぐ区間の長さ(ms) / Length of each copied sequence
pub const SEQUENCE_MS: i32 = 82;
/// つなぎ目を探す幅(ms) / Width of the search for the best splice
pub const SEEK_MS: i32 = 28;
/// クロスフェードの長さ(ms) / Cross-fade length
pub const OVERLAP_MS: i32 = 12;

pub fn stretch(pcm: &Arc<Pcm>, rate: f32) -> Arc<Pcm> {
    let is_valid = rate > 0.0 && rate != 1.0 && pcm.channels > 0 && pcm.sample_rate > 0;
    if !is_valid || pcm.len < pcm.channels as usize {
        return pcm.clone();
    }
    let channels = pcm.channels as usize;
    let stretched = stretch_samples(&pcm.to_floats(), channels, pcm.sample_rate, rate.into());
    // クリッピング回避のため浮動小数点数で保持する。 / Kept as float so nothing clips here.
    Arc::new(Pcm::from_floats(pcm.channels, pcm.sample_rate, stretched))
}

/// Interleaved samples, silent outside of their range
struct Source<'a> {
    samples: &'a [f32],
    channels: usize,
    frames: i64,
}

impl Source<'_> {
    fn sample(&self, frame: i64, channel: usize) -> f32 {
        if (0..self.frames).contains(&frame) {
            self.samples[frame as usize * self.channels + channel]
        } else {
            0.0
        }
    }

    /// Copies frames; outside the source is silence
    fn copy(&self, from: i64, output: &mut [f32]) {
        for (i, frame) in output.chunks_mut(self.channels).enumerate() {
            for (channel, sample) in frame.iter_mut().enumerate() {
                *sample = self.sample(from + i as i64, channel);
            }
        }
    }
}

/// インターリーブされたサンプルを伸縮する。`tempo` は再生速度で、2 なら半分の長さ
pub fn stretch_samples(samples: &[f32], channels: usize, sample_rate: i32, tempo: f64) -> Vec<f32> {
    let frames = samples.len() / channels;
    let source = Source {
        samples,
        channels,
        frames: frames as i64,
    };
    let to_frames = |millis: i32| (i64::from(sample_rate) * i64::from(millis) / 1000) as usize;
    let sequence = to_frames(SEQUENCE_MS).max(8);
    let overlap = to_frames(OVERLAP_MS).min(sequence / 4).max(2);
    let seek = to_frames(SEEK_MS).max(1);
    let hop = sequence - overlap;
    let skip = tempo * hop as f64;

    let mono: Vec<f32> = samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().fold(0.0, |sum, &x| sum + x))
        .collect();
    let steps = (frames as f64 / skip).ceil() as usize + 1;
    let mut out = vec![0.0f32; (steps * hop + overlap) * channels];
    let mut mid = vec![0.0f32; overlap * channels];
    let mut reference = vec![0.0f32; overlap];
    let mut written = 0;
    // 写す区間の中央が時間どおりの位置になるようにずらす。音の位置のずれが最大でも半分になる。
    // Shifts each sequence so its middle, not its start, lands on the nominal time: halves the
    // worst timing error.
    let centre = sequence as f64 / 2.0 * (tempo - 1.0);
    for step in 0..steps {
        let target = &mut out[written * channels..(written + hop) * channels];
        let (fade, rest) = target.split_at_mut(overlap * channels);
        let start = if step == 0 {
            // 音の頭はクロスフェードせずにそのまま使う。 / The attack is copied as is, without a fade-in.
            source.copy(0, fade);
            0
        } else {
            let position = round_half_up(step as f64 * skip + centre);
            let start = best_start(&mono, &reference, position - seek as i64 / 2, seek);
            for (i, frame) in fade.chunks_mut(channels).enumerate() {
                let fade_in = i as f32 / overlap as f32;
                for (channel, sample) in frame.iter_mut().enumerate() {
                    let x = source.sample(start + i as i64, channel);
                    *sample = mid[i * channels + channel] * (1.0 - fade_in) + x * fade_in;
                }
            }
            start
        };
        source.copy(start + overlap as i64, rest);
        source.copy(start + hop as i64, &mut mid);
        for (i, frame) in mid.chunks(channels).enumerate() {
            // 端ほど軽く重み付けして、つなぎ目の中央で波形を合わせる。 / Weighted toward the middle of the fade.
            let sum = frame.iter().fold(0.0, |sum, &x| sum + x);
            reference[i] = sum * i as f32 * (overlap - i) as f32;
        }
        written += hop;
    }
    out[written * channels..].copy_from_slice(&mid);
    written += overlap;
    // 長さは 1 / tempo 倍。ただし鳴っている音は切らない。 / 1 / tempo of the length, never cutting a sound short.
    let sounding = out
        .iter()
        .rposition(|&x| x != 0.0)
        .map_or(0, |i| i / channels + 1);
    let nominal = round_half_up(frames as f64 / tempo) as usize;
    out.truncate(written.min(nominal.max(sounding)) * channels);
    out
}

/// つなぎ目の波形がいちばん似ている開始位置 / The start whose waveform matches the previous tail best
fn best_start(mono: &[f32], reference: &[f32], from: i64, seek: usize) -> i64 {
    let at = |frame: usize| mono.get(frame).copied().unwrap_or(0.0);
    let from = from.max(0) as usize;
    let overlap = reference.len();
    let reference_energy = reference.iter().fold(0.0, |sum, &r| sum + f64::from(r * r));
    if reference_energy < 1e-12 {
        // 無音のあとは時間どおりの位置を使う。 / After silence, keep the nominal position.
        return (from + seek / 2) as i64;
    }
    let mut energy = (0..overlap).fold(0.0, |sum, i| {
        let x = at(from + i);
        sum + f64::from(x * x)
    });
    let mut best = from + seek / 2;
    let mut best_score = f64::NEG_INFINITY;
    for offset in 0..seek {
        let start = from + offset;
        let correlation =
            (1..overlap).fold(0.0, |sum, i| sum + f64::from(reference[i] * at(start + i)));
        let normalized = correlation / (energy.max(1e-12) * reference_energy).sqrt();
        let centre = (2 * offset as i64 - seek as i64) as f64 / seek as f64;
        let score = (normalized + 0.1) * (1.0 - 0.25 * centre * centre);
        if score > best_score {
            best_score = score;
            best = start;
        }
        let (leaving, entering) = (at(start), at(start + overlap));
        // Not `f64::max`, which would drop a NaN
        let change = energy - f64::from(leaving * leaving) + f64::from(entering * entering);
        energy = if change < 0.0 { 0.0 } else { change };
    }
    best as i64
}

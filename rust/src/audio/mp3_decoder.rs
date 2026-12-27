use nanomp3_core::{DecodeError, Decoder, MAX_SAMPLES_PER_FRAME};

use super::pcm_loader::{PcmError, RawPcm};

/// Decodes every frame of an MP3 stream, the first ones included: nothing is cut off for the
/// delay of the encoder, so that charts keep their timing.
pub(super) fn decode(data: &[u8]) -> Result<RawPcm, PcmError> {
    let mut rest = &data[id3_length(data).min(data.len())..];
    let mut decoder = Decoder::new();
    let mut buffer = [0i16; MAX_SAMPLES_PER_FRAME];
    let mut samples = Vec::new();
    let mut format = None;
    while !rest.is_empty() {
        let (consumed, result) = decoder.decode(rest, &mut buffer);
        if consumed == 0 {
            break;
        }
        rest = &rest[consumed.min(rest.len())..];
        let info = match &result {
            Ok(info) => info,
            Err(DecodeError::NoFrame) => continue,
            // The frame still takes its time
            Err(e) => {
                buffer.fill(0);
                match e.frame_info() {
                    Some(info) => info,
                    None => continue,
                }
            }
        };
        let source = usize::from(info.channels.num());
        let (channels, _) = *format.get_or_insert((source, info.sample_rate));
        let frames = match info.samples_produced {
            0 if info.layer == 1 => 384,
            0 if info.layer == 3 && info.sample_rate < 32000 => 576,
            0 => 1152,
            frames => frames,
        };
        for frame in buffer[..frames * source].chunks(source) {
            samples.extend((0..channels).map(|channel| frame[channel.min(source - 1)]));
        }
    }
    let (channels, sample_rate) = format.ok_or_else(|| PcmError("no MP3 frame".into()))?;
    Ok(RawPcm::shorts(
        channels as i32,
        sample_rate as i32,
        &samples,
    ))
}

/// Length of the ID3v2 tag at the start
fn id3_length(data: &[u8]) -> usize {
    match data {
        [b'I', b'D', b'3', _, _, _, size @ ..] if size.len() >= 4 => {
            10 + size[..4]
                .iter()
                .fold(0, |length, &b| length << 7 | usize::from(b & 127))
        }
        _ => 0,
    }
}

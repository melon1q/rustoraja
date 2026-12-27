use std::io::Cursor;

use lewton::inside_ogg::OggStreamReader;

use super::pcm_loader::{PcmError, RawPcm};

/// Decodes an Ogg Vorbis file. A broken file is played up to the damage.
pub(super) fn decode(data: &[u8]) -> Result<RawPcm, PcmError> {
    let mut reader =
        OggStreamReader::new(Cursor::new(data)).map_err(|e| PcmError(e.to_string()))?;
    let channels = usize::from(reader.ident_hdr.audio_channels);
    let sample_rate = reader.ident_hdr.audio_sample_rate;
    let mut samples: Vec<i16> = Vec::new();
    while let Ok(Some(packet)) = reader.read_dec_packet_generic::<Vec<Vec<f32>>>() {
        for frame in 0..packet.first().map_or(0, Vec::len) {
            samples.extend(packet.iter().map(|channel| to_short(channel[frame])));
        }
    }
    Ok(RawPcm::shorts(
        channels as i32,
        sample_rate as i32,
        &samples,
    ))
}

fn to_short(sample: f32) -> i16 {
    (f64::from(sample) * 32767.0) as i16
}

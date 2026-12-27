use claxon::FlacReader;

use super::pcm_loader::{PcmError, RawPcm};

/// Decodes a FLAC file.
pub(super) fn decode(data: &[u8]) -> Result<RawPcm, PcmError> {
    let mut reader = FlacReader::new(data).map_err(|e| PcmError(e.to_string()))?;
    let info = reader.streaminfo();
    let mut output = RawPcm {
        channels: info.channels as i32,
        sample_rate: info.sample_rate as i32,
        bits: info.bits_per_sample as i32,
        data: Vec::new(),
    };
    for sample in reader.samples() {
        let sample = sample.map_err(|e| PcmError(e.to_string()))?;
        match output.bits {
            8 => output.data.push((sample + 128) as u8),
            16 => output.data.extend((sample as i16).to_le_bytes()),
            24 => output.data.extend(&sample.to_le_bytes()[..3]),
            bits => return Err(PcmError(format!("{bits} bit FLAC isn't supported"))),
        }
    }
    Ok(output)
}

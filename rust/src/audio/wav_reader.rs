use super::pcm_loader::PcmError;

/// WAVファイルのヘッダとサンプルデータ
pub(crate) struct WavReader<'a> {
    pub format: i32,
    pub channels: i32,
    pub sample_rate: i32,
    pub bits: i32,
    /// Bytes of samples according to the header
    pub length: usize,
    /// The samples the file really has
    pub data: &'a [u8],
}

/// Reads on after the end like a stream whose reads return -1.
struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn read(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    fn read_unsigned(&mut self, bytes: u32) -> u32 {
        (0..bytes).fold(0, |value, i| {
            value | u32::from(self.read().unwrap_or(0xff)) << (i * 8)
        })
    }

    fn read_u16(&mut self) -> i32 {
        self.read_unsigned(2) as i32
    }

    fn read_i32(&mut self) -> i32 {
        self.read_unsigned(4) as i32
    }

    fn skip(&mut self, count: i32) -> Result<(), PcmError> {
        let count = usize::try_from(count).unwrap_or(0);
        self.0 = self
            .0
            .get(count..)
            .ok_or_else(|| PcmError("Unable to skip.".into()))?;
        Ok(())
    }

    fn expect(&mut self, id: &[u8; 4], message: &str) -> Result<(), PcmError> {
        // The original stops at the first difference, which no one can see
        if id.iter().all(|&c| self.read() == Some(c)) {
            Ok(())
        } else {
            Err(PcmError(message.into()))
        }
    }

    /// Finds a chunk and returns its length. Some writers leave out the padding byte after a
    /// chunk of an odd length, so a zero in its place is skipped only if it is there.
    fn seek_to_chunk(&mut self, id: &[u8; 4], mut after_odd: bool) -> Result<i32, PcmError> {
        loop {
            let mut first = self.read();
            if after_odd && first == Some(0) {
                first = self.read();
            }
            let name = [first, self.read(), self.read(), self.read()];
            let length = self.read_i32();
            if length == -1 {
                let id = String::from_utf8_lossy(id);
                return Err(PcmError(format!("Chunk not found: {id}")));
            }
            if name == id.map(Some) {
                return Ok(length);
            }
            self.skip(length)?;
            after_odd = length & 1 != 0;
        }
    }
}

impl<'a> WavReader<'a> {
    pub const FORMAT_PCM: i32 = 1;
    pub const FORMAT_FLOAT: i32 = 3;
    pub const FORMAT_MP3: i32 = 85;
    /// The real format is in the sub format
    const FORMAT_EXTENSIBLE: i32 = 0xFFFE;

    pub fn new(file: &'a [u8]) -> Result<Self, PcmError> {
        let mut input = Input(file);
        input.expect(b"RIFF", "RIFF header not found")?;
        input.skip(4)?;
        input.expect(b"WAVE", "Invalid wave file header")?;
        let fmt_length = input.seek_to_chunk(b"fmt ", false)?;
        let mut format = input.read_u16();
        let channels = input.read_u16();
        let sample_rate = input.read_i32();
        input.skip(6)?;
        let bits = input.read_u16();
        if format == Self::FORMAT_EXTENSIBLE && fmt_length >= 26 {
            input.skip(8)?;
            format = input.read_u16();
            input.skip(fmt_length - 26)?;
        } else {
            input.skip(fmt_length.saturating_sub(16))?;
        }
        let length = input.seek_to_chunk(b"data", fmt_length & 1 != 0)?;
        let length =
            usize::try_from(length).map_err(|_| PcmError(format!("data length {length}")))?;
        Ok(Self {
            format,
            channels,
            sample_rate,
            bits,
            length,
            data: &input.0[..length.min(input.0.len())],
        })
    }
}

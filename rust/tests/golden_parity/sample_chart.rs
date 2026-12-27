use std::io::Read;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::bms::model::{BmsModel, ByteArrayChartSource, ChartInformation, decoder_for};
use flate2::read::GzDecoder;

use crate::Line;

/// The chart of a "chart" line, which both sides decode.
#[derive(Default)]
pub struct SampleChart(Option<ChartInformation>);

impl SampleChart {
    pub fn new(line: &Line) -> Self {
        let packed = BASE64_URL_SAFE_NO_PAD.decode(line.args[4]).unwrap();
        let mut data = Vec::new();
        GzDecoder::new(&packed[..]).read_to_end(&mut data).unwrap();
        let source = ByteArrayChartSource::new(Some(line.args[1].into()), data);
        let randoms = line.optional(3, |list| {
            crate::list(list).map(|n| n.parse().unwrap()).collect()
        });
        let info = ChartInformation::new(source, line.arg(2), randoms);
        Self(Some(info))
    }

    /// A new model at each call.
    pub fn decode(&self) -> BmsModel {
        let info = self.0.as_ref().expect("a chart line comes first");
        let mut decoder = decoder_for(info.source.location().unwrap()).unwrap();
        decoder.decode(info).unwrap()
    }
}

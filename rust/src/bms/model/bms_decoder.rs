use md5::Md5;
use sha2::{Digest, Sha256};

use super::bms_model::print_log;
use super::command_word::COMMAND_WORDS;
use super::section::{Section, StartedLongNote, Tables, TimeLineBuilder, UNDEFINED, to_id};
use super::{
    BmsModel, ByteArrayChartSource, ChartDecoder, ChartInformation, DecodeLog, Encoding, Mode,
    TotalType, parse_int36, parse_int62,
};
use crate::java_random::JavaRandom;
use crate::java_text::{parse_double, parse_int, trim};

/// 番号付きヘッダーの最大数 (62 * 62)
const MAX_IDS: usize = 62 * 62;
/// 文字コードの判別に使用するデータの長さ
const ENCODING_SAMPLE_LENGTH: usize = 65536;

/// BMS ファイルをデコードする
#[derive(Debug, Default)]
pub struct BmsDecoder {
    log: Vec<DecodeLog>,
}

impl BmsDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// `data` をデコードする。`randoms` が `None` の場合は `#RANDOM` の値をランダムに選択する
    pub fn decode_bytes(
        &mut self,
        data: &[u8],
        location: Option<&str>,
        is_pms: bool,
        lntype: i32,
        randoms: Option<Vec<i32>>,
    ) -> Option<BmsModel> {
        let source = ByteArrayChartSource::new(location.map(str::to_string), data);
        self.decode_data(
            &ChartInformation::new(source, lntype, randoms),
            data,
            is_pms,
        )
    }

    fn decode_data(
        &mut self,
        info: &ChartInformation,
        data: &[u8],
        is_pms: bool,
    ) -> Option<BmsModel> {
        self.log.clear();
        let result = self.parse(info, data, is_pms);
        print_log(info.source.location(), &self.log);
        match result {
            Ok(model) => Some(model),
            Err(message) => {
                let location = info.source.location().unwrap_or("null");
                log::error!("{location}:BMSファイル解析失敗: {message}");
                None
            }
        }
    }

    fn warn(&mut self, message: impl Into<String>) {
        self.log.push(DecodeLog::warning(message));
    }

    fn parse(
        &mut self,
        info: &ChartInformation,
        data: &[u8],
        is_pms: bool,
    ) -> Result<BmsModel, &'static str> {
        let encoding = Encoding::detect(&data[..data.len().min(ENCODING_SAMPLE_LENGTH)]);
        let text = encoding.decode(data);
        let lines = split_lines(&text);

        let mut model = BmsModel::new(if is_pms { Mode::Popn9K } else { Mode::Beat5K });
        self.parse_base(&mut model, &lines);

        let mut header = Header::new();
        for line in &lines {
            self.parse_line(&mut model, &mut header, info, line)?;
        }
        if !header.skip.is_empty() {
            self.warn("#IFに対応する#ENDIFが定義されていません");
        }
        self.make_time_lines(&mut model, &header)?;

        model.md5 = to_hex(&Md5::digest(data));
        model.sha256 = to_hex(&Sha256::digest(data));
        let randoms = info.selected_randoms.clone().unwrap_or(header.selected);
        model.chart_information = Some(ChartInformation {
            source: info.source.clone(),
            lntype: info.lntype,
            selected_randoms: Some(randoms),
        });
        Ok(model)
    }

    /// 番号の解釈が変わるため、`#BASE` は他のヘッダーより先に処理する
    fn parse_base(&mut self, model: &mut BmsModel, lines: &[&[u16]]) {
        for line in lines {
            if !matches_reserve_word(line, "BASE") || line[0] != u16::from(b'#') {
                continue;
            }
            if line.len() == 5 {
                self.warn("#BASEに数字が定義されていません");
                continue;
            }
            if line[5] != u16::from(b' ') {
                continue;
            }
            match parse_int(&argument(line, 6)) {
                Some(base @ (36 | 62)) => model.set_base(base),
                base => {
                    model.set_base(36);
                    self.warn(match base {
                        Some(_) => "#BASEに無効な数字が定義されています",
                        None => "#BASEに数字が定義されていません",
                    });
                }
            }
        }
    }

    fn parse_line(
        &mut self,
        model: &mut BmsModel,
        header: &mut Header,
        info: &ChartInformation,
        line: &[u16],
    ) -> Result<(), &'static str> {
        if line.len() < 2 {
            return Ok(());
        }
        const SHARP: u16 = b'#' as u16;
        const PERCENT: u16 = b'%' as u16;
        const AT: u16 = b'@' as u16;
        match line[0] {
            SHARP => {}
            PERCENT | AT => {
                let space = line.iter().position(|&c| c == u16::from(b' '));
                if let Some(space) = space.filter(|&space| line.len() > space + 1) {
                    let name = String::from_utf16_lossy(&line[1..space]);
                    let value = String::from_utf16_lossy(&line[space + 1..]);
                    model.values.insert(name, value);
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        if self.parse_control(header, info, line)? || header.skip.last() == Some(&true) {
            return Ok(());
        }
        if line[1] < 0x80 && (line[1] as u8).is_ascii_digit() && line.len() > 6 {
            let digit = |c: u16| {
                let value = c.wrapping_sub(b'0'.into());
                (value < 10).then_some(usize::from(value))
            };
            match (digit(line[1]), digit(line[2]), digit(line[3])) {
                (Some(d1), Some(d2), Some(d3)) => {
                    let section = d1 * 100 + d2 * 10 + d3;
                    if header.sections.len() <= section {
                        header.sections.resize(section + 1, Vec::new());
                    }
                    header.sections[section].push(line.to_vec());
                }
                _ => self.warn(format!("小節に数字が定義されていません : {}", text(line))),
            }
            return Ok(());
        }
        if let Err(message) = self.parse_definition(model, header, line) {
            self.warn(format!("{message} : {}", text(line)));
        }
        Ok(())
    }

    /// `#RANDOM` などの制御構文を処理する。`line` が制御構文かどうかを返す
    fn parse_control(
        &mut self,
        header: &mut Header,
        info: &ChartInformation,
        line: &[u16],
    ) -> Result<bool, &'static str> {
        if matches_reserve_word(line, "RANDOM") {
            let Some(max) = parse_int(&argument(line, 8)) else {
                self.warn("#RANDOMに数字が定義されていません");
                return Ok(true);
            };
            let index = header.random_count;
            header.random_count += 1;
            let value = match &info.selected_randoms {
                Some(selected) => *selected
                    .get(index)
                    .ok_or("#RANDOMの選択値が不足しています")?,
                None => {
                    let value = (header.random.next_double() * f64::from(max)) as i32;
                    let value = value.wrapping_add(1);
                    header.selected.push(value);
                    value
                }
            };
            header.randoms.push(value);
        } else if matches_reserve_word(line, "IF") {
            match (header.randoms.last(), parse_int(&argument(line, 4))) {
                (None, _) => self.warn("#IFに対応する#RANDOMが定義されていません"),
                (_, None) => self.warn("#IFに数字が定義されていません"),
                (Some(&random), Some(value)) => header.skip.push(random != value),
            }
        } else if matches_reserve_word(line, "ENDIF") {
            if header.skip.pop().is_none() {
                self.warn(format!("ENDIFに対応するIFが存在しません: {}", text(line)));
            }
        } else if matches_reserve_word(line, "ENDRANDOM") {
            if header.randoms.pop().is_none() {
                self.warn(format!(
                    "ENDRANDOMに対応するRANDOMが存在しません: {}",
                    text(line)
                ));
            }
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// 番号付きヘッダーとその他のヘッダーを処理する
    fn parse_definition(
        &mut self,
        model: &mut BmsModel,
        header: &mut Header,
        line: &[u16],
    ) -> Result<(), &'static str> {
        let base = model.base();
        let id_at = |index: usize| {
            let char_at = |index: usize| {
                char::from_u32(line[index].into()).unwrap_or(char::REPLACEMENT_CHARACTER)
            };
            let (c1, c2) = (char_at(index), char_at(index + 1));
            if base == 62 {
                parse_int62(c1, c2)
            } else {
                parse_int36(c1, c2)
            }
        };
        let file = || argument(line, 7).replace('\\', "/");
        if matches_reserve_word(line, "BPM") {
            const NOT_POSITIVE: &str = "0以下のBPMはサポートされていません";
            if line.len() == 4 || line[4] == u16::from(b' ') {
                let bpm =
                    parse_double(&argument(line, 5)).ok_or("#BPMに数字が定義されていません")?;
                model.bpm = positive(bpm).ok_or(NOT_POSITIVE)?;
            } else {
                let bpm =
                    parse_double(&argument(line, 7)).ok_or("#BPMxxに数字が定義されていません")?;
                let bpm = positive(bpm).ok_or(NOT_POSITIVE)?;
                let id = id_at(4).ok_or("#BPMxxの番号が不正です")?;
                header.tables.bpm.insert(id, bpm);
            }
        } else if matches_reserve_word(line, "WAV") {
            if line.len() < 8 {
                return Err("#WAVxxは不十分な定義です");
            }
            let id = id_at(4).ok_or("#WAVxxの番号が不正です")?;
            header.wav_ids[id as usize] = header.wav_list.len() as i32;
            header.wav_list.push(file());
        } else if matches_reserve_word(line, "BMP") {
            if line.len() < 8 {
                return Err("#BMPxxは不十分な定義です");
            }
            let id = id_at(4).ok_or("#BMPxxの番号が不正です")?;
            header.bga_ids[id as usize] = header.bga_list.len() as i32;
            header.bga_list.push(file());
        } else if matches_reserve_word(line, "STOP") {
            if line.len() < 9 {
                return Err("#STOPxxは不十分な定義です");
            }
            let stop =
                parse_double(&argument(line, 8)).ok_or("#STOPxxに数字が定義されていません")?;
            let mut stop = stop / 192.0;
            if stop < 0.0 {
                stop = stop.abs();
                self.warn(format!(
                    "#negative STOPはサポートされていません : {}",
                    text(line)
                ));
            }
            let id = id_at(5).ok_or("#STOPxxの番号が不正です")?;
            header.tables.stop.insert(id, stop);
        } else if matches_reserve_word(line, "SCROLL") {
            if line.len() < 11 {
                return Err("#SCROLLxxは不十分な定義です");
            }
            let scroll =
                parse_double(&argument(line, 10)).ok_or("#SCROLLxxに数字が定義されていません")?;
            let id = id_at(7).ok_or("#SCROLLxxの番号が不正です")?;
            header.tables.scroll.insert(id, scroll);
        } else if matches_reserve_word(line, "SPEED") {
            if line.len() < 10 {
                return Err("#SPEEDxxは不十分な定義です");
            }
            let speed =
                parse_double(&argument(line, 9)).ok_or("#SPEEDxxに数字が定義されていません")?;
            let id = id_at(6).ok_or("#SPEEDxxの番号が不正です")?;
            header.tables.speed.insert(id, speed);
        } else if let Some((name, command)) = COMMAND_WORDS
            .iter()
            .find(|(name, _)| line.len() > name.len() + 2 && matches_reserve_word(line, name))
        {
            command(model, &argument(line, name.len() + 2))?;
        }
        Ok(())
    }

    fn make_time_lines(
        &mut self,
        model: &mut BmsModel,
        header: &Header,
    ) -> Result<(), &'static str> {
        model.wav_list.clone_from(&header.wav_list);
        model.bga_list.clone_from(&header.bga_list);
        let mut sections: Vec<Section> = Vec::with_capacity(header.sections.len());
        for lines in &header.sections {
            let section =
                Section::new(model, sections.last(), lines, &header.tables, &mut self.log);
            sections.push(section);
        }
        let mut builder = TimeLineBuilder::new(model, &header.wav_ids, &header.bga_ids);
        for section in &sections {
            section.make_time_lines(&mut builder, &mut self.log);
        }
        let TimeLineBuilder {
            mut timelines,
            positions,
            started_long_notes,
            undefined_wavs,
            ..
        } = builder;
        if !undefined_wavs.is_empty() {
            let ids: Vec<_> = undefined_wavs
                .iter()
                .map(|&id| to_id(id, model.base()))
                .collect();
            self.warn(format!("未定義の#WAVを参照しています : {}", ids.join(", ")));
        }
        if timelines[0].bpm == 0.0 {
            let message = "開始BPMが定義されていないため、BMS解析に失敗しました";
            self.log.push(DecodeLog::error(message));
            return Err(message);
        }
        for (lane, started) in started_long_notes.iter().enumerate() {
            let Some(started) = started else { continue };
            self.warn(format!(
                "曲の終端までにLN終端定義されていないLNがあります。lane:{}",
                lane + 1
            ));
            if let StartedLongNote::Note(note) = *started
                && let Some(&(_, start)) = positions.get(model.notes[note].section)
            {
                timelines[start].set_note(&mut model.notes, lane, None);
            }
        }
        let mut timelines: Vec<_> = timelines.into_iter().map(Some).collect();
        model.timelines = positions
            .entries()
            .iter()
            .filter_map(|&(_, (_, index))| timelines[index].take())
            .collect();
        self.check(model);
        Ok(())
    }

    fn check(&mut self, model: &BmsModel) {
        if model.total_type != TotalType::Bms {
            self.warn("TOTALが未定義です");
        }
        if model.total <= 60.0 {
            self.warn("TOTAL値が少なすぎます");
        }
        let end = model.timelines.last().map_or(0, |last| last.time());
        if end >= model.last_time().wrapping_add(30000) {
            self.warn("最後のノート定義から30秒以上の余白があります");
        }
        if model.player > 1 && model.mode().player() == 1 && model.mode() != Mode::Popn9K {
            self.warn("#PLAYER定義が2以上にもかかわらず2P側のノーツ定義が一切ありません");
        }
        if model.player == 1 && model.mode().player() == 2 {
            self.warn("#PLAYER定義が1にもかかわらず2P側のノーツ定義が存在します");
        }
    }
}

impl ChartDecoder for BmsDecoder {
    fn decode(&mut self, info: &ChartInformation) -> Option<BmsModel> {
        self.log.clear();
        let location = info.source.location();
        match info.source.read() {
            Ok(data) => {
                let is_pms = location.is_some_and(|l| l.to_lowercase().ends_with(".pms"));
                self.decode_data(info, &data, is_pms)
            }
            Err(error) => {
                self.log
                    .push(DecodeLog::error("BMSファイルが見つかりません"));
                let location = location.unwrap_or("null");
                log::error!("{location}:BMSファイル解析中の例外 : {error}");
                None
            }
        }
    }

    fn decode_log(&self) -> &[DecodeLog] {
        &self.log
    }
}

/// 譜面の定義
struct Header {
    wav_list: Vec<String>,
    /// WAV の番号に対応する `wav_list` の位置
    wav_ids: Vec<i32>,
    bga_list: Vec<String>,
    bga_ids: Vec<i32>,
    tables: Tables,
    /// 各小節の行
    sections: Vec<Vec<Vec<u16>>>,
    random: JavaRandom,
    random_count: usize,
    /// ランダムに選択した値
    selected: Vec<i32>,
    /// 有効な `#RANDOM` の値
    randoms: Vec<i32>,
    /// 有効な `#IF` の範囲をスキップするかどうか
    skip: Vec<bool>,
}

impl Header {
    fn new() -> Self {
        Self {
            wav_list: Vec::new(),
            wav_ids: vec![UNDEFINED; MAX_IDS],
            bga_list: Vec::new(),
            bga_ids: vec![UNDEFINED; MAX_IDS],
            tables: Tables::default(),
            sections: vec![Vec::new()],
            random: JavaRandom::from_entropy(),
            random_count: 0,
            selected: Vec::new(),
            randoms: Vec::new(),
            skip: Vec::new(),
        }
    }
}

fn positive(value: f64) -> Option<f64> {
    Some(value).filter(|&value| value > 0.0)
}

fn text(line: &[u16]) -> String {
    String::from_utf16_lossy(line)
}

/// `index` 文字目以降の前後の空白を除いた文字列
fn argument(line: &[u16], index: usize) -> String {
    let argument = line.get(index..).unwrap_or_default();
    trim(&String::from_utf16_lossy(argument)).into()
}

/// 1文字目以降が大文字の予約語 `word` で始まり、かつその後に文字があるかどうか。大文字と小文字を区別しない
fn matches_reserve_word(line: &[u16], word: &str) -> bool {
    line.len() > word.len()
        && line[1..]
            .iter()
            .zip(word.bytes())
            .all(|(&c, word)| c == u16::from(word) || c == u16::from(word) + 32)
}

/// `BufferedReader.readLine`
fn split_lines(text: &[u16]) -> Vec<&[u16]> {
    const CR: u16 = b'\r' as u16;
    const LF: u16 = b'\n' as u16;
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.iter().position(|&c| c == CR || c == LF);
        let end = end.unwrap_or(rest.len());
        lines.push(&rest[..end]);
        rest = match rest[end..] {
            [CR, LF, ..] => &rest[end + 2..],
            [_, ..] => &rest[end + 1..],
            [] => &[],
        };
    }
    lines
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        _ = write!(text, "{byte:02x}");
        text
    })
}

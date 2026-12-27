use std::collections::BTreeSet;

use super::sorted_map::SortedMap;
use super::{
    BmsModel, DecodeLog, Layer, LayerEvent, LayerEventType, LayerSequence, Mode, Note, NoteId,
    NoteKind, TimeLine, parse_int36, parse_int62, to_base62,
};
use crate::java_text::{double_to_string, parse_double};

/// 未定義の WAV または BMP
pub(super) const UNDEFINED: i32 = -2;

const LANE_AUTOPLAY: i32 = 1;
const SECTION_RATE: i32 = 2;
const BPM_CHANGE: i32 = 3;
const BGA_PLAY: i32 = 4;
const POOR_PLAY: i32 = 6;
const LAYER_PLAY: i32 = 7;
const BPM_CHANGE_EXTEND: i32 = 8;
const STOP: i32 = 9;
const SCROLL: i32 = 1020;
const SPEED: i32 = 1033;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoteChannel {
    Key,
    Invisible,
    Long,
    Mine,
}

/// 各プレイヤーの最初のレーンのチャンネル
const NOTE_CHANNELS: [(NoteChannel, [i32; 2]); 4] = [
    (NoteChannel::Key, [36 + 1, 2 * 36 + 1]),
    (NoteChannel::Invisible, [3 * 36 + 1, 4 * 36 + 1]),
    (NoteChannel::Long, [5 * 36 + 1, 6 * 36 + 1]),
    (NoteChannel::Mine, [13 * 36 + 1, 14 * 36 + 1]),
];
const CHANNEL_LANES: i32 = 9;

const NONE: usize = usize::MAX;
const CHANNEL_ASSIGN_BEAT5: [usize; 18] = [
    0, 1, 2, 3, 4, 5, NONE, NONE, NONE, 6, 7, 8, 9, 10, 11, NONE, NONE, NONE,
];
const CHANNEL_ASSIGN_BEAT7: [usize; 18] = [
    0, 1, 2, 3, 4, 7, NONE, 5, 6, 8, 9, 10, 11, 12, 15, NONE, 13, 14,
];
const CHANNEL_ASSIGN_POPN: [usize; 18] = [
    0, 1, 2, 3, 4, NONE, NONE, NONE, NONE, NONE, 5, 6, 7, 8, NONE, NONE, NONE, NONE,
];

/// チャンネルに対応するノートの種類、プレイヤー、レーン
fn note_channel(channel: i32) -> Option<(NoteChannel, usize, usize)> {
    NOTE_CHANNELS.iter().find_map(|&(kind, bases)| {
        let player = bases
            .iter()
            .position(|base| (0..CHANNEL_LANES).contains(&(channel - base)))?;
        Some((kind, player, (channel - bases[player]) as usize))
    })
}

/// 番号付きヘッダーの値
#[derive(Debug, Default)]
pub(super) struct Tables {
    pub bpm: SortedMap<i32, f64>,
    pub stop: SortedMap<i32, f64>,
    pub scroll: SortedMap<i32, f64>,
    pub speed: SortedMap<i32, f64>,
}

/// 小節
pub(super) struct Section<'a> {
    /// 小節の拡大倍率
    rate: f64,
    /// POOR アニメーション
    poor: Vec<i32>,
    number: f64,
    channel_lines: Vec<&'a [u16]>,
    bpm_change: SortedMap<f64, f64>,
    stop: SortedMap<f64, f64>,
    scroll: SortedMap<f64, f64>,
    speed: SortedMap<f64, f64>,
}

fn char_at(line: &[u16], index: usize) -> char {
    char::from_u32(line[index].into()).unwrap_or(char::REPLACEMENT_CHARACTER)
}

fn line_channel(line: &[u16]) -> Option<i32> {
    parse_int36(char_at(line, 4), char_at(line, 5))
}

fn text(line: &[u16]) -> String {
    String::from_utf16_lossy(line)
}

/// コロン以降の2文字ごとの値。不正な値は `None`
fn data(line: &[u16], base: i32) -> impl ExactSizeIterator<Item = Option<i32>> {
    let colon = line.iter().position(|&c| c == u16::from(b':'));
    let data = &line[colon.map_or(0, |colon| colon + 1)..];
    data.as_chunks().0.iter().map(move |pair: &[u16; 2]| {
        let (c1, c2) = (char_at(pair, 0), char_at(pair, 1));
        if base == 62 {
            parse_int62(c1, c2)
        } else {
            parse_int36(c1, c2)
        }
    })
}

/// 0 以外の値とその小節内の位置
fn objects(line: &[u16], base: i32) -> impl Iterator<Item = (f64, i32)> {
    let data = data(line, base);
    let split = data.len() as f64;
    data.enumerate()
        .filter_map(move |(i, value)| Some((i as f64 / split, value.filter(|&value| value > 0)?)))
}

fn has_data(line: &[u16], base: i32) -> bool {
    objects(line, base).next().is_some()
}

fn log_invalid_data(title: &str, line: &[u16], base: i32, log: &mut Vec<DecodeLog>) {
    if data(line, base).any(|value| value.is_none()) {
        let line = text(line);
        log.push(DecodeLog::warning(format!(
            "{title}:チャンネル定義中の不正な値:{line}"
        )));
    }
}

/// 番号のヘッダーでの表記
pub(super) fn to_id(value: i32, base: i32) -> String {
    if base == 62 {
        return to_base62(value);
    }
    let digit = |value: i32| char::from_digit(value as u32, 36).unwrap_or('0');
    [digit(value / 36 % 36), digit(value % 36)]
        .iter()
        .collect::<String>()
        .to_uppercase()
}

/// 62進数で読んだ値を36進数で読み直す
fn as_base36(value: i32, base: i32) -> i32 {
    if base != 62 {
        return value;
    }
    let mut digits = to_base62(value).chars().collect::<Vec<_>>().into_iter();
    let (c1, c2) = (digits.next(), digits.next());
    c1.zip(c2)
        .and_then(|(c1, c2)| parse_int36(c1, c2))
        .unwrap_or(value)
}

impl<'a> Section<'a> {
    pub fn new(
        model: &mut BmsModel,
        previous: Option<&Section>,
        lines: &'a [Vec<u16>],
        tables: &Tables,
        log: &mut Vec<DecodeLog>,
    ) -> Self {
        let base = model.base();
        let mut section = Self {
            rate: 1.0,
            poor: Vec::new(),
            number: previous.map_or(0.0, |previous| previous.number + previous.rate),
            channel_lines: Vec::with_capacity(lines.len()),
            bpm_change: SortedMap::default(),
            stop: SortedMap::default(),
            scroll: SortedMap::default(),
            speed: SortedMap::default(),
        };
        for line in lines {
            let channel = line_channel(line);
            match channel {
                None => log.push(DecodeLog::warning(format!(
                    "チャンネル定義が無効です : {}",
                    text(line)
                ))),
                Some(LANE_AUTOPLAY | BGA_PLAY | LAYER_PLAY) => section.channel_lines.push(line),
                Some(SECTION_RATE) => section.set_rate(line, log),
                Some(BPM_CHANGE) => {
                    for (position, value) in objects(line, base) {
                        let value = as_base36(value, base);
                        let bpm = f64::from(value / 36) * 16.0 + f64::from(value % 36);
                        section.bpm_change.insert(position, bpm);
                    }
                    log_invalid_data(&model.title, line, base, log);
                }
                Some(POOR_PLAY) => {
                    section.set_poor(line, base);
                    log_invalid_data(&model.title, line, base, log);
                }
                Some(channel @ (BPM_CHANGE_EXTEND | STOP | SCROLL | SPEED)) => {
                    let (name, table, changes) = match channel {
                        BPM_CHANGE_EXTEND => ("BPM変化", &tables.bpm, &mut section.bpm_change),
                        STOP => ("STOP", &tables.stop, &mut section.stop),
                        SCROLL => ("SCROLL", &tables.scroll, &mut section.scroll),
                        _ => ("SPEED", &tables.speed, &mut section.speed),
                    };
                    for (position, id) in objects(line, base) {
                        match table.get(id) {
                            Some(&value) => changes.insert(position, value),
                            None => log.push(DecodeLog::warning(format!(
                                "未定義の{name}を参照しています : {}",
                                to_id(id, base)
                            ))),
                        }
                    }
                    log_invalid_data(&model.title, line, base, log);
                }
                Some(_) => {}
            }
            if let Some((_, player, lane)) = channel.and_then(note_channel) {
                section.channel_lines.push(line);
                // 5/10KEY => 7/14KEY
                let is_7key = matches!(lane, 7 | 8);
                if is_7key && has_data(line, base) {
                    match model.mode() {
                        Mode::Beat5K => model.set_mode(Mode::Beat7K),
                        Mode::Beat10K => model.set_mode(Mode::Beat14K),
                        _ => {}
                    }
                }
                // 5/7KEY => 10/14KEY
                if player == 1 && has_data(line, base) {
                    match model.mode() {
                        Mode::Beat5K => model.set_mode(Mode::Beat10K),
                        Mode::Beat7K => model.set_mode(Mode::Beat14K),
                        _ => {}
                    }
                }
            }
        }
        section
    }

    fn set_rate(&mut self, line: &[u16], log: &mut Vec<DecodeLog>) {
        let line = text(line);
        let value = line.split_once(':').map_or(&*line, |(_, value)| value);
        match parse_double(value) {
            Some(rate)
                if rate.is_finite()
                    && rate > 0.0
                    && (self.number + rate).is_finite()
                    && self.number + rate > self.number =>
            {
                self.rate = rate;
            }
            _ => log.push(DecodeLog::warning(format!(
                "小節の拡大率が不正です : {line}"
            ))),
        }
    }

    fn set_poor(&mut self, line: &[u16], base: i32) {
        self.poor = data(line, base).map(Option::unwrap_or_default).collect();
        // アニメーションが単一画像のみの定義の場合、0 を除外する
        let mut ids = self.poor.iter().copied().filter(|&id| id != 0);
        let first = ids.next().unwrap_or(0);
        if ids.all(|id| id == first) {
            self.poor = vec![first];
        }
    }

    /// Section からタイムラインを作成し、`builder` に追加する
    pub fn make_time_lines(&self, builder: &mut TimeLineBuilder, log: &mut Vec<DecodeLog>) {
        let base = builder.model.base();
        let mode = builder.model.mode();
        let assign = match mode {
            Mode::Popn9K => &CHANNEL_ASSIGN_POPN,
            Mode::Beat7K | Mode::Beat14K => &CHANNEL_ASSIGN_BEAT7,
            _ => &CHANNEL_ASSIGN_BEAT5,
        };
        // 小節線追加
        let first = builder.time_line(self.number);
        builder.timelines[first].section_line = true;
        if !self.poor.is_empty() {
            builder.timelines[first].event_layer = vec![self.poor_layer(builder.bga_ids)];
        }
        self.add_changes(builder);

        for &line in &self.channel_lines {
            let Some(channel) = line_channel(line) else {
                continue;
            };
            let note_channel = note_channel(channel);
            let lane = note_channel.map_or(0, |(_, player, lane)| {
                assign[player * CHANNEL_LANES as usize + lane]
            });
            if lane != NONE {
                for (position, id) in objects(line, base) {
                    let timeline = builder.time_line(self.number + self.rate * position);
                    match note_channel.map(|(kind, ..)| kind) {
                        Some(NoteChannel::Key) => builder.add_note(timeline, lane, id, log),
                        Some(NoteChannel::Invisible) => {
                            let wav = builder.wav(id);
                            let note = builder.model.notes.add(Note::normal(wav));
                            builder.timelines[timeline].set_hidden_note(
                                &mut builder.model.notes,
                                lane,
                                Some(note),
                            );
                        }
                        Some(NoteChannel::Long) => {
                            builder.add_long_note(timeline, lane, id, self.number, log);
                        }
                        Some(NoteChannel::Mine) => {
                            let damage = as_base36(id, base);
                            builder.add_mine_note(timeline, lane, damage, self.number, log);
                        }
                        None if channel == LANE_AUTOPLAY => {
                            let wav = builder.wav(id);
                            let note = builder.model.notes.add(Note::normal(wav));
                            builder.timelines[timeline]
                                .add_background_note(&mut builder.model.notes, note);
                        }
                        None if channel == BGA_PLAY => {
                            builder.timelines[timeline].bga = builder.bga_ids[id as usize];
                        }
                        None => {
                            builder.timelines[timeline].layer = builder.bga_ids[id as usize];
                        }
                    }
                }
            }
            log_invalid_data(&builder.model.title, line, base, log);
        }
    }

    fn poor_layer(&self, bga_ids: &[i32]) -> Layer {
        const POOR_TIME: usize = 500;
        let mut sequence: Vec<_> = (0_usize..)
            .zip(&self.poor)
            .map(|(i, &id)| {
                let time = i * POOR_TIME / self.poor.len();
                let id = match bga_ids[id as usize] {
                    UNDEFINED => -1,
                    id => id,
                };
                LayerSequence::new(time as i64, id)
            })
            .collect();
        sequence.push(LayerSequence::end(POOR_TIME as i64));
        Layer {
            event: LayerEvent {
                event_type: LayerEventType::Miss,
                interval: 1,
            },
            sequence: vec![sequence],
        }
    }

    /// BPM変化、ストップ、スクロール、スピード
    fn add_changes(&self, builder: &mut TimeLineBuilder) {
        #[derive(Clone, Copy)]
        enum Change {
            Speed,
            Scroll,
            Bpm,
            Stop,
        }
        // 同じ位置では Change の順に処理する
        let mut changes: Vec<(f64, Change, f64)> = Vec::new();
        for (change, entries) in [
            (Change::Speed, self.speed.entries()),
            (Change::Scroll, self.scroll.entries()),
            (Change::Bpm, self.bpm_change.entries()),
            (Change::Stop, self.stop.entries()),
        ] {
            changes.extend(
                entries
                    .iter()
                    .map(|&(position, value)| (position, change, value)),
            );
        }
        changes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (position, change, value) in changes {
            let index = builder.time_line(self.number + position * self.rate);
            let timeline = &mut builder.timelines[index];
            match change {
                Change::Speed => timeline.set_speed_object(value),
                Change::Scroll => timeline.scroll = value,
                Change::Bpm => timeline.bpm = value,
                Change::Stop => {
                    timeline.micro_stop = (240_000_000.0 * value / timeline.bpm) as i64;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum StartedLongNote {
    Note(NoteId),
    /// 他のロングノート内で始まったため無視する
    Ignored,
}

/// 譜面のタイムラインを作成順に保持し、小節の位置から取得する
pub(super) struct TimeLineBuilder<'a> {
    pub model: &'a mut BmsModel,
    pub wav_ids: &'a [i32],
    pub bga_ids: &'a [i32],
    pub timelines: Vec<TimeLine>,
    /// 小節の位置に対応する時間(us)とタイムラインの番号
    pub positions: SortedMap<f64, (f64, usize)>,
    /// 各レーンの追加済みのロングノート始点
    long_notes: Vec<Vec<NoteId>>,
    /// 各レーンの終点が未定義のロングノート
    pub started_long_notes: Vec<Option<StartedLongNote>>,
    /// 各レーンの最後にノートを追加したタイムライン
    last_note_timelines: Vec<Option<usize>>,
    pub undefined_wavs: BTreeSet<i32>,
}

impl<'a> TimeLineBuilder<'a> {
    pub fn new(model: &'a mut BmsModel, wav_ids: &'a [i32], bga_ids: &'a [i32]) -> Self {
        let lanes = model.mode().key();
        let mut first = TimeLine::new(0.0, 0, lanes);
        first.bpm = model.bpm;
        let mut positions = SortedMap::default();
        positions.insert(0.0, (0.0, 0));
        Self {
            model,
            wav_ids,
            bga_ids,
            timelines: vec![first],
            positions,
            long_notes: vec![Vec::new(); lanes],
            started_long_notes: vec![None; lanes],
            last_note_timelines: vec![None; lanes],
            undefined_wavs: BTreeSet::new(),
        }
    }

    /// `section` の位置のタイムラインの番号。ない場合は追加する
    fn time_line(&mut self, section: f64) -> usize {
        if let Some(&(_, index)) = self.positions.get(section) {
            return index;
        }
        let &(lower_section, (lower_time, lower)) = self
            .positions
            .lower_entry(section)
            .expect("the first timeline is at 0");
        let lower = &self.timelines[lower];
        let time = lower_time
            + lower.micro_stop as f64
            + 240_000_000.0 * (section - lower_section) / lower.bpm;
        let mut timeline = TimeLine::new(section, time as i64, self.model.mode().key());
        timeline.bpm = lower.bpm;
        timeline.scroll = lower.scroll;
        timeline.speed = lower.speed;
        let index = self.timelines.len();
        self.timelines.push(timeline);
        self.positions.insert(section, (time, index));
        index
    }

    /// `id` の WAV の番号。未定義の場合は記録する
    fn wav(&mut self, id: i32) -> i32 {
        let wav = self.wav_ids[id as usize];
        if wav == UNDEFINED {
            self.undefined_wavs.insert(id);
        }
        wav
    }

    fn set_note(&mut self, timeline: usize, lane: usize, note: Option<NoteId>) {
        self.timelines[timeline].set_note(&mut self.model.notes, lane, note);
    }

    fn add_note(&mut self, timeline: usize, lane: usize, id: i32, log: &mut Vec<DecodeLog>) {
        let time = self.timelines[timeline].time();
        if self.timelines[timeline].note(lane).is_some() {
            log.push(DecodeLog::warning(format!(
                "通常ノート追加時に衝突が発生しました : {}:{time}",
                lane + 1
            )));
        }
        if id == self.model.lnobj {
            self.end_long_note(timeline, lane, log);
            return;
        }
        let wav = self.wav(id);
        let note = self.model.notes.add(Note::normal(wav));
        self.set_note(timeline, lane, Some(note));
        self.last_note_timelines[lane] = Some(timeline);
    }

    /// 直前のノートを `timeline` で終わるロングノートにする
    fn end_long_note(&mut self, timeline: usize, lane: usize, log: &mut Vec<DecodeLog>) {
        let section = self.timelines[timeline].section();
        let start = self.last_note_timelines[lane]
            .filter(|&start| self.timelines[start].section() < section)
            .and_then(|start| Some((start, self.timelines[start].note(lane)?)));
        let Some((start_timeline, start)) = start else {
            log.push(DecodeLog::warning(format!(
                "LNオブジェクトに対応する始点のノートがありません。レーン: {} - Time(ms):{}",
                lane + 1,
                self.timelines[timeline].time()
            )));
            return;
        };
        let start = match self.model.notes[start].kind {
            NoteKind::Normal => {
                let mut note = Note::long(self.model.notes[start].wav);
                if let Some(long) = note.long_note_mut() {
                    long.note_type = self.model.lnmode;
                }
                let start = self.model.notes.add(note);
                self.set_note(start_timeline, lane, Some(start));
                start
            }
            NoteKind::Long(long) if long.pair.is_none() => {
                log.push(DecodeLog::warning(format!(
                    "LNレーンで開始定義し、LNオブジェクトで終端定義しています。レーン: {} - Section : {} - {}",
                    lane + 1,
                    double_to_string(self.timelines[start_timeline].section()),
                    double_to_string(section)
                )));
                self.started_long_notes[lane] = None;
                start
            }
            _ => {
                log.push(DecodeLog::warning(format!(
                    "LNオブジェクトの対応が取れません。レーン: {} - Time(ms):{}",
                    lane + 1,
                    self.timelines[start_timeline].time()
                )));
                return;
            }
        };
        self.pair_long_note(start, timeline, lane, UNDEFINED);
    }

    /// `start` の終点を `timeline` に追加する
    fn pair_long_note(&mut self, start: NoteId, timeline: usize, lane: usize, end_wav: i32) {
        let end = self.model.notes.add(Note::long(end_wav));
        self.set_note(timeline, lane, Some(end));
        self.model.notes.set_pair(start, end);
        self.long_notes[lane].push(start);
        self.last_note_timelines[lane] = Some(timeline);
    }

    fn is_inside_long_note(&self, lane: usize, section: f64, current_section: f64) -> bool {
        let notes = &self.model.notes;
        for &start in self.long_notes[lane].iter().rev() {
            let end = notes[start].pair().map_or(0.0, |end| notes[end].section);
            if end < current_section {
                return false;
            }
            if notes[start].section <= section && section <= end {
                return true;
            }
        }
        false
    }

    fn add_long_note(
        &mut self,
        timeline: usize,
        lane: usize,
        id: i32,
        current_section: f64,
        log: &mut Vec<DecodeLog>,
    ) {
        let section = self.timelines[timeline].section();
        let time = self.timelines[timeline].time();
        let started = self.started_long_notes[lane].take();
        if self.is_inside_long_note(lane, section, current_section) {
            let edge = match started {
                None => {
                    self.started_long_notes[lane] = Some(StartedLongNote::Ignored);
                    "開始"
                }
                Some(started) => {
                    if let StartedLongNote::Note(start) = started {
                        let start = self.model.notes[start].section;
                        if let Some(&(_, start)) = self.positions.get(start) {
                            self.set_note(start, lane, None);
                            if self.last_note_timelines[lane] == Some(start) {
                                self.last_note_timelines[lane] = None;
                            }
                        }
                    }
                    "終端"
                }
            };
            log.push(DecodeLog::warning(format!(
                "LN内にLN{edge}ノートを定義しようとしています : {} - Section : {} - Time(ms):{time}",
                lane + 1,
                double_to_string(section)
            )));
            return;
        }
        match started {
            None => {
                let wav = self.wav_ids[id as usize];
                if let Some(existing) = self.timelines[timeline].note(lane) {
                    log.push(DecodeLog::warning(format!(
                        "LN開始位置に{}が存在します。レーン: {} - Time(ms):{time}",
                        note_name(&self.model.notes[existing]),
                        lane + 1
                    )));
                    let existing_note = &self.model.notes[existing];
                    if existing_note.is_normal() && existing_note.wav != wav {
                        self.timelines[timeline]
                            .add_background_note(&mut self.model.notes, existing);
                    }
                }
                let wav = self.wav(id);
                let start = self.model.notes.add(Note::long(wav));
                self.set_note(timeline, lane, Some(start));
                self.started_long_notes[lane] = Some(StartedLongNote::Note(start));
                self.last_note_timelines[lane] = Some(timeline);
            }
            Some(StartedLongNote::Ignored) => {}
            Some(StartedLongNote::Note(start)) => {
                // LN内にあるノートを取り除く
                let start_section = self.model.notes[start].section;
                let first = self.positions.lower_len(section);
                let inside: Vec<_> = self.positions.entries()[..first]
                    .iter()
                    .rev()
                    .take_while(|(position, _)| *position > start_section)
                    .map(|&(_, (_, index))| index)
                    .collect();
                for index in inside {
                    let Some(note) = self.timelines[index].note(lane) else {
                        continue;
                    };
                    log.push(DecodeLog::warning(format!(
                        "LN内に{}が存在します。レーン: {} - Time(ms):{}",
                        note_name(&self.model.notes[note]),
                        lane + 1,
                        self.timelines[index].time()
                    )));
                    self.set_note(index, lane, None);
                    if self.last_note_timelines[lane] == Some(index) {
                        self.last_note_timelines[lane] = None;
                    }
                    if self.model.notes[note].is_normal() {
                        self.timelines[index].add_background_note(&mut self.model.notes, note);
                    }
                }
                let lnmode = self.model.lnmode;
                if let Some(long) = self.model.notes[start].long_note_mut() {
                    long.note_type = lnmode;
                }
                let wav = self.wav_ids[id as usize];
                let end_wav = if self.model.notes[start].wav == wav {
                    UNDEFINED
                } else {
                    wav
                };
                self.pair_long_note(start, timeline, lane, end_wav);
            }
        }
    }

    fn add_mine_note(
        &mut self,
        timeline: usize,
        lane: usize,
        damage: i32,
        current_section: f64,
        log: &mut Vec<DecodeLog>,
    ) {
        let section = self.timelines[timeline].section();
        if self.timelines[timeline].note(lane).is_some()
            || self.is_inside_long_note(lane, section, current_section)
        {
            log.push(DecodeLog::warning(format!(
                "地雷ノート追加時に衝突が発生しました : {}:{}",
                lane + 1,
                self.timelines[timeline].time()
            )));
            return;
        }
        let note = Note::mine(self.wav_ids[0], damage.into());
        let note = self.model.notes.add(note);
        self.set_note(timeline, lane, Some(note));
        self.last_note_timelines[lane] = Some(timeline);
    }
}

fn note_name(note: &Note) -> &'static str {
    match note.kind {
        NoteKind::Normal => "通常ノート",
        NoteKind::Long(_) => "ロングノート",
        NoteKind::Mine { .. } => "地雷ノート",
    }
}

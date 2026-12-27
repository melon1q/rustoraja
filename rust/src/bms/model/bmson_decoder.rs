use std::collections::HashMap;

use sha2::{Digest, Sha256};

use super::bms_decoder::to_hex;
use super::bms_model::print_log;
use super::bmson::{BNote, Bga, Bmson, Event, MineChannel, Note as BmsonNote, SoundChannel};
use super::sorted_map::SortedMap;
use super::{
    BmsModel, ChartDecoder, ChartInformation, DecodeLog, Encoding, JudgeRankType, Layer,
    LayerEvent, LayerEventType, LayerSequence, LongNoteType, Mode, Note, NoteId, TimeLine,
    TotalType,
};
use crate::java_text::double_to_string;
use crate::json::Json;

/// ロングノート終端の音源がない場合の WAV 番号
const NO_WAV: i32 = -2;

/// bmson ファイルをデコードする
#[derive(Debug, Default)]
pub struct BmsonDecoder {
    log: Vec<DecodeLog>,
}

impl BmsonDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn warn(&mut self, message: impl Into<String>) {
        self.log.push(DecodeLog::warning(message));
    }

    /// 失敗した場合はその理由を返す
    fn parse(&mut self, info: &ChartInformation) -> Result<BmsModel, String> {
        let data = info
            .source
            .read()
            .map_err(|error| format!("BMSONファイルの読み込みに失敗しました : {error}"))?;
        let (json, consumed) = parse_json(&data)?;
        let bmson = Bmson::new(&json).map_err(|e| format!("BMSONの解析に失敗しました : {e}"))?;
        let mut bmson = Valid::new(bmson)?;

        let mut model = BmsModel::new(Mode::Beat7K);
        model.sha256 = to_hex(&Sha256::digest(&data[..consumed]));
        self.set_info(&mut model, &bmson);
        let resolution = match bmson.info.resolution {
            resolution @ 1.. => f64::from(resolution.wrapping_mul(4)),
            _ => 960.0,
        };

        let mut builder = Builder::new(&mut model, resolution);
        self.add_changes(&mut builder, &mut bmson);
        for &y in &bmson.lines {
            let timeline = builder.time_line(y);
            builder.timelines[timeline].section_line = true;
        }
        let mut names = Vec::new();
        let mut start_time = 0;
        for channel in &mut bmson.sound_channels {
            let wav = names.len() as i32;
            channel.1.sort_by_key(|note| note.y);
            self.add_sound_channel(&mut builder, wav, &channel.1, &mut start_time);
            names.push(std::mem::take(&mut channel.0));
        }
        for (name, notes) in &mut bmson.key_channels {
            let wav = names.len() as i32;
            notes.sort_by_key(|note| note.y);
            for note in notes {
                let timeline = builder.time_line(note.y);
                if let Some(lane) = builder.lane(note.x) {
                    let hidden = builder.model.notes.add(Note::normal(wav));
                    let notes = &mut builder.model.notes;
                    builder.timelines[timeline].set_hidden_note(notes, lane, Some(hidden));
                }
            }
            names.push(std::mem::take(name));
        }
        for (name, notes) in &mut bmson.mine_channels {
            let wav = names.len() as i32;
            notes.sort_by_key(|note| note.y);
            for note in notes {
                let timeline = builder.time_line(note.y);
                let Some(lane) = builder.lane(note.x) else {
                    continue;
                };
                let conflict = if builder.find_long_note(lane, note.y).is_some() {
                    "LN内に地雷ノートを定義しています"
                } else if builder.timelines[timeline].note(lane).is_some() {
                    "地雷ノートを定義している位置に通常ノートが存在します"
                } else {
                    let mine = builder.model.notes.add(Note::mine(wav, note.damage));
                    builder.set_note(timeline, lane, mine);
                    continue;
                };
                self.warn(format!("{conflict} - x :  {} y : {}", note.x, note.y));
            }
            names.push(std::mem::take(name));
        }
        if let Some(bga) = &bmson.bga {
            self.add_bga(&mut builder, bga);
        }

        let Builder {
            timelines,
            positions,
            ..
        } = builder;
        let mut timelines: Vec<_> = timelines.into_iter().map(Some).collect();
        model.timelines = positions
            .entries()
            .iter()
            .filter_map(|&(_, (_, index))| timelines[index].take())
            .collect();
        model.wav_list = names;
        model.chart_information = Some(info.clone());
        Ok(model)
    }

    fn set_info(&mut self, model: &mut BmsModel, bmson: &Valid) {
        let info = &bmson.info;
        model.title.clone_from(&info.title);
        model.subtitle.clone_from(&info.subtitle);
        if !info.chart_name.is_empty() {
            if !info.subtitle.is_empty() {
                model.subtitle.push(' ');
            }
            model.subtitle += &format!("[{}]", info.chart_name);
        }
        model.artist.clone_from(&info.artist);
        for name in &info.subartists {
            if !model.subartist.is_empty() {
                model.subartist.push(',');
            }
            model.subartist += name.as_deref().unwrap_or("null");
        }
        model.genre.clone_from(&info.genre);
        model.judge_type.bmson_judge_rank = info.declared_judge_rank;
        let rank = info.judge_rank;
        if rank < 0 {
            self.warn(format!("judge_rankが0未満です。judge_rank = {rank}"));
        } else {
            model.judgerank = rank;
            model.judgerank_type = JudgeRankType::BmsonJudgeRank;
            if rank < 5 {
                model.judgerank_type = JudgeRankType::BmsRank;
                self.warn(format!(
                    "judge_rankの定義が仕様通りでない可能性があります。judge_rank = {rank}"
                ));
            }
        }
        if info.total > 0.0 {
            model.total = info.total;
            model.total_type = TotalType::Bmson;
        } else {
            let total = double_to_string(info.total);
            self.warn(format!("totalが0以下です。total = {total}"));
        }
        model.bpm = info.init_bpm;
        model.playlevel = info.level.to_string();
        let hint = info.mode_hint.as_deref();
        let mode = hint.and_then(Mode::from_hint);
        if mode.is_none() {
            let hint = hint.unwrap_or("null");
            self.warn(format!("非対応のmode_hintです。mode_hint = {hint}"));
        }
        model.set_mode(mode.unwrap_or(Mode::Beat7K));
        if let Some(lnmode) = LongNoteType::of(info.ln_type) {
            model.lnmode = lnmode;
        }
        model.banner.clone_from(&info.banner_image);
        model.backbmp.clone_from(&info.back_image);
        model.stagefile.clone_from(&info.eyecatch_image);
        model.preview.clone_from(&info.preview_music);
    }

    /// bpm変化、ストップ、スクロールを位置の順に追加する
    fn add_changes(&mut self, builder: &mut Builder, bmson: &mut Valid) {
        bmson.bpm_events.sort_by_key(|event| event.y);
        bmson.stop_events.sort_by_key(|event| event.y);
        bmson.scroll_events.sort_by_key(|event| event.y);
        let (mut bpms, mut stops, mut scrolls) = (
            bmson.bpm_events.iter().peekable(),
            bmson.stop_events.iter().peekable(),
            bmson.scroll_events.iter().peekable(),
        );
        loop {
            let bpm_y = bpms.peek().map_or(i32::MAX, |event| event.y);
            let stop_y = stops.peek().map_or(i32::MAX, |event| event.y);
            let scroll_y = scrolls.peek().map_or(i32::MAX, |event| event.y);
            if scroll_y <= stop_y && scroll_y <= bpm_y {
                let Some(event) = scrolls.next() else { break };
                let timeline = builder.time_line(event.y);
                builder.timelines[timeline].scroll = event.rate;
            } else if bpm_y <= stop_y {
                let Some(event) = bpms.next() else { break };
                if event.bpm > 0.0 {
                    let timeline = builder.time_line(event.y);
                    builder.timelines[timeline].bpm = event.bpm;
                } else {
                    self.warn(format!(
                        "0以下のBPMはサポートされていません - y : {} bpm : {}",
                        event.y,
                        double_to_string(event.bpm)
                    ));
                }
            } else {
                let Some(event) = stops.next() else { break };
                if event.duration >= 0 {
                    let index = builder.time_line(event.y);
                    let timeline = &mut builder.timelines[index];
                    let stop =
                        240_000_000.0 * event.duration as f64 / (timeline.bpm * builder.resolution);
                    timeline.micro_stop = stop as i64;
                } else {
                    self.warn(format!(
                        "negative STOPはサポートされていません - y : {} duration : {}",
                        event.y, event.duration
                    ));
                }
            }
        }
    }

    /// `start_time` は音源を続けて鳴らす場合の開始時間(us)
    fn add_sound_channel(
        &mut self,
        builder: &mut Builder,
        wav: i32,
        notes: &[BmsonNote],
        start_time: &mut i64,
    ) {
        for (i, note) in notes.iter().enumerate() {
            let next = notes[i + 1..].iter().find(|next| next.y > note.y);
            if !note.c {
                *start_time = 0;
            }
            let timeline = builder.time_line(note.y);
            let mut duration = 0;
            // 音切りあり・なし両方が存在する場合は音切りありを優先する
            if let Some(next) = next.filter(|next| next.c) {
                let end = builder.time_line(next.y);
                duration = builder.timelines[end]
                    .micro_time()
                    .wrapping_sub(builder.timelines[timeline].micro_time());
            }
            let long = Note::long_with_range(wav, *start_time, duration);
            let normal = Note::normal_with_range(wav, *start_time, duration);
            match builder.lane(note.x) {
                None => builder.add_background_note(timeline, normal),
                Some(lane) if note.up => builder.add_end_sound(lane, note, long),
                Some(lane) => {
                    if let Err(conflict) = builder.add_key_note(timeline, lane, note, normal, long)
                    {
                        self.warn(format!("{conflict} - x :  {} y : {}", note.x, note.y));
                    }
                }
            }
            *start_time = start_time.wrapping_add(duration);
        }
    }

    fn bga_id(&mut self, ids: &HashMap<i32, i32>, id: i32) -> i32 {
        ids.get(&id).copied().unwrap_or_else(|| {
            self.warn(format!("未定義のBGA IDを参照しています : {id}"));
            -1
        })
    }

    fn add_bga(&mut self, builder: &mut Builder, bga: &ValidBga) {
        let mut ids = HashMap::new();
        for (index, (id, name)) in (0..).zip(&bga.header) {
            builder.model.bga_list.push(name.clone());
            ids.insert(*id, index);
        }
        for event in &bga.bga_events {
            let timeline = builder.time_line(event.y);
            builder.timelines[timeline].bga = self.bga_id(&ids, event.id);
        }
        let sequence_of = |decoder: &mut Self, id: i32| {
            bga.sequences.get(&id).cloned().unwrap_or_else(|| {
                let id = decoder.bga_id(&ids, id);
                vec![LayerSequence::new(0, id), LayerSequence::end(500)]
            })
        };
        for event in &bga.layer_events {
            let event_type = match &*event.condition {
                "play" => LayerEventType::Play,
                "miss" => LayerEventType::Miss,
                _ => LayerEventType::Always,
            };
            let layer = Layer {
                event: LayerEvent {
                    event_type,
                    interval: event.interval,
                },
                sequence: event
                    .id_set
                    .as_deref()
                    .unwrap_or(&[event.id])
                    .iter()
                    .map(|&id| sequence_of(self, id))
                    .collect(),
            };
            let timeline = builder.time_line(event.y);
            builder.timelines[timeline].event_layer = vec![layer];
        }
        for event in &bga.poor_events {
            let layer = Layer {
                event: LayerEvent {
                    event_type: LayerEventType::Miss,
                    interval: 1,
                },
                sequence: vec![sequence_of(self, event.id)],
            };
            let timeline = builder.time_line(event.y);
            builder.timelines[timeline].event_layer = vec![layer];
        }
    }
}

impl ChartDecoder for BmsonDecoder {
    fn decode(&mut self, info: &ChartInformation) -> Option<BmsModel> {
        self.log.clear();
        let model = self
            .parse(info)
            .map_err(|message| self.log.push(DecodeLog::error(message)));
        print_log(info.source.location(), &self.log);
        model.ok()
    }

    fn decode_log(&self) -> &[DecodeLog] {
        &self.log
    }
}

/// Java のハッシュ値は Jackson が読んだ範囲から計算されるため、その長さも返す
fn parse_json(data: &[u8]) -> Result<(Json, usize), String> {
    const READ_SIZE: usize = 8000;
    let is_zero = |index: usize| data.get(index) == Some(&0);
    let encoding = Encoding::from_bom(data).or(match (is_zero(0), is_zero(1)) {
        (true, true) => Some(Encoding::Utf32Be),
        (true, false) => Some(Encoding::Utf16Be),
        (false, true) if is_zero(2) => Some(Encoding::Utf32Le),
        (false, true) => Some(Encoding::Utf16Le),
        (false, false) => None,
    });
    let decoded;
    let (text, bom) = match encoding {
        None | Some(Encoding::Utf8) => {
            let bom = if encoding.is_some() { 3 } else { 0 };
            let data = &data[bom..];
            let valid = match std::str::from_utf8(data) {
                Ok(text) => text,
                // 不正な文字があるとその位置で失敗する
                Err(error) => str::from_utf8(&data[..error.valid_up_to()]).unwrap_or_default(),
            };
            (valid, bom)
        }
        Some(encoding) => {
            decoded = String::from_utf16_lossy(&encoding.decode(data));
            (decoded.trim_start_matches('\u{feff}'), 0)
        }
    };
    match Json::parse_prefix(text) {
        Ok((json, end)) if matches!(encoding, None | Some(Encoding::Utf8)) => {
            let read = (bom + end).next_multiple_of(READ_SIZE);
            Ok((json, read.min(data.len())))
        }
        Ok((json, _)) => Ok((json, data.len())),
        Err(error) => {
            let before = &text[..error.offset.min(text.len())];
            let line = before.matches('\n').count() + 1;
            let column = before.chars().rev().take_while(|&c| c != '\n').count() + 1;
            Err(format!(
                "BMSONの解析に失敗しました : {} - line : {line} column : {column}",
                error.message
            ))
        }
    }
}

/// 検証済みの bmson
struct Valid {
    info: super::bmson::BmsInfo,
    lines: Vec<i32>,
    bpm_events: Vec<super::bmson::BpmEvent>,
    stop_events: Vec<super::bmson::StopEvent>,
    scroll_events: Vec<super::bmson::ScrollEvent>,
    /// 音源の名前とノート
    sound_channels: Vec<(String, Vec<BmsonNote>)>,
    key_channels: Vec<(String, Vec<super::bmson::MineNote>)>,
    mine_channels: Vec<(String, Vec<super::bmson::MineNote>)>,
    bga: Option<ValidBga>,
}

struct ValidBga {
    header: Vec<(i32, String)>,
    sequences: HashMap<i32, Vec<LayerSequence>>,
    bga_events: Vec<BNote>,
    layer_events: Vec<BNote>,
    poor_events: Vec<BNote>,
}

fn is_valid_y(y: i32) -> bool {
    (0..i32::MAX).contains(&y)
}

fn valid_events<T: Event>(events: Vec<Option<T>>, name: &str) -> Result<Vec<T>, String> {
    events
        .into_iter()
        .map(|event| event.filter(|event| is_valid_y(event.y())))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("{name}に不正な要素があります"))
}

fn valid_channels(
    channels: Vec<Option<MineChannel>>,
    name: &str,
) -> Result<Vec<(String, Vec<super::bmson::MineNote>)>, String> {
    channels
        .into_iter()
        .map(|channel| {
            let channel = channel.ok_or_else(|| format!("{name}にnull要素があります"))?;
            let notes = valid_events(channel.notes, &format!("{name}.notes"))?;
            Ok((channel.name, notes))
        })
        .collect()
}

impl Valid {
    fn new(bmson: Bmson) -> Result<Self, String> {
        Ok(Self {
            info: bmson.info.ok_or("infoが定義されていません")?,
            lines: bmson
                .lines
                .into_iter()
                .map(|y| y.filter(|&y| is_valid_y(y)))
                .collect::<Option<_>>()
                .ok_or("linesに不正な要素があります")?,
            bpm_events: valid_events(bmson.bpm_events, "bpm_events")?,
            stop_events: valid_events(bmson.stop_events, "stop_events")?,
            scroll_events: valid_events(bmson.scroll_events, "scroll_events")?,
            sound_channels: bmson
                .sound_channels
                .into_iter()
                .map(Self::sound_channel)
                .collect::<Result<_, _>>()?,
            key_channels: valid_channels(bmson.key_channels, "key_channels")?,
            mine_channels: valid_channels(bmson.mine_channels, "mine_channels")?,
            bga: bmson.bga.map(Self::bga).transpose()?.flatten(),
        })
    }

    fn sound_channel(channel: Option<SoundChannel>) -> Result<(String, Vec<BmsonNote>), String> {
        let channel = channel.ok_or("sound_channelsにnull要素があります")?;
        let notes = valid_events(channel.notes, "sound_channels.notes")?;
        let is_too_long = |note: &BmsonNote| {
            note.l > 0 && note.y.checked_add(note.l).is_none_or(|y| y == i32::MAX)
        };
        if notes.iter().any(is_too_long) {
            return Err("ロングノートの終端座標が範囲外です".into());
        }
        Ok((channel.name, notes))
    }

    /// `bga_header` がない場合は他の要素も使用しない
    fn bga(bga: Bga) -> Result<Option<ValidBga>, String> {
        let header = bga
            .header
            .map(|header| {
                header
                    .into_iter()
                    .map(|header| header.map(|header| (header.id, header.name)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("bga_headerにnull要素があります")
            })
            .transpose()?;
        let mut sequences = HashMap::new();
        for sequence in bga.sequence.into_iter().flatten() {
            let items = sequence
                .sequence
                .ok_or("bga_sequence.sequenceがnullです")?
                .into_iter()
                .map(|item| {
                    item.map(|item| LayerSequence {
                        time: item.time,
                        id: item.id,
                    })
                })
                .collect::<Option<_>>()
                .ok_or("bga_sequence.sequenceにnull要素があります")?;
            sequences.insert(sequence.id, items);
        }
        let bga_events = valid_events(bga.bga_events, "bga_events")?;
        let layer_events = valid_events(bga.layer_events, "layer_events")?;
        let poor_events = valid_events(bga.poor_events, "poor_events")?;
        Ok(header.map(|header| ValidBga {
            header,
            sequences,
            bga_events,
            layer_events,
            poor_events,
        }))
    }
}

/// 譜面のタイムラインを作成順に保持し、位置から取得する
struct Builder<'a> {
    model: &'a mut BmsModel,
    resolution: f64,
    timelines: Vec<TimeLine>,
    /// 位置に対応する時間(us)とタイムラインの番号
    positions: SortedMap<i32, (f64, usize)>,
    lane_assign: Vec<Option<usize>>,
    /// 各レーンの、始点の小節に対応するロングノート
    long_notes: Vec<SortedMap<f64, NoteId>>,
    /// 対応するロングノートより先に定義された終端。キーは x, y
    long_note_ends: HashMap<(i32, i32), NoteId>,
}

impl<'a> Builder<'a> {
    fn new(model: &'a mut BmsModel, resolution: f64) -> Self {
        let mode = model.mode();
        let mut first = TimeLine::new(0.0, 0, mode.key());
        first.bpm = model.bpm;
        let mut positions = SortedMap::default();
        positions.insert(0, (0.0, 0));
        let beat5 = |first: usize| {
            let keys = (first..first + 5).map(Some);
            keys.chain([None, None, Some(first + 5)])
        };
        Self {
            model,
            resolution,
            timelines: vec![first],
            positions,
            lane_assign: match mode {
                Mode::Beat5K => beat5(0).collect(),
                Mode::Beat10K => beat5(0).chain(beat5(6)).collect(),
                _ => (0..mode.key()).map(Some).collect(),
            },
            long_notes: vec![SortedMap::default(); mode.key()],
            long_note_ends: HashMap::new(),
        }
    }

    /// `y` の位置のタイムラインの番号。ない場合は追加する
    fn time_line(&mut self, y: i32) -> usize {
        if let Some(&(_, index)) = self.positions.get(y) {
            return index;
        }
        let &(lower_y, (lower_time, lower)) = self
            .positions
            .lower_entry(y)
            .expect("the first timeline is at 0");
        let lower = &self.timelines[lower];
        let time = lower_time
            + lower.micro_stop as f64
            + 240_000_000.0 * (f64::from(y - lower_y) / self.resolution) / lower.bpm;
        let section = f64::from(y) / self.resolution;
        let mut timeline = TimeLine::new(section, time as i64, self.model.mode().key());
        timeline.bpm = lower.bpm;
        let index = self.timelines.len();
        self.timelines.push(timeline);
        self.positions.insert(y, (time, index));
        index
    }

    fn lane(&self, x: i32) -> Option<usize> {
        let index = usize::try_from(x).ok()?.checked_sub(1)?;
        *self.lane_assign.get(index)?
    }

    /// `y` より前に始まり、`y` 以降に終わるロングノートの始点
    fn find_long_note(&self, lane: usize, y: i32) -> Option<NoteId> {
        let section = f64::from(y) / self.resolution;
        let &(_, start) = self.long_notes[lane].lower_entry(section)?;
        let end = self.model.notes[start].pair()?;
        (section <= self.model.notes[end].section).then_some(start)
    }

    fn set_note(&mut self, timeline: usize, lane: usize, note: NoteId) {
        self.timelines[timeline].set_note(&mut self.model.notes, lane, Some(note));
    }

    fn add_background_note(&mut self, timeline: usize, note: Note) {
        let note = self.model.notes.add(note);
        self.timelines[timeline].add_background_note(&mut self.model.notes, note);
    }

    /// ロングノート終端の音源を設定する。まだロングノートがない場合は後で使用する
    fn add_end_sound(&mut self, lane: usize, note: &BmsonNote, end: Note) {
        let section = f64::from(note.y) / self.resolution;
        let existing = self
            .find_long_note(lane, note.y)
            .and_then(|start| self.model.notes[start].pair())
            .filter(|&existing| self.model.notes[existing].section == section);
        if let Some(existing) = existing {
            let existing = &mut self.model.notes[existing];
            existing.wav = end.wav;
            existing.micro_start_time = end.micro_start_time;
            existing.micro_duration = end.micro_duration;
        } else if !self.long_note_ends.contains_key(&(note.x, note.y)) {
            let end = self.model.notes.add(end);
            self.long_note_ends.insert((note.x, note.y), end);
        }
    }

    /// `note` を通常ノート `normal` またはロングノート `long` として追加する
    fn add_key_note(
        &mut self,
        timeline: usize,
        lane: usize,
        note: &BmsonNote,
        normal: Note,
        long: Note,
    ) -> Result<(), &'static str> {
        const INSIDE_LONG_NOTE: &str = "LN内にノートを定義しています";
        const SAME_POSITION: &str = "同一の位置にノートが複数定義されています";
        if self.find_long_note(lane, note.y).is_some() {
            self.add_background_note(timeline, normal);
            return Err(INSIDE_LONG_NOTE);
        }
        let existing = self.timelines[timeline].note(lane);
        if note.l <= 0 {
            let normal = |builder: &mut Self| builder.model.notes.add(normal);
            match existing {
                None => {
                    let note = normal(self);
                    self.set_note(timeline, lane, note);
                }
                Some(existing) if self.model.notes[existing].is_normal() => {
                    let note = normal(self);
                    self.model.notes.add_layered_note(existing, note);
                }
                Some(_) => return Err(SAME_POSITION),
            }
            return Ok(());
        }
        let end_y = note.y + note.l;
        let end_timeline = self.time_line(end_y);
        if let Some(existing) = existing {
            // レイヤーノートとして扱うのは終端も同じ位置の場合のみ
            let pair = self.model.notes[existing].pair();
            if pair.is_none() || self.timelines[end_timeline].note(lane) != pair {
                return Err(SAME_POSITION);
            }
            let long = self.model.notes.add(long);
            self.model.notes.add_layered_note(existing, long);
            return Ok(());
        }
        let entries = self.positions.entries();
        let is_occupied = entries[self.positions.lower_len(note.y + 1)..]
            .iter()
            .take_while(|(y, _)| *y <= end_y)
            .any(|&(_, (_, index))| self.timelines[index].note(lane).is_some());
        if is_occupied {
            self.add_background_note(timeline, normal);
            return Err(INSIDE_LONG_NOTE);
        }
        let start = self.model.notes.add(long);
        self.set_note(timeline, lane, start);
        let end = match self.long_note_ends.get(&(note.x, end_y)) {
            Some(&end) => end,
            None => self.model.notes.add(Note::long(NO_WAV)),
        };
        self.set_note(end_timeline, lane, end);
        let lnmode = self.model.lnmode;
        if let Some(long) = self.model.notes[start].long_note_mut() {
            long.note_type = match LongNoteType::of(note.t) {
                None | Some(LongNoteType::Undefined) => lnmode,
                Some(note_type) => note_type,
            };
        }
        self.model.notes.set_pair(start, end);
        let section = self.timelines[timeline].section();
        self.long_notes[lane].insert(section, start);
        Ok(())
    }
}

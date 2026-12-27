use std::fmt;

use crate::Validatable;
use crate::bms::model::{BmsModel, LongNoteType, NoteKind, bms_model_utils};
use crate::java_hash::{hash_f64, sort_as_hash_map};
use crate::java_text::{double_to_string, parse_double, parse_int};

const MAX_ANALYSIS_DURATION_MILLIS: i32 = 6 * 60 * 60 * 1000;

/// 楽曲詳細情報
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SongInformation {
    /// 譜面のハッシュ値
    pub sha256: String,
    /// 通常ノート総数
    pub n: i32,
    /// ロングノート総数
    pub ln: i32,
    /// スクラッチノート総数
    pub s: i32,
    /// ロングスクラッチノート総数
    pub ls: i32,
    /// 平均密度
    pub density: f64,
    /// 最大密度
    pub peakdensity: f64,
    /// 終盤最大密度
    pub enddensity: f64,
    /// TOTAL
    pub total: f64,
    pub mainbpm: f64,
    distribution: String,
    #[serde(rename = "distributionValues")]
    distribution_values: Vec<[i32; 7]>,
    speedchange: String,
    #[serde(rename = "speedchangeValues")]
    speedchange_values: Vec<[f64; 2]>,
    lanenotes: String,
    #[serde(rename = "lanenotesValues")]
    lanenotes_values: Vec<[i32; 3]>,
}

/// 譜面情報の解析可能時間を超えている譜面。最後の時間(ms)を持つ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartTooLong(pub i32);

impl fmt::Display for ChartTooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "譜面情報の解析可能時間を超えています : {}ms", self.0)
    }
}

impl std::error::Error for ChartTooLong {}

impl SongInformation {
    /// 秒単位の解析ができる長さの譜面かどうかを返す。時刻が桁あふれした譜面は負になる。
    pub fn is_analyzable(model: &BmsModel) -> bool {
        (0..=MAX_ANALYSIS_DURATION_MILLIS).contains(&model.last_time())
    }

    pub fn new(model: &BmsModel) -> Result<Self, ChartTooLong> {
        use bms_model_utils::{TotalNotesType, total_notes_of};
        let last_time = model.last_time();
        if !Self::is_analyzable(model) {
            return Err(ChartTooLong(last_time));
        }
        let count = |kind| total_notes_of(model, kind) as i32;
        let mut info = Self {
            sha256: model.sha256.clone(),
            n: count(TotalNotesType::Key),
            ln: count(TotalNotesType::LongKey),
            s: count(TotalNotesType::Scratch),
            ls: count(TotalNotesType::LongScratch),
            total: model.total,
            ..Self::default()
        };
        if !model.timelines.is_empty() {
            let (seconds, lane_notes, border) = count_by_second(model);
            info.set_densities(&seconds, border, model.total_notes());
            info.set_distribution_values(seconds);
            info.set_speeds(model);
            info.set_lanenotes_values(lane_notes);
        }
        Ok(info)
    }

    fn set_densities(&mut self, seconds: &[[i32; 7]], border: usize, total_notes: usize) {
        // 地雷ノーツを除く
        let notes: Vec<i32> = seconds
            .iter()
            .map(|second| second[..6].iter().sum())
            .collect();
        let threshold = (total_notes / seconds.len() / 4) as i32;
        let busy: Vec<_> = notes.iter().filter(|&&notes| notes >= threshold).collect();
        self.peakdensity = notes.iter().copied().max().unwrap_or(0).max(0).into();
        self.density = busy.iter().map(|&&notes| f64::from(notes)).sum();
        if !busy.is_empty() {
            self.density /= busy.len() as f64;
        }
        let length = 5.min((seconds.len() - border).saturating_sub(1));
        if length > 0 {
            let windows = (border..seconds.len() - length).map(|i| &notes[i..i + length]);
            let max = windows
                .map(|window| window.iter().sum::<i32>())
                .max()
                .unwrap_or(0);
            self.enddensity = f64::from(max.max(0)) / length as f64;
        }
    }

    fn set_speeds(&mut self, model: &BmsModel) {
        let mut speed = model.bpm;
        let mut speeds = vec![[speed, 0.0]];
        let mut bpm_notes: Vec<(f64, i32)> = Vec::new();
        for tl in &model.timelines {
            // 譜面の LN の種類に関係なく、終端を数えない
            let notes = tl.total_notes(&model.notes, 0) as i32;
            match bpm_notes.iter_mut().find(|(bpm, _)| hash_eq(*bpm, tl.bpm)) {
                Some((_, count)) => *count += notes,
                None => bpm_notes.push((tl.bpm, notes)),
            }
            let next = if tl.stop() > 0 {
                0.0
            } else {
                tl.bpm * tl.scroll
            };
            if speed != next {
                speed = next;
                speeds.push([speed, tl.time().into()]);
            }
        }
        // 同じ数の場合に選ばれる BPM は、Java の HashMap の順で決まる
        sort_as_hash_map(&mut bpm_notes, |&(bpm, _)| hash_f64(bpm));
        let mut max = 0;
        for (bpm, count) in bpm_notes {
            if count > max {
                max = count;
                self.mainbpm = bpm;
            }
        }
        let last_time = f64::from(model.timelines.last().map_or(0, |tl| tl.time()));
        if speeds.last().is_some_and(|&[_, time]| time != last_time) {
            speeds.push([speed, last_time]);
        }
        self.set_speedchange_values(speeds);
    }

    /// 1秒ごとの分布。皿の LN 始点, LN 中, 通常と、鍵盤の同じ3つと、地雷の数
    pub fn distribution(&self) -> &str {
        &self.distribution
    }

    pub fn distribution_values(&self) -> &[[i32; 7]] {
        &self.distribution_values
    }

    pub fn set_distribution(&mut self, distribution: &str) {
        self.distribution = distribution.into();
        self.distribution_values.clear();
        if distribution.is_empty() {
            return;
        }
        let (columns, digits): (&[usize], _) = match distribution.strip_prefix('#') {
            Some(digits) => (&[0, 1, 2, 3, 4, 5, 6], digits),
            None => (&[0, 2, 3, 5, 6], distribution),
        };
        let digits: Vec<_> = digits.chars().map(|digit| digit.to_digit(36)).collect();
        if digits.is_empty() || digits.len() % (columns.len() * 2) != 0 {
            log::warn!("distributionのString超が不正です");
            return;
        }
        for second in digits.chunks_exact(columns.len() * 2) {
            let mut values = [0; 7];
            for (&column, pair) in columns.iter().zip(second.as_chunks::<2>().0) {
                let [high, low] = pair;
                match high.zip(*low) {
                    Some((high, low)) => values[column] = (high * 36 + low) as i32,
                    None => log::warn!("distribution解析中の例外:null"),
                }
            }
            self.distribution_values.push(values);
        }
    }

    pub fn set_distribution_values(&mut self, values: Vec<[i32; 7]>) {
        let digit = |value: i32| {
            u32::try_from(value)
                .ok()
                .and_then(|value| char::from_digit(value, 36))
                // 負の数は、数字の前の文字になる
                .unwrap_or_else(|| char::from((value + i32::from(b'0')) as u8))
        };
        let digits = values.iter().flatten().flat_map(|&value| {
            let value = value.min(36 * 36 - 1);
            [digit(value / 36), digit(value % 36)]
        });
        self.distribution = std::iter::once('#').chain(digits).collect();
        self.distribution_values = values;
    }

    /// BPM遷移。速さと時間(ms)の組
    pub fn speedchange(&self) -> &str {
        &self.speedchange
    }

    pub fn speedchange_values(&self) -> &[[f64; 2]] {
        &self.speedchange_values
    }

    pub fn set_speedchange(&mut self, speedchange: &str) {
        self.speedchange = speedchange.into();
        self.speedchange_values = parse_rows(speedchange, parse_double);
    }

    pub fn set_speedchange_values(&mut self, values: Vec<[f64; 2]>) {
        self.speedchange = join(
            values
                .iter()
                .flatten()
                .map(|&value| double_to_string(value)),
        );
        self.speedchange_values = values;
    }

    /// 各レーンの通常ノーツ, ロングノーツ, 地雷ノーツの数
    pub fn lanenotes(&self) -> &str {
        &self.lanenotes
    }

    pub fn lanenotes_values(&self) -> &[[i32; 3]] {
        &self.lanenotes_values
    }

    pub fn set_lanenotes(&mut self, lanenotes: &str) {
        self.lanenotes = lanenotes.into();
        self.lanenotes_values = parse_rows(lanenotes, parse_int);
    }

    pub fn set_lanenotes_values(&mut self, values: Vec<[i32; 3]>) {
        self.lanenotes = join(values.iter().flatten().map(i32::to_string));
        self.lanenotes_values = values;
    }
}

fn hash_eq(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

fn join(values: impl Iterator<Item = String>) -> String {
    values.collect::<Vec<_>>().join(",")
}

/// 数字を `N` 個ずつ読む。余りは無視し、読めない数字があれば空にする
fn parse_rows<T: Copy, const N: usize>(
    text: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Vec<[T; N]> {
    let values: Option<Vec<T>> = text.split(',').map(parse).collect();
    let values = values.unwrap_or_default();
    let (rows, _) = values.as_chunks();
    rows.to_vec()
}

/// 1秒ごととレーンごとのノーツ数と、終盤が始まる秒
fn count_by_second(model: &BmsModel) -> (Vec<[i32; 7]>, Vec<[i32; 3]>, usize) {
    let mode = model.mode();
    let mut lanes = vec![[0; 3]; mode.key()];
    let mut seconds = vec![[0; 7]; model.last_time() as usize / 1000 + 2];
    let ignores_ends = match model.lnmode {
        LongNoteType::LongNote => true,
        LongNoteType::Undefined => model.lntype() == 0,
        _ => false,
    };
    let mut border = 0;
    let mut remaining = if model.total > 0.0 {
        (model.total_notes() as f64 * (1.0 - 100.0 / model.total)) as i32
    } else {
        0
    };
    for tl in &model.timelines {
        let Some(second) = usize::try_from(tl.time() / 1000)
            .ok()
            .filter(|&s| s < seconds.len())
        else {
            continue;
        };
        for (lane, counts) in lanes.iter_mut().enumerate() {
            let Some(id) = tl.note(lane) else { continue };
            let note = &model.notes[id];
            let column = if mode.is_scratch_key(lane) { 0 } else { 3 };
            if let Some(pair) = note.pair().filter(|_| !note.is_long_end()) {
                let end = usize::try_from(model.notes[pair].time() / 1000).unwrap_or(0);
                for second in seconds.iter_mut().take(end + 1).skip(second) {
                    second[column + 1] += 1;
                }
            }
            if ignores_ends && note.is_long_end() {
                continue;
            }
            match note.kind {
                NoteKind::Normal => {
                    seconds[second][column + 2] += 1;
                    counts[0] += 1;
                }
                NoteKind::Long(_) => {
                    seconds[second][column] += 1;
                    seconds[second][column + 1] -= 1;
                    counts[1] += 1;
                }
                NoteKind::Mine { .. } => {
                    seconds[second][6] += 1;
                    counts[2] += 1;
                }
            }
            remaining = remaining.wrapping_sub(1);
            if remaining == 0 {
                border = second;
            }
        }
    }
    (seconds, lanes, border)
}

impl Validatable for SongInformation {
    fn validate(&mut self) -> bool {
        crate::java_text::utf16_len(&self.sha256) == 64
            && [self.n, self.ln, self.s, self.ls]
                .iter()
                .all(|&notes| notes >= 0)
            && !(self.density < 0.0
                || self.peakdensity < 0.0
                || self.enddensity < 0.0
                || self.density > self.peakdensity
                || self.enddensity > self.peakdensity)
    }
}

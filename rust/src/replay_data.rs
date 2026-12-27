use std::collections::HashSet;
use std::io::{self, Read, Write};

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::input::KeyInputLog;
use crate::pattern::PatternModifyLog;
use crate::{PlayConfig, PlayerConfig, Validatable, remove_invalid_elements};

/// リプレイデータ。キー入力ログ、譜面変更情報、ゲージ種類を含む
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReplayData {
    /// プレイヤー名
    pub player: Option<String>,
    /// 楽曲のSHA-256
    pub sha256: Option<String>,
    /// モード
    pub mode: i32,
    /// キー入力ログ
    pub keylog: Vec<Option<KeyInputLog>>,
    /// 圧縮したキー入力ログ
    pub keyinput: Option<String>,
    /// `None` for legacy replays; logical keys recorded through the lossless keyboard judgment stream.
    pub keyboard_event_keys: Option<Vec<i32>>,
    /// `None` in legacy/keyboard-only replays; logical controller keys using ordered judgment events.
    pub controller_event_keys: Option<Vec<i32>>,
    /// `None` in older replays; logical keys recorded through the mouse-scratch judgment FIFO.
    pub mouse_scratch_event_keys: Option<Vec<i32>>,
    /// ゲージの種類
    pub gauge: i32,
    /// BATTLE の 2P のゲージの種類。-1 は記録していない(1P と同じ)
    #[serde(rename = "gauge2P")]
    pub gauge_2p: i32,
    /// Missing in older replays, which always use beatoraja.
    pub primary_scoring_rule_id: Option<String>,
    pub requested_primary_scoring_rule_id: Option<String>,
    pub primary_scoring_fallback_reason: Option<String>,
    pub scoring_rule_version: i32,
    pub scoring_frame_us: i64,
    /// Actual beatoraja note-selection algorithm; older replays use config.judgetype.
    pub judge_algorithm: Option<String>,
    /// `None` in legacy replays, which did not record these chart modifiers.
    pub chart_modifiers: Option<ChartModifiers>,
    /// `None` in older replays, which use the current scoring settings for compatibility.
    pub scoring_settings: Option<ScoringSettings>,
    /// 譜面オプションによる変更ログ。旧データとの互換性維持用
    pub pattern: Option<Vec<Option<PatternModifyLog>>>,
    pub lane_shuffle_pattern: Option<Vec<Vec<i32>>>,
    /// ランダムシーケンスを含むbmsの場合、選択されたRANDOM番号
    pub rand: Vec<i32>,
    /// プレイ日時(unixtime)
    pub date: i64,
    /// KEY MODE CONVERT ([`KeyModeConvert`](crate::pattern::KeyModeConvert) の ID)。
    /// -1 は変換を記録していない旧形式。`seven_to_nine_pattern` / `doubleoption` から読み替える
    pub key_mode_convert: i32,
    /// 7to9配置。旧形式では 0 が 7to9 OFF を表す
    pub seven_to_nine_pattern: i32,
    /// 7to9 スクラッチ処理タイプ 0:そのまま 1:連打回避 2:交互。皿位置しか記録していない旧形式では `None`
    pub seven_to_nine_type: Option<i32>,
    /// 7to9 連打回避のしきい値 BPM。旧形式では `None`
    #[serde(rename = "sevenToNineHranThresholdBPM")]
    pub seven_to_nine_hran_threshold_bpm: Option<i32>,
    /// DOUBLE MIRROR の皿 0:手動 1:AUTO
    pub double_mirror_scratch: i32,
    /// 譜面オプション
    pub randomoption: i32,
    pub randomoptionseed: i64,
    /// 譜面オプション(2P)
    pub randomoption2: i32,
    pub randomoption2seed: i64,
    /// DP用オプション 0:OFF 1:FLIP。
    /// 旧形式の 2(BATTLE)/3(BATTLE AS) は KEY MODE CONVERT の DOUBLE MIRROR を表す
    pub doubleoption: i32,
    /// プレイコンフィグ
    pub config: Option<PlayConfig>,
    /// Initial BATTLE 2P speed/cover settings; `None` in older replays.
    #[serde(rename = "config2P")]
    pub config_2p: Option<PlayConfig>,
}

impl Default for ReplayData {
    fn default() -> Self {
        Self {
            player: None,
            sha256: None,
            mode: 0,
            keylog: Vec::new(),
            keyinput: None,
            keyboard_event_keys: None,
            controller_event_keys: None,
            mouse_scratch_event_keys: None,
            gauge: 0,
            gauge_2p: -1,
            primary_scoring_rule_id: None,
            requested_primary_scoring_rule_id: None,
            primary_scoring_fallback_reason: None,
            scoring_rule_version: 1,
            scoring_frame_us: 0,
            judge_algorithm: None,
            chart_modifiers: None,
            scoring_settings: None,
            pattern: None,
            lane_shuffle_pattern: None,
            rand: Vec::new(),
            date: 0,
            key_mode_convert: -1,
            seven_to_nine_pattern: 0,
            seven_to_nine_type: None,
            seven_to_nine_hran_threshold_bpm: None,
            double_mirror_scratch: 0,
            randomoption: 0,
            randomoptionseed: -1,
            randomoption2: 0,
            randomoption2seed: -1,
            doubleoption: 0,
            config: None,
            config_2p: None,
        }
    }
}

/// 判定とゲージの設定
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScoringSettings {
    pub custom_judge: bool,
    pub key_perfect_great: i32,
    pub key_great: i32,
    pub key_good: i32,
    pub scratch_perfect_great: i32,
    pub scratch_great: i32,
    pub scratch_good: i32,
    pub longnote_margin: i32,
    pub gauge_auto_shift: i32,
    pub bottom_shiftable_gauge: i32,
}

impl Default for ScoringSettings {
    fn default() -> Self {
        Self {
            custom_judge: false,
            key_perfect_great: 100,
            key_great: 100,
            key_good: 100,
            scratch_perfect_great: 100,
            scratch_great: 100,
            scratch_good: 100,
            longnote_margin: 100,
            gauge_auto_shift: 0,
            bottom_shiftable_gauge: 0,
        }
    }
}

impl ScoringSettings {
    pub fn capture(config: &PlayerConfig) -> Self {
        Self {
            custom_judge: config.custom_judge,
            key_perfect_great: config.key_judge_window_rate_perfect_great,
            key_great: config.key_judge_window_rate_great,
            key_good: config.key_judge_window_rate_good,
            scratch_perfect_great: config.scratch_judge_window_rate_perfect_great,
            scratch_great: config.scratch_judge_window_rate_great,
            scratch_good: config.scratch_judge_window_rate_good,
            longnote_margin: config.longnote_margin_rate,
            gauge_auto_shift: config.gauge_auto_shift,
            bottom_shiftable_gauge: config.bottom_shiftable_gauge,
        }
    }

    /// A separate config limits restoration to scoring options and leaves the user profile intact.
    pub fn to_player_config(&self, gauge: i32) -> PlayerConfig {
        let mut config = PlayerConfig::default();
        config.gauge = gauge;
        config.custom_judge = self.custom_judge;
        config.key_judge_window_rate_perfect_great = self.key_perfect_great;
        config.key_judge_window_rate_great = self.key_great;
        config.key_judge_window_rate_good = self.key_good;
        config.scratch_judge_window_rate_perfect_great = self.scratch_perfect_great;
        config.scratch_judge_window_rate_great = self.scratch_great;
        config.scratch_judge_window_rate_good = self.scratch_good;
        config.longnote_margin_rate = self.longnote_margin;
        config.gauge_auto_shift = self.gauge_auto_shift;
        config.bottom_shiftable_gauge = self.bottom_shiftable_gauge;
        config
    }
}

/// 譜面を変える設定
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChartModifiers {
    pub seed: i64,
    pub scroll_mode: i32,
    pub scroll_section: i32,
    pub longnote_mode: i32,
    pub mine_mode: i32,
    pub extranote_type: i32,
    pub extranote_depth: i32,
    pub scroll_rate: f64,
    pub longnote_rate: f64,
    pub extranote_scratch: bool,
}

const KEY_LOG_BYTES: usize = 9;

impl ReplayData {
    /// キー入力ログを圧縮する
    pub fn shrink(&mut self) {
        if self.keylog.is_empty() {
            return;
        }
        let logs = std::mem::take(&mut self.keylog);
        let data: Vec<u8> = logs.iter().flatten().flat_map(encode_key_log).collect();
        self.keyinput = Some(BASE64_URL_SAFE.encode(gzip(&data)));
    }
}

fn encode_key_log(log: &KeyInputLog) -> [u8; KEY_LOG_BYTES] {
    let key = log.keycode.wrapping_add(1) as i8;
    let mut data = [0; KEY_LOG_BYTES];
    data[0] = if log.pressed { key } else { key.wrapping_neg() } as u8;
    data[1..].copy_from_slice(&log.time().to_le_bytes());
    data
}

fn decode_key_log(data: &[u8; KEY_LOG_BYTES]) -> KeyInputLog {
    let key = i32::from(data[0] as i8);
    let time = data[1..].try_into().expect("a time of 8 bytes");
    KeyInputLog::new(i64::from_le_bytes(time), key.abs() - 1, key >= 0)
}

pub(crate) fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("writing to memory");
    encoder.finish().expect("writing to memory")
}

/// URL に使える base64 と gzip を解く。末尾の `=` は無くてもよい
pub(crate) fn decode_base64_gzip(text: &str) -> io::Result<impl Read> {
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    let config =
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
    let data = GeneralPurpose::new(&base64::alphabet::URL_SAFE, config).decode(text);
    let data = data.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(GzDecoder::new(io::Cursor::new(data)))
}

/// 範囲外と重複したキーを除く。多すぎる場合は `false`
fn normalize_event_keys(keys: &mut Option<Vec<i32>>) -> bool {
    let Some(keys) = keys else { return true };
    if keys.len() > 256 {
        return false;
    }
    let mut seen = HashSet::new();
    keys.retain(|&key| (0..256).contains(&key) && seen.insert(key));
    true
}

impl Validatable for ReplayData {
    fn validate(&mut self) -> bool {
        if !(normalize_event_keys(&mut self.mouse_scratch_event_keys)
            && normalize_event_keys(&mut self.controller_event_keys)
            && normalize_event_keys(&mut self.keyboard_event_keys))
        {
            return false;
        }
        if let Some(input) = self.keyinput.take() {
            let mut data = Vec::new();
            let result =
                decode_base64_gzip(&input).and_then(|mut gzip| gzip.read_to_end(&mut data));
            if result.is_ok() {
                let (logs, _) = data.as_chunks::<KEY_LOG_BYTES>();
                self.keylog = logs.iter().map(|log| Some(decode_key_log(log))).collect();
            }
        }
        let logs = remove_invalid_elements(std::mem::take(&mut self.keylog));
        self.keylog = logs.into_iter().map(Some).collect();
        if let Some(pattern) = &mut self.pattern {
            let valid = remove_invalid_elements(std::mem::take(pattern));
            *pattern = valid.into_iter().map(Some).collect();
        }
        !self.keylog.is_empty()
    }
}

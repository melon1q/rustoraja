use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use log::{error, warn};
use serde::{Deserialize, Serialize};

use crate::bms::model::Mode;
use crate::config::is_usable_path;
use crate::gdx_json;
use crate::input::controller::ControllerBackend;
use crate::input::keyboard::KeyboardShortcut;
use crate::ir::ir_connection_manager;
use crate::java_text::{is_blank, utf16_len, utf16_prefix};
use crate::pattern::key_mode_convert::{ConvertSetting, KeyModeConvert, normalize_double_option};
use crate::play::{GrooveGauge, SecondaryScoringRule};
use crate::preview::preview_guard;
use crate::select::{BarSorter, DifficultyFilter, ModeFilter};
use crate::skin::{SkinConfig, SkinType};
use crate::validatable::{Validatable, remove_invalid_elements};
use crate::{Config, IrConfig, PlayModeConfig, PlaySide, safe_files};

/// 書き込む側に上限はない。スキン履歴だけで 1MB を超えうるので、実際の設定が届かない大きさにする。
/// Saving has no limit and the skin histories alone can pass 1 MB, so stay far above any real config.
const MAX_PLAYER_CONFIG_FILE_SIZE: u64 = 16 * 1024 * 1024;
const MAX_SKIN_HISTORY_ENTRIES: usize = 256;
const MAX_TARGET_LIST_ENTRIES: usize = 64;
const MAX_PLAYER_NAME_LENGTH: usize = 64;

/// 旧コンフィグパス。そのうち削除
const CONFIG_PATH_OLD: &str = "config.json";
/// コンフィグパス(UTF-8)
const CONFIG_PATH: &str = "config_player.json";

const DEFAULT_TARGETS: [&str; 41] = [
    "RATE_A-",
    "RATE_A",
    "RATE_A+",
    "RATE_AA-",
    "RATE_AA",
    "RATE_AA+",
    "RATE_AAA-",
    "RATE_AAA",
    "RATE_AAA+",
    "RATE_MAX-",
    "MAX",
    "RANK_NEXT",
    "IR_NEXT_1",
    "IR_NEXT_2",
    "IR_NEXT_3",
    "IR_NEXT_4",
    "IR_NEXT_5",
    "IR_NEXT_10",
    "IR_RANK_1",
    "IR_RANK_5",
    "IR_RANK_10",
    "IR_RANK_20",
    "IR_RANK_30",
    "IR_RANK_40",
    "IR_RANK_50",
    "IR_RANKRATE_5",
    "IR_RANKRATE_10",
    "IR_RANKRATE_15",
    "IR_RANKRATE_20",
    "IR_RANKRATE_25",
    "IR_RANKRATE_30",
    "IR_RANKRATE_35",
    "IR_RANKRATE_40",
    "IR_RANKRATE_45",
    "IR_RANKRATE_50",
    "RIVAL_RANK_1",
    "RIVAL_RANK_2",
    "RIVAL_RANK_3",
    "RIVAL_NEXT_1",
    "RIVAL_NEXT_2",
    "RIVAL_NEXT_3",
];

/// プレイヤー毎の設定項目
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayerConfig {
    pub id: Option<String>,
    secondary_scoring_rule_ids: Vec<String>,
    /// モード名ごとのプレイルール
    primary_scoring_rule_ids: BTreeMap<String, String>,
    /// Keep the existing JSON field and unmodified key codes for older profiles.
    select_shortcuts: BTreeMap<String, i32>,
    /// プレイヤーネーム
    pub name: String,
    /// ゲージの種類
    pub gauge: i32,
    /// BATTLE の 2P のゲージの種類。-1 は 1P と同じ
    #[serde(rename = "gauge2P")]
    gauge_2p: i32,
    /// 譜面オプション
    pub random: i32,
    /// 譜面オプション(2P)
    pub random2: i32,
    /// DP用オプション
    doubleoption: i32,
    pub chart_replication_mode: String,
    /// スコアターゲット
    pub targetid: String,
    pub targetlist: Vec<String>,
    /// 判定タイミング
    pub judgetiming: i32,
    /// ディスプレイ表示タイミング自動調整
    pub notes_display_timing_auto_adjust: bool,
    /// ディスプレイ表示タイミング自動調整の速さ。[`Self::AUTOADJUST_FAST`] から [`Self::AUTOADJUST_SONG`]
    notes_display_timing_auto_adjust_speed: i32,
    /// 選曲時のモードフィルター
    mode: Option<Mode>,
    mode_filter: Option<ModeFilter>,
    /// 選曲時に切り替え可能なMODEフィルター。複合フィルターはデフォルトでは含めない。
    enabled_mode_filters: Vec<Option<ModeFilter>>,
    /// 選曲時の難易度フィルター
    pub difficulty_filter: DifficultyFilter,
    /// 指定がない場合のミスレイヤー表示時間(ms)
    pub misslayer_duration: i32,
    /// LNモード
    pub lnmode: i32,
    /// スクロール追加/削除モード
    pub scroll_mode: i32,
    pub scroll_section: i32,
    pub scroll_rate: f64,
    /// ロングノート追加/削除モード
    pub longnote_mode: i32,
    pub longnote_rate: f64,
    /// アシストオプション:カスタムジャッジ
    pub custom_judge: bool,
    pub key_judge_window_rate_perfect_great: i32,
    pub key_judge_window_rate_great: i32,
    pub key_judge_window_rate_good: i32,
    pub scratch_judge_window_rate_perfect_great: i32,
    pub scratch_judge_window_rate_great: i32,
    pub scratch_judge_window_rate_good: i32,
    pub longnote_margin_rate: i32,
    /// 地雷モード
    pub mine_mode: i32,
    /// アシストオプション:BPMガイド
    pub bpmguide: bool,
    pub extranote_type: i32,
    pub extranote_depth: i32,
    pub extranote_scratch: bool,
    pub showjudgearea: bool,
    pub markprocessednote: bool,
    /// H-RANDOM連打しきい値BPM
    #[serde(rename = "hranThresholdBPM")]
    pub hran_threshold_bpm: i32,
    /// プレイ中のゲージ切替
    pub gauge_auto_shift: i32,
    /// GASで遷移可能なゲージの下限  ASSIST EASY, EASY, NORMALから選択
    pub bottom_shiftable_gauge: i32,
    pub autosavereplay: Vec<i32>,
    /// プレイごとにリプレイ履歴を保存するか
    pub save_replay_log: bool,
    /// KEY MODE CONVERT 0:OFF 1:7to9 2:DOUBLE MIRROR ([`KeyModeConvert`])。
    /// -1 は旧設定 (未指定)。その間は `seven_to_nine_pattern` が 1 以上なら 7to9 とみなす
    /// ([`Self::key_mode_convert`])。変換を明示的に設定したときに確定する
    key_mode_convert: i32,
    /// 7to9 スクラッチ鍵盤位置関係 1:SC1KEY2~8 2:SC1KEY3~9 3:SC2KEY3~9 4:SC8KEY1~7 5:SC9KEY1~7 6:SC9KEY2~8。
    /// 旧設定では 0 が 7to9 OFF を表していた
    seven_to_nine_pattern: i32,
    /// DOUBLE MIRROR の皿 0:手動 1:AUTO
    double_mirror_scratch: i32,
    /// 7to9 スクラッチ処理タイプ 0:そのまま 1:連打回避 2:交互
    pub seven_to_nine_type: i32,
    /// START+SELECTを押すと終了するまでの時間
    pub exit_press_duration: i32,
    /// Guide SE
    #[serde(rename = "isGuideSE")]
    pub guide_se: bool,
    #[serde(rename = "guideSEAtLNStart")]
    pub guide_se_at_ln_start: bool,
    /// Window Hold
    #[serde(rename = "isWindowHold")]
    pub window_hold: bool,
    /// Enable folder random select bar
    #[serde(rename = "isRandomSelect")]
    pub random_select: bool,
    /// スキンの種類の ID ごとの設定
    skin: Vec<Option<SkinConfig>>,
    skin_history: Vec<SkinConfig>,
    independent_play_sides: bool,
    /// [`PlaySide::MODES`] の順
    right_side_input: Option<Vec<Option<PlayModeConfig>>>,
    right_side_skin: Option<Vec<Option<SkinConfig>>>,
    right_side_skin_history: Option<Vec<SkinConfig>>,
    mode5: PlayModeConfig,
    mode7: PlayModeConfig,
    mode10: PlayModeConfig,
    mode14: PlayModeConfig,
    mode9: PlayModeConfig,
    mode24: PlayModeConfig,
    mode24double: PlayModeConfig,
    /// HIDDENノートを表示するかどうか
    pub showhiddennote: bool,
    /// 通過ノートを表示するかどうか
    pub showpastnote: bool,
    /// チャートプレビューを使用するかどうか
    pub chart_preview: bool,
    /// 選択中の選曲時ソート
    sort: i32,
    /// 選択中の選曲時ソート
    sortid: Option<String>,
    /// Sort choices in cycling order. Numeric skin IDs remain unchanged.
    enabled_bar_sorters: Vec<Option<BarSorter>>,
    /// 選曲時でのキー入力方式
    pub musicselectinput: i32,
    pub irconfig: Vec<IrConfig>,
    // -- Stream
    pub enable_request: bool,
    pub notify_request: bool,
    pub max_request_count: i32,
    pub event_mode: bool,
    #[serde(skip)]
    controller_backend: ControllerBackend,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        let mut config = Self {
            id: None,
            secondary_scoring_rule_ids: Vec::new(),
            primary_scoring_rule_ids: BTreeMap::new(),
            select_shortcuts: BTreeMap::new(),
            name: "NO NAME".into(),
            gauge: 0,
            gauge_2p: -1,
            random: 0,
            random2: 0,
            doubleoption: 0,
            chart_replication_mode: "RIVALCHART".into(),
            targetid: "MAX".into(),
            targetlist: DEFAULT_TARGETS.map(Into::into).into(),
            judgetiming: 0,
            notes_display_timing_auto_adjust: false,
            notes_display_timing_auto_adjust_speed: Self::AUTOADJUST_STANDARD,
            mode: None,
            mode_filter: Some(ModeFilter::All),
            enabled_mode_filters: ModeFilter::DEFAULT.map(Some).into(),
            difficulty_filter: DifficultyFilter::All,
            misslayer_duration: 500,
            lnmode: 0,
            scroll_mode: 0,
            scroll_section: 4,
            scroll_rate: 0.5,
            longnote_mode: 0,
            longnote_rate: 1.0,
            custom_judge: false,
            key_judge_window_rate_perfect_great: 400,
            key_judge_window_rate_great: 400,
            key_judge_window_rate_good: 100,
            scratch_judge_window_rate_perfect_great: 400,
            scratch_judge_window_rate_great: 400,
            scratch_judge_window_rate_good: 100,
            longnote_margin_rate: 100,
            mine_mode: 0,
            bpmguide: false,
            extranote_type: 0,
            extranote_depth: 0,
            extranote_scratch: false,
            showjudgearea: false,
            markprocessednote: false,
            hran_threshold_bpm: 120,
            gauge_auto_shift: Self::GAUGEAUTOSHIFT_NONE,
            bottom_shiftable_gauge: GrooveGauge::ASSIST_EASY as i32,
            autosavereplay: vec![0; 4],
            save_replay_log: false,
            key_mode_convert: -1,
            seven_to_nine_pattern: 0,
            double_mirror_scratch: 0,
            seven_to_nine_type: 0,
            exit_press_duration: 1000,
            guide_se: false,
            guide_se_at_ln_start: false,
            window_hold: false,
            random_select: false,
            skin: Vec::new(),
            skin_history: Vec::new(),
            independent_play_sides: false,
            right_side_input: None,
            right_side_skin: None,
            right_side_skin_history: None,
            mode5: PlayModeConfig::new(Mode::Beat5K),
            mode7: PlayModeConfig::new(Mode::Beat7K),
            mode10: PlayModeConfig::new(Mode::Beat10K),
            mode14: PlayModeConfig::new(Mode::Beat14K),
            mode9: PlayModeConfig::new(Mode::Popn9K),
            mode24: PlayModeConfig::new(Mode::Keyboard24K),
            mode24double: PlayModeConfig::new(Mode::Keyboard24KDouble),
            showhiddennote: false,
            showpastnote: false,
            chart_preview: true,
            sort: 0,
            sortid: None,
            enabled_bar_sorters: BarSorter::DEFAULT.map(Some).into(),
            musicselectinput: 0,
            irconfig: Vec::new(),
            enable_request: false,
            notify_request: false,
            max_request_count: 30,
            event_mode: false,
            controller_backend: ControllerBackend::JInput,
        };
        config.validate();
        config
    }
}

impl PlayerConfig {
    pub const MISS_LAYER_DURATION_MIN: i32 = 0;
    pub const MISS_LAYER_DURATION_MAX: i32 = 5000;
    pub const HRAN_THRESHOLD_BPM_MIN: i32 = 1;
    pub const HRAN_THRESHOLD_BPM_MAX: i32 = 1000;
    pub const EXIT_PRESS_DURATION_MIN: i32 = 0;
    pub const EXIT_PRESS_DURATION_MAX: i32 = 100_000;
    pub const EXTRA_NOTE_DEPTH_MIN: i32 = 0;
    pub const EXTRA_NOTE_DEPTH_MAX: i32 = 100;
    pub const MAX_REQUEST_COUNT_MIN: i32 = 0;
    pub const MAX_REQUEST_COUNT_MAX: i32 = 100;
    pub const JUDGETIMING_MAX: i32 = 500;
    pub const JUDGETIMING_MIN: i32 = -500;
    /// 自動調整の速さ: 約 10 ノーツ分の統計で合わせる / Auto adjust follows about 10 notes
    pub const AUTOADJUST_FAST: i32 = 0;
    /// 約 30 ノーツ分。以前の自動調整と同じくらい / About 30 notes, close to the earlier auto adjust
    pub const AUTOADJUST_STANDARD: i32 = 1;
    /// 約 100 ノーツ分 / About 100 notes
    pub const AUTOADJUST_SLOW: i32 = 2;
    /// 曲の終わりに、1 曲分のずれの中央値でまとめて合わせる / Once per song, by the median of its timing
    pub const AUTOADJUST_SONG: i32 = 3;
    pub const GAUGEAUTOSHIFT_NONE: i32 = 0;
    pub const GAUGEAUTOSHIFT_CONTINUE: i32 = 1;
    pub const GAUGEAUTOSHIFT_SURVIVAL_TO_GROOVE: i32 = 2;
    pub const GAUGEAUTOSHIFT_BESTCLEAR: i32 = 3;
    pub const GAUGEAUTOSHIFT_SELECT_TO_UNDER: i32 = 4;

    pub fn is_independent_play_sides(&self) -> bool {
        self.independent_play_sides
    }

    pub fn set_independent_play_sides(&mut self, enabled: bool) {
        self.independent_play_sides = enabled;
        if enabled {
            self.ensure_right_side_settings();
        }
    }

    fn ensure_right_side_settings(&mut self) {
        let mut inputs = self.right_side_input.take().unwrap_or_default();
        let mut skins = self.right_side_skin.take().unwrap_or_default();
        inputs.resize(PlaySide::MODES.len(), None);
        skins.resize(PlaySide::SKINS.len(), None);
        for (input, mode) in inputs.iter_mut().zip(PlaySide::MODES) {
            input.get_or_insert_with(|| {
                let mut copy = self.play_config(mode).copy_inputs();
                copy.select_controller_backend(self.controller_backend, mode);
                copy
            });
        }
        for (skin, skin_type) in skins.iter_mut().zip(PlaySide::SKINS) {
            if !skin.as_mut().is_some_and(Validatable::validate) {
                let left = self.skin(skin_type).cloned();
                *skin = Some(left.unwrap_or_else(|| SkinConfig::default_for(skin_type.id())));
            }
        }
        self.right_side_input = Some(inputs);
        self.right_side_skin = Some(skins);
    }

    /// プレイする側に別の設定があれば、その番号
    fn right_side_index(&self, mode: Mode, side: PlaySide) -> Option<usize> {
        let index = PlaySide::index(mode)?;
        (self.independent_play_sides && side == PlaySide::P2).then_some(index)
    }

    pub fn play_input_config(&mut self, mode: Mode, side: PlaySide) -> &mut PlayModeConfig {
        let Some(index) = self.right_side_index(mode, side) else {
            return self.play_config_mut(mode);
        };
        self.ensure_right_side_settings();
        let inputs = self.right_side_input.as_mut().expect("created above");
        inputs[index].as_mut().expect("created above")
    }

    /// [`play_input_config`](Self::play_input_config) と同じ設定を読む。2P 側の設定がまだなければ 1P と同じもの
    pub fn play_input(&self, mode: Mode, side: PlaySide) -> &PlayModeConfig {
        let index = self.right_side_index(mode, side);
        let inputs = self.right_side_input.as_ref();
        let right = index.and_then(|index| inputs?.get(index)?.as_ref());
        right.unwrap_or_else(|| self.play_config(mode))
    }

    /// 選曲画面の操作に使うモード
    pub fn music_select_mode(&self) -> Mode {
        match self.musicselectinput {
            1 => Mode::Popn9K,
            2 => Mode::Beat14K,
            _ => Mode::Beat7K,
        }
    }

    pub fn music_select_input_config(&mut self, side: PlaySide) -> &mut PlayModeConfig {
        match self.music_select_mode() {
            Mode::Beat7K => self.play_input_config(Mode::Beat7K, side),
            mode => self.play_config_mut(mode),
        }
    }

    pub fn skin(&self, skin: SkinType) -> Option<&SkinConfig> {
        self.skin.get(skin.id() as usize)?.as_ref()
    }

    fn skin_slot(&mut self, skin: SkinType, side: PlaySide) -> &mut Option<SkinConfig> {
        let index = match skin.mode() {
            Some(mode) if PlaySide::supports_skin(skin) => self.right_side_index(mode, side),
            _ => None,
        };
        match index {
            Some(index) => {
                self.ensure_right_side_settings();
                &mut self.right_side_skin.as_mut().expect("created above")[index]
            }
            None => &mut self.skin[skin.id() as usize],
        }
    }

    pub fn skin_config(&mut self, skin: SkinType, side: PlaySide) -> Option<&mut SkinConfig> {
        self.skin_slot(skin, side).as_mut()
    }

    pub fn set_skin_config(&mut self, skin: SkinType, side: PlaySide, config: Option<SkinConfig>) {
        *self.skin_slot(skin, side) = config;
    }

    pub fn skin_history(&self, side: PlaySide) -> &[SkinConfig] {
        match side {
            PlaySide::P1 => &self.skin_history,
            PlaySide::P2 => self.right_side_skin_history.as_deref().unwrap_or_default(),
        }
    }

    pub fn set_skin_history(&mut self, side: PlaySide, history: Vec<SkinConfig>) {
        match side {
            PlaySide::P1 => self.skin_history = history,
            PlaySide::P2 => self.right_side_skin_history = Some(history),
        }
    }

    pub fn select_controller_backend(&mut self, backend: ControllerBackend) {
        self.controller_backend = backend;
        for mode in Mode::ALL {
            self.play_config_mut(play_config_mode(mode))
                .select_controller_backend(backend, play_config_mode(mode));
        }
        let inputs = self.right_side_input.iter_mut().flatten();
        for (input, mode) in inputs.zip(PlaySide::MODES) {
            if let Some(input) = input {
                input.select_controller_backend(backend, mode);
            }
        }
    }

    /// BATTLE の 2P のゲージの種類。未設定なら 1P と同じ
    pub fn gauge_2p(&self) -> i32 {
        if self.gauge_2p >= 0 {
            self.gauge_2p
        } else {
            self.gauge
        }
    }

    pub fn set_gauge_2p(&mut self, gauge: i32) {
        self.gauge_2p = gauge.clamp(0, 5);
    }

    pub fn notes_display_timing_auto_adjust_speed(&self) -> i32 {
        self.notes_display_timing_auto_adjust_speed
    }

    pub fn set_notes_display_timing_auto_adjust_speed(&mut self, speed: i32) {
        self.notes_display_timing_auto_adjust_speed =
            speed.clamp(Self::AUTOADJUST_FAST, Self::AUTOADJUST_SONG);
    }

    /// 自動調整の設定を 1 つの値で返す。0 は OFF、1 から 4 は速い・標準・ゆっくり・曲の終わりにまとめて。
    ///
    /// The auto adjust setting as one value: 0 is off, 1 to 4 are fast, standard, slow and once per song.
    pub fn notes_display_timing_auto_adjust_mode(&self) -> i32 {
        if self.notes_display_timing_auto_adjust {
            self.notes_display_timing_auto_adjust_speed + 1
        } else {
            0
        }
    }

    pub fn set_notes_display_timing_auto_adjust_mode(&mut self, mode: i32) {
        self.notes_display_timing_auto_adjust = mode > 0;
        if mode > 0 {
            self.set_notes_display_timing_auto_adjust_speed(mode - 1);
        }
    }

    pub fn doubleoption(&self) -> i32 {
        self.doubleoption
    }

    /// DP オプション 0:OFF 1:FLIP を設定する。
    /// 旧設定の 2(BATTLE)/3(BATTLE AS) は KEY MODE CONVERT の DOUBLE MIRROR (手動/AUTO) として設定する
    pub fn set_doubleoption(&mut self, doubleoption: i32) {
        self.resolve_key_mode_convert();
        if doubleoption >= 2 {
            self.key_mode_convert = KeyModeConvert::DoubleMirror.id();
            self.double_mirror_scratch = i32::from(doubleoption == 3);
        }
        self.doubleoption = normalize_double_option(doubleoption);
    }

    pub fn key_mode_convert(&self) -> KeyModeConvert {
        if self.key_mode_convert >= 0 {
            KeyModeConvert::of(self.key_mode_convert)
        } else if self.seven_to_nine_pattern > 0 {
            KeyModeConvert::SevenToNine
        } else {
            KeyModeConvert::Off
        }
    }

    pub fn set_key_mode_convert(&mut self, convert: KeyModeConvert) {
        self.key_mode_convert = convert.id();
    }

    pub fn double_mirror_scratch(&self) -> i32 {
        self.double_mirror_scratch
    }

    pub fn set_double_mirror_scratch(&mut self, scratch: i32) {
        self.double_mirror_scratch = scratch.clamp(0, 1);
    }

    pub fn play_config(&self, mode: Mode) -> &PlayModeConfig {
        match mode {
            Mode::Beat5K => &self.mode5,
            Mode::Beat7K | Mode::Popn5K => &self.mode7,
            Mode::Beat10K => &self.mode10,
            Mode::Beat14K => &self.mode14,
            Mode::Popn9K => &self.mode9,
            Mode::Keyboard24K => &self.mode24,
            Mode::Keyboard24KDouble => &self.mode24double,
        }
    }

    pub fn play_config_mut(&mut self, mode: Mode) -> &mut PlayModeConfig {
        match mode {
            Mode::Beat5K => &mut self.mode5,
            Mode::Beat7K | Mode::Popn5K => &mut self.mode7,
            Mode::Beat10K => &mut self.mode10,
            Mode::Beat14K => &mut self.mode14,
            Mode::Popn9K => &mut self.mode9,
            Mode::Keyboard24K => &mut self.mode24,
            Mode::Keyboard24KDouble => &mut self.mode24double,
        }
    }

    /// 選曲時のモードフィルターの代表のモード
    pub fn mode(&self) -> Option<Mode> {
        self.mode_filter().primary_mode()
    }

    pub fn set_mode(&mut self, mode: Option<Mode>) {
        self.set_mode_filter(ModeFilter::from_mode(mode));
    }

    pub fn mode_filter(&self) -> ModeFilter {
        self.mode_filter
            .unwrap_or_else(|| ModeFilter::from_mode(self.mode))
    }

    pub fn set_mode_filter(&mut self, filter: ModeFilter) {
        self.mode_filter = Some(filter);
        self.mode = filter.primary_mode();
    }

    pub fn enabled_mode_filters(&self) -> Vec<ModeFilter> {
        self.enabled_mode_filters
            .iter()
            .copied()
            .flatten()
            .collect()
    }

    pub fn set_enabled_mode_filters(&mut self, filters: &[ModeFilter]) {
        self.enabled_mode_filters = filters.iter().copied().map(Some).collect();
        self.sanitize_mode_filters();
    }

    pub fn is_mode_filter_enabled(&self, filter: ModeFilter) -> bool {
        self.enabled_mode_filters.contains(&Some(filter))
    }

    fn sanitize_mode_filters(&mut self) {
        let filters: BTreeSet<_> = self.enabled_mode_filters.iter().flatten().collect();
        self.enabled_mode_filters = if filters.is_empty() {
            ModeFilter::DEFAULT.map(Some).into()
        } else {
            filters.into_iter().copied().map(Some).collect()
        };
    }

    pub fn sort(&self) -> i32 {
        self.sort
    }

    pub fn set_sort(&mut self, sort: i32) {
        self.sort = sort;
    }

    pub fn sortid(&self) -> Option<&str> {
        self.sortid.as_deref()
    }

    pub fn set_sortid(&mut self, sortid: Option<&str>) {
        self.sortid = sortid.map(Into::into);
    }

    pub fn enabled_bar_sorters(&self) -> Vec<BarSorter> {
        self.enabled_bar_sorters.iter().copied().flatten().collect()
    }

    pub fn set_enabled_bar_sorters(&mut self, sorters: &[BarSorter]) {
        self.enabled_bar_sorters = sorters.iter().copied().map(Some).collect();
        self.sanitize_bar_sorters();
    }

    fn sanitize_bar_sorters(&mut self) {
        let mut sorters: Vec<Option<BarSorter>> = Vec::new();
        for sorter in &self.enabled_bar_sorters {
            if sorter.is_some() && !sorters.contains(sorter) {
                sorters.push(*sorter);
            }
        }
        if sorters.is_empty() {
            sorters = BarSorter::DEFAULT.map(Some).into();
        }
        self.enabled_bar_sorters = sorters;
    }

    pub fn cycle_bar_sorter(&mut self, direction: i32) {
        let sorters = self.enabled_bar_sorters();
        let selected = self.sortid.as_deref().and_then(BarSorter::from_name);
        let index = selected.and_then(|selected| sorters.iter().position(|&s| s == selected));
        let next = match (index, direction >= 0) {
            (None, true) => 0,
            (None, false) => sorters.len() - 1,
            (Some(index), true) => (index + 1) % sorters.len(),
            (Some(index), false) => (index + sorters.len() - 1) % sorters.len(),
        };
        let selected = sorters[next];
        self.sortid = Some(selected.name().into());
        // Keep the legacy eight-choice numeric property independent of array order.
        if let Some(sort) = BarSorter::DEFAULT.iter().position(|&s| s == selected) {
            self.sort = sort as i32;
        }
    }

    /// 7to9 の皿位置 1〜6。旧設定の 0(OFF) は既定値 (SC2KEY3~9) を返す
    pub fn seven_to_nine_pattern(&self) -> i32 {
        if (1..=6).contains(&self.seven_to_nine_pattern) {
            self.seven_to_nine_pattern
        } else {
            ConvertSetting::DEFAULT_SEVEN_TO_NINE_PATTERN
        }
    }

    /// 7to9 の皿位置 1〜6 を設定する。変換の種類は変えない
    pub fn set_seven_to_nine_pattern(&mut self, pattern: i32) {
        self.resolve_key_mode_convert();
        self.seven_to_nine_pattern = pattern.clamp(1, 6);
    }

    pub fn shortcut_binding(&self, action: KeyboardShortcut) -> i32 {
        let binding = self.select_shortcuts.get(action.name());
        binding.copied().unwrap_or(action.default_binding())
    }

    pub fn shortcut_conflict(
        &self,
        action: KeyboardShortcut,
        binding: i32,
    ) -> Option<KeyboardShortcut> {
        if binding == KeyboardShortcut::DISABLED {
            return None;
        }
        KeyboardShortcut::ALL.into_iter().find(|&other| {
            other != action && action.overlaps(other) && self.shortcut_binding(other) == binding
        })
    }

    /// 割り当てられないキーや、他の操作と重なるキーなら `false`
    pub fn set_shortcut_binding(&mut self, action: KeyboardShortcut, binding: i32) -> bool {
        if !action.is_assignable(binding) || self.shortcut_conflict(action, binding).is_some() {
            return false;
        }
        if binding == action.default_binding() {
            self.select_shortcuts.remove(action.name());
        } else {
            self.select_shortcuts.insert(action.name().into(), binding);
        }
        true
    }

    pub fn reset_shortcuts(&mut self) {
        self.select_shortcuts.clear();
    }

    fn validate_shortcuts(&mut self) {
        self.select_shortcuts.retain(|name, binding| {
            let mut actions = KeyboardShortcut::ALL.into_iter();
            actions
                .find(|action| action.name() == name)
                .is_some_and(|action| {
                    *binding != action.default_binding() && action.is_assignable(*binding)
                })
        });
        // Restore invalid collisions without rejecting intentional swaps of defaults.
        loop {
            let collides = |action: &KeyboardShortcut| {
                self.select_shortcuts
                    .get(action.name())
                    .is_some_and(|&binding| self.shortcut_conflict(*action, binding).is_some())
            };
            let collisions: Vec<_> = KeyboardShortcut::ALL.into_iter().filter(collides).collect();
            if collisions.is_empty() {
                break;
            }
            for action in collisions {
                self.select_shortcuts.remove(action.name());
            }
        }
    }

    pub fn secondary_scoring_rule_ids(&self) -> &[String] {
        &self.secondary_scoring_rule_ids
    }

    /// 知らないルールと beatoraja のルール、重複を除いて設定する
    pub fn set_secondary_scoring_rule_ids(&mut self, ids: &[String]) {
        let mut rules: Vec<String> = Vec::new();
        for id in ids {
            let secondary = SecondaryScoringRule::by_id(id)
                .is_some_and(|rule| rule != SecondaryScoringRule::Beatoraja);
            if secondary && !rules.contains(id) {
                rules.push(id.clone());
            }
        }
        self.secondary_scoring_rule_ids = rules;
    }

    pub fn primary_scoring_rule(&self, mode: Mode) -> SecondaryScoringRule {
        self.primary_scoring_rule_ids
            .get(mode.name())
            .and_then(|id| SecondaryScoringRule::by_id(id))
            .unwrap_or(SecondaryScoringRule::Beatoraja)
    }

    pub fn set_primary_scoring_rule(&mut self, mode: Mode, rule: SecondaryScoringRule) {
        self.primary_scoring_rule_ids
            .insert(mode.name().into(), rule.id().into());
    }

    /// 旧設定の 7to9 (sevenToNinePattern 1〜6) と DP オプションの BATTLE (doubleoption 2/3) を
    /// KEY MODE CONVERT に移す。両方有効だった場合は、7KEYS で実際に効いていた BATTLE を優先する
    fn migrate_key_mode_convert(&mut self) {
        if self.doubleoption >= 2 {
            self.key_mode_convert = KeyModeConvert::DoubleMirror.id();
            self.double_mirror_scratch = i32::from(self.doubleoption == 3);
        }
        self.doubleoption = normalize_double_option(self.doubleoption);
        if self.key_mode_convert >= 0 {
            self.key_mode_convert = KeyModeConvert::of(self.key_mode_convert).id();
        }
        self.double_mirror_scratch = self.double_mirror_scratch.clamp(0, 1);
        self.seven_to_nine_pattern = self.seven_to_nine_pattern.clamp(0, 6);
    }

    /// 未指定 (旧設定) の KEY MODE CONVERT を、旧設定から読み取った値で確定する
    fn resolve_key_mode_convert(&mut self) {
        self.key_mode_convert = self.key_mode_convert().id();
    }

    fn validate_skins(&mut self) {
        self.skin.resize(SkinType::ALL.len(), None);
        for (skin, skin_type) in self.skin.iter_mut().zip(SkinType::ALL) {
            if !skin.as_mut().is_some_and(Validatable::validate) {
                let mut default = SkinConfig::default_for(skin_type.id());
                *skin = default.validate().then_some(default);
            }
        }
        let histories = [
            Some(&mut self.skin_history),
            self.right_side_skin_history.as_mut(),
        ];
        for history in histories.into_iter().flatten() {
            history.truncate(MAX_SKIN_HISTORY_ENTRIES);
            *history = remove_invalid_elements(std::mem::take(history).into_iter().map(Some));
        }
    }

    fn validate_play_modes(&mut self) {
        self.select_controller_backend(self.controller_backend);
        for mode in Mode::ALL
            .into_iter()
            .filter(|&mode| play_config_mode(mode) == mode)
        {
            self.play_config_mut(mode).validate(mode);
        }
        if self.independent_play_sides
            || self.right_side_input.is_some()
            || self.right_side_skin.is_some()
        {
            self.ensure_right_side_settings();
            let inputs = self.right_side_input.iter_mut().flatten().flatten();
            for (input, mode) in inputs.zip(PlaySide::MODES) {
                input.clear_playconfig();
                input.validate_inputs(mode);
            }
        }
    }

    fn validate_ir(&mut self) {
        if self.irconfig.is_empty() {
            let names = ir_connection_manager::names();
            self.irconfig = names.iter().map(|name| IrConfig::new(name)).collect();
        }
        let keeps_unknown = ir_connection_manager::keeps_unknown_accounts();
        let mut known = BTreeSet::new();
        self.irconfig.retain_mut(|ir| {
            let is_new = known.insert(ir.irname.clone());
            is_new && (ir.validate() || keeps_unknown)
        });
    }

    pub fn validate(&mut self) {
        let clamp = |value: &mut i32, min, max| *value = (*value).clamp(min, max);
        let clamp_finite = |value: &mut f64, default| {
            *value = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                default
            };
        };

        let ids = std::mem::take(&mut self.secondary_scoring_rule_ids);
        self.set_secondary_scoring_rule_ids(&ids);
        self.validate_shortcuts();
        self.validate_skins();
        self.validate_play_modes();

        clamp(&mut self.sort, 0, BarSorter::DEFAULT.len() as i32 - 1);
        self.sanitize_bar_sorters();
        let sorter = self.sortid.as_deref().and_then(BarSorter::from_name);
        if sorter.is_none() {
            self.sortid = Some(BarSorter::DEFAULT[self.sort as usize].name().into());
        }
        clamp(&mut self.gauge, 0, 5);
        clamp(&mut self.gauge_2p, -1, 5);
        clamp(
            &mut self.gauge_auto_shift,
            Self::GAUGEAUTOSHIFT_NONE,
            Self::GAUGEAUTOSHIFT_SELECT_TO_UNDER,
        );
        clamp(
            &mut self.bottom_shiftable_gauge,
            GrooveGauge::ASSIST_EASY as i32,
            GrooveGauge::NORMAL as i32,
        );
        clamp(&mut self.random, 0, 9);
        clamp(&mut self.random2, 0, 9);
        self.migrate_key_mode_convert();
        self.name = if is_blank(&self.name) {
            "NO NAME".into()
        } else {
            utf16_prefix(&self.name, MAX_PLAYER_NAME_LENGTH).into()
        };
        if is_blank(&self.chart_replication_mode) {
            self.chart_replication_mode = "NONE".into();
        }
        if is_blank(&self.targetid) {
            self.targetid = "MAX".into();
        }
        self.targetlist.truncate(MAX_TARGET_LIST_ENTRIES);
        self.targetlist
            .retain(|target| !is_blank(target) && utf16_len(target) <= 128);
        clamp(
            &mut self.judgetiming,
            Self::JUDGETIMING_MIN,
            Self::JUDGETIMING_MAX,
        );
        self.set_notes_display_timing_auto_adjust_speed(
            self.notes_display_timing_auto_adjust_speed,
        );
        clamp(
            &mut self.misslayer_duration,
            Self::MISS_LAYER_DURATION_MIN,
            Self::MISS_LAYER_DURATION_MAX,
        );
        // 旧設定はモードだけを保存している
        let filter = match self.mode_filter {
            Some(ModeFilter::All) if self.mode.is_some() => ModeFilter::from_mode(self.mode),
            _ => self.mode_filter(),
        };
        self.set_mode_filter(filter);
        self.sanitize_mode_filters();
        clamp(&mut self.musicselectinput, 0, 2);
        clamp(&mut self.lnmode, 0, 2);
        clamp(&mut self.key_judge_window_rate_perfect_great, 25, 400);
        clamp(&mut self.key_judge_window_rate_great, 0, 400);
        clamp(&mut self.key_judge_window_rate_good, 0, 400);
        clamp(&mut self.scratch_judge_window_rate_perfect_great, 25, 400);
        clamp(&mut self.scratch_judge_window_rate_great, 0, 400);
        clamp(&mut self.scratch_judge_window_rate_good, 0, 400);
        clamp(&mut self.longnote_margin_rate, 0, 400);
        clamp(
            &mut self.hran_threshold_bpm,
            Self::HRAN_THRESHOLD_BPM_MIN,
            Self::HRAN_THRESHOLD_BPM_MAX,
        );
        self.autosavereplay.resize(4, 0);
        clamp(&mut self.seven_to_nine_type, 0, 2);
        clamp(
            &mut self.exit_press_duration,
            Self::EXIT_PRESS_DURATION_MIN,
            Self::EXIT_PRESS_DURATION_MAX,
        );
        // 0 は変更なし、1 からは ScrollSpeedModifier, LongNoteModifier, MineNoteModifier のモード
        clamp(&mut self.scroll_mode, 0, 2);
        clamp(&mut self.longnote_mode, 0, 5);
        clamp(&mut self.mine_mode, 0, 4);
        clamp(&mut self.scroll_section, 1, 1024);
        clamp_finite(&mut self.scroll_rate, 0.5);
        clamp_finite(&mut self.longnote_rate, 1.0);
        clamp(
            &mut self.extranote_depth,
            Self::EXTRA_NOTE_DEPTH_MIN,
            Self::EXTRA_NOTE_DEPTH_MAX,
        );
        self.validate_ir();
        clamp(
            &mut self.max_request_count,
            Self::MAX_REQUEST_COUNT_MIN,
            Self::MAX_REQUEST_COUNT_MAX,
        );
    }

    /// プレイヤーがいなければ player1 を作る
    pub fn init(config: &mut Config) {
        // TODO プレイヤーアカウント検証
        if !is_usable_path(&config.playerpath) {
            warn!("Invalid player directory in system config");
            return;
        }
        if let Err(error) = init_player(config) {
            warn!("Failed to create the first player : {error}");
        }
    }

    pub fn create(playerpath: &str, playerid: &str) {
        let Some(directory) = player_directory(playerpath, playerid) else {
            warn!("Refusing to create player with an invalid id");
            return;
        };
        if directory.exists() {
            return;
        }
        if let Err(error) = fs::create_dir_all(&directory) {
            warn!("Failed to create player : {error}");
            return;
        }
        let mut player = Self {
            id: Some(playerid.into()),
            ..Self::default()
        };
        player.write(playerpath);
    }

    /// 名前順
    pub fn read_all_player_id(playerpath: &str) -> Vec<String> {
        let paths = match fs::read_dir(playerpath) {
            Ok(paths) => paths,
            Err(error) => {
                warn!("Failed to list players : {error}");
                return Vec::new();
            }
        };
        let mut ids: Vec<_> = paths
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_valid_player_id(name))
            .collect();
        ids.sort();
        ids
    }

    /// 読めない設定ファイルは別名で残して初期設定を返す。ID かフォルダが使えないときだけ `None`
    pub fn read(playerpath: &str, playerid: &str, backend: ControllerBackend) -> Option<Self> {
        let Some(directory) = player_directory(playerpath, playerid) else {
            warn!("Refusing to load player config with an invalid path or id");
            return None;
        };
        let path = directory.join(CONFIG_PATH);
        // 旧コンフィグ読み込み。そのうち削除
        let path_old = directory.join(CONFIG_PATH_OLD);
        let mut player = if path.exists() {
            read_file(&path).unwrap_or_else(|error| {
                warn!(
                    "PlayerConfigの読み込み失敗 - Path : {} , Log : {error}",
                    path.display()
                );
                safe_files::keep_copy(&path, "config_backup");
                Self::default()
            })
        } else if path_old.exists() {
            read_file(&path_old).unwrap_or_else(|error| {
                warn!(
                    "PlayerConfigの読み込み失敗 - Path : {} , Log : {error}",
                    path_old.display()
                );
                Self::default()
            })
        } else {
            Self::default()
        };
        player.id = Some(playerid.into());
        player.select_controller_backend(backend);
        player.validate();
        Some(player)
    }

    /// 保存できたかどうかを返す
    pub fn write(&mut self, playerpath: &str) -> bool {
        if preview_guard::blocks("player config write") {
            return false;
        }
        let id = self.id.as_deref().unwrap_or_default();
        let Some(directory) = player_directory(playerpath, id) else {
            warn!("Refusing to write player config with an invalid path or id");
            return false;
        };
        self.validate();
        let json = gdx_json::to_string(self);
        let result = safe_files::write(&directory.join(CONFIG_PATH), json.as_bytes());
        if let Err(error) = &result {
            error!("プレイヤー設定の保存失敗 : {error}");
        }
        result.is_ok()
    }
}

/// 設定を持つモード。持たないモードは 7KEYS の設定を使う
fn play_config_mode(mode: Mode) -> Mode {
    match mode {
        Mode::Popn5K => Mode::Beat7K,
        mode => mode,
    }
}

fn read_file(path: &Path) -> io::Result<PlayerConfig> {
    if !path.is_file() || path.metadata()?.len() > MAX_PLAYER_CONFIG_FILE_SIZE {
        return Err(io::Error::other(format!(
            "file is not regular or exceeds {MAX_PLAYER_CONFIG_FILE_SIZE} bytes"
        )));
    }
    let json = fs::read_to_string(path)?;
    let config: Option<PlayerConfig> = gdx_json::from_str(&json).map_err(io::Error::other)?;
    config.ok_or_else(|| io::Error::other("root value is null"))
}

pub fn is_valid_player_id(id: &str) -> bool {
    let is_reserved = |c: char| matches!(c, '/' | '\\') || c.is_control();
    !is_blank(id)
        && utf16_len(id) <= MAX_PLAYER_NAME_LENGTH
        && !matches!(id, "." | "..")
        && !id.contains(is_reserved)
}

fn player_directory(playerpath: &str, playerid: &str) -> Option<PathBuf> {
    (is_usable_path(playerpath) && is_valid_player_id(playerid))
        .then(|| Path::new(playerpath).join(playerid))
}

fn init_player(config: &mut Config) -> io::Result<()> {
    fs::create_dir_all(&config.playerpath)?;
    let has_player = !PlayerConfig::read_all_player_id(&config.playerpath).is_empty()
        && PlayerConfig::read(
            &config.playerpath,
            &config.playername,
            ControllerBackend::JInput,
        )
        .is_some();
    if has_player {
        return Ok(());
    }
    PlayerConfig::create(&config.playerpath, "player1");
    let directory = Path::new(&config.playerpath).join("player1");
    // スコアデータコピー
    if Path::new("playerscore.db").exists() {
        fs::copy("playerscore.db", directory.join("score.db"))?;
    }
    // リプレイデータコピー
    let replay = directory.join("replay");
    fs::create_dir(&replay)?;
    if let Ok(paths) = fs::read_dir("replay") {
        for path in paths.flatten() {
            if let Err(error) = fs::copy(path.path(), replay.join(path.file_name())) {
                warn!("Failed to copy a replay : {error}");
                break;
            }
        }
    }
    config.playername = "player1".into();
    Ok(())
}

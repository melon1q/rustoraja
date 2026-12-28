use std::cell::RefCell;
use std::sync::Arc;

use crate::bms::model::{BmsModel, Mode};
use crate::ir::RankingData;
use crate::play::secondary_judging_group::GaugeHistory;
use crate::play::{
    GrooveGauge, JudgeAlgorithm, JudgeManager, KeyDensityRegistry, KeyPressLog, KeyPressStats,
    LaneCanvas, LaneRenderer, LaneSkin, PracticeConfiguration, ScoringInfo, SecondaryScoringRule,
};
use crate::result::TimingDistribution;
use crate::select::BarList;
use crate::select::bar::Bar;
use crate::skin::SkinType;
use crate::skin::object::{Canvas, Placement};
use crate::song::SongData;
use crate::{
    BmsPlayerMode, CourseDataConstraint, MainContext, MainStateType, PlayConfig, PlayerConfig,
    PlayerInformation, ReplayData, ScoreData, ScoreDataProperty,
};

/// 画面。スキンの属性はこの公開範囲だけを見る
pub trait Screen {
    fn kind(&self) -> MainStateType;

    /// 表示中のスコアから計算した値
    fn score(&self) -> &ScoreDataProperty;

    /// 表示中のスコア
    fn score_data(&self) -> Option<&ScoreData>;

    /// 表示中のスコアと比べるライバルのスコア
    fn rival_score_data(&self) -> Option<&ScoreData> {
        None
    }

    fn judge_count(&self, judge: usize, fast: bool) -> i32 {
        self.score_data()
            .map_or(0, |score| score.judge_count_side(judge, fast))
    }

    /// 現在開いているパネル(LR2スキンの panel 番号)。0 は通常画面。パネルを持たない画面は常に0
    fn panel_state(&self) -> i32 {
        0
    }

    /// パネルを開く。開いていれば閉じる
    fn toggle_panel(&mut self, _main: &mut MainContext, _panel: i32) {}

    /// 画面ごとに決まっているイベントと、スキンが定義したイベント
    fn execute_event(&mut self, _main: &mut MainContext, _id: i32, _arg1: i32, _arg2: i32) {}

    /// 画面が使うスキンの種類
    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        None
    }

    /// 画面に入る。スキンはこの後に読み込む
    fn create(&mut self, _main: &mut MainContext) {}

    /// スキンを読み込んだ後、描画を始める前
    fn prepare(&mut self, _main: &mut MainContext) {}

    /// フレームごとに状態を進める
    fn render(&mut self, _main: &mut MainContext) {}

    /// フレームごとに入力を処理する
    fn input(&mut self, _main: &mut MainContext) {}

    /// スキンが処理しなかったマウスの操作。`is_on_timer` は、指定したタイマーで表示中の画像の上か
    fn mouse_pressed_outside(
        &mut self,
        _main: &mut MainContext,
        _button: i32,
        _is_on_timer: &dyn Fn(i32) -> bool,
    ) {
    }

    /// 選んでいるスキンの見本を描く(スキン設定画面)
    fn draw_preview(
        &mut self,
        _main: &mut MainContext,
        _canvas: &mut dyn Canvas,
        _placement: &Placement,
    ) {
    }

    /// 今の画面でスキンを描くか
    fn draws_skin(&self, _main: &MainContext) -> bool {
        true
    }

    /// スキンが描かないものを、画面が文字だけで描く
    fn draw_fallback(&mut self, _main: &mut MainContext, _canvas: &mut dyn Canvas) {}

    /// 画面を離れる
    fn shutdown(&mut self, _main: &mut MainContext) {}

    fn select(&self) -> Option<&dyn SelectView> {
        None
    }

    fn select_mut(&mut self) -> Option<&mut dyn SelectView> {
        None
    }

    fn play(&self) -> Option<&dyn PlayView> {
        None
    }

    fn play_mut(&mut self) -> Option<&mut dyn PlayView> {
        None
    }

    fn result(&self) -> Option<&dyn ResultView> {
        None
    }

    fn result_mut(&mut self) -> Option<&mut dyn ResultView> {
        None
    }

    fn key_config(&self) -> Option<&dyn KeyConfigView> {
        None
    }

    fn key_config_mut(&mut self) -> Option<&mut dyn KeyConfigView> {
        None
    }

    fn skin_config(&self) -> Option<&dyn SkinConfigView> {
        None
    }

    fn skin_config_mut(&mut self) -> Option<&mut dyn SkinConfigView> {
        None
    }
}

/// 選曲画面
pub trait SelectView {
    fn selected_bar(&self) -> Option<&Arc<Bar>>;
    fn bar_list(&self) -> BarList<'_>;
    /// クリックで開いたパネルの番号。無ければ 0
    fn click_panel(&self) -> i32;
    /// マウスで選んだバーを開くか、プレイする
    fn open_bar(&mut self, main: &mut MainContext, bar: &Arc<Bar>);
    /// 今のフォルダを閉じる
    fn close_folder(&mut self, main: &mut MainContext);
    /// 指定したバーでライバルのスコアを比べられるか
    fn can_compare_rival_with(&self, main: &MainContext, bar: &Bar) -> bool;
    fn directory_text(&self) -> &str;
    fn selected_position(&self) -> f32;
    /// 選択位置を動かし、選択中のバーに合わせて表示を更新する
    fn move_to_position(&mut self, main: &mut MainContext, position: f32);

    fn ranking(&self) -> Option<&RankingData>;
    fn ranking_offset(&self) -> usize;
    fn ranking_position(&self) -> f32;
    fn set_ranking_position(&mut self, position: f32);
    /// ランキングを読み込むまでの時間(ミリ秒)。読み込まない場合は `None`
    fn ranking_duration(&self) -> Option<i64>;

    /// 選択中のリプレイ。無ければ `None`
    fn selected_replay(&self) -> Option<usize>;
    fn rival(&self) -> Option<&PlayerInformation>;
    fn can_compare_rival(&self, main: &MainContext) -> bool;
    /// `None` でライバルを外す。番号はライバルの一覧の添字
    fn set_rival(&mut self, main: &mut MainContext, rival: Option<usize>);
    /// 選択中のライバルの、一覧の中の番号
    fn rival_index(&self) -> Option<usize>;

    fn has_constraint(&self, constraint: CourseDataConstraint) -> bool;
    fn scoring_info(&self, main: &MainContext) -> Option<ScoringInfo>;
    /// 選択中の譜面のスコア計算。`is_configured` なら設定された値
    fn primary_scoring_rule(
        &self,
        main: &MainContext,
        is_configured: bool,
    ) -> Option<SecondaryScoringRule>;
    /// 選択中のバーのプレイ設定。`side` は BATTLE の 2P なら 1。モードの違う曲を含むコースなら `None`
    fn play_config<'a>(&self, player: &'a PlayerConfig, side: usize) -> Option<&'a PlayConfig>;
    fn play_config_mut<'a>(
        &self,
        player: &'a mut PlayerConfig,
        side: usize,
    ) -> Option<&'a mut PlayConfig>;
    /// 今のフォルダを読み直す
    fn update_bars(&mut self, main: &mut MainContext);
    /// 選択中の曲かフォルダを開く
    fn select_song(&mut self, main: &mut MainContext, mode: BmsPlayerMode);
    fn search(&mut self, main: &mut MainContext, text: &str);
    /// 選択中のバーがローカルの難易度表なら読み直して `true`
    fn update_local_table(&mut self, main: &mut MainContext) -> bool;
}

/// プレイ画面の段階
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlayState {
    Preload,
    Practice,
    PracticeFinished,
    Ready,
    Play,
    Failed,
    Finished,
}

/// 譜面を読み終えてから使えるもの
#[derive(Clone, Copy)]
pub struct PlayParts<'a> {
    pub judge: &'a JudgeManager,
    lanes: &'a [LaneRenderer],
    gauges: &'a [GrooveGauge],
}

impl<'a> PlayParts<'a> {
    /// `lanes` と `gauges` は 1P から順に並び、空ではない
    pub fn new(
        judge: &'a JudgeManager,
        lanes: &'a [LaneRenderer],
        gauges: &'a [GrooveGauge],
    ) -> Self {
        Self {
            judge,
            lanes,
            gauges,
        }
    }

    /// 2P が無ければ 1P のもの
    pub fn lane(&self, side: usize) -> &'a LaneRenderer {
        self.lanes.get(side).unwrap_or(&self.lanes[0])
    }

    /// 2P が無ければ 1P のもの
    pub fn gauge(&self, side: usize) -> &'a GrooveGauge {
        self.gauges.get(side).unwrap_or(&self.gauges[0])
    }
}

/// プレイ画面
pub trait PlayView {
    fn parts(&self) -> Option<PlayParts<'_>>;
    fn state(&self) -> PlayState;
    fn mode(&self) -> Option<Mode>;
    fn judge_algorithm(&self, main: &MainContext) -> JudgeAlgorithm;
    /// 実際に使った譜面のオプション
    fn option_information(&self) -> Option<&ReplayData>;
    /// 曲の長さ(ミリ秒)
    fn playtime(&self) -> i32;
    fn practice(&self) -> &PracticeConfiguration;
    fn practice_mut(&mut self) -> &mut PracticeConfiguration;
    fn key_press_log(&self) -> &KeyPressLog;
    fn key_press_stats(&self) -> &RefCell<KeyPressStats>;
    /// 打鍵密度などの計算。スキンが読み込み時に登録する
    fn key_density(&self) -> &RefCell<KeyDensityRegistry>;
    /// BATTLE か
    fn is_battle(&self) -> bool;
    fn is_poor_layer_showing(&self, main: &MainContext, player: usize) -> bool;
    /// 演奏中の譜面。判定の結果も入っている
    fn model(&self) -> Option<&BmsModel>;
    /// レーンに描く譜面上の時刻(ms)。`time` は画面の時間
    fn chart_time(&self, main: &MainContext, time: i64) -> i64;
    /// 1人分のレーンを描く。`side` は BATTLE の 2P なら 1
    fn draw_lanes(
        &mut self,
        main: &mut MainContext,
        side: usize,
        skin: &LaneSkin,
        canvas: &mut dyn LaneCanvas,
    );
    /// 画面を続けたままスキンを入れ替えた。スキンから作ったものを作り直す
    fn skin_replaced(&mut self, _note_expansion_rate: [i32; 2]) {}
}

/// リプレイの保存状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayStatus {
    Exist,
    NotExist,
    Saved,
}

/// 曲のリザルト画面だけにある表示
pub struct MusicResultView<'a> {
    /// 譜面を読んでいなければ `None`
    pub total_notes: Option<i32>,
    /// 他のルールのスコアと切り替えられるか
    pub can_switch_score_display: bool,
    pub is_showing_secondary_score: bool,
    /// 表示中のスコアを保存するか
    pub is_score_update_allowed: bool,
    /// 難易度を評価できる曲と、そのロングノートの種類
    pub editable_level_review: Option<(&'a Arc<SongData>, i32)>,
    pub scoring_rule_name: String,
    pub scoring_summary: String,
    pub primary_scoring_details: String,
}

/// 曲とコースのリザルト画面
pub trait ResultView {
    /// 表示するスコア
    fn display_score(&self) -> Option<&ScoreData>;
    /// プレイ前のスコア
    fn display_old_score(&self) -> &ScoreData;
    /// プレイしたルールでの、プレイ前のスコア
    fn old_score(&self) -> &ScoreData {
        self.display_old_score()
    }
    fn gauge_type(&self) -> i32;
    fn display_gauge_value(&self, main: &MainContext) -> f32;
    /// 表示するスコアのルールのゲージ
    fn display_gauge<'a>(&'a self, main: &'a MainContext) -> Option<&'a GrooveGauge> {
        main.resource.groove_gauge.as_ref()
    }
    /// 演奏が終わったときのゲージ。コースでは最後の曲のもの
    fn final_gauge_value(&self, main: &MainContext) -> f32 {
        self.display_gauge_value(main)
    }
    /// 時間の付いたゲージの推移。無ければ `None`
    fn display_gauge_history(&self) -> Option<&GaugeHistory> {
        None
    }
    /// 表示中のルールの判定の幅。測っていなければ `None`
    fn display_timing_judge_area(&self, _main: &MainContext) -> Option<[[i32; 2]; 5]> {
        None
    }
    fn replay_status(&self, index: usize) -> Option<ReplayStatus>;
    fn save_replay(&mut self, main: &mut MainContext, index: usize);

    /// IR に送らないプレイか
    fn is_offline(&self) -> bool;
    fn ranking(&self) -> Option<&RankingData>;
    fn ranking_offset(&self) -> usize;
    fn ranking_position(&self) -> f32;
    fn set_ranking_position(&mut self, position: f32);

    /// 緑数字の平均(マイクロ秒)。測っていなければ `None`
    fn average_duration(&self) -> Option<i64>;
    fn timing_distribution(&self) -> &TimingDistribution;

    /// コースのリザルト画面では `None`
    fn music(&self, _main: &MainContext) -> Option<MusicResultView<'_>> {
        None
    }

    /// 表示するスコアのルールを切り替える
    fn change_score_display(&mut self, _main: &mut MainContext, _direction: i32) {}
}

/// キーコンフィグ画面の大きさ
pub mod key_config {
    /// キーを割り当てる機器
    pub const SLOT_KEYBOARD: usize = 0;
    pub const SLOT_CONTROLLER1: usize = 1;
    pub const SLOT_CONTROLLER2: usize = 2;
    pub const SLOT_MIDI: usize = 3;
    /// LR2 の画面の、割り当ての欄の数
    pub const SLOT_COUNT: usize = 8;
    /// 一覧に表示する行数
    pub const LIST_ROWS: usize = 16;
    /// スキンから参照できるキーの数
    pub const KEY_ROWS: usize = 64;
    /// ショートカットの一覧に表示する行数
    pub const SHORTCUT_VISIBLE_ROWS: usize = 10;
}

/// キーコンフィグ画面の文字
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyConfigText {
    Slot(usize),
    ShortcutLabel(usize),
    ShortcutBinding(usize),
    ShortcutScope(usize),
    KeyLabel(usize),
    /// キーと機器
    Key(usize, usize),
    RowLabel(usize),
    /// 一覧の行と機器
    Row(usize, usize),
    KeyAssign(usize),
    Mode,
    Target,
    Controller(usize),
    InputDevice,
    Status,
    MusicSelectInput,
    Position,
    ShortcutStatus,
    ShortcutPosition,
}

/// キーコンフィグ画面の状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyConfigFlag {
    /// 指定した機器の入力待ち
    Capturing(usize),
    ShortcutRow(usize),
    ShortcutRowSelected(usize),
    Key(usize),
    KeySelected(usize),
    KeyWaiting(usize),
    Row(usize),
    RowSelected(usize),
    RightSide,
    WaitingInput,
    SelectingDevice,
    EditingShortcuts,
    CapturingShortcut,
    Controller2,
}

/// キーコンフィグ画面の操作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyConfigAction {
    AssignKey(usize),
    /// LR2 のボタンの ID
    SelectLr2Button(i32),
    AssignSlot(usize),
    SelectKey(usize),
    /// キーと機器
    AssignKeySlot(usize, usize),
    SelectRow(usize),
    /// 一覧の行と機器
    AssignRow(usize, usize),
    SelectShortcutRow(usize),
    MoveLr2Cursor(i32),
    ChangeMode(i32),
    MoveCursor(i32),
    /// 選択中のキーを割り当てる
    Assign,
    Delete,
    Cancel,
    CycleController(usize),
    SelectControllerByPress(usize),
    RestoreDefault(usize),
    ChangeMusicSelectInput(i32),
    OpenShortcuts,
    Back,
    MoveShortcutCursor(i32),
    CaptureShortcut,
    DisableShortcut,
    RestoreShortcutDefault,
    ResetAllShortcuts,
    CloseShortcuts,
}

/// キーコンフィグ画面
pub trait KeyConfigView {
    fn text(&self, main: &MainContext, text: KeyConfigText) -> String;
    fn is(&self, main: &MainContext, flag: KeyConfigFlag) -> bool;
    fn perform(&mut self, main: &mut MainContext, action: KeyConfigAction);
    fn mode_index(&self) -> usize;
    /// LR2 の画面のページ。0 は 7KEYS、1 は 9KEYS、2 は 5KEYS
    fn lr2_page(&self) -> i32;
    fn lr2_image_index(&self, id: i32) -> i32;
}

/// スキンプレビューを進める時間(ミリ秒)
pub const PREVIEW_SEEK_MS: i64 = 5000;

/// スキンコンフィグ画面
pub trait SkinConfigView {
    fn skin_type(&self) -> SkinType;
    fn category_name(&self, index: usize) -> String;
    fn display_value(&self, index: usize) -> String;
    fn skin_select_position(&self) -> f32;
    fn set_skin_select_position(&mut self, position: f32);
    /// 選択中のスキンの名前と作者
    fn selected_skin(&self) -> Option<(&str, &str)>;
    fn change_skin(&mut self, main: &mut MainContext, direction: i32);
    fn restart_preview(&mut self, main: &mut MainContext);
    fn toggle_preview_pause(&mut self, main: &mut MainContext);
    fn seek_preview(&mut self, main: &mut MainContext, offset_ms: i64);
    fn change_preview_scenario(&mut self, main: &mut MainContext, direction: i32);
}

/// 表示に必要な状態
#[derive(Clone, Copy)]
pub struct StateRef<'a> {
    pub main: &'a MainContext,
    pub screen: &'a dyn Screen,
}

impl<'a> StateRef<'a> {
    pub fn kind(&self) -> MainStateType {
        self.screen.kind()
    }

    pub fn is_decide(&self) -> bool {
        self.kind() == MainStateType::Decide
    }

    pub fn score(&self) -> &'a ScoreDataProperty {
        self.screen.score()
    }

    pub fn song(&self) -> Option<&'a SongData> {
        self.main.resource.song.as_deref()
    }

    /// 曲のリザルト画面の表示
    pub fn music_result(&self) -> Option<MusicResultView<'a>> {
        self.screen.result()?.music(self.main)
    }

    /// プレイ画面で譜面を読み終えているか
    pub fn play_parts(&self) -> Option<PlayParts<'a>> {
        self.screen.play()?.parts()
    }

    /// 選択中のランキングと、表示を始める順位
    pub fn ranking(&self) -> Option<(&'a RankingData, usize)> {
        let (ranking, offset) = match (self.screen.select(), self.screen.result()) {
            (Some(select), _) => (select.ranking(), select.ranking_offset()),
            (_, Some(result)) => (result.ranking(), result.ranking_offset()),
            _ => (None, 0),
        };
        Some((ranking?, offset))
    }

    /// 比べる相手のスコアを表示できるか
    pub fn is_target_available(&self) -> bool {
        if let Some(select) = self.screen.select() {
            return select.rival().is_some() && select.can_compare_rival(self.main);
        }
        self.main.resource.target_score.is_some()
            && !self
                .music_result()
                .is_some_and(|result| result.is_showing_secondary_score)
    }
}

/// 操作に必要な状態
pub struct StateMut<'a> {
    pub main: &'a mut MainContext,
    pub screen: &'a mut dyn Screen,
}

impl StateMut<'_> {
    pub fn as_ref(&self) -> StateRef<'_> {
        StateRef {
            main: self.main,
            screen: self.screen,
        }
    }
}

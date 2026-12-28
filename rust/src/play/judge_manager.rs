use super::angolmois_engine::AngolmoisError;
use super::angolmois_judge::AngolmoisJudge;
use super::bms_player_rule::is_ordinary_long_note;
use super::judge_property::{JudgeRank, JudgeWindow, NoteType};
use super::lunatic_rave2_judge::LunaticRave2Judge;
use super::standard_judge::StandardJudge;
use super::{
    AngolmoisChart, AngolmoisChartError, BmsPlayerRule, ChartParameters, GrooveGauge,
    JudgeAlgorithm, KeyPressRecorder, LaneProperty, LogLane, NotesDisplayTimingAutoAdjuster,
    PulsusNoteRules, SecondaryJudgingGroup, battle_sides,
};
use crate::bms::model::{BmsModel, Lane, Mode, NoteId};
use crate::course_data::CourseDataConstraint;
use crate::input::{KeyEvent, KeyStates};
use crate::skin::skin_property::*;
use crate::skin::skin_property_mapper as mapper;
use crate::{BmsPlayerMode, ClearType, PlayerConfig, ScoreData, TimerManager, bms_player_mode};

const JUDGE_TIMERS: [i32; 3] = [TIMER_JUDGE_1P, TIMER_JUDGE_2P, TIMER_JUDGE_3P];
const COMBO_TIMERS: [i32; 3] = [TIMER_COMBO_1P, TIMER_COMBO_2P, TIMER_COMBO_3P];
const SPLIT_JUDGE_REGIONS: usize = 3;
const RECENT_JUDGES: usize = 100;

/// 判定した時に、判定の外で行うこと。副判定では何もしない `()` を使う
///
/// What happens outside the judge because of a judgement. A secondary judge uses `()`, which does nothing.
pub trait JudgeOutput {
    /// キー音を鳴らす
    fn play_note(&mut self, _note: NoteId) {}
    fn stop_note(&mut self, _note: NoteId) {}
    /// 鳴っているキー音を、聞こえるようにするか消音する
    fn set_note_audible(&mut self, _note: NoteId, _audible: bool) {}
    /// 判定ごとのガイド音を鳴らす
    fn play_judge_sound(&mut self, _judge: usize, _fast: bool) {}
    /// キーが押された。キービームなどに使う
    fn lane_pressed(&mut self, _lane: usize) {}
    /// 判定とゲージが変わった
    fn note_judged(&mut self, _judged: &NoteJudged) {}
    /// ノーツ表示タイミングを動かす。[`shift_timing`](super::notes_display_timing_auto_adjuster::shift_timing) に渡す
    fn shift_display_timing(&mut self, _step: i32) {}
    /// オートプレイで、このノーツを押すか。スキンプレビューのデモ画面が、ミスや閉店を見せるときに `false` を返す
    fn autoplay_presses(&self, _note: NoteId) -> bool {
        true
    }
}

impl JudgeOutput for () {}

/// 1 つの判定
#[derive(Debug, Clone, Copy)]
pub struct NoteJudged<'a> {
    /// 0:1P 1:2P(BATTLE のみ)
    pub player: usize,
    /// 0:PG, 1:GR, 2:GD, 3:BD, 4:PR, 5:MS
    pub judge: usize,
    /// 判定した時間(ms)
    pub time: i64,
    /// この側のスコア
    pub score: &'a ScoreData,
    pub combo: i32,
}

/// 判定が読み書きするもの
pub struct JudgeContext<'a> {
    pub model: &'a mut BmsModel,
    /// 1P のゲージと、BATTLE なら 2P のゲージ
    pub gauges: &'a mut [GrooveGauge],
    /// 副判定なら `None`
    pub timers: Option<&'a mut TimerManager>,
    pub output: &'a mut dyn JudgeOutput,
}

impl JudgeContext<'_> {
    pub(super) fn start_timer(&mut self, id: Option<i32>) {
        if let (Some(timers), Some(id)) = (&mut self.timers, id) {
            timers.start(id);
        }
    }

    pub(super) fn stop_timer(&mut self, id: Option<i32>) {
        self.switch_timer(id, false);
    }

    pub(super) fn switch_timer(&mut self, id: Option<i32>, on: bool) {
        if let (Some(timers), Some(id)) = (&mut self.timers, id) {
            timers.switch(id, on);
        }
    }
}

/// 判定の設定
#[derive(Clone, Copy)]
pub struct JudgeSettings<'a> {
    pub model: &'a BmsModel,
    pub lanes: &'a LaneProperty,
    /// 変換前のモード
    pub original_mode: Mode,
    pub play_mode: BmsPlayerMode,
    /// BMS でなければ `None`
    pub chart: Option<&'a ChartParameters>,
    /// 譜面の先頭に足した時間(ms)
    pub margin_time: i64,
    pub player_config: &'a PlayerConfig,
    /// 判定に使う設定。リプレイでは記録したもの
    pub scoring_config: &'a PlayerConfig,
    pub judge_algorithm: JudgeAlgorithm,
    pub constraints: &'a [CourseDataConstraint],
    /// コースの前の曲までのコンボ数と最大コンボ数
    pub course_combo: Option<(i32, i32)>,
    /// 1P と 2P を分けて数える
    pub battle: bool,
    /// スキンの判定表示の数
    pub judge_regions: usize,
    /// ボムを出す一番下の判定
    pub bomb_judge: usize,
}

/// 判定の分布と、判定の幅
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimingData {
    /// 判定のずれ(ms)。正は早い
    pub timings: Vec<i32>,
    /// PG, GR, GD, BD, 空POOR の遅い側と早い側の幅(ms)
    pub judge_area: [[i32; 2]; 5],
}

/// 判定表示に出す判定。`rank` は 1 が PG
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayJudgement {
    pub rank: usize,
    pub timing_ms: i32,
}

/// 判定表示の領域ごとの、今の判定
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegionJudgement {
    /// 判定 + 1。判定がなければ 0
    pub judge: usize,
    pub combo: i32,
    /// 判定差時間(us)。+ は早押しで - は遅押し
    pub micro_timing: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayEnd {
    /// 判定は曲の時計に合わせて進むので、曲の時間だけで終わりを決められる
    Unsynchronized,
    Playing,
    Failed,
    Finished,
}

/// ノーツごとの判定
#[derive(Debug, Clone)]
struct Ghost {
    judges: Vec<i32>,
    durations: Vec<i32>,
}

impl Ghost {
    fn new(notes: usize) -> Self {
        Self {
            judges: vec![4; notes],
            durations: vec![1_000_000; notes],
        }
    }

    fn complete_statistics(&self, score: &mut ScoreData) {
        let notes = self.judges.iter().zip(&self.durations);
        let total = notes
            .map(|(&judge, &duration)| {
                if judge < 4 {
                    duration.into()
                } else {
                    1_000_000
                }
            })
            .sum::<i64>();
        score.total_duration = total;
        score.avgjudge = match self.judges.len() {
            0 => i64::MAX,
            notes => total / notes as i64,
        };
        score.encode_ghost(&self.judges);
    }
}

/// 1人分のスコア
#[derive(Debug, Clone)]
struct Side {
    score: ScoreData,
    combo: i32,
    ghost: Ghost,
}

/// 1つのレーンの状態のうち、どの判定方式にもあるもの
#[derive(Debug, Clone)]
pub(super) struct LaneState {
    pub player: usize,
    /// スキンでのキーの番号
    pub offset: usize,
    /// 皿なら、その番号
    pub scratch: Option<usize>,
    pub keys: Vec<usize>,
    pub bomb_timer: Option<i32>,
    pub hold_timer: Option<i32>,
    pub notes: Lane,
    /// 押しているロングノートの終点
    pub processing: Option<NoteId>,
    pub start_judge: usize,
    pub start_duration: i64,
    pub release_time: Option<i64>,
}

/// 押下の処理中に出た判定
#[derive(Debug, Clone, Copy, Default)]
struct PendingPress {
    /// 押されたレーン
    lane: Option<usize>,
    /// その押下の最初の判定だけを自動調整に数える
    /// Only the first judgment of the press feeds auto adjust
    adjusts_timing: bool,
    judge: Option<(usize, i64)>,
}

/// どの判定方式にも共通の部分
#[derive(Debug, Clone)]
pub(super) struct JudgeCore {
    /// 副判定か。表示や音は出さず、判定方式ごとの細かい違いもある
    pub headless: bool,
    /// 1P と、BATTLE なら 2P
    sides: Vec<Side>,
    course_combo: i32,
    course_max_combo: i32,
    /// 判定連動レーザーの色。プレイヤーとスキンでのキーの番号の順
    lasers: Vec<Vec<i32>>,
    regions: Vec<RegionJudgement>,
    split_judgements: [Option<DisplayJudgement>; SPLIT_JUDGE_REGIONS * 2],
    bomb_judge: usize,
    pub lanes: Vec<LaneState>,
    pub key_to_lane: Vec<usize>,
    /// コンボが続く判定
    pub keeps_combo: [bool; 6],
    /// コンボが増える判定
    pub adds_combo: [bool; 6],
    /// 見逃し POOR を、空 POOR が出たノーツに重ねない
    pub single_miss: bool,
    pub window: JudgeWindow,
    /// 前回の時間(us)
    pub previous_time: i64,
    events: Vec<KeyEvent>,
    /// オートプレイで各キーを押した時間(ms)
    pub auto_press_times: Vec<Option<i64>>,
    /// 直近100ノーツの判定差時間(us)
    recent_judges: [Option<i64>; RECENT_JUDGES],
    recent_judge: usize,
    /// 判定差時間(ms)
    timings: Vec<i32>,
    /// 打鍵ログ(表示用の判定だけが持つ) / Key press log, held only by the displayed judge
    recorder: Option<KeyPressRecorder>,
    pending: PendingPress,
    /// ノーツ表示タイミングの自動調整 / Notes display timing auto adjust
    adjuster: Option<NotesDisplayTimingAutoAdjuster>,
}

/// 判定を記録する時の条件
#[derive(Debug, Clone, Copy)]
pub(super) struct Judged {
    pub time: i64,
    pub judge: usize,
    /// ノーツの時間 - 押した時間(us)
    pub fast: i64,
    /// ノーツを消費する
    pub vanish: bool,
    pub guide_sound: bool,
}

impl JudgeCore {
    fn new(settings: &JudgeSettings, setup: &RuleSetup, notes: usize, headless: bool) -> Self {
        let model = settings.model;
        let mode = model.mode();
        let rule = setup.rule.judge();
        let is_battle = !headless && settings.battle && mode.player() == 2;
        let side = |notes: usize| {
            let mut score = ScoreData::new(settings.original_mode);
            score.notes = notes as i32;
            score.sha256.clone_from(&model.sha256);
            score.judge_algorithm = Some(setup.algorithm);
            score.rule = Some(setup.rule);
            Side {
                score,
                combo: 0,
                ghost: Ghost::new(notes),
            }
        };
        let lanes = settings.lanes;
        let lane_states = model.lanes().into_iter().enumerate().map(|(lane, notes)| {
            let player = lanes.lane_to_player()[lane];
            let offset = lanes.lane_to_skin_offset()[lane];
            LaneState {
                player,
                offset,
                scratch: lanes.lane_to_scratch()[lane],
                keys: lanes.lane_to_key()[lane].clone(),
                bomb_timer: mapper::bomb_timer_id(player, offset),
                hold_timer: mapper::hold_timer_id(player, offset),
                notes,
                processing: None,
                start_judge: 0,
                start_duration: 0,
                release_time: None,
            }
        });
        let config = settings.player_config;
        let adjusts_timing = !headless
            && config.notes_display_timing_auto_adjust
            && matches!(
                settings.play_mode.mode,
                bms_player_mode::Mode::Play | bms_player_mode::Mode::Practice
            );
        let (course_combo, course_max_combo) = settings.course_combo.unwrap_or_default();
        Self {
            headless,
            // BATTLE は 1P/2P で判定を分ける(表示用の判定だけ。副判定は全レーンを 1 人分として数える)
            sides: if is_battle {
                let notes = |player| battle_sides::notes(model, player);
                vec![side(notes(0)), side(notes(1))]
            } else {
                vec![side(notes)]
            },
            course_combo,
            course_max_combo,
            lasers: vec![vec![0; mode.key() / mode.player() + 1]; mode.player()],
            regions: vec![
                RegionJudgement::default();
                if headless { 0 } else { settings.judge_regions }
            ],
            split_judgements: Default::default(),
            bomb_judge: settings.bomb_judge,
            lanes: lane_states.collect(),
            key_to_lane: lanes.key_to_lane().to_vec(),
            keeps_combo: rule.combo(),
            adds_combo: {
                let mut adds = rule.combo();
                adds[5] = false;
                adds
            },
            single_miss: false,
            window: JudgeWindow::new(rule, setup.judge_rank, setup.key_rates),
            previous_time: 0,
            events: Vec::new(),
            auto_press_times: vec![None; lanes.key_to_lane().len()],
            recent_judges: [None; RECENT_JUDGES],
            recent_judge: 0,
            timings: Vec::new(),
            recorder: None,
            pending: PendingPress::default(),
            adjuster: adjusts_timing.then(|| {
                let speed = config.notes_display_timing_auto_adjust_speed();
                NotesDisplayTimingAutoAdjuster::new(speed)
            }),
        }
    }

    pub fn score(&self) -> &ScoreData {
        &self.sides[0].score
    }

    /// キーのレーン。POPN_5K のように、譜面にないレーンのキーがあるモードもある
    pub fn lane_of(&self, key: usize) -> Option<usize> {
        let lane = *self.key_to_lane.get(key)?;
        (lane < self.lanes.len()).then_some(lane)
    }

    pub fn score_mut(&mut self) -> &mut ScoreData {
        &mut self.sides[0].score
    }

    /// レーンの側。BATTLE の 2P のレーンは 2P
    fn side(&self, lane: usize) -> usize {
        self.lanes[lane].player.min(self.sides.len() - 1)
    }

    /// レーンのプレイヤー側のゲージ
    pub fn gauge<'a>(&self, context: &'a mut JudgeContext, lane: usize) -> &'a mut GrooveGauge {
        &mut context.gauges[self.side(lane)]
    }

    pub fn set_laser(&mut self, lane: usize, value: i32) {
        let LaneState { player, offset, .. } = self.lanes[lane];
        self.lasers[player][offset] = value;
    }

    /// 判定を記録し、スコア・コンボ・ゲージ・表示を更新する
    pub fn judge(&mut self, context: &mut JudgeContext, lane: usize, id: NoteId, judged: Judged) {
        let Judged { judge, fast, .. } = judged;
        let player = self.side(lane);
        // BATTLE の 2P のレーンなら 2P のスコア・コンボ・ゴーストに記録する
        let side = &mut self.sides[player];
        let note = &mut context.model.notes[id];
        if judged.vanish {
            let passed = side.score.passnotes as usize;
            if let Some(recorded) = side.ghost.judges.get_mut(passed) {
                *recorded = judge as i32;
                side.ghost.durations[passed] = fast.abs() as i32;
            }
            note.state = judge as i32 + 1;
            side.score.passnotes += 1;
        }
        if self.single_miss && judge == 4 && note.play_time() != 0 {
            return;
        }
        note.micro_play_time = fast;
        side.score.add_judge_count(judge, fast >= 0, 1);
        if self.pending.lane == Some(lane) && self.pending.judge.is_none() {
            self.pending.judge = Some((judge, fast));
        }
        if judge < 4 {
            self.timings.push((fast / 1000) as i32);
            self.recent_judge = (self.recent_judge + 1) % RECENT_JUDGES;
            self.recent_judges[self.recent_judge] = Some(fast);
        }
        if self.adds_combo[judge] {
            side.combo += 1;
            side.score.maxcombo = side.score.maxcombo.max(side.combo);
        }
        if !self.keeps_combo[judge] {
            side.combo = 0;
        }
        if player == 0 {
            if self.adds_combo[judge] {
                self.course_combo += 1;
                self.course_max_combo = self.course_max_combo.max(self.course_combo);
            }
            if !self.keeps_combo[judge] {
                self.course_combo = 0;
            }
        }
        context.gauges[player].update_judgment(judge, fast);
        if !self.headless {
            self.show(context, lane, player, judged);
            self.adjust_timing(context, lane, player, id, judged);
        }
    }

    /// 判定を表示し、音を鳴らす
    fn show(&mut self, context: &mut JudgeContext, lane: usize, player: usize, judged: Judged) {
        let Judged { judge, fast, .. } = judged;
        if judge != 4 {
            let laser = match judge {
                0 => 1,
                _ => judge as i32 * 2 + i32::from(fast <= 0),
            };
            self.set_laser(lane, laser);
        }
        if judge <= self.bomb_judge {
            context.start_timer(self.lanes[lane].bomb_timer);
        }
        let mut region = 0;
        if !self.regions.is_empty() {
            // 割り切れないレーン数でも範囲内に収める(7KEY に 3 領域のスキンなど)。 / Stay in range when the lanes do not divide evenly.
            region = (lane * self.regions.len() / self.lanes.len()).min(JUDGE_TIMERS.len() - 1);
            context.start_timer(Some(JUDGE_TIMERS[region]));
            if self.regions.len() >= 3 {
                for (i, &timer) in COMBO_TIMERS.iter().enumerate() {
                    if i != region {
                        context.stop_timer(Some(timer));
                    }
                }
            }
            context.start_timer(Some(COMBO_TIMERS[region]));
            self.regions[region] = RegionJudgement {
                judge: judge + 1,
                combo: match player {
                    0 => self.course_combo,
                    _ => self.sides[player].combo,
                },
                micro_timing: fast,
            };
        }
        // Without a judge image, split properties still have one shared region.
        let slot = split_slot(region, self.lanes[lane].scratch.is_some());
        self.split_judgements[slot] = Some(DisplayJudgement {
            rank: judge + 1,
            timing_ms: (fast / 1000) as i32,
        });
        context.start_timer(Some(TIMER_JUDGE_1P_KEYS + slot as i32));
        context.output.note_judged(&NoteJudged {
            player,
            judge,
            time: judged.time / 1000,
            score: &self.sides[player].score,
            combo: self.sides[player].combo,
        });
        if judged.guide_sound {
            context.output.play_judge_sound(judge, fast >= 0);
        }
    }

    /// ノーツ表示タイミングの自動調整は、1P が押したときの最初の判定だけを数える。LN の終端(BSS 終端を含む)と BATTLE の 2P は数えない。
    /// Auto adjust counts only the first judgment of a 1P press: never LN ends (BSS ends included) or BATTLE 2P.
    fn adjust_timing(
        &mut self,
        context: &mut JudgeContext,
        lane: usize,
        player: usize,
        id: NoteId,
        judged: Judged,
    ) {
        if self.pending.lane != Some(lane) || !self.pending.adjusts_timing {
            return;
        }
        let Some(adjuster) = &mut self.adjuster else {
            return;
        };
        self.pending.adjusts_timing = false;
        if player == 0
            && !context.model.notes[id].is_long_end()
            && let Some(step) = adjuster.add(judged.judge, judged.fast)
        {
            context.output.shift_display_timing(step);
        }
    }

    /// 入力イベントの処理前に呼ぶ / Call before processing an input event
    pub fn begin_key(&mut self, event: KeyEvent) {
        let lane = self.lane_of(event.key);
        self.pending = PendingPress {
            lane: lane.filter(|_| event.pressed),
            adjusts_timing: true,
            judge: None,
        };
    }

    /// 入力イベントの処理後に呼ぶ / Call after processing an input event
    pub fn end_key(&mut self, event: KeyEvent) {
        let judge = std::mem::take(&mut self.pending).judge;
        let lane = self.lane_of(event.key);
        let (Some(recorder), Some(lane)) = (&self.recorder, lane) else {
            return;
        };
        if event.pressed {
            let (judge, fast) = judge.unzip();
            let key = Some(event.key);
            recorder.record_press(lane, key, event.time, judge, fast.unwrap_or(0));
        } else {
            recorder.record_release(lane, event.key, event.time);
        }
    }

    /// オートプレイの押下を記録する。 Records an autoplay press.
    pub fn record_auto_press(&self, lane: usize, time: i64, judge: Option<usize>) {
        if let Some(recorder) = &self.recorder {
            recorder.record_press(lane, None, time, judge, 0);
        }
    }

    /// 押下の処理後に判定エンジンが出した判定を、そのレーンの最新の押下に付ける。
    /// Attaches a judgement the engine made after handling the press to the lane's latest press.
    pub fn record_deferred_judge(&self, lane: usize, judge: usize, fast: i64) {
        if let Some(recorder) = &self.recorder {
            recorder.record_deferred_judge(lane, judge, fast);
        }
    }
}

fn split_slot(region: usize, scratch: bool) -> usize {
    region + if scratch { SPLIT_JUDGE_REGIONS } else { 0 }
}

/// 終点も判定するロングノートか
pub(super) fn is_charge_note(model: &BmsModel, id: NoteId) -> bool {
    let note = model.notes[id].long_note();
    note.is_some_and(|note| !is_ordinary_long_note(model, note.note_type))
}

/// 判定方式の設定
struct RuleSetup {
    rule: BmsPlayerRule,
    algorithm: JudgeAlgorithm,
    judge_rank: JudgeRank,
    key_rates: [i32; 3],
    scratch_rates: [i32; 3],
    /// 譜面の判定ランクと、判定幅の設定を使うか
    uses_chart_rank: bool,
}

impl RuleSetup {
    fn new(
        settings: &JudgeSettings,
        rule: BmsPlayerRule,
        algorithm: JudgeAlgorithm,
        uses_chart_rank: bool,
    ) -> Self {
        let config = settings.scoring_config;
        let mut key_rates = [100; 3];
        let mut scratch_rates = [100; 3];
        if uses_chart_rank && config.custom_judge {
            key_rates = [
                config.key_judge_window_rate_perfect_great,
                config.key_judge_window_rate_great,
                config.key_judge_window_rate_good,
            ];
            scratch_rates = [
                config.scratch_judge_window_rate_perfect_great,
                config.scratch_judge_window_rate_great,
                config.scratch_judge_window_rate_good,
            ];
        }
        for constraint in settings.constraints {
            let removed = match constraint {
                CourseDataConstraint::NoGreat => 1..3,
                CourseDataConstraint::NoGood => 2..3,
                _ => continue,
            };
            key_rates[removed.clone()].fill(0);
            scratch_rates[removed].fill(0);
        }
        let judge_rank = if uses_chart_rank {
            settings.model.judgerank
        } else {
            100
        };
        Self {
            rule,
            algorithm,
            judge_rank: JudgeRank::Uniform(judge_rank),
            key_rates,
            scratch_rates,
            uses_chart_rank,
        }
    }
}

/// 判定方式ごとの部分
enum Engine {
    Standard(StandardJudge),
    LunaticRave2(LunaticRave2Judge),
    Angolmois(Box<AngolmoisJudge>),
}

/// ノーツ判定管理用クラス
pub struct JudgeManager {
    core: JudgeCore,
    engine: Engine,
}

impl JudgeManager {
    /// 表示用の判定を作る。`rule` は標準のルールか、選んだ判定方式
    ///
    /// Angolmois で遊べない譜面ならエラーになる
    pub fn new(settings: &JudgeSettings, rule: BmsPlayerRule) -> Result<Self, AngolmoisChartError> {
        Ok(match rule {
            BmsPlayerRule::LunaticRave2 => Self::lunatic_rave2(settings, false),
            BmsPlayerRule::Angolmois => {
                let setup = RuleSetup::new(settings, rule, JudgeAlgorithm::Lowest, true);
                let chart = AngolmoisChart::new(settings.model)?;
                let notes = chart.engine.notes() as usize;
                let mut core = JudgeCore::new(settings, &setup, notes, false);
                let engine = AngolmoisJudge::new(chart, &mut core, settings.margin_time);
                let engine = Engine::Angolmois(Box::new(engine));
                Self { core, engine }
            }
            BmsPlayerRule::Pulsus => {
                let rank = settings.chart.map(|chart| chart.rank);
                let rules = PulsusNoteRules::for_rank(rank);
                Self::standard(settings, Some(rule), Some(rules), false)
            }
            BmsPlayerRule::Raindrop | BmsPlayerRule::Bemuse => {
                Self::standard(settings, Some(rule), None, false)
            }
            _ => Self::standard(settings, None, None, false),
        })
    }

    /// `profile`: 判定幅を固定した判定方式。`None` なら譜面のモードに合った標準のルール
    pub(super) fn standard(
        settings: &JudgeSettings,
        profile: Option<BmsPlayerRule>,
        pulsus_rules: Option<PulsusNoteRules>,
        headless: bool,
    ) -> Self {
        let rule = profile.unwrap_or(BmsPlayerRule::for_mode(settings.original_mode));
        let setup = RuleSetup::new(settings, rule, settings.judge_algorithm, profile.is_none());
        let notes = match pulsus_rules {
            // Count both hold endpoints without changing the chart count used by GrooveGauge.
            Some(_) => super::standard_judge::count_pulsus_notes(settings.model),
            None => settings.model.total_notes(),
        };
        let mut core = JudgeCore::new(settings, &setup, notes, headless);
        let config = settings.scoring_config;
        let margin = rule.judge().long_note_margin();
        let long_note_margin = if setup.uses_chart_rank && config.custom_judge {
            margin * i64::from(config.longnote_margin_rate) / 100
        } else {
            margin
        };
        let windows = [
            (NoteType::Note, setup.key_rates),
            (NoteType::Scratch, setup.scratch_rates),
        ];
        let windows = windows.map(|(note_type, rates)| {
            let property = rule.judge();
            property.judge_window(note_type, setup.judge_rank, rates)
        });
        let engine = StandardJudge::new(
            &mut core,
            settings,
            rule.judge(),
            long_note_margin,
            windows.iter().flatten().flatten().copied(),
            pulsus_rules,
        );
        let engine = Engine::Standard(engine);
        Self { core, engine }
    }

    pub(super) fn lunatic_rave2(settings: &JudgeSettings, headless: bool) -> Self {
        let rule = BmsPlayerRule::LunaticRave2;
        let setup = RuleSetup::new(settings, rule, JudgeAlgorithm::Lowest, !headless);
        let notes = settings.model.total_notes();
        let core = JudgeCore::new(settings, &setup, notes, headless);
        let engine = Engine::LunaticRave2(LunaticRave2Judge::new(&core, settings));
        Self { core, engine }
    }

    /// 打鍵ログを設定する。先にログのレーンを [`log_lanes`](Self::log_lanes) にしておく
    ///
    /// Sets the key press log. Configure the log with [`log_lanes`](Self::log_lanes) first.
    pub fn set_key_press_recorder(&mut self, recorder: Option<KeyPressRecorder>) {
        self.core.recorder = recorder;
    }

    /// 打鍵ログのレーン
    pub fn log_lanes(&self) -> impl Iterator<Item = LogLane> {
        self.core.lanes.iter().map(|lane| LogLane {
            player: lane.player as i32,
            offset: lane.offset as i32,
        })
    }

    /// `time` (us)まで判定を進める。副判定があれば、同じ入力を渡す
    pub fn update(
        &mut self,
        context: &mut JudgeContext,
        time: i64,
        input: &mut KeyStates,
        secondary: Option<&mut SecondaryJudgingGroup>,
    ) -> Result<(), AngolmoisError> {
        let mut events = std::mem::take(&mut self.core.events);
        input.queue_mut().drain(&mut events);
        let secondary = secondary.filter(|secondary| secondary.is_running());
        let legacy = secondary.as_ref().map(|_| self.unqueued_events(input));
        let result = match &mut self.engine {
            Engine::LunaticRave2(engine) => {
                engine.process_input(&mut self.core, context, time, &events, input);
                Ok(())
            }
            Engine::Angolmois(engine) => {
                engine.process_input(&mut self.core, context, time, &events, input)
            }
            Engine::Standard(engine) => {
                engine.process_input(&mut self.core, context, time, &events, input);
                Ok(())
            }
        };
        if let (Some(secondary), Some(legacy)) = (secondary, legacy) {
            let overflow = input.queue().is_overflowed();
            secondary.advance(time, &events, &legacy, overflow);
        }
        self.core.events = events;
        result
    }

    /// キューを通らないキーの変更
    fn unqueued_events(&self, input: &KeyStates) -> Vec<KeyEvent> {
        unqueued_keys(&self.core, input).collect()
    }

    /// 記録した入力で副判定を進める。`events` はキューの入力、`legacy` はキューを通らない入力
    pub(super) fn update_captured(
        &mut self,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        legacy: &[KeyEvent],
    ) {
        match &mut self.engine {
            Engine::Standard(engine) => {
                engine.process_captured_input(&mut self.core, context, time, events, legacy);
            }
            Engine::LunaticRave2(engine) => {
                engine.process_captured_input(&mut self.core, context, time, events, legacy);
            }
            Engine::Angolmois(_) => {}
        }
    }

    /// オートプレイで、キー入力なしに `time` まで判定を進める(スキンプレビューのデモ画面用。入力キューは触らない)
    pub fn update_autoplay(&mut self, context: &mut JudgeContext, time: i64) {
        if let Engine::Standard(engine) = &mut self.engine {
            engine.advance_passing(&mut self.core, context, time, None);
            engine.finish_time(&mut self.core, context, time);
        }
    }

    /// 曲が終わったときに呼ぶ。自動調整が「曲の終わりにまとめて」なら、ノーツ表示タイミングを動かす量を返す。
    /// Call when the song ends; the once-per-song auto adjust returns how far to move the notes display timing.
    pub fn finish_timing_auto_adjust(&mut self) -> Option<i32> {
        self.core.adjuster.as_mut()?.finish()
    }

    /// 判定のずれの合計とゴーストをスコアに書く
    pub fn complete_score_statistics(&mut self) {
        for side in &mut self.core.sides {
            side.ghost.complete_statistics(&mut side.score);
        }
    }

    pub fn play_end(&self, play_ms: i64, end_ms: i64) -> PlayEnd {
        match &self.engine {
            Engine::LunaticRave2(engine) => engine.play_end(play_ms, end_ms),
            _ => PlayEnd::Unsynchronized,
        }
    }

    /// 判定を終えた時間(us)。失敗した LR2 の判定は途中で止まる
    pub(super) fn processed_through(&self, time: i64) -> i64 {
        match &self.engine {
            Engine::LunaticRave2(engine) => engine.processed_through(time),
            _ => time,
        }
    }

    pub(super) fn is_standard(&self) -> bool {
        matches!(self.engine, Engine::Standard(_))
    }

    /// Optional full-combo lamp override for a completed, unassisted single song.
    pub fn completed_combo_clear(&self, gauge: &GrooveGauge) -> Option<ClearType> {
        match &self.engine {
            Engine::Standard(_) => None,
            Engine::Angolmois(_) if gauge.is_qualified() => Some(ClearType::Normal),
            Engine::Angolmois(_) => Some(ClearType::Failed),
            Engine::LunaticRave2(_) => {
                let score = self.core.score();
                if score.notes <= 0 || score.maxcombo != score.notes {
                    None
                } else if !gauge.is_qualified() || score.judge_count(2) > 0 {
                    Some(ClearType::FullCombo)
                } else if score.judge_count(1) == 0 {
                    Some(ClearType::Max)
                } else {
                    Some(ClearType::Perfect)
                }
            }
        }
    }

    pub fn timing_data(&self) -> TimingData {
        TimingData {
            timings: self.core.timings.clone(),
            judge_area: self.timing_judge_area(),
        }
    }

    /// PG, GR, GD, BD, 空POOR の遅い側と早い側の幅(ms)
    pub fn timing_judge_area(&self) -> [[i32; 2]; 5] {
        let area = match &self.engine {
            Engine::Standard(engine) => engine.judge_area(),
            Engine::LunaticRave2(engine) => Some(engine.judge_area()),
            Engine::Angolmois(_) => Some(super::angolmois_judge::judge_area()),
        };
        area.unwrap_or_else(|| {
            std::array::from_fn(|judge| {
                let time = |early| self.core.window.time(NoteType::Note, judge, early);
                [false, true].map(|early| (time(early) / 1000) as i32)
            })
        })
    }

    pub fn judge_window(&self) -> &JudgeWindow {
        &self.core.window
    }

    /// 直近のノーツの判定差時間(us)と、その中の最新の位置
    pub fn recent_judges(&self) -> (&[Option<i64>; RECENT_JUDGES], usize) {
        (&self.core.recent_judges, self.core.recent_judge)
    }

    /// 判定表示の領域ごとの、今の判定
    pub fn region_judgement(&self, region: usize) -> RegionJudgement {
        self.core.regions.get(region).copied().unwrap_or_default()
    }

    /// 鍵盤と皿を分けた、判定表示の領域の今の判定
    pub fn split_judgement(&self, region: usize, scratch: bool) -> Option<DisplayJudgement> {
        if region < SPLIT_JUDGE_REGIONS {
            self.core.split_judgements[split_slot(region, scratch)]
        } else {
            None
        }
    }

    /// 押しているロングノートの終点
    pub fn processing_long_note(&self, lane: usize) -> Option<NoteId> {
        self.core.lanes[lane].processing
    }

    /// 判定線を通過中の HCN の始点
    pub fn passing_long_note(&self, lane: usize) -> Option<NoteId> {
        match &self.engine {
            Engine::Standard(engine) => engine.passing_long_note(lane),
            _ => None,
        }
    }

    /// HCN でゲージが増えているか
    pub fn is_hell_charge_held(&self, lane: usize) -> bool {
        matches!(&self.engine, Engine::Standard(engine) if engine.is_hell_charge_held(lane))
    }

    pub fn is_scratch(&self, lane: usize) -> bool {
        self.core.lanes[lane].scratch.is_some()
    }

    pub fn auto_press_times(&self) -> &[Option<i64>] {
        &self.core.auto_press_times
    }

    /// 判定連動レーザーの色。値の番号はスキンの `VALUE_JUDGE_*`
    pub fn laser(&self, value_id: i32) -> Option<i32> {
        let (player, offset) = mapper::key_judge_value(value_id);
        let lasers = self.core.lasers.get(usize::try_from(player).ok()?)?;
        lasers.get(usize::try_from(offset).ok()?).copied()
    }

    /// BATTLE で 1P/2P の判定を分けているか
    pub fn is_battle(&self) -> bool {
        self.core.sides.len() > 1
    }

    fn side(&self, player: usize) -> &Side {
        self.core.sides.get(player).unwrap_or(&self.core.sides[0])
    }

    /// 指定プレイヤー側のスコア。BATTLE でなければ常に 1P のもの
    pub fn score(&self, player: usize) -> &ScoreData {
        &self.side(player).score
    }

    /// 表示用のスコアに、判定の外で決まる値を書くため
    pub fn score_mut(&mut self, player: usize) -> &mut ScoreData {
        let player = player.min(self.core.sides.len() - 1);
        &mut self.core.sides[player].score
    }

    /// 指定プレイヤー側の、現在の1曲内のコンボ数
    pub fn combo(&self, player: usize) -> i32 {
        self.side(player).combo
    }

    /// 現在のコース内のコンボ数と、最大コンボ数
    pub fn course_combo(&self) -> (i32, i32) {
        (self.core.course_combo, self.core.course_max_combo)
    }

    /// 指定プレイヤー側の処理済みノーツ数
    pub fn past_notes(&self, player: usize) -> i32 {
        self.score(player).passnotes
    }

    /// 指定プレイヤー側のゴースト(判定ログ)
    pub fn ghost(&self, player: usize) -> &[i32] {
        &self.side(player).ghost.judges
    }
}

/// キューを通らないキーの変更
pub(super) fn unqueued_keys(core: &JudgeCore, input: &KeyStates) -> impl Iterator<Item = KeyEvent> {
    let keys = 0..core.key_to_lane.len();
    keys.filter(|&key| !input.queue().is_queued(key))
        .filter_map(|key| {
            Some(KeyEvent {
                key,
                pressed: input.is_pressed(key),
                time: input.changed_time(key)?,
            })
        })
}

//! スキンプレビューで表示する固定のデータ。ユーザーの曲・スコアのデータベースや BMS ファイルは読まない。
//!
//! 譜面はメモリ上で作り、プレイ結果は乱数の種を固定した疑似プレイで作る。毎回同じ内容になる。

use std::sync::Arc;

use crate::bms::model::{BmsModel, Mode, Note, NoteId, TimeLine};
use crate::ir::{IrPlayerData, IrScoreData, RankingData};
use crate::java_math::round_half_up;
use crate::java_random::JavaRandom;
use crate::pattern::{ConvertSetting, KeyModeConvert, ModeModifier, PatternModifier};
use crate::play::{BmsPlayerRule, GrooveGauge};
use crate::player_resource::GaugeLog;
use crate::skin::SkinType;
use crate::song::SongData;
use crate::{
    BmsPlayerMode, ClearType, CourseData, CourseDataConstraint, PlayerConfig, PlayerResource,
    ReplayData, ScoreData,
};

/// 曲の長さ(ms)
const LENGTH: i32 = 120_000;
/// プレイ画面のデモの譜面の長さ(ms)
const PLAY_LENGTH: i32 = 32_000;
const BPM: f64 = 150.0;
/// 16分(ms)
const STEP: i32 = 100;
/// 1小節(ms)
const SECTION: f64 = 1600.0;
/// 疑似プレイの日時(2026-01-01 00:00 UTC、秒)
pub const PLAY_DATE: i64 = 1_767_225_600;
/// IR ランキングの「自分」の ID
const RANKING_PLAYER_ID: &str = "preview-you";

/// リザルトのシナリオ: 自己ベスト更新のクリア・フルコンボ・失敗
pub const RESULT_SCENARIOS: &[&str] = &["CLEAR", "FULL COMBO", "FAILED"];
const RESULT_FULL_COMBO: usize = 1;
const RESULT_FAILED: usize = 2;
/// コースリザルトのシナリオ: 合格・3曲目で閉店
pub const COURSE_SCENARIOS: &[&str] = &["CLEAR", "FAILED"];
const COURSE_FAILED: usize = 1;

/// 決定画面などで表示する曲(譜面付き)
pub fn song() -> SongData {
    SongData::from_model(chart("Skin Preview", "[ANOTHER]", 1), false)
}

/// 指定した時間までの、16分ごとの空のタイムライン
fn empty_timelines(length: i32, mode: Mode) -> Vec<TimeLine> {
    let timeline = |i: i32| {
        let time = i * STEP;
        let section = f64::from(time) / SECTION;
        let mut timeline = TimeLine::new(section, i64::from(time) * 1000, mode.key());
        timeline.bpm = BPM;
        timeline.section_line = i % 16 == 0;
        timeline
    };
    (0..=length / STEP).map(timeline).collect()
}

fn empty_chart(mode: Mode, title: &str, subtitle: &str, seed: i64, length: i32) -> BmsModel {
    let mut model = BmsModel::new(mode);
    model.title = title.into();
    model.subtitle = subtitle.into();
    model.artist = "beatoraja".into();
    model.subartist = "preview chart".into();
    model.genre = "PREVIEW".into();
    model.playlevel = "12".into();
    model.difficulty = 4;
    model.bpm = BPM;
    model.judgerank = 100;
    model.total = 300.0;
    model.sha256 = format!("{seed:064x}");
    model.md5 = format!("{seed:032x}");
    model.timelines = empty_timelines(length, mode);
    model
}

/// `period`(ms)ごとに上下する、`min` から `min + range` の密度
fn density(time: i32, period: f64, min: f64, range: f64) -> f64 {
    let wave = (std::f64::consts::PI * f64::from(time) / period).sin();
    min + range * wave * wave
}

/// 7鍵の譜面。BPM 150、2分。密度に波があり、ノーツ分布グラフに山と谷ができる
pub fn chart(title: &str, subtitle: &str, seed: i64) -> BmsModel {
    let mode = Mode::Beat7K;
    let mut model = empty_chart(mode, title, subtitle, seed, LENGTH);
    let mut random = JavaRandom::new(seed);
    for index in 0..model.timelines.len() {
        let time = index as i32 * STEP;
        if !(2000..=LENGTH - 4000).contains(&time) {
            continue;
        }
        let density = density(time, 30_000.0, 0.35, 1.3);
        for lane in 0..mode.key() {
            let rate = if mode.is_scratch_key(lane) {
                0.08
            } else {
                0.14
            };
            if random.next_double() < rate * density {
                add_note(&mut model, index, lane, Note::normal(-1));
            }
        }
    }
    BmsPlayerRule::validate(&mut model);
    model
}

fn add_note(model: &mut BmsModel, timeline: usize, lane: usize, note: Note) -> NoteId {
    let note = model.notes.add(note);
    model.set_note(timeline, lane, Some(note));
    note
}

/// プレイ画面のデモの譜面。約30秒で、通常ノーツ・ロングノーツ・地雷を含む。
/// 鍵盤の種類はスキンに合わせ、BATTLE は本物のプレイと同じ変換で SP の譜面を左右に複製する
pub fn play_chart(kind: SkinType) -> Option<BmsModel> {
    let mode = kind.mode()?;
    let mut model = empty_chart(mode, "Skin Preview", "[ANOTHER]", 31, PLAY_LENGTH);
    let mut random = JavaRandom::new(31);
    let count = model.timelines.len();
    // ロングノーツの終わりまで、そのレーンには置かない
    let mut busy_until = vec![0; mode.key()];
    for index in 0..count {
        let time = index as i32 * STEP;
        if !(1600..=PLAY_LENGTH - 2400).contains(&time) {
            continue;
        }
        let density = density(time, 12_000.0, 0.4, 1.2);
        for (lane, busy_until) in busy_until.iter_mut().enumerate() {
            if index <= *busy_until {
                continue;
            }
            let value = random.next_double();
            let rate = if mode.is_scratch_key(lane) {
                0.06
            } else {
                0.11
            };
            let rate = rate * density;
            if value < rate * 0.12 && index + 12 < count {
                // ロングノーツ(4〜12 ステップ)
                let end = index + 4 + random.next_int_bounded(9) as usize;
                let start = add_note(&mut model, index, lane, Note::long(-1));
                let tail = add_note(&mut model, end, lane, Note::long(-2));
                model.notes.set_pair(start, tail);
                *busy_until = end + 1;
            } else if value < rate {
                add_note(&mut model, index, lane, Note::normal(-1));
            } else if value < rate + 0.004 {
                add_note(&mut model, index, lane, Note::mine(-1, 10.0));
            }
        }
    }
    BmsPlayerRule::validate(&mut model);
    if kind.is_battle() {
        let pattern = ConvertSetting::DEFAULT_SEVEN_TO_NINE_PATTERN;
        let setting = ConvertSetting::new(KeyModeConvert::Battle, pattern, 0, 0);
        ModeModifier::new(setting, 0).modify(&mut model);
    }
    Some(model)
}

/// 疑似プレイの条件
struct Performance {
    seed: i64,
    /// 0〜1。高いほど PGREAT が多く、BAD・POOR が少ない
    skill: f64,
    /// BAD・POOR を出さない(フルコンボ)
    no_miss: bool,
    /// この位置(譜面の長さに対する割合)から先は全部見逃す(POOR)
    collapse_at: f64,
}

/// 疑似プレイの結果
struct Performed {
    score: ScoreData,
    /// ゲージ種別ごとの 500ms ごとの値(本物のプレイと同じ形式)
    gauges: GaugeLog,
    /// 判定したノーツと、その状態とズレ(us)
    judged: Vec<(NoteId, i32, i64)>,
}

impl Performed {
    /// ノーツに判定とズレを書き込む(リザルトのグラフ用)
    fn apply_to(&self, model: &mut BmsModel) {
        for &(note, state, time) in &self.judged {
            model.notes[note].state = state;
            model.notes[note].micro_play_time = time;
        }
    }
}

impl Performance {
    fn new(seed: i64, skill: f64) -> Self {
        Self {
            seed,
            skill,
            no_miss: false,
            collapse_at: 2.0,
        }
    }

    /// 譜面を疑似プレイする。`gauge` はコースでは曲をまたいで引き継ぐ。
    /// 閉店した後のノーツは判定せず、BP に数える
    fn play(&self, model: &BmsModel, gauge: &mut GrooveGauge) -> Performed {
        let mut random = JavaRandom::new(self.seed);
        let mut score = ScoreData::new(model.mode());
        let mut gauges: GaugeLog = vec![Vec::new(); gauge.gauges().len()];
        let mut judged = Vec::new();
        let (mut combo, mut max_combo, mut bp, mut hits, mut duration) = (0, 0, 0, 0, 0);
        let last_time = model.last_note_time();
        for timeline in &model.timelines {
            log_gauge(&mut gauges, gauge, timeline.time());
            let position = f64::from(timeline.time()) / f64::from(last_time);
            for &id in timeline.lane_notes().iter().flatten() {
                // 地雷とロングノーツの終わりは判定しない(ロングノーツは始まりで1つ)
                let note = &model.notes[id];
                if note.is_mine() || note.is_long_end() {
                    continue;
                }
                if gauge.is_failed() {
                    bp += 1;
                    continue;
                }
                let judge = if position >= self.collapse_at {
                    4
                } else if position > 0.55 && position < 0.65 {
                    // 難所として判定を悪くする
                    roll_judge(&mut random, self.skill - 0.35)
                } else {
                    roll_judge(&mut random, self.skill)
                };
                let judge = if self.no_miss { judge.min(2) } else { judge };
                let fast = match judge {
                    4 => -1_000_000,
                    _ => roll_timing(&mut random, judge),
                };
                score.add_judge_count(judge, fast >= 0, 1);
                score.passnotes += 1;
                gauge.update(judge);
                if judge <= 2 {
                    combo += 1;
                    max_combo = max_combo.max(combo);
                } else {
                    combo = 0;
                    bp += 1;
                }
                if judge != 4 {
                    duration += fast.abs();
                    hits += 1;
                }
                judged.push((id, judge as i32 + 1, fast));
            }
        }
        log_gauge(&mut gauges, gauge, last_time + 500);
        score.sha256.clone_from(&model.sha256);
        score.notes = model.total_notes() as i32;
        score.maxcombo = max_combo;
        score.minbp = bp;
        score.total_duration = duration;
        score.avgjudge = if hits > 0 { duration / hits } else { 0 };
        score.gauge = gauge.gauge_type() as i32;
        score.playcount = 12;
        score.clearcount = 5;
        score.date = PLAY_DATE;
        score.playtime = Some(i64::from(model.last_time() / 1000));
        score.clear = clear_type(gauge, &score).id();
        Performed {
            score,
            gauges,
            judged,
        }
    }
}

fn log_gauge(log: &mut GaugeLog, gauge: &GrooveGauge, time: i32) {
    let count = time as usize / 500 + 1;
    for (values, gauge) in log.iter_mut().zip(gauge.gauges()) {
        if values.len() < count {
            values.resize(count, gauge.value());
        }
    }
}

/// 判定(0:PG 1:GR 2:GD 3:BD 4:PR)
fn roll_judge(random: &mut JavaRandom, skill: f64) -> usize {
    let skill = skill.clamp(0.0, 1.0);
    let weights = [
        0.45 + 0.35 * skill,
        0.33 - 0.18 * skill,
        0.12 - 0.10 * skill,
        0.05 - 0.035 * skill,
        0.05 - 0.035 * skill,
    ];
    let mut value = random.next_double();
    let is_reached = |weight: &f64| {
        value -= weight;
        value < 0.0
    };
    weights.iter().position(is_reached).unwrap_or(0)
}

/// 判定に応じたズレ(us)。正が FAST
fn roll_timing(random: &mut JavaRandom, judge: usize) -> i64 {
    const LIMITS: [i32; 5] = [0, 18, 40, 90, 140];
    let (from, to) = (LIMITS[judge], LIMITS[judge + 1]);
    let extra = random.next_double() * f64::from(to - from) * 1000.0;
    let time = i64::from(from) * 1000 + extra as i64;
    if random.next_double() < 0.55 {
        time
    } else {
        -time
    }
}

fn clear_type(gauge: &GrooveGauge, score: &ScoreData) -> ClearType {
    if !gauge.is_qualified() {
        ClearType::Failed
    } else if score.minbp != 0 {
        gauge.clear_type()
    } else if score.judge_count(2) > 0 {
        ClearType::FullCombo
    } else if score.judge_count(1) > 0 {
        ClearType::Perfect
    } else {
        ClearType::Max
    }
}

/// プレイヤーが選んでいるゲージの種類
pub fn gauge_type(player: &PlayerConfig) -> usize {
    player.gauge.clamp(0, GrooveGauge::HAZARD as i32) as usize
}

fn gauge(model: &BmsModel, player: &PlayerConfig, is_course: bool) -> GrooveGauge {
    GrooveGauge::with_property(&model.into(), gauge_type(player), is_course, None)
}

fn performed(model: &BmsModel, player: &PlayerConfig, performance: &Performance) -> Performed {
    performance.play(model, &mut gauge(model, player, false))
}

fn set_target(resource: &mut PlayerResource, target: &ScoreData) {
    resource.target_score = Some(target.clone());
    resource.rival_score = Some(target.clone());
}

/// 自己ベストとターゲットのスコア
pub struct Compared {
    pub best: ScoreData,
    pub target: ScoreData,
}

/// プレイ画面のデータを入れる(オートプレイ)
pub fn play(resource: &mut PlayerResource, player: &PlayerConfig, model: &BmsModel) -> Compared {
    let song = SongData::from_model(model.clone(), false);
    let best = performed(model, player, &Performance::new(41, 0.6)).score;
    let target = performed(model, player, &Performance::new(42, 0.8)).score;
    resource.play_mode = Some(BmsPlayerMode::AUTOPLAY);
    resource.original_mode = Some(model.mode());
    resource.model = song.model().cloned();
    resource.song = Some(Arc::new(song));
    resource.replay = Some(ReplayData::default());
    set_target(resource, &target);
    Compared { best, target }
}

/// リザルト画面のデータを入れる。今回のスコア・ターゲット・ゲージの推移・ノーツごとの判定。
/// 自己ベスト(今回より前のスコア)を返す
pub fn result(resource: &mut PlayerResource, player: &PlayerConfig, scenario: usize) -> ScoreData {
    let mut model = chart("Skin Preview", "[ANOTHER]", 1);
    let best = performed(&model, player, &Performance::new(11, 0.55)).score;
    let target = performed(&model, player, &Performance::new(12, 0.75)).score;
    let performance = match scenario {
        RESULT_FULL_COMBO => Performance {
            no_miss: true,
            ..Performance::new(14, 0.95)
        },
        // 後半で崩れて、ゲージが足りずに終わる
        RESULT_FAILED => Performance {
            collapse_at: 0.5,
            ..Performance::new(15, 0.4)
        },
        _ => Performance::new(13, 0.85),
    };
    let mut gauge = gauge(&model, player, false);
    let now = performance.play(&model, &mut gauge);
    now.apply_to(&mut model);

    let song = SongData::from_model(model, false);
    resource.play_mode = Some(BmsPlayerMode::PLAY);
    resource.original_mode = song.model().map(|model| model.mode());
    resource.model = song.model().cloned();
    resource.song = Some(Arc::new(song));
    resource.replay = Some(ReplayData::default());
    resource.max_combo = now.score.maxcombo;
    resource.score = Some(now.score);
    resource.groove_gauge = Some(gauge);
    resource.gauge = Some(now.gauges);
    set_target(resource, &target);
    best
}

fn stage_chart(index: usize, title: &str) -> BmsModel {
    chart(title, "[ANOTHER]", 101 + index as i64)
}

/// 判定の数を足す
fn add_judges(total: &mut ScoreData, score: &ScoreData) {
    for judge in 0..score.early.len() {
        for fast in [true, false] {
            total.add_judge_count(judge, fast, score.judge_count_side(judge, fast));
        }
    }
}

/// コースリザルト画面のデータを入れる。4曲のコース(段位ゲージ)を通しで疑似プレイする。
/// 自己ベスト(今回より前のコーススコア)を返す
pub fn course_result(
    resource: &mut PlayerResource,
    player: &PlayerConfig,
    scenario: usize,
) -> ScoreData {
    let titles = [
        "Skin Preview Stage 1",
        "Skin Preview Stage 2",
        "Skin Preview Stage 3",
        "Skin Preview Final",
    ];
    let stages = titles.iter().enumerate();
    let mut models: Vec<_> = stages.map(|(i, title)| stage_chart(i, title)).collect();
    let mode = models[0].mode();
    let mut gauge = gauge(&models[0], player, true);
    let mut best_gauge = gauge.clone();
    let mut total = ScoreData::new(mode);
    total.minbp = 0;
    let mut distribution = vec![0; 301];
    let mut last = None;
    resource.course_gauges.clear();
    for (i, model) in models.iter_mut().enumerate() {
        let notes = model.total_notes() as i32;
        total.notes += notes;
        if gauge.is_failed() {
            // 閉店した後の曲はプレイしない。ゲージの推移は本物と同じく 0 で埋める
            total.minbp += notes;
            let count = (model.last_note_time() + 500) as usize / 500;
            let empty = vec![vec![0.0; count]; gauge.gauges().len()];
            resource.course_gauges.push(empty);
            continue;
        }
        let mut performance = Performance::new(201 + i as i64, 0.8 - 0.05 * i as f64);
        if scenario == COURSE_FAILED && i == 2 {
            performance.collapse_at = 0.3;
        }
        let performed = performance.play(model, &mut gauge);
        performed.apply_to(model);
        let score = &performed.score;
        add_judges(&mut total, score);
        total.passnotes += score.passnotes;
        total.minbp += score.minbp;
        total.total_duration += score.total_duration;
        total.maxcombo = total.maxcombo.max(score.maxcombo);
        total.add_playtime(score.playtime);
        add_timing(model, &mut distribution);
        resource.course_gauges.push(performed.gauges.clone());
        last = Some((i, performed));
    }
    total.avgjudge = total.total_duration / i64::from(total.notes.max(1));
    total.gauge = gauge.gauge_type() as i32;
    total.date = PLAY_DATE;
    total.playcount = 4;
    total.clear = clear_type(&gauge, &total).id();

    // 自己ベスト: 同じコースを少し下手に通した結果
    let mut best = ScoreData::new(mode);
    best.notes = total.notes;
    best.minbp = 0;
    for (seed, model) in (301..).zip(&models) {
        let score = Performance::new(seed, 0.6)
            .play(model, &mut best_gauge)
            .score;
        add_judges(&mut best, &score);
        best.minbp += score.minbp;
    }
    best.clear = clear_type(&best_gauge, &best).id();

    let mut course = CourseData {
        name: "Skin Preview Course".into(),
        constraint: vec![CourseDataConstraint::Class],
        release: false,
        ..CourseData::default()
    };
    course.set_models(models);
    resource.play_mode = Some(BmsPlayerMode::PLAY);
    resource.original_mode = Some(mode);
    let models = course
        .songs
        .iter()
        .flatten()
        .map(|song| song.model().cloned());
    resource.course_models = Some(models.collect());
    resource.course_index = 0;
    resource.set_course_timing(distribution);
    resource.replay = Some(ReplayData::default());
    // 最後にプレイした曲(閉店したらその曲)
    if let Some((index, played)) = last {
        let song = course.songs[index].clone();
        resource.model = song.as_ref().and_then(|song| song.model().cloned());
        resource.song = song.map(Arc::new);
        resource.score = Some(played.score);
        resource.gauge = Some(played.gauges);
    }
    resource.max_combo = total.maxcombo;
    resource.groove_gauge = Some(gauge);
    resource.course_score = Some(total);
    resource.course = Some(Arc::new(course));
    resource.target_score = Some(best.clone());
    best
}

/// ノーツに書き込んだズレを、タイミング分布(±150ms、1ms刻み)に足す
fn add_timing(model: &BmsModel, distribution: &mut [i32]) {
    let center = distribution.len() as i32 / 2;
    for note in model.lane_notes().filter(|note| note.state >= 1) {
        let index = usize::try_from(note.play_time() + center).ok();
        if let Some(count) = index.and_then(|index| distribution.get_mut(index)) {
            *count += 1;
        }
    }
}

/// 選曲画面に並べる譜面。所持曲として表示するため、実在しないパスを入れる(ファイルは読まない)。
/// `difficulty`: 1:BEGINNER 〜 5:INSANE
pub fn select_chart(
    title: &str,
    subtitle: &str,
    seed: i64,
    difficulty: i32,
    level: i32,
) -> SongData {
    let mut model = chart(title, subtitle, seed);
    model.difficulty = difficulty;
    model.playlevel = level.to_string();
    let path = format!("preview/{}.bms", model.sha256);
    let mut song = SongData::from_model(model, false);
    song.set_path(path);
    song.adddate = PLAY_DATE as i32;
    song
}

/// 選曲画面の自己ベスト。同じ譜面の疑似プレイの結果に、指定のクリアランプを付ける
pub fn select_score(
    song: &SongData,
    player: &PlayerConfig,
    seed: i64,
    skill: f64,
    clear: ClearType,
) -> Option<ScoreData> {
    let model = song.model()?;
    let mut score = performed(model, player, &Performance::new(seed, skill)).score;
    score.clear = clear.id();
    if clear.id() >= ClearType::FullCombo.id() {
        score.minbp = 0;
        score.maxcombo = model.total_notes() as i32;
    }
    Some(score)
}

/// 判定の割合だけで作るスコア(IR ランキングの他のプレイヤー・コースの自己ベスト用)。
/// `rate`: EX スコアの割合(0〜1)
pub fn score_of(sha256: &str, notes: i32, rate: f64, clear: ClearType) -> ScoreData {
    let rate = rate.clamp(0.5, 1.0);
    let miss = if clear.id() >= ClearType::FullCombo.id() {
        0
    } else {
        round_half_up(f64::from(notes) * (1.0 - rate) * 0.2) as i32
    };
    let pg = round_half_up(f64::from(notes) * (2.0 * rate - 1.0)) as i32;
    let pg = pg.min(notes - miss).max(0);
    let gr = (notes - pg - miss).max(0);
    let mut score = ScoreData::new(Mode::Beat7K);
    score.sha256 = sha256.into();
    score.early = [pg - pg / 2, gr / 2, 0, miss / 3, 0, 0];
    score.late = [pg / 2, gr - gr / 2, 0, 0, miss - miss / 3, 0];
    score.notes = notes;
    score.passnotes = notes;
    score.minbp = miss + miss / 2;
    score.maxcombo = if miss == 0 {
        notes
    } else {
        notes / (miss + 1) + miss
    };
    score.clear = clear.id();
    score.playcount = 3 + (rate * 20.0) as i32;
    if clear.id() > ClearType::Failed.id() {
        score.clearcount = 2 + (rate * 10.0) as i32;
    }
    score.date = PLAY_DATE;
    score
}

/// IR ランキング。他のプレイヤーのスコアは乱数の種で決まる。自分のスコア(`mine`)があれば順位に入れる
pub fn ranking(
    sha256: &str,
    notes: i32,
    mine: Option<&ScoreData>,
    players: usize,
    seed: i64,
) -> RankingData {
    let mut random = JavaRandom::new(seed);
    let other = |i: usize| {
        let last = players.saturating_sub(1).max(1);
        let rate = 0.97 - 0.42 * i as f64 / last as f64 + (random.next_double() - 0.5) * 0.02;
        let clear = match rate {
            _ if rate > 0.95 => ClearType::FullCombo,
            _ if rate > 0.88 => ClearType::ExHard,
            _ if rate > 0.8 => ClearType::Hard,
            _ if rate > 0.7 => ClearType::Normal,
            _ if rate > 0.62 => ClearType::Easy,
            _ if rate > 0.58 => ClearType::AssistEasy,
            _ => ClearType::Failed,
        };
        let mut score = score_of(sha256, notes, rate, clear);
        score.player = format!("PLAYER {:02}", i + 1);
        score.id = format!("preview-{i}");
        IrScoreData::from(&score)
    };
    let mut scores: Vec<_> = (0..players).map(other).collect();
    if let Some(mine) = mine {
        let mut mine = mine.clone();
        mine.player = "YOU".into();
        mine.id = RANKING_PLAYER_ID.into();
        scores.push(IrScoreData::from(&mine));
    }
    let player = IrPlayerData {
        id: Some(RANKING_PLAYER_ID.into()),
        name: Some("YOU".into()),
        rank: Some(String::new()),
    };
    let mut ranking = RankingData::default();
    ranking.update_score(&player, &[], scores, mine);
    ranking
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::*;
    use crate::play::bga::BgaProcessor;
    use crate::preview::silent_audio::SilentAudio;
    use crate::{BmsResource, Config};

    fn describe(score: &ScoreData) -> String {
        let judges = (0..5).map(|judge| format!("{},{} ", score.early[judge], score.late[judge]));
        format!(
            "{}notes {} combo {} bp {} avg {} dur {} clear {} ex {} pt {}",
            judges.collect::<String>(),
            score.notes,
            score.maxcombo,
            score.minbp,
            score.avgjudge,
            score.total_duration,
            score.clear,
            score.exscore(),
            score.playtime.unwrap_or(-1)
        )
    }

    /// The charts, plays and rankings are those of the original
    /// (`parity/java/bms/player/beatoraja/preview/PreviewFixturesGolden.java`).
    #[test]
    fn matches_the_original() {
        let player = PlayerConfig::default();
        let bga = BgaProcessor::new(&Config::default(), None);
        let bms = BmsResource::new(Arc::new(SilentAudio), bga);
        let mut resource = PlayerResource::new(bms, &player);
        let mut text = String::new();
        for scenario in 0..RESULT_SCENARIOS.len() {
            let best = result(&mut resource, &player, scenario);
            writeln!(text, "result {scenario} best {}", describe(&best)).unwrap();
            writeln!(
                text,
                "now {} gauge {:?} log {} target {}",
                describe(resource.score.as_ref().unwrap()),
                resource.groove_gauge.as_ref().unwrap().value(),
                resource.gauge.as_ref().unwrap()[2].len(),
                describe(resource.target_score.as_ref().unwrap())
            )
            .unwrap();
        }
        for scenario in 0..COURSE_SCENARIOS.len() {
            let best = course_result(&mut resource, &player, scenario);
            writeln!(text, "course {scenario} best {}", describe(&best)).unwrap();
            let total = describe(resource.course_score.as_ref().unwrap());
            let gauge = resource.groove_gauge.as_ref().unwrap().value();
            writeln!(text, "total {total} gauge {gauge:?}").unwrap();
            let timing = resource.course_timing().unwrap();
            let hash = timing.iter().fold(0_i64, |hash, &count| {
                hash.wrapping_mul(31).wrapping_add(i64::from(count))
            });
            writeln!(text, "timing {hash}").unwrap();
        }
        for kind in [
            SkinType::Play5Keys,
            SkinType::Play7Keys,
            SkinType::Play14Keys,
            SkinType::Play9Keys,
            SkinType::Play7KeysBattle,
            SkinType::Play24Keys,
        ] {
            let scores = play(&mut resource, &player, &play_chart(kind).unwrap());
            let (best, target) = (describe(&scores.best), describe(&scores.target));
            writeln!(text, "play {} best {best} target {target}", kind.id()).unwrap();
        }
        let song = select_chart("Skin Preview", "[ANOTHER]", 1, 4, 12);
        let mine = select_score(&song, &player, 21, 0.85, ClearType::Hard).unwrap();
        writeln!(text, "select {}", describe(&mine)).unwrap();
        let seed = i64::from(crate::java_hash::hash_str(song.sha256()));
        let ranking = ranking(song.sha256(), song.notes, Some(&mine), 40, seed);
        write!(text, "ranking {} ", ranking.rank).unwrap();
        for ranked in ranking.scores() {
            write!(
                text,
                "{}:{} ",
                ranked.score.exscore(),
                ranked.score.clear.id()
            )
            .unwrap();
        }
        text.push('\n');
        let golden = include_str!("../../tests/golden/preview_fixtures.txt");
        for (line, golden) in text.lines().zip(golden.lines()) {
            assert_eq!(line, golden);
        }
        assert_eq!(text.lines().count(), golden.lines().count());
    }
}

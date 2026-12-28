use std::collections::HashSet;

use super::super::BmsPlayerRule;
use super::super::judge_manager::{JudgeOutput, NoteJudged};
use super::*;
use crate::bms::model::NoteId;
use crate::pattern::KeyModeConvert;

/// スキンプレビューのデモ画面。譜面を本物のオートプレイと同じ順で最後まで流す
///
/// 入力・BGM・BGA は使わず、スコアや設定の保存も画面遷移もしない
pub(crate) struct DemoPlay {
    pub player: BmsPlayer,
    /// 見逃すノーツ
    missed: HashSet<NoteId>,
}

/// 決めたノーツを見逃すオートプレイ
struct DemoOutput<'a> {
    events: JudgeEvents,
    missed: &'a HashSet<NoteId>,
}

impl JudgeOutput for DemoOutput<'_> {
    fn play_note(&mut self, note: NoteId) {
        self.events.play_note(note);
    }

    fn stop_note(&mut self, note: NoteId) {
        self.events.stop_note(note);
    }

    fn set_note_audible(&mut self, note: NoteId, audible: bool) {
        self.events.set_note_audible(note, audible);
    }

    fn play_judge_sound(&mut self, judge: usize, fast: bool) {
        self.events.play_judge_sound(judge, fast);
    }

    fn lane_pressed(&mut self, lane: usize) {
        self.events.lane_pressed(lane);
    }

    fn note_judged(&mut self, judged: &NoteJudged) {
        self.events.note_judged(judged);
    }

    fn shift_display_timing(&mut self, step: i32) {
        self.events.shift_display_timing(step);
    }

    fn autoplay_presses(&self, note: NoteId) -> bool {
        !self.missed.contains(&note)
    }
}

impl DemoPlay {
    /// 譜面はオプションを掛けずにそのまま使う。BATTLE なら左右に複製しておく
    pub fn new(model: BmsModel, is_battle: bool) -> Self {
        let mut options = ReplayData::default();
        if is_battle {
            options.key_mode_convert = KeyModeConvert::Battle.id();
        }
        let setup = PlaySetup {
            options,
            replay: None,
            assist: 0,
            rule: BmsPlayerRule::for_mode(model.mode()),
            playtime: model.last_time() + TIME_MARGIN,
            restored_battle_config: None,
            model,
        };
        let player = BmsPlayer {
            setup: Some(setup),
            ..BmsPlayer::new()
        };
        Self {
            player,
            missed: HashSet::new(),
        }
    }

    /// 譜面の最初から、レーン・判定・ゲージを用意し直す。スキンを読み込んだ後に呼ぶ
    ///
    /// `is_missed` は、ノーツの時刻(us)から見逃すかを決める
    pub fn reset(
        &mut self,
        main: &mut MainContext,
        gauge_type: usize,
        is_missed: impl Fn(i64) -> bool,
    ) {
        let player = &mut self.player;
        let (Some(setup), Some(skin)) = (&mut player.setup, &mut main.skin.play) else {
            return;
        };
        for note in setup.model.notes.iter_mut() {
            note.state = 0;
            note.micro_play_time = 0;
        }
        skin.pomyu.init();
        let timelines = setup.model.timelines.iter();
        self.missed = timelines
            .filter(|timeline| is_missed(timeline.micro_time()))
            .flat_map(|timeline| timeline.lane_notes().iter().copied().flatten())
            .collect();
        let skin = skin.clone();
        let mut stage = match Stage::new(main, setup, &skin) {
            Ok(stage) => stage,
            Err(error) => {
                log::error!("デモの判定を作れませんでした : {error}");
                return;
            }
        };
        stage.secondary = None;
        for (side, gauge) in stage.gauges.iter_mut().enumerate() {
            *gauge = setup.gauge(main, side, gauge_type as i32);
        }
        player.key_press_log.configure(stage.judge.log_lanes());
        let recorder = player.key_press_log.recorder();
        stage.judge.set_key_press_recorder(Some(recorder));
        player.score = ScoreDataProperty::new();
        if stage.judge.is_battle() {
            main.resource.target_score = Some(stage.judge.score(1).clone());
        }
        player.stage = Some(stage);
        player.state = PlayState::Preload;
        player.poor_layer_times = [None; 2];
        player.previous_time = 0;
    }

    /// 自己ベストとターゲットを、スキンに見せるスコアに設定する。BATTLE ではターゲットが 2P のスコアになる
    pub fn set_target_score(&mut self, best: &ScoreData, target: &ScoreData) {
        let Some(judge) = self.player.judge() else {
            return;
        };
        let (notes, is_battle) = (judge.score(0).notes, judge.is_battle());
        let (best, target) = (best.exscore(), target.exscore());
        let score = &mut self.player.score;
        score.set_target_score(best, None, target, None, notes, notes * 2);
        if is_battle {
            score.update_live_rival_score(0);
        }
    }

    /// 1フレーム進める。ゲージが尽きたら閉店する。フェードアウト(閉店なら close の時間)が終わったら `true`
    pub fn advance(&mut self, main: &mut MainContext) -> bool {
        let Some(skin) = main.skin.play.clone() else {
            return false;
        };
        if self.player.stage.is_none() {
            return false;
        }
        let now = main.timer.now_micro_time();
        if now > main.skin.input * 1000 {
            main.timer.switch(TIMER_STARTINPUT, true);
        }
        let elapsed = |main: &MainContext, timer| main.timer.elapsed(timer).unwrap_or(0);
        let mut is_over = false;
        match self.player.state {
            PlayState::Preload => {
                if now > (skin.load_start + skin.load_end) * 1000 {
                    self.player.state = PlayState::Ready;
                    main.timer.start(TIMER_READY);
                }
                start_neutral_timers(main);
            }
            PlayState::Ready => {
                if elapsed(main, TIMER_READY) > skin.play_start {
                    self.player.state = PlayState::Play;
                    main.timer.set(TIMER_PLAY, Some(now));
                    main.timer.set(TIMER_RHYTHM, Some(now));
                }
            }
            PlayState::Play => self.advance_play(main, now),
            PlayState::Finished => {
                if elapsed(main, TIMER_MUSIC_END) > skin.finish_margin {
                    main.timer.switch(TIMER_FADEOUT, true);
                }
                is_over = elapsed(main, TIMER_FADEOUT) > main.skin.fadeout;
            }
            PlayState::Failed => is_over = elapsed(main, TIMER_FAILED) > skin.close,
            PlayState::Practice | PlayState::PracticeFinished => {}
        }
        self.player.update_beams(main);
        self.player.drain_key_presses(main);
        self.player.previous_time = now;
        is_over
    }

    fn judge(&mut self, main: &mut MainContext, time: i64) {
        let player = &mut self.player;
        let (Some(setup), Some(stage)) = (&mut player.setup, &mut player.stage) else {
            return;
        };
        let mut output = DemoOutput {
            events: JudgeEvents::default(),
            missed: &self.missed,
        };
        let mut context = JudgeContext {
            model: &mut setup.model,
            gauges: &mut stage.gauges,
            timers: Some(&mut main.timer),
            output: &mut output,
        };
        stage.judge.update_autoplay(&mut context, time);
        for event in output.events.0 {
            player.handle(main, event);
        }
    }

    fn advance_play(&mut self, main: &mut MainContext, now: i64) {
        let time = main.timer.elapsed_micros(TIMER_PLAY).unwrap_or(0);
        self.judge(main, time);
        let player = &mut self.player;
        let (Some(setup), Some(stage)) = (&player.setup, &mut player.stage) else {
            return;
        };
        let (delta, bpm) = (now - player.previous_time, stage.lanes[0].now_bpm);
        stage.rhythm.update(&mut main.timer, delta, bpm, 100, 100);
        let (play_ms, end_ms) = (time / 1000, i64::from(setup.playtime));
        stage.log_gauges(play_ms);
        let timers = [TIMER_GAUGE_MAX_1P, TIMER_GAUGE_MAX_2P];
        for (gauge, timer) in stage.gauges.iter().zip(timers) {
            main.timer.switch(timer, gauge.gauge().is_max());
        }
        if let Some(skin) = &mut main.skin.play {
            let is_max = stage.gauges[0].gauge().is_max();
            let past_notes = stage.judge.past_notes(0);
            skin.pomyu
                .update_timers(&mut main.timer, past_notes, is_max);
        }
        // BATTLE は両方が落ちたら閉店する
        if stage.gauges.iter().all(GrooveGauge::is_failed) {
            player.state = PlayState::Failed;
            main.timer.start(TIMER_FAILED);
        } else if play_ms > end_ms {
            player.state = PlayState::Finished;
            main.timer.start(TIMER_MUSIC_END);
            stop_chara_timers(main, TIMER_PM_CHARA_2P_BAD);
            main.timer.stop(TIMER_PM_CHARA_DANCE);
        } else if end_ms - i64::from(TIME_MARGIN) < play_ms {
            main.timer.switch(TIMER_ENDOFNOTE_1P, true);
        }
    }
}

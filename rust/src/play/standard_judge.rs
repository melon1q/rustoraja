//! The standard beatoraja judgment engine, including CN, HCN and autoplay.

use super::JudgeAlgorithm;
use super::PulsusNoteRules;
use super::judge_manager::{
    JudgeContext, JudgeCore, JudgeSettings, Judged, is_charge_note, unqueued_keys,
};
use super::judge_property::{JudgeProperty, MissCondition, NoteType};
use crate::bms::model::{BmsModel, LongNoteType, Note, NoteId};
use crate::bms_player_mode::Mode;
use crate::input::{KeyEvent, KeyStates};
use crate::skin::skin_property_mapper as mapper;

/// [`BmsModel::lntype`] の HCN
const LNTYPE_HELL_CHARGE_NOTE: i32 = 2;
/// HCNの増減間隔(us)
const HCN_DURATION: i64 = 200_000;
/// オートプレイでキーを押下する最小時間(ms)
const AUTO_MIN_DURATION: i64 = 80;

#[derive(Debug, Clone)]
struct StandardLane {
    active_timer: Option<i32>,
    damage_timer: Option<i32>,
    /// 通過中の HCN の始点
    passing: Option<NoteId>,
    increase: bool,
    /// HCN を通過した時間(us)。押していない間は減る
    passing_time: i64,
    /// 離した後の判定。`LaneState::release_time` があるときに決まっている
    end_judge: Option<usize>,
    pulsus: PulsusLane,
}

/// 次に調べるノーツの位置
#[derive(Debug, Clone, Default)]
struct PulsusLane {
    /// ロングノートの終点を、始点の順に並べたもの
    tails: Vec<NoteId>,
    cursor: usize,
    tail_cursor: usize,
}

#[derive(Debug, Clone)]
pub(super) struct StandardJudge {
    lanes: Vec<StandardLane>,
    passing_advanced: bool,
    /// 皿ごとの、BSS を始めたキー
    scratch_keys: Vec<usize>,
    /// 判定するノーツの範囲(us)
    judge_start: i64,
    judge_end: i64,
    /// 離しすぎの猶予(us)
    long_note_margin: i64,
    long_scratch_margin: i64,
    miss: MissCondition,
    /// 各判定毎のノートの判定を消失するかどうか。PG, GR, GD, BD, PR, MSの順
    vanish: [bool; 6],
    autoplay: bool,
    guide_sound_at_start: bool,
    algorithm: JudgeAlgorithm,
    pulsus_rules: Option<PulsusNoteRules>,
    /// 副判定で使う、押されているキー
    captured_held: Vec<bool>,
}

fn is_pulsus_note(note: &Note) -> bool {
    note.is_normal() || note.pair().is_some()
}

pub(super) fn count_pulsus_notes(model: &BmsModel) -> usize {
    model
        .lane_notes()
        .filter(|note| is_pulsus_note(note))
        .count()
}

/// 押している間の範囲もゲージに影響するロングノートか
fn is_hell_charge_note(model: &BmsModel, id: NoteId) -> bool {
    let note = model.notes[id].long_note();
    note.is_some_and(|note| match note.note_type {
        LongNoteType::HellChargeNote => true,
        LongNoteType::Undefined => model.lntype() == LNTYPE_HELL_CHARGE_NOTE,
        _ => false,
    })
}

impl StandardJudge {
    /// `windows`: 押した時の判定幅の境界
    pub fn new(
        core: &mut JudgeCore,
        settings: &JudgeSettings,
        property: JudgeProperty,
        long_note_margin: i64,
        windows: impl Iterator<Item = i64> + Clone,
        pulsus_rules: Option<PulsusNoteRules>,
    ) -> Self {
        let model = settings.model;
        core.single_miss = property.miss() == MissCondition::One;
        if pulsus_rules.is_some() {
            core.keeps_combo[5] = true;
        }
        let lanes = core.lanes.iter().map(|lane| {
            let tails = lane.notes.notes().filter_map(|id| {
                let note = &model.notes[id];
                note.pair().filter(|_| !note.is_long_end())
            });
            StandardLane {
                active_timer: mapper::hcn_active_timer_id(lane.player, lane.offset),
                damage_timer: mapper::hcn_damage_timer_id(lane.player, lane.offset),
                passing: None,
                increase: false,
                passing_time: 0,
                end_judge: None,
                pulsus: PulsusLane {
                    tails: tails.collect(),
                    ..PulsusLane::default()
                },
            }
        });
        Self {
            lanes: lanes.collect(),
            passing_advanced: false,
            scratch_keys: vec![0; model.mode().scratch_key().len()],
            judge_start: windows.clone().min().unwrap_or(0).min(0),
            judge_end: windows.max().unwrap_or(0).max(0),
            long_note_margin,
            long_scratch_margin: property.long_scratch_margin(),
            miss: property.miss(),
            vanish: property.judge_vanish(),
            autoplay: settings.play_mode.mode == Mode::Autoplay,
            guide_sound_at_start: settings.player_config.guide_se_at_ln_start,
            algorithm: settings.judge_algorithm,
            pulsus_rules,
            captured_held: vec![false; core.key_to_lane.len()],
        }
    }

    pub fn judge_area(&self) -> Option<[[i32; 2]; 5]> {
        let rules = self.pulsus_rules?;
        let [pg, gr, gd] =
            [rules.perfect_great_us, rules.great_us, rules.good_us].map(|us| us / 1000);
        Some([[-pg, pg], [-gr, gr], [-gd, gd], [-200, 200], [-200, 1000]])
    }

    pub fn passing_long_note(&self, lane: usize) -> Option<NoteId> {
        self.lanes[lane].passing
    }

    pub fn is_hell_charge_held(&self, lane: usize) -> bool {
        self.lanes[lane].increase
    }

    pub fn process_input(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        input: &mut KeyStates,
    ) {
        self.process_events(core, context, time, events, Some(input));
        let unqueued: Vec<_> = unqueued_keys(core, input).collect();
        for event in unqueued {
            core.begin_key(event);
            self.process_key(core, context, event, time);
            core.end_key(event);
            input.reset_changed_time(event.key);
        }
        self.finish_time(core, context, time);
    }

    pub fn process_captured_input(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        legacy: &[KeyEvent],
    ) {
        // Legacy routes supply a snapshot; queued keys change at each FIFO checkpoint.
        for &event in legacy {
            self.capture_held(event);
        }
        self.process_events(core, context, time, events, None);
        for &event in legacy {
            self.process_key(core, context, event, time);
        }
        self.finish_time(core, context, time);
    }

    fn capture_held(&mut self, event: KeyEvent) {
        if let Some(held) = self.captured_held.get_mut(event.key) {
            *held = event.pressed;
        }
    }

    /// 同じ時間の入力ごとに、その時間まで判定を進める
    fn process_events(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        mut input: Option<&mut KeyStates>,
    ) {
        for group in events.chunk_by(|a, b| a.time == b.time) {
            for &event in group {
                match &mut input {
                    Some(input) => input.queue_mut().apply(event.key, event.pressed),
                    None => self.capture_held(event),
                }
            }
            let checkpoint = group[0].time.max(core.previous_time).min(time);
            self.advance_passing(core, context, checkpoint, input.as_deref());
            for &event in group {
                core.begin_key(event);
                self.process_key(core, context, event, checkpoint);
                core.end_key(event);
                if let Some(input) = &mut input {
                    input.clear_queued_time(event);
                }
            }
            self.finish_time(core, context, checkpoint);
        }
        self.advance_passing(core, context, time, input.as_deref());
    }

    /// 通過系の判定
    pub fn advance_passing(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        input: Option<&KeyStates>,
    ) {
        if self.passing_advanced && time == core.previous_time {
            return;
        }
        self.passing_advanced = true;
        let now = match &context.timers {
            Some(timers) => timers.now_time(),
            None => time / 1000,
        };
        for lane in 0..self.lanes.len() {
            let start = core.previous_time + self.judge_start - 100_000;
            core.lanes[lane].notes.mark((start / 1000) as i32);
            // オートプレイでは入力を無効にしているので、キーは押されていない
            let is_pressed = |&key: &usize| match input {
                _ if core.headless => self.captured_held[key],
                Some(input) => !self.autoplay && input.is_judged_pressed(key),
                None => false,
            };
            let pressed = core.lanes[lane].keys.iter().any(is_pressed);
            while let Some(id) = core.lanes[lane].notes.next_note() {
                let note = &context.model.notes[id];
                if note.micro_time > time {
                    break;
                }
                if note.micro_time <= core.previous_time {
                    continue;
                }
                self.pass_note(core, context, lane, id, pressed);
                if self.autoplay {
                    self.autoplay_note(core, context, lane, id, time, now);
                }
            }
            // HCNゲージ増減判定
            let state = &mut self.lanes[lane];
            let pair = state
                .passing
                .and_then(|note| context.model.notes[note].pair());
            let is_hit =
                pair.is_some_and(|pair| (1..=3).contains(&context.model.notes[pair].state));
            state.increase = state.passing.is_some() && (pressed || is_hit || self.autoplay);
            if self.autoplay && core.lanes[lane].processing.is_none() {
                for &key in &core.lanes[lane].keys {
                    let press_time = &mut core.auto_press_times[key];
                    if press_time.is_some_and(|press_time| now - press_time > AUTO_MIN_DURATION) {
                        *press_time = None;
                    }
                }
            }
        }
        for lane in 0..self.lanes.len() {
            self.update_hell_charge_gauge(core, context, lane, time - core.previous_time);
        }
        core.previous_time = time;
    }

    /// 判定線を通ったノーツを処理する
    fn pass_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        id: NoteId,
        pressed: bool,
    ) {
        let note = &context.model.notes[id];
        if note.is_long() {
            // HCN判定
            if self.pulsus_rules.is_none() && is_hell_charge_note(context.model, id) {
                let state = &mut self.lanes[lane];
                if note.is_long_end() {
                    state.passing = None;
                    state.passing_time = 0;
                } else {
                    state.passing = Some(id);
                }
            }
        } else if let Some(damage) = note.mine_damage()
            && pressed
        {
            // 地雷ノート判定
            core.gauge(context, lane).add_value(-damage as f32);
            context.output.play_note(id);
        }
    }

    fn autoplay_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        id: NoteId,
        time: i64,
        now: i64,
    ) {
        let note = &context.model.notes[id];
        if note.state != 0 || note.is_mine() {
            return;
        }
        let is_charge = is_charge_note(context.model, id);
        let perfect = Judged {
            time,
            judge: 0,
            fast: 0,
            vanish: true,
            guide_sound: true,
        };
        if note.is_long_end() {
            if !is_charge {
                return;
            }
            let state = &core.lanes[lane];
            if state.scratch.is_some()
                && let [first, second, ..] = state.keys[..]
            {
                core.auto_press_times[first] = None;
                core.auto_press_times[second] = Some(now);
            }
            core.judge(context, lane, id, perfect);
            if let Some(processing) = core.lanes[lane].processing.take() {
                context.output.play_note(processing);
            }
            return;
        }
        let is_long = note.is_long();
        if (is_long && core.lanes[lane].processing.is_some())
            || !context.output.autoplay_presses(id)
        {
            return;
        }
        let pair = note.pair();
        let key = core.lanes[lane].keys[0];
        core.auto_press_times[key] = Some(now);
        context.output.play_note(id);
        if is_long && !is_charge {
            self.lanes[lane].passing_time = 0;
            if self.guide_sound_at_start {
                context.output.play_judge_sound(0, true);
            }
            // LN時のレーザー色変更処理
            core.set_laser(lane, 8);
            core.record_auto_press(lane, time, None);
        } else {
            core.judge(context, lane, id, perfect);
            core.record_auto_press(lane, time, Some(0));
        }
        if is_long {
            core.lanes[lane].processing = pair;
        }
    }

    fn update_hell_charge_gauge(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        elapsed: i64,
    ) {
        let state = &mut self.lanes[lane];
        let passing = state.passing;
        let Some(passing) = passing.filter(|&note| context.model.notes[note].state != 0) else {
            context.stop_timer(state.active_timer);
            context.stop_timer(state.damage_timer);
            return;
        };
        if state.increase {
            state.passing_time += elapsed;
            if state.passing_time > HCN_DURATION {
                core.gauge(context, lane).update_with_rate(1, 0.5);
                state.passing_time -= HCN_DURATION;
            }
            context.switch_timer(state.active_timer, true);
            context.stop_timer(state.damage_timer);
        } else {
            state.passing_time -= elapsed;
            if state.passing_time < -HCN_DURATION {
                core.gauge(context, lane).update_with_rate(3, 0.5);
                state.passing_time += HCN_DURATION;
            }
            context.stop_timer(state.active_timer);
            context.switch_timer(state.damage_timer, true);
        }
        let pair = context.model.notes[passing].pair();
        if pair.is_some_and(|pair| context.model.notes[pair].state > 3) {
            context.output.set_note_audible(passing, state.increase);
        }
    }

    fn process_key(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        event: KeyEvent,
        time: i64,
    ) {
        let Some(lane) = core.lane_of(event.key) else {
            return;
        };
        if let Some(rules) = self.pulsus_rules {
            self.expire_pulsus_notes(core, context, event.time, rules);
            if event.pressed {
                self.press_pulsus_note(core, context, lane, event.time, rules);
            } else {
                self.release_pulsus_note(core, context, lane, event.time, rules);
            }
            return;
        }
        core.lanes[lane].notes.reset();
        if event.pressed {
            match core.lanes[lane].processing {
                Some(processing) => {
                    self.press_again(core, context, lane, processing, event, time);
                }
                None => self.press(core, context, lane, event, time),
            }
            context.output.lane_pressed(lane);
        } else if let Some(processing) = core.lanes[lane].processing {
            self.release(core, context, lane, processing, event, time);
        }
    }

    fn cancel_release(&mut self, core: &mut JudgeCore, lane: usize) {
        core.lanes[lane].release_time = None;
        self.lanes[lane].end_judge = None;
    }

    /// 判定したロングノートの終わりの音を鳴らし、次のノーツを押せるようにする
    fn finish_long_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        end: NoteId,
    ) {
        context.output.play_note(end);
        core.lanes[lane].processing = None;
        self.cancel_release(core, lane);
    }

    /// ロングノートの途中で押した
    fn press_again(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        processing: NoteId,
        event: KeyEvent,
        time: i64,
    ) {
        let scratch = core.lanes[lane].scratch;
        if let Some(scratch) = scratch
            && is_charge_note(context.model, processing)
            && event.key != self.scratch_keys[scratch]
        {
            // BSS終端処理
            let fast = context.model.notes[processing].micro_time - event.time;
            let judged = Judged {
                time,
                judge: core.window.judge(NoteType::LongScratchEnd, fast),
                fast,
                vanish: true,
                guide_sound: true,
            };
            context.output.play_note(processing);
            core.judge(context, lane, processing, judged);
            core.lanes[lane].processing = None;
            self.scratch_keys[scratch] = 0;
        }
        // 押し直し処理
        self.cancel_release(core, lane);
    }

    fn press(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        event: KeyEvent,
        time: i64,
    ) {
        let Some((id, judge)) = self.select_note(core, context.model, lane, event.time) else {
            if !core.headless {
                self.press_nothing(core, context, lane, event.time);
            }
            return;
        };
        // TODO この時点で空POOR処理を分岐させるべきか
        let note = &context.model.notes[id];
        let pair = note.pair();
        let is_long = note.is_long();
        let is_charge = is_charge_note(context.model, id);
        let fast = note.micro_time - event.time;
        let vanish = self.vanish[judge];
        context.output.play_note(id);
        if is_long && vanish {
            let state = &mut core.lanes[lane];
            state.processing = pair;
            if !is_charge {
                state.start_judge = judge;
                state.start_duration = fast;
            }
            if let Some(scratch) = state.scratch {
                self.scratch_keys[scratch] = event.key;
            }
            self.cancel_release(core, lane);
            if !is_charge {
                // LN処理
                if self.guide_sound_at_start {
                    context.output.play_judge_sound(judge, fast >= 0);
                }
                // LN時のレーザー色変更処理
                core.set_laser(lane, 8);
                return;
            }
        }
        let judged = Judged {
            time,
            judge,
            fast,
            vanish,
            guide_sound: true,
        };
        core.judge(context, lane, id, judged);
    }

    /// 対象ノーツの抽出
    fn select_note(
        &self,
        core: &mut JudgeCore,
        model: &BmsModel,
        lane: usize,
        press_time: i64,
    ) -> Option<(NoteId, usize)> {
        let state = &mut core.lanes[lane];
        let window = &core.window;
        let note_type = if state.scratch.is_some() {
            NoteType::Scratch
        } else {
            NoteType::Note
        };
        let time = |judge, early| window.time(note_type, judge, early);
        let mut target: Option<NoteId> = None;
        // 最後に調べたノーツの判定。対象が変わらなくても更新する
        let mut judge = 0;
        while let Some(id) = state.notes.next_note() {
            let note = &model.notes[id];
            let fast = note.micro_time - press_time;
            if fast > self.judge_end || (fast == self.judge_end && !core.headless) {
                break;
            }
            if fast < self.judge_start || note.is_mine() || note.is_long_end() {
                continue;
            }
            if let Some(target) = target.map(|target| &model.notes[target])
                && target.state == 0
                && !(self.algorithm).prefers_second(target, note, press_time, window, note_type)
            {
                continue;
            }
            // 空POORを出したノーツは、GOOD 以上で押せるときだけ対象にする
            let is_missed = note.state != 0
                || (note.play_time() != 0 && !(time(2, false)..=time(2, true)).contains(&fast));
            if self.miss == MissCondition::One && is_missed {
                continue;
            }
            judge = if note.state != 0 {
                let is_empty_poor = (!core.headless || window.has_window(note_type, 4))
                    && (time(4, false)..=time(4, true)).contains(&fast);
                if is_empty_poor { 5 } else { 6 }
            } else {
                match window.judge(note_type, fast) {
                    judge if core.headless && !window.has_window(note_type, judge) => 6,
                    judge @ 4.. => judge + 1,
                    judge => judge,
                }
            };
            if judge >= 6 {
                target = None;
                continue;
            }
            let is_nearer = target.is_none_or(|target| {
                (model.notes[target].micro_time - press_time).abs() > fast.abs()
            });
            if judge < 4 || is_nearer {
                target = Some(id);
            }
        }
        Some((target?, judge))
    }

    /// 空POOR判定がないときの処理
    fn press_nothing(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        press_time: i64,
    ) {
        // レーザー色変更処理
        core.set_laser(lane, 0);
        // キー音処理
        let model = &*context.model;
        let notes = &core.lanes[lane].notes;
        let is_past = |id: &NoteId| model.notes[*id].micro_time < press_time;
        let mut sound = notes.notes().next();
        if let Some(hidden) = notes.hiddens().take_while(is_past).last() {
            sound = Some(hidden);
        }
        for id in notes.notes().take_while(is_past) {
            let note = &model.notes[id];
            let is_later =
                sound.is_none_or(|sound| model.notes[sound].micro_time <= note.micro_time);
            if is_later && !(note.is_long() && note.state != 0) {
                sound = Some(id);
            }
        }
        if let Some(sound) = sound.filter(|&sound| !model.notes[sound].is_mine())
            && self.lanes[lane].passing.is_none()
        {
            context.output.play_note(sound);
        }
    }

    /// ロングノートを離した
    fn release(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        end: NoteId,
        event: KeyEvent,
        time: i64,
    ) {
        let state = &core.lanes[lane];
        let note_type = if state.scratch.is_some() {
            NoteType::LongScratchEnd
        } else {
            NoteType::LongNoteEnd
        };
        let mut fast = context.model.notes[end].micro_time - event.time;
        let mut judge = core.window.judge(note_type, fast);
        let is_charge = is_charge_note(context.model, end);
        if let Some(scratch) = state.scratch {
            // BSS は、始めた向きのキーを終端まで押し続けなくてもよい
            if (is_charge && judge != 4) || event.key != self.scratch_keys[scratch] {
                return;
            }
            self.scratch_keys[scratch] = 0;
        }
        let target = if is_charge {
            // CN, HCN離し処理
            if judge >= 3 && fast > 0 {
                core.lanes[lane].release_time = Some(time);
                self.lanes[lane].end_judge = Some(judge);
                return;
            }
            Some(end)
        } else {
            // LN離し処理
            judge = judge.max(state.start_judge);
            if state.start_duration.abs() > fast.abs() {
                fast = state.start_duration;
            }
            if fast > 0 {
                core.lanes[lane].release_time = Some(event.time);
                self.lanes[lane].end_judge = Some(judge.min(3));
                return;
            }
            context.model.notes[end].pair()
        };
        let judged = Judged {
            time,
            judge,
            fast,
            vanish: true,
            guide_sound: is_charge || !self.guide_sound_at_start,
        };
        if let Some(target) = target {
            core.judge(context, lane, target, judged);
        }
        self.finish_long_note(core, context, lane, end);
    }

    /// ノート通過系判定
    pub fn finish_time(&mut self, core: &mut JudgeCore, context: &mut JudgeContext, time: i64) {
        if let Some(rules) = self.pulsus_rules {
            self.expire_pulsus_notes(core, context, time, rules);
            return;
        }
        for lane in 0..self.lanes.len() {
            if let Some(end) = core.lanes[lane].processing {
                self.finish_held_long_note(core, context, lane, end, time);
            }
            self.miss_notes(core, context, lane, time);
            // LN処理タイマー
            // TODO processing値の変化のときのみ実行したい
            // TODO HCNは別タイマーにするかも
            let passing = &self.lanes[lane];
            let state = &core.lanes[lane];
            let held =
                state.processing.is_some() || (passing.passing.is_some() && passing.increase);
            context.switch_timer(state.hold_timer, held);
        }
    }

    /// LN終端判定
    fn finish_held_long_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        end: NoteId,
        time: i64,
    ) {
        let state = &core.lanes[lane];
        let margin = match state.scratch {
            Some(_) => self.long_scratch_margin,
            None => self.long_note_margin,
        };
        let end_time = context.model.notes[end].micro_time;
        let pair = context.model.notes[end].pair();
        let released = state.release_time.zip(self.lanes[lane].end_judge);
        let is_expired = |release_time| release_time + margin <= time;
        let judged = |judge, fast, guide_sound| Judged {
            time,
            judge,
            fast,
            vanish: true,
            guide_sound,
        };
        if is_charge_note(context.model, end) {
            let Some((release_time, judge)) = released.filter(|released| is_expired(released.0))
            else {
                return;
            };
            if let Some(pair) = pair.filter(|_| judge >= 3) {
                context.output.set_note_audible(pair, false);
            }
            let judged = judged(judge, end_time - release_time, true);
            core.judge(context, lane, end, judged);
        } else {
            let (judge, fast) = match released {
                Some((release_time, judge)) if judge >= 3 && is_expired(release_time) => {
                    if let Some(pair) = pair {
                        context.output.set_note_audible(pair, false);
                    }
                    (judge, end_time - release_time)
                }
                _ if end_time >= time => return,
                Some((release_time, judge)) => (judge, end_time - release_time),
                None => (state.start_judge, state.start_duration),
            };
            if let Some(pair) = pair {
                let judged = judged(judge, fast, !self.guide_sound_at_start);
                core.judge(context, lane, pair, judged);
            }
        }
        self.finish_long_note(core, context, lane, end);
    }

    /// 見逃しPOOR判定
    fn miss_notes(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        time: i64,
    ) {
        let note_type = match core.lanes[lane].scratch {
            Some(_) => NoteType::Scratch,
            None => NoteType::Note,
        };
        let limit = time + core.window.time(note_type, 3, false);
        core.lanes[lane].notes.reset();
        while let Some(id) = core.lanes[lane].notes.next_note() {
            let note = &context.model.notes[id];
            if note.micro_time >= limit {
                break;
            }
            if note.state != 0 || note.is_mine() {
                continue;
            }
            let missed = Judged {
                time,
                judge: 4,
                fast: ((note.micro_time - time) as i32).into(),
                vanish: true,
                guide_sound: true,
            };
            let pair = note.pair();
            let is_charge = is_charge_note(context.model, id);
            if note.is_long_end() {
                if is_charge {
                    core.judge(context, lane, id, missed);
                    core.lanes[lane].processing = None;
                    self.cancel_release(core, lane);
                    if let Some(scratch) = core.lanes[lane].scratch {
                        self.scratch_keys[scratch] = 0;
                    }
                }
            } else if is_charge {
                core.judge(context, lane, id, missed);
                if let Some(pair) = pair {
                    core.judge(context, lane, pair, missed);
                }
            } else if !note.is_long() || core.lanes[lane].processing != pair {
                core.judge(context, lane, id, missed);
            }
        }
    }

    fn press_pulsus_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        input_us: i64,
        rules: PulsusNoteRules,
    ) {
        let mut closest = None;
        let mut distance = i64::MAX;
        for id in core.lanes[lane]
            .notes
            .notes()
            .skip(self.lanes[lane].pulsus.cursor)
        {
            let note = &context.model.notes[id];
            let delta = note.micro_time - input_us;
            if delta >= PulsusNoteRules::EARLY_LIMIT_US || (delta >= 0 && delta >= distance) {
                break;
            }
            if is_pulsus_note(note)
                && note.state == 0
                && !note.is_long_end()
                && delta.abs() < distance
            {
                closest = Some((id, delta));
                distance = delta.abs();
            }
        }
        if let Some((id, delta)) = closest {
            let judge = rules.judge(delta, false) as usize;
            let judged = pulsus_judged(input_us, judge, delta, judge != 5);
            core.judge(context, lane, id, judged);
        }
    }

    fn release_pulsus_note(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        lane: usize,
        input_us: i64,
        rules: PulsusNoteRules,
    ) {
        let notes = &context.model.notes;
        let PulsusLane {
            tails, tail_cursor, ..
        } = &mut self.lanes[lane].pulsus;
        let judged = tails[*tail_cursor..].iter();
        *tail_cursor += judged.take_while(|&&tail| notes[tail].state != 0).count();
        let mut closest = None;
        let mut distance = i64::MAX;
        for &tail in &tails[*tail_cursor..] {
            let note = &notes[tail];
            let Some(head) = note.pair().map(|head| &notes[head]) else {
                continue;
            };
            // Tails become candidates in head order, even for a very long hold.
            if head.micro_time - input_us > PulsusNoteRules::EARLY_LIMIT_US {
                break;
            }
            let delta = note.micro_time - input_us;
            if note.state == 0 && delta.abs() < distance {
                closest = Some((tail, delta, head.state != 0));
                distance = delta.abs();
            }
        }
        if let Some((tail, delta, true)) = closest {
            let judge = rules.judge(delta, true) as usize;
            let judged = pulsus_judged(input_us, judge, delta, true);
            core.judge(context, lane, tail, judged);
        }
    }

    fn expire_pulsus_notes(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        now_us: i64,
        rules: PulsusNoteRules,
    ) {
        for lane in 0..self.lanes.len() {
            while let Some(id) = core.lanes[lane].notes.note(self.lanes[lane].pulsus.cursor) {
                let note = &context.model.notes[id];
                if is_pulsus_note(note) && note.state == 0 {
                    let delta = note.micro_time - now_us;
                    if delta >= -PulsusNoteRules::LATE_LIMIT_US {
                        break;
                    }
                    let tail = note.pair().filter(|_| !note.is_long_end());
                    core.judge(context, lane, id, pulsus_judged(now_us, 4, delta, true));
                    // A missed head resolves the paired tail at the same timestamp.
                    if let Some(tail) = tail.filter(|&tail| context.model.notes[tail].state == 0) {
                        let delta = context.model.notes[tail].micro_time - now_us;
                        let judge = rules.judge(delta, true) as usize;
                        core.judge(
                            context,
                            lane,
                            tail,
                            pulsus_judged(now_us, judge, delta, true),
                        );
                    }
                }
                self.lanes[lane].pulsus.cursor += 1;
            }
        }
    }
}

fn pulsus_judged(time: i64, judge: usize, fast: i64, vanish: bool) -> Judged {
    Judged {
        time,
        judge,
        fast,
        vanish,
        guide_sound: true,
    }
}

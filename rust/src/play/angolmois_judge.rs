//! Live presentation of the same fixed-frame engine used by the Angolmois secondary.

use super::angolmois_engine::{AngolmoisError, ChartObject, HEAD, Judgement, Listener};
use super::judge_manager::{JudgeContext, JudgeCore, Judged, unqueued_keys};
use super::{AngolmoisChart, AngolmoisEngine};
use crate::bms::model::NoteId;
use crate::input::{KeyEvent, KeyStates};

/// PG, GR, GD, BD, 空POOR の遅い側と早い側の幅(ms)
pub(super) fn judge_area() -> [[i32; 2]; 5] {
    let area = AngolmoisEngine::JUDGE_AREA;
    std::array::from_fn(|judge| [area[judge * 2], area[judge * 2 + 1]])
}

/// 皿の2つの向きは同じレーンだが、エンジンには別のキーとして渡す
/// / Retain the two logical scratch directions as separate physical keys sharing lane 7.
pub(super) fn engine_key(key: usize, key_to_lane: &[usize]) -> Option<usize> {
    let lane = *key_to_lane.get(key)?;
    let is_second_scratch = lane == 7 && key == key_to_lane.len() - 1;
    Some(if is_second_scratch { 8 } else { lane })
}

pub(super) struct AngolmoisJudge {
    chart: AngolmoisChart,
    /// エンジンの時間 - 曲の時間(us)
    offset_us: i64,
}

impl AngolmoisJudge {
    pub fn new(chart: AngolmoisChart, core: &mut JudgeCore, margin_time: i64) -> Self {
        let engine = &chart.engine;
        let score = core.score_mut();
        score.native_score = 0;
        score.native_max_score = engine.max_score();
        score.rule_progress_maxima = Some(engine.progress_maxima().to_vec());
        core.keeps_combo = [true, true, true, false, false, false];
        core.adds_combo = [true, true, false, false, false, false];
        let offset_us = engine.origin_delay_us() - margin_time * 1000;
        Self { chart, offset_us }
    }

    pub fn process_input(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
        events: &[KeyEvent],
        input: &mut KeyStates,
    ) -> Result<(), AngolmoisError> {
        for &event in events {
            input.queue_mut().apply(event.key, event.pressed);
            self.offer(core, event)?;
            input.clear_queued_time(event);
        }
        let unqueued: Vec<_> = unqueued_keys(core, input).collect();
        for event in unqueued {
            self.offer(core, event)?;
            input.reset_changed_time(event.key);
        }
        self.finish_time(core, context, time)
    }

    fn offer(&mut self, core: &mut JudgeCore, event: KeyEvent) -> Result<(), AngolmoisError> {
        core.begin_key(event);
        if let Some(key) = engine_key(event.key, &core.key_to_lane) {
            let time = event.time + self.offset_us;
            self.chart.engine.offer(key, event.pressed, time)?;
        }
        core.end_key(event);
        Ok(())
    }

    fn finish_time(
        &mut self,
        core: &mut JudgeCore,
        context: &mut JudgeContext,
        time: i64,
    ) -> Result<(), AngolmoisError> {
        let engine = &mut self.chart.engine;
        let mut presenter = Presenter {
            core,
            context,
            notes: &self.chart.notes,
            offset_us: self.offset_us,
        };
        engine.advance(time + self.offset_us, &mut presenter)?;
        context.gauges[0].sync_angolmois(engine);
        let score = core.score_mut();
        score.native_score = engine.score();
        score.native_max_score = engine.max_score();
        score.maxcombo = engine.max_combo();
        core.previous_time = time;
        Ok(())
    }
}

struct Presenter<'a, 'b> {
    core: &'a mut JudgeCore,
    context: &'a mut JudgeContext<'b>,
    notes: &'a [Option<NoteId>],
    offset_us: i64,
}

impl Listener for Presenter<'_, '_> {
    fn judge(&mut self, judgement: Judgement) {
        let Judgement { object, grade, .. } = judgement;
        let Some(note) = self.notes[object.source] else {
            return;
        };
        self.core.score_mut().native_score = judgement.score;
        let processing = &mut self.core.lanes[object.lane].processing;
        if grade == 0 {
            *processing = None;
        } else if object.kind == HEAD {
            *processing = Some(note);
        }
        let judged = Judged {
            time: (judgement.frame_us - self.offset_us).max(0),
            judge: 4 - grade,
            fast: (judgement.signed_ms * 1000.0) as i64,
            vanish: judgement.vanish,
            guide_sound: true,
        };
        self.core.judge(self.context, object.lane, note, judged);
        // エンジンは押下を後でまとめて判定するので、当たった判定(grade > 0)は直前の押下に付ける
        // The engine judges presses later in a batch, so a hit (grade > 0) is attached to the latest press
        if grade > 0 {
            self.core
                .record_deferred_judge(object.lane, judged.judge, judged.fast);
        }
    }

    fn release(&mut self, object: &ChartObject) {
        if let Some(note) = self.notes[object.source] {
            self.context.model.notes[note].state = 1;
        }
        self.core.lanes[object.lane].processing = None;
    }

    fn sound(&mut self, object: &ChartObject) {
        if let Some(note) = self.notes[object.source] {
            self.context.output.play_note(note);
        }
    }
}

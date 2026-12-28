use super::judge_manager::{JudgeOutput, NoteJudged};
use crate::bms::model::{NoteId, Notes};
use crate::{MainContext, audio::AudioDriver};

/// 判定の結果として、判定の後で行うこと
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum JudgeEvent {
    PlayNote(NoteId),
    StopNote(NoteId),
    SetNoteAudible(NoteId, bool),
    PlayJudgeSound {
        judge: usize,
        is_fast: bool,
    },
    LanePressed(usize),
    Judged {
        player: usize,
        judge: usize,
        /// 判定した時間(ms)
        time: i64,
        combo: i32,
    },
    ShiftDisplayTiming(i32),
}

/// 判定の間は譜面とタイマーを借りているので、行うことを順に溜める
#[derive(Debug, Default)]
pub(super) struct JudgeEvents(pub Vec<JudgeEvent>);

impl JudgeOutput for JudgeEvents {
    fn play_note(&mut self, note: NoteId) {
        self.0.push(JudgeEvent::PlayNote(note));
    }

    fn stop_note(&mut self, note: NoteId) {
        self.0.push(JudgeEvent::StopNote(note));
    }

    fn set_note_audible(&mut self, note: NoteId, audible: bool) {
        self.0.push(JudgeEvent::SetNoteAudible(note, audible));
    }

    fn play_judge_sound(&mut self, judge: usize, fast: bool) {
        let is_fast = fast;
        self.0.push(JudgeEvent::PlayJudgeSound { judge, is_fast });
    }

    fn lane_pressed(&mut self, lane: usize) {
        self.0.push(JudgeEvent::LanePressed(lane));
    }

    fn note_judged(&mut self, judged: &NoteJudged) {
        self.0.push(JudgeEvent::Judged {
            player: judged.player,
            judge: judged.judge,
            time: judged.time,
            combo: judged.combo,
        });
    }

    fn shift_display_timing(&mut self, step: i32) {
        self.0.push(JudgeEvent::ShiftDisplayTiming(step));
    }
}

/// 音に関わるものなら鳴らして `true`
pub(super) fn play_event(main: &MainContext, notes: &Notes, event: JudgeEvent) -> bool {
    let (audio, volume): (&dyn AudioDriver, f32) = (&*main.audio, main.config.audio.keyvolume);
    match event {
        JudgeEvent::PlayNote(note) => audio.play_note(notes, note, volume, 0),
        JudgeEvent::StopNote(note) => audio.stop_note(notes, note),
        JudgeEvent::SetNoteAudible(note, is_audible) => {
            audio.set_note_volume(notes, note, if is_audible { volume } else { 0.0 });
        }
        JudgeEvent::PlayJudgeSound { judge, is_fast } => audio.play_judge(judge, is_fast),
        _ => return false,
    }
    true
}

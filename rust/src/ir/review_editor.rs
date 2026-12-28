//! The reactions of the player to one chart, as shown and changed in a panel. Drawing it is left to
//! the owner of the window.

use std::sync::Arc;
use std::sync::mpsc::TryRecvError;

use super::{Answer, InvalidReview, IrFavoriteSync, IrFavoriteUpdate, IrResult, IrReviewState};
use crate::MainContext;
use crate::main_state::Screen;
use crate::song::SongData;

/// The reactions in the order of their flags
pub const REACTIONS: [&str; 6] = [
    "音楽",
    "演奏感",
    "映像・世界観",
    "発想",
    "心に残った",
    "また遊びたい",
];

const LN_MODES: [&str; 3] = ["LN", "CN", "HCN"];

pub struct ReviewEditor {
    /// `None` if reactions are not synchronized with an IR the player is logged in to
    sync: Option<Arc<IrFavoriteSync>>,
    sha256: String,
    ln_mode: i32,
    pub title: String,
    pub status: String,
    /// What the IR answered last. Without it, nothing can be changed.
    confirmed: Option<IrReviewState>,
    displayed: i32,
    answer: Option<Answer>,
}

/// The chart shown by the screen, and the LN mode its review belongs to
fn target(main: &MainContext, screen: &dyn Screen) -> Option<(Arc<SongData>, i32)> {
    if let Some(select) = screen.select() {
        let bar = select
            .selected_bar()?
            .song()
            .filter(|bar| bar.exists_song())?;
        let song = bar.song();
        let ln_mode = main.review_ln_mode(&song);
        return Some((song, ln_mode));
    }
    let result = screen.result()?.music(main)?;
    let (song, ln_mode) = result.editable_level_review?;
    Some((song.clone(), ln_mode))
}

impl ReviewEditor {
    /// Opens the reactions to the chart of the screen, if it has one, and asks the IR for them.
    pub fn open(
        main: &MainContext,
        screen: &dyn Screen,
        sync: Option<Arc<IrFavoriteSync>>,
    ) -> Option<Self> {
        let (song, ln_mode) = target(main, screen)?;
        if song.sha256().is_empty() {
            return None;
        }
        // The IR may have changed the state after a play.
        let is_forced = screen.result().is_some();
        Some(Self::new(&song, ln_mode, sync, is_forced))
    }

    /// `is_forced`: do not use a recent answer of the IR again
    pub fn new(
        song: &SongData,
        ln_mode: i32,
        sync: Option<Arc<IrFavoriteSync>>,
        is_forced: bool,
    ) -> Self {
        let sha256 = song.sha256().to_string();
        let cached = { &sync }
            .as_ref()
            .and_then(|sync| sync.cached(&sha256, ln_mode));
        let ln_name = usize::try_from(ln_mode).ok();
        let ln_name = ln_name.and_then(|mode| LN_MODES.get(mode)).unwrap_or(&"?");
        let mut editor = Self {
            sync,
            sha256,
            ln_mode,
            title: format!("{}  [{ln_name}]", song.title),
            status: String::new(),
            confirmed: None,
            displayed: cached.map_or(0, |state| state.favorite()),
            answer: None,
        };
        if editor.sync.is_some() {
            editor.query(is_forced);
        } else {
            editor.status =
                "Primary IRの「ここが好き」同期を有効にし、対応するIRにログインしてください。"
                    .into();
        }
        editor
    }

    pub fn is_selected(&self, reaction: usize) -> bool {
        self.displayed & (1 << reaction) != 0
    }

    pub fn can_change(&self) -> bool {
        self.confirmed.is_some() && self.answer.is_none()
    }

    pub fn can_refresh(&self) -> bool {
        self.sync.is_some() && self.answer.is_none()
    }

    /// Selects or clears one reaction. The others are not sent.
    pub fn toggle(&mut self, reaction: usize) {
        let (Some(sync), Some(confirmed), None) = (&self.sync, &self.confirmed, &self.answer)
        else {
            return;
        };
        let flag = 1 << reaction;
        let Ok(update) = IrFavoriteUpdate::new(flag, confirmed.favorite() & flag == 0) else {
            return;
        };
        self.displayed = confirmed.favorite() ^ flag;
        let answer = sync.update(&self.sha256, self.ln_mode, update);
        self.wait_for(answer, "送信中…");
    }

    pub fn refresh(&mut self) {
        if self.can_refresh() {
            self.query(true);
        }
    }

    fn query(&mut self, is_forced: bool) {
        if let Some(sync) = &self.sync {
            let answer = sync.query(&self.sha256, self.ln_mode, is_forced);
            self.wait_for(answer, "取得中…");
        }
    }

    fn wait_for(&mut self, answer: Result<Answer, InvalidReview>, status: &str) {
        match answer {
            Ok(answer) => {
                self.answer = Some(answer);
                self.status = status.into();
            }
            Err(error) => self.complete(Err(error.into())),
        }
    }

    /// Takes the answer of the IR if it is there. Call it every frame.
    pub fn update(&mut self) {
        let Some(answer) = &self.answer else {
            return;
        };
        match answer.try_recv() {
            Ok(result) => self.complete(result),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.fail("通信に失敗しました。"),
        }
    }

    fn complete(&mut self, result: IrResult<IrReviewState>) {
        match result {
            Ok(state) => {
                self.answer = None;
                self.displayed = state.favorite();
                self.confirmed = Some(state);
                self.status = "選択するとMochaに反映されます。再度選択すると解除します。".into();
            }
            Err(error) => self.fail(error.message()),
        }
    }

    /// Nobody knows whether a change arrived, so the state must be looked up again.
    fn fail(&mut self, reason: &str) {
        self.answer = None;
        self.confirmed = None;
        self.status = format!("反映を確認できません。再取得して状態を確認してください。\n{reason}");
    }
}

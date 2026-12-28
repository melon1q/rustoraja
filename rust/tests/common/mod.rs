use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender};

use beatoraja::ir::{
    IrAccount, IrChartData, IrConnection, IrCourseData, IrError, IrPlayerData, IrResult, IrReview,
    IrReviewState, IrScoreData, IrScoreSync, IrTableData,
};

type Handler<A, T> = Box<dyn Fn(A) -> IrResult<T> + Send + Sync>;

/// An IR whose answers are set by a test. Everything else fails.
#[derive(Default)]
pub struct FakeIr {
    pub login: Option<Handler<IrAccount, IrPlayerData>>,
    pub rivals: Option<Handler<(), Vec<IrPlayerData>>>,
    pub scores_since: Option<Handler<(Option<IrPlayerData>, i64), IrScoreSync>>,
    pub review: Option<Handler<(String, i32), Option<IrReviewState>>>,
    pub set_review: Option<Handler<IrReview, Option<IrReviewState>>>,
    pub illegal_songs: Option<Handler<(), Vec<String>>>,
    pub play_data: Option<Handler<(), Vec<IrScoreData>>>,
    pub send: Option<Handler<IrScoreData, ()>>,
    pub calls: Mutex<HashMap<&'static str, usize>>,
}

impl FakeIr {
    fn call<A, T>(
        &self,
        name: &'static str,
        handler: &Option<Handler<A, T>>,
        argument: A,
    ) -> IrResult<T> {
        *self.calls.lock().unwrap().entry(name).or_default() += 1;
        match handler {
            Some(handler) => handler(argument),
            None => Err(IrError::not_supported()),
        }
    }

    pub fn count(&self, name: &str) -> usize {
        self.calls.lock().unwrap().get(name).copied().unwrap_or(0)
    }
}

impl IrConnection for FakeIr {
    fn register(&self, _: &IrAccount) -> IrResult<IrPlayerData> {
        self.call("register", &None, ())
    }

    fn login(&self, account: &IrAccount) -> IrResult<IrPlayerData> {
        self.call("login", &self.login, account.clone())
    }

    fn rivals(&self) -> IrResult<Vec<IrPlayerData>> {
        self.call("rivals", &self.rivals, ())
    }

    fn table_data(&self) -> IrResult<Vec<IrTableData>> {
        self.call("table_data", &None, ())
    }

    fn play_data(
        &self,
        _: Option<&IrPlayerData>,
        _: Option<&IrChartData>,
    ) -> IrResult<Vec<IrScoreData>> {
        self.call("play_data", &self.play_data, ())
    }

    fn play_data_since(
        &self,
        player: Option<&IrPlayerData>,
        revision: i64,
    ) -> IrResult<IrScoreSync> {
        let argument = (player.cloned(), revision);
        self.call("play_data_since", &self.scores_since, argument)
    }

    fn course_play_data(
        &self,
        _: Option<&IrPlayerData>,
        _: &IrCourseData,
    ) -> IrResult<Vec<IrScoreData>> {
        self.call("course_play_data", &None, ())
    }

    fn send_play_data(&self, _: &IrChartData, score: &IrScoreData) -> IrResult<()> {
        self.call("send_play_data", &self.send, score.clone())
    }

    fn review(&self, sha256: &str, ln_mode: i32) -> IrResult<Option<IrReviewState>> {
        self.call("review", &self.review, (sha256.into(), ln_mode))
    }

    fn set_review(&self, review: &IrReview) -> IrResult<Option<IrReviewState>> {
        self.call("set_review", &self.set_review, review.clone())
    }

    fn send_course_play_data(&self, _: &IrCourseData, _: &IrScoreData) -> IrResult<()> {
        self.call("send_course_play_data", &None, ())
    }

    fn song_url(&self, _: &IrChartData) -> Option<String> {
        None
    }

    fn course_url(&self, _: &IrCourseData) -> Option<String> {
        None
    }

    fn player_url(&self, _: &IrPlayerData) -> Option<String> {
        None
    }

    fn illegal_songs(&self) -> IrResult<Vec<String>> {
        self.call("illegal_songs", &self.illegal_songs, ())
    }
}

/// Lets a test stop a call in another thread and continue it later.
pub struct Gate {
    entered: Sender<()>,
    released: Mutex<Receiver<()>>,
}

impl Gate {
    pub fn new() -> (Self, Receiver<()>, Sender<()>) {
        let (entered, on_enter) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let released = Mutex::new(released);
        (Self { entered, released }, on_enter, release)
    }

    pub fn pass(&self) {
        self.entered.send(()).unwrap();
        self.released.lock().unwrap().recv().unwrap();
    }
}

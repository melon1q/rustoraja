//! An IR without a server, for the smoke test.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use beatoraja::ir::ir_connection_manager::{self, IrMetadata};
use beatoraja::ir::{
    IrAccount, IrChartData, IrConnection, IrCourseData, IrPlayerData, IrResult, IrReview,
    IrReviewState, IrScoreData, IrTableData,
};

pub const NAME: &str = "Smoke IR";

/// What the server received: the logins, and the hash of the chart, the one of the score and the note
/// count of each score
#[derive(Default)]
struct Received {
    logins: usize,
    scores: Vec<(String, String, i32)>,
    /// The charts whose reactions were looked up
    reviews: Vec<String>,
    favorite: i32,
}

#[derive(Clone, Default)]
pub struct Server(Arc<Mutex<Received>>);

pub fn register() -> Server {
    let server = Server::default();
    let metadata = IrMetadata {
        name: NAME.into(),
        home: None,
    };
    let connection = server.clone();
    ir_connection_manager::register(metadata, move || Arc::new(connection.clone()));
    server
}

impl Server {
    fn received<T>(&self, read: impl FnOnce(&mut Received) -> T) -> T {
        read(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The played chart must have been sent once, by a user who has logged in.
    pub fn check(&self, sha256: &str) -> Result<(), String> {
        // Scores are sent by a thread of their own.
        let deadline = Instant::now() + Duration::from_secs(5);
        let is_waiting =
            || self.received(|received| received.scores.is_empty() || received.reviews.is_empty());
        while is_waiting() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        self.received(|received| {
            if received.logins == 0 {
                return Err("Native smoke test: the IR login did not work".into());
            }
            if received.scores != [(sha256.to_owned(), sha256.to_owned(), 2)] {
                let scores = &received.scores;
                return Err(format!("Native smoke test: the IR received {scores:?}"));
            }
            if received.reviews != [sha256] {
                let reviews = &received.reviews;
                return Err(format!(
                    "Native smoke test: reviews of {reviews:?} were read"
                ));
            }
            Ok(())
        })
    }
}

impl IrConnection for Server {
    fn register(&self, account: &IrAccount) -> IrResult<IrPlayerData> {
        self.login(account)
    }

    fn login(&self, account: &IrAccount) -> IrResult<IrPlayerData> {
        self.received(|received| received.logins += 1);
        Ok(IrPlayerData {
            id: account.id.clone(),
            name: Some("Smoke".into()),
            ..IrPlayerData::default()
        })
    }

    fn rivals(&self) -> IrResult<Vec<IrPlayerData>> {
        Ok(Vec::new())
    }

    fn table_data(&self) -> IrResult<Vec<IrTableData>> {
        Ok(Vec::new())
    }

    fn play_data(
        &self,
        _: Option<&IrPlayerData>,
        _: Option<&IrChartData>,
    ) -> IrResult<Vec<IrScoreData>> {
        Ok(Vec::new())
    }

    fn course_play_data(
        &self,
        _: Option<&IrPlayerData>,
        _: &IrCourseData,
    ) -> IrResult<Vec<IrScoreData>> {
        Ok(Vec::new())
    }

    fn send_play_data(&self, chart: &IrChartData, score: &IrScoreData) -> IrResult<()> {
        let score = (chart.sha256.clone(), score.sha256.clone(), score.notes);
        self.received(|received| received.scores.push(score));
        Ok(())
    }

    fn review(&self, sha256: &str, ln_mode: i32) -> IrResult<Option<IrReviewState>> {
        let favorite = self.received(|received| {
            received.reviews.push(sha256.into());
            received.favorite
        });
        Ok(Some(IrReviewState::new(sha256, ln_mode, favorite)?))
    }

    fn set_review(&self, review: &IrReview) -> IrResult<Option<IrReviewState>> {
        let (Some(update), Some(ln_mode)) = (review.favorite(), review.ln_mode()) else {
            return Err(IrReview::unsupported());
        };
        let favorite = self.received(|received| {
            received.favorite &= !update.flag();
            if update.selected() {
                received.favorite |= update.flag();
            }
            received.favorite
        });
        let state = IrReviewState::new(review.sha256(), ln_mode, favorite)?;
        Ok(Some(state))
    }

    fn send_course_play_data(&self, _: &IrCourseData, _: &IrScoreData) -> IrResult<()> {
        Ok(())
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
}

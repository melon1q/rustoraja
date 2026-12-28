use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use log::{info, warn};

use crate::ScoreData;
use crate::ir::{
    IrChartData, IrConnection, IrCourseData, IrError, IrResult, IrScoreData, IrStatus,
    RankingTarget, SharedRanking,
};

/// IR に送るスコア
#[derive(Debug, Clone)]
pub(super) enum Submission {
    Song(Arc<IrChartData>, Arc<IrScoreData>),
    Course(Arc<IrCourseData>, Arc<IrScoreData>),
}

impl Submission {
    fn title(&self) -> &str {
        match self {
            Self::Song(chart, _) => &chart.title,
            Self::Course(course, _) => &course.name,
        }
    }

    fn send(&self, ir: &dyn IrConnection) -> IrResult<()> {
        match self {
            Self::Song(chart, score) => ir.send_play_data(chart, score),
            Self::Course(course, score) => ir.send_course_play_data(course, score),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendState {
    /// 失敗した回数
    Waiting(i32),
    Sent,
    /// 届いたか分からないので、送り直さない
    Unknown,
}

struct PendingSubmission {
    ir: Arc<dyn IrConnection>,
    submission: Submission,
    state: Mutex<SendState>,
}

impl PendingSubmission {
    /// 送って、成功したかを返す
    fn send(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let SendState::Waiting(retry) = *state else {
            return *state == SendState::Sent;
        };
        let title = self.submission.title();
        info!("IRへスコア送信中 : {title}");
        match self.submission.send(&*self.ir) {
            Ok(()) => {
                info!("IRスコア送信完了 : {title}");
                *state = SendState::Sent;
                true
            }
            Err(error) => {
                warn!("IRスコア送信失敗 : {error}");
                *state = if matches!(error, IrError::OutcomeUnknown(_)) {
                    warn!("IR送信結果が不明なため自動再送を中止します");
                    SendState::Unknown
                } else {
                    SendState::Waiting(retry + 1)
                };
                false
            }
        }
    }

    fn is_finished(&self, max_retries: i32) -> bool {
        match *self.state.lock().unwrap_or_else(PoisonError::into_inner) {
            SendState::Waiting(retry) => retry > max_retries,
            _ => true,
        }
    }
}

/// 送信の進み具合。送り手がなくなったら終わり
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum IrEvent {
    Began,
    /// 全て成功したか
    Sent(bool),
    /// ランキングを更新した
    Ranked,
}

/// 送った後に取得するランキング
pub(super) struct RankingRequest {
    pub ir: IrStatus,
    pub target: RankingTarget,
    pub rivals: Vec<Option<String>>,
    pub local_score: ScoreData,
    pub ranking: SharedRanking,
}

/// 送信待ちのスコア。送れなかったものは次のリザルト画面で送り直す
///
/// 前の結果の送信が終わる前に次の結果が加わることがある。
/// The next result may be added while the previous one is still being sent.
#[derive(Clone, Default)]
pub(super) struct SubmissionQueue(Arc<Mutex<Vec<Arc<PendingSubmission>>>>);

impl SubmissionQueue {
    pub fn add(&self, ir: &IrStatus, submission: Submission) {
        self.lock().push(Arc::new(PendingSubmission {
            ir: ir.connection.clone(),
            submission,
            state: Mutex::new(SendState::Waiting(0)),
        }));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Arc<PendingSubmission>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 裏で送り、ランキングを取得する
    pub fn start(&self, max_retries: i32, request: RankingRequest) -> Receiver<IrEvent> {
        let (sender, receiver) = channel();
        let queue = self.clone();
        thread::spawn(move || queue.run(max_retries, &request, &sender));
        receiver
    }

    fn run(&self, max_retries: i32, request: &RankingRequest, events: &Sender<IrEvent>) {
        let submissions = self.lock().clone();
        if submissions.is_empty() {
            return;
        }
        // 画面を離れた後も最後まで送る
        let _ = events.send(IrEvent::Began);
        let mut is_successful = true;
        let mut finished: Vec<_> = Vec::new();
        for submission in submissions {
            match catch_unwind(AssertUnwindSafe(|| submission.send())) {
                Ok(is_sent) => {
                    is_successful &= is_sent;
                    if submission.is_finished(max_retries) {
                        finished.push(submission);
                    }
                }
                Err(_) => {
                    warn!("IR送信時の例外");
                    // remove from queue
                    finished.push(submission);
                }
            }
        }
        self.lock()
            .retain(|item| !finished.iter().any(|finished| Arc::ptr_eq(item, finished)));
        let _ = events.send(IrEvent::Sent(is_successful));

        let fetch = || request.target.fetch(&*request.ir.connection);
        match catch_unwind(AssertUnwindSafe(fetch)) {
            Ok(Ok(scores)) => {
                let (player, local) = (&request.ir.player, &request.local_score);
                request.ranking.update(|ranking| {
                    ranking.update_score(player, &request.rivals, scores, Some(local));
                });
                let _ = events.send(IrEvent::Ranked);
                info!("IRからのスコア取得成功");
            }
            Ok(Err(error)) => warn!("IRからのスコア取得失敗 : {error}"),
            Err(_) => warn!("IRからのスコア取得時例外"),
        }
    }
}

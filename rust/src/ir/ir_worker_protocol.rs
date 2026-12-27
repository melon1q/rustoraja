//! 本体プロセスとIR workerプロセスの間で使うJSONプロトコル定義。
//!
//! 1行に1つの要求または応答を書く。Java 版の worker と同じ形式なので、Java で書かれた IR プラグインも使える。

use serde::{Deserialize, Serialize};

use super::{
    IrAccount, IrChartData, IrCourseData, IrFavoriteUpdate, IrPlayerData, IrReview, IrReviewState,
    IrScoreData, IrTableData, IrVersionInfo,
};
use crate::gdx_json::serde_by_name;
use crate::ir::review::InvalidReview;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Register,
    Login,
    GetRivals,
    GetTableDatas,
    GetPlayData,
    GetCoursePlayData,
    SendPlayData,
    SetReview,
    GetReview,
    SendCoursePlayData,
    GetSongUrl,
    GetCourseUrl,
    GetPlayerUrl,
    GetVersionInfo,
    GetIllegalSongs,
}

serde_by_name!(Method);

impl Method {
    pub const ALL: [Self; 15] = [
        Self::Register,
        Self::Login,
        Self::GetRivals,
        Self::GetTableDatas,
        Self::GetPlayData,
        Self::GetCoursePlayData,
        Self::SendPlayData,
        Self::SetReview,
        Self::GetReview,
        Self::SendCoursePlayData,
        Self::GetSongUrl,
        Self::GetCourseUrl,
        Self::GetPlayerUrl,
        Self::GetVersionInfo,
        Self::GetIllegalSongs,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Login => "login",
            Self::GetRivals => "getRivals",
            Self::GetTableDatas => "getTableDatas",
            Self::GetPlayData => "getPlayData",
            Self::GetCoursePlayData => "getCoursePlayData",
            Self::SendPlayData => "sendPlayData",
            Self::SetReview => "setReview",
            Self::GetReview => "getReview",
            Self::SendCoursePlayData => "sendCoursePlayData",
            Self::GetSongUrl => "getSongURL",
            Self::GetCourseUrl => "getCourseURL",
            Self::GetPlayerUrl => "getPlayerURL",
            Self::GetVersionInfo => "getVersionInfo",
            Self::GetIllegalSongs => "getIllegalSongs",
        }
    }
}

/// worker が使える IR。`--metadata` を付けて起動したときの応答
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Discovery {
    pub connections: Option<Vec<Option<Metadata>>>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Metadata {
    pub name: Option<String>,
    pub home: Option<String>,
}

/// workerへ送る1リクエスト分のデータ
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub method: Method,
    #[serde(default)]
    pub account: Option<IrAccount>,
    #[serde(default)]
    pub player: Option<IrPlayerData>,
    #[serde(default)]
    pub chart: Option<IrChartData>,
    #[serde(default)]
    pub course: Option<IrCourseData>,
    #[serde(default)]
    pub score: Option<IrScoreData>,
    #[serde(default)]
    pub review: Option<Review>,
    #[serde(default, rename = "reviewSha256")]
    pub review_sha256: Option<String>,
    #[serde(default, rename = "reviewLnmode")]
    pub review_ln_mode: i32,
    #[serde(default, rename = "currentVersion")]
    pub current_version: Option<String>,
    #[serde(default = "unknown_revision", rename = "scoreRevision")]
    pub score_revision: i64,
}

fn unknown_revision() -> i64 {
    -1
}

impl Request {
    pub fn new(method: Method) -> Self {
        Self {
            method,
            account: None,
            player: None,
            chart: None,
            course: None,
            score: None,
            review: None,
            review_sha256: None,
            review_ln_mode: 0,
            current_version: None,
            score_revision: unknown_revision(),
        }
    }
}

/// workerから返す1レスポンス分のデータ
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Response {
    pub succeeded: bool,
    pub review_unsupported: bool,
    pub review_state: Option<ReviewState>,
    pub message: String,
    pub player: Option<IrPlayerData>,
    pub players: Vec<Option<IrPlayerData>>,
    pub tables: Vec<Option<IrTableData>>,
    pub scores: Vec<Option<IrScoreData>>,
    pub text: Option<String>,
    pub version: Option<IrVersionInfo>,
    pub illegal_songs: Vec<Option<String>>,
    pub score_revision: i64,
    pub has_more: bool,
}

impl Default for Response {
    fn default() -> Self {
        Self {
            succeeded: false,
            review_unsupported: false,
            review_state: None,
            message: String::new(),
            player: None,
            players: Vec::new(),
            tables: Vec::new(),
            scores: Vec::new(),
            text: None,
            version: None,
            illegal_songs: Vec::new(),
            score_revision: unknown_revision(),
            has_more: false,
        }
    }
}

impl Response {
    pub fn succeeded() -> Self {
        Self {
            succeeded: true,
            ..Self::default()
        }
    }

    /// worker内で発生したエラーを通常のIR失敗レスポンスとして返す
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    sha256: String,
    level: Option<f64>,
    comment: Option<String>,
    favorite: Option<Favorite>,
    lnmode: Option<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Favorite {
    flag: i32,
    selected: bool,
}

impl From<&IrReview> for Review {
    fn from(review: &IrReview) -> Self {
        Self {
            sha256: review.sha256().into(),
            level: review.level(),
            comment: review.comment().map(str::to_owned),
            favorite: review.favorite().map(|update| Favorite {
                flag: update.flag(),
                selected: update.selected(),
            }),
            lnmode: review.ln_mode(),
        }
    }
}

impl Review {
    /// 使えない値があれば、その説明を返す
    pub fn to_review(&self) -> Result<IrReview, String> {
        let favorite =
            |favorite: &Favorite| IrFavoriteUpdate::new(favorite.flag, favorite.selected);
        let favorite = self.favorite.as_ref().map(favorite).transpose();
        let favorite = favorite.map_err(|error| error.to_string())?;
        let comment = self.comment.clone();
        IrReview::new(&self.sha256, self.level, comment, favorite, self.lnmode)
            .map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewState {
    sha256: String,
    lnmode: i32,
    favorite: i32,
}

impl From<&IrReviewState> for ReviewState {
    fn from(state: &IrReviewState) -> Self {
        Self {
            sha256: state.sha256().into(),
            lnmode: state.ln_mode(),
            favorite: state.favorite(),
        }
    }
}

impl ReviewState {
    pub fn to_state(&self) -> Result<IrReviewState, InvalidReview> {
        IrReviewState::new(&self.sha256, self.lnmode, self.favorite)
    }
}

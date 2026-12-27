use super::{
    IrAccount, IrChartData, IrCourseData, IrError, IrPlayerData, IrResult, IrReview, IrReviewState,
    IrScoreData, IrScoreSync, IrTableData, IrVersionInfo,
};

/// IR接続用インターフェイス
pub trait IrConnection: Send + Sync {
    /// IRに新規ユーザー登録する
    fn register(&self, account: &IrAccount) -> IrResult<IrPlayerData>;

    /// IRにログインする。起動時に呼び出される
    fn login(&self, account: &IrAccount) -> IrResult<IrPlayerData>;

    /// ライバルデータを取得する
    fn rivals(&self) -> IrResult<Vec<IrPlayerData>>;

    /// IRに設定されている表データを取得する
    fn table_data(&self) -> IrResult<Vec<IrTableData>>;

    /// スコアデータを取得する
    ///
    /// - `player`: 譜面に登録されているスコアデータを全取得する場合は `None`
    /// - `chart`: ユーザーのスコアデータを全取得する場合は `None`
    fn play_data(
        &self,
        player: Option<&IrPlayerData>,
        chart: Option<&IrChartData>,
    ) -> IrResult<Vec<IrScoreData>>;

    /// Retrieves score changes after a server-issued revision cursor.
    /// Implementations that do not support incremental synchronization retain the
    /// existing full-score behavior and leave the cursor at `-1`.
    fn play_data_since(
        &self,
        player: Option<&IrPlayerData>,
        _score_revision: i64,
    ) -> IrResult<IrScoreSync> {
        Ok(IrScoreSync {
            scores: self.play_data(player, None)?,
            score_revision: -1,
            has_more: false,
        })
    }

    fn course_play_data(
        &self,
        player: Option<&IrPlayerData>,
        course: &IrCourseData,
    ) -> IrResult<Vec<IrScoreData>>;

    /// スコアデータを送信する
    fn send_play_data(&self, chart: &IrChartData, score: &IrScoreData) -> IrResult<()>;

    /// Reads the authenticated user's review of one chart and score LN mode.
    fn review(&self, _sha256: &str, _ln_mode: i32) -> IrResult<Option<IrReviewState>> {
        Err(IrReviewState::unsupported())
    }

    /// Updates only the supplied review fields for the authenticated user. Returns the new state if
    /// the IR tells it.
    fn set_review(&self, _review: &IrReview) -> IrResult<Option<IrReviewState>> {
        Err(IrReview::unsupported())
    }

    /// コーススコアデータを送信する
    fn send_course_play_data(&self, course: &IrCourseData, score: &IrScoreData) -> IrResult<()>;

    /// 楽曲のURL。存在しない場合は `None`
    fn song_url(&self, chart: &IrChartData) -> Option<String>;

    /// コースのURL。存在しない場合は `None`
    fn course_url(&self, course: &IrCourseData) -> Option<String>;

    fn player_url(&self, player: &IrPlayerData) -> Option<String>;

    /// IRが提供するbeatorajaのバージョン情報を取得する
    fn version_info(&self, _current_version: &str) -> IrResult<Option<IrVersionInfo>> {
        Err(IrError::not_supported())
    }

    /// IRが起動拒否対象として扱うBMSのSHA256一覧を取得する
    fn illegal_songs(&self) -> IrResult<Vec<String>> {
        Err(IrError::not_supported())
    }

    /// 接続を終える。以降の操作は失敗する
    fn close(&self) {}
}

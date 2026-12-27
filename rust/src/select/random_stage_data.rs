/// ランダムコースのステージデータ
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RandomStageData {
    /// ステージタイトル
    pub title: Option<String>,
    /// DB に対する SQL
    pub sql: Option<String>,
}

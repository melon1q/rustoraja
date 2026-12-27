use serde::{Deserialize, Serialize};

/// ランダムコースのステージデータ
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RandomStageData {
    /// ステージタイトル
    pub title: Option<String>,
    /// DB に対する SQL
    pub sql: Option<String>,
}

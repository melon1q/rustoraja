/// プレイヤーの情報
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInformation {
    /// プレイヤー ID
    pub id: Option<String>,
    /// プレイヤー名
    pub name: Option<String>,
    /// 段位
    pub rank: Option<String>,
    /// Last score activity revision synchronized from the IR server. -1 means never synchronized.
    pub sync_revision: i64,
}

impl Default for PlayerInformation {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            rank: None,
            sync_revision: -1,
        }
    }
}

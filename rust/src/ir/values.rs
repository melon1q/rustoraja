use std::fmt;

/// IR のログイン情報
#[derive(Clone, PartialEq, Eq)]
pub struct IrAccount {
    /// プレイヤー ID
    pub id: Option<String>,
    /// パスワード
    pub password: Option<String>,
    /// プレイヤー名
    pub name: Option<String>,
}

/// パスワードをログに出さない
impl fmt::Debug for IrAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IrAccount")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// IR 用プレイヤーデータ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrPlayerData {
    /// プレイヤー ID
    pub id: Option<String>,
    /// プレイヤー名
    pub name: Option<String>,
    /// 段位
    pub rank: Option<String>,
}

/// IR が提供する beatoraja 更新情報
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrVersionInfo {
    /// 最新バージョン名。例: `beatoraja 0.8.9`
    pub version: Option<String>,
    /// UI に表示する更新メッセージ。空の場合は本体側で生成する
    pub message: Option<String>,
    /// ダウンロード URL
    pub download_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_hides_the_password() {
        let account = IrAccount {
            id: Some("player".into()),
            password: Some("hunter2".into()),
            name: None,
        };
        let text = format!("{account:?}");
        assert!(text.contains("player") && !text.contains("hunter2"));
    }
}

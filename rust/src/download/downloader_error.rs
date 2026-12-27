use std::fmt;

/// ダウンローダーの要求が失敗したことを表す
///
/// ダウンローダーが返した JSON-RPC のエラーはその `code` を、本体側で判定した失敗は負の大きな値を持つ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloaderError {
    pub code: i32,
    pub message: String,
    /// ダウンローダーが `error.data.fallbackUrl` で示したURL
    pub fallback_url: Option<String>,
}

pub const NOT_FOUND: i32 = -32001;
pub const POLICY: i32 = -32002;
pub const NETWORK: i32 = -32003;
pub const PLACEMENT: i32 = -32004;
pub const CANCELLED: i32 = -32800;
/// ダウンローダーが異常終了した、またはプロトコル違反があった(本体側で付与)
pub const HOST_CRASHED: i32 = -1_000_001;
/// 返されたファイルを本体が検証して拒否した(本体側で付与)
pub const HOST_REJECTED: i32 = -1_000_002;
/// ダウンローダーを利用できない(本体側で付与)
pub const HOST_UNAVAILABLE: i32 = -1_000_003;

impl DownloaderError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fallback_url: None,
        }
    }
}

impl fmt::Display for DownloaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DownloaderError {}

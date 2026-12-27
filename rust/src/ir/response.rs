use std::{error::Error, fmt};

/// IR への操作の結果
pub type IrResult<T> = Result<T, IrError>;

/// IR への操作が失敗した理由と、画面やログに出すメッセージ
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrError {
    Failed(String),
    /// この IR は対応していない操作
    Unsupported(String),
    /// Failed submission whose delivery cannot be established. Callers must not automatically retry it:
    /// even an IR plugin's negative response may represent an HTTP timeout after commit.
    OutcomeUnknown(String),
}

impl IrError {
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    /// 対応していない IR が返す既定の結果
    pub fn not_supported() -> Self {
        Self::Unsupported("Not supported".into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Failed(message) | Self::Unsupported(message) | Self::OutcomeUnknown(message) => {
                message
            }
        }
    }
}

impl fmt::Display for IrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl Error for IrError {}

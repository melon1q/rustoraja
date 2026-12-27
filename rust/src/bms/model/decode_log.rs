/// デコード時に発生したログ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeLog {
    pub state: DecodeLogState,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodeLogState {
    Info,
    Warning,
    Error,
}

impl DecodeLog {
    pub fn new(state: DecodeLogState, message: impl Into<String>) -> Self {
        Self {
            state,
            message: message.into(),
        }
    }

    pub(super) fn warning(message: impl Into<String>) -> Self {
        Self::new(DecodeLogState::Warning, message)
    }

    pub(super) fn error(message: impl Into<String>) -> Self {
        Self::new(DecodeLogState::Error, message)
    }
}

/// IR からのレスポンスデータのインターフェイス
pub trait IrResponse<T> {
    /// IR への操作が成功したかどうか
    fn is_succeeded(&self) -> bool;

    /// IR からのメッセージ
    fn message(&self) -> Option<&str>;

    /// IR からのデータ
    fn data(&self) -> Option<&T>;

    /// Whether it is unknown if the submission reached the IR. Such a submission must not be
    /// retried automatically. (Java checks this with `instanceof IRSubmissionResponse`.)
    fn is_outcome_unknown(&self) -> bool {
        false
    }
}

/// worker から戻ってきた結果を [`IrResponse`] として扱うための単純な値実装
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleIrResponse<T> {
    succeeded: bool,
    message: String,
    data: Option<T>,
}

impl<T> SimpleIrResponse<T> {
    /// `message` が無い場合は空文字列になる
    pub fn new(succeeded: bool, message: Option<String>, data: Option<T>) -> Self {
        Self {
            succeeded,
            message: message.unwrap_or_default(),
            data,
        }
    }
}

impl<T> IrResponse<T> for SimpleIrResponse<T> {
    fn is_succeeded(&self) -> bool {
        self.succeeded
    }

    fn message(&self) -> Option<&str> {
        Some(&self.message)
    }

    fn data(&self) -> Option<&T> {
        self.data.as_ref()
    }
}

/// Failed submission whose delivery cannot be established. Callers must not automatically retry it:
/// even an IR plugin's negative response may represent an HTTP timeout after commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrSubmissionResponse {
    message: Option<String>,
}

impl IrSubmissionResponse {
    pub fn unknown(message: Option<String>) -> Self {
        Self { message }
    }
}

impl<T> IrResponse<T> for IrSubmissionResponse {
    fn is_succeeded(&self) -> bool {
        false
    }

    fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    fn data(&self) -> Option<&T> {
        None
    }

    fn is_outcome_unknown(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_message_becomes_empty() {
        let response = SimpleIrResponse::<i32>::new(true, None, Some(5));
        assert!(response.is_succeeded() && !response.is_outcome_unknown());
        assert_eq!((response.message(), response.data()), (Some(""), Some(&5)));
    }

    #[test]
    fn only_submission_response_has_an_unknown_outcome() {
        let responses: [Box<dyn IrResponse<i32>>; 2] = [
            Box::new(IrSubmissionResponse::unknown(Some("timeout".into()))),
            Box::new(SimpleIrResponse::new(false, Some("rejected".into()), None)),
        ];
        assert!(
            responses
                .iter()
                .all(|r| !r.is_succeeded() && r.data().is_none())
        );
        assert_eq!(responses[0].message(), Some("timeout"));
        assert!(responses[0].is_outcome_unknown());
        assert!(!responses[1].is_outcome_unknown());
    }
}

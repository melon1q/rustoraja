//! `tools/` フォルダの外部ツール

/// 外部ツールの ID として使える名前か
pub fn is_valid_id(id: &str) -> bool {
    let is_alphanumeric = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut bytes = id.bytes();
    id.len() <= 64
        && bytes.next().is_some_and(is_alphanumeric)
        && bytes.all(|c| is_alphanumeric(c) || matches!(c, b'.' | b'_' | b'-'))
}

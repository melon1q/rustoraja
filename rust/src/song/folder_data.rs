/// フォルダデータ
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderData {
    /// フォルダ名称
    pub title: String,
    pub subtitle: Option<String>,
    pub command: Option<String>,
    pub path: String,
    pub banner: Option<String>,
    /// 親フォルダの CRC
    pub parent: String,
    /// 更新日時(秒)
    pub date: i32,
    pub max: i32,
    /// 登録日時(秒)
    pub adddate: i32,
    pub kind: i32,
}

/// 譜面の変更がスコアに与える影響
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum AssistLevel {
    #[default]
    None,
    LightAssist,
    Assist,
}

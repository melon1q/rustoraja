/// ミキサー内部の送り先(バス)。エフェクトはバス単位、またはバス合算後(MASTER)にかける。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioBus {
    /// システム音・プレビュー音楽など、パス指定で再生される音
    System,
    /// プレイヤー操作による鍵盤音・判定追加音
    Key,
    /// BG レーン(自動再生)の音
    Bg,
}

impl AudioBus {
    pub const ALL: [Self; 3] = [Self::System, Self::Key, Self::Bg];
}

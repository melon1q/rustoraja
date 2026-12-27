/// イベントレイヤー
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub event: LayerEvent,
    pub sequence: Vec<Vec<LayerSequence>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerEvent {
    pub event_type: LayerEventType,
    pub interval: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayerEventType {
    Always,
    Play,
    Miss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerSequence {
    pub time: i64,
    /// BGA の番号。シーケンスの終端では `None`
    pub id: Option<i32>,
}

impl LayerSequence {
    pub fn new(time: i64, id: i32) -> Self {
        Self { time, id: Some(id) }
    }

    pub fn end(time: i64) -> Self {
        Self { time, id: None }
    }

    pub fn is_end(&self) -> bool {
        self.id.is_none()
    }
}

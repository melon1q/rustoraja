/// 入力デバイスの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputDeviceType {
    Keyboard,
    BmController,
    Midi,
}

crate::gdx_json::serde_by_name!(InputDeviceType);

impl InputDeviceType {
    pub const ALL: [Self; 3] = [Self::Keyboard, Self::BmController, Self::Midi];

    /// Java の enum 定数名
    pub const fn name(self) -> &'static str {
        match self {
            Self::Keyboard => "KEYBOARD",
            Self::BmController => "BM_CONTROLLER",
            Self::Midi => "MIDI",
        }
    }
}

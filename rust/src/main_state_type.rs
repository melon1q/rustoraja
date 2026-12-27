use crate::gdx_json::serde_by_name;

/// 画面の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MainStateType {
    MusicSelect,
    Decide,
    Play,
    Result,
    CourseResult,
    Config,
    SkinConfig,
}

impl MainStateType {
    pub const ALL: [Self; 7] = [
        Self::MusicSelect,
        Self::Decide,
        Self::Play,
        Self::Result,
        Self::CourseResult,
        Self::Config,
        Self::SkinConfig,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::MusicSelect => "MUSICSELECT",
            Self::Decide => "DECIDE",
            Self::Play => "PLAY",
            Self::Result => "RESULT",
            Self::CourseResult => "COURSERESULT",
            Self::Config => "CONFIG",
            Self::SkinConfig => "SKINCONFIG",
        }
    }
}

serde_by_name!(MainStateType);

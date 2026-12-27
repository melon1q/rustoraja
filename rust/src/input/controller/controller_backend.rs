use crate::gdx_json::serde_by_name;

/// Selected once, before the first controller manager is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ControllerBackend {
    #[default]
    JInput,
    Sdl,
    SdlRaw,
    SdlRawAsync,
    SdlAsync,
}

impl ControllerBackend {
    pub const ALL: [Self; 5] = [
        Self::JInput,
        Self::Sdl,
        Self::SdlRaw,
        Self::SdlRawAsync,
        Self::SdlAsync,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::JInput => "JINPUT",
            Self::Sdl => "SDL",
            Self::SdlRaw => "SDL_RAW",
            Self::SdlRawAsync => "SDL_RAW_ASYNC",
            Self::SdlAsync => "SDL_ASYNC",
        }
    }

    /// Acquisition variants share one persistent binding bank.
    pub const fn binding_backend(self) -> Self {
        match self {
            Self::SdlRawAsync => Self::SdlRaw,
            Self::SdlAsync => Self::Sdl,
            backend => backend,
        }
    }
}

serde_by_name!(ControllerBackend);

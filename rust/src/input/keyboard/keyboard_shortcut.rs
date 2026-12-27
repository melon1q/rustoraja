use super::keys;
use super::windows_keyboard_mapping::is_conversion_key;
use crate::MainStateType::{self, *};
use crate::gdx_json::serde_by_name;

pub const MASK_SHIFT: i32 = 1 << 0;
pub const MASK_CTRL: i32 = 1 << 1;
pub const MASK_ALT: i32 = 1 << 2;

/// Action names and unmodified key codes are compatible with existing player profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyboardShortcut {
    Search,
    ModeFilter,
    Sort,
    LnMode,
    NextReplay,
    Options,
    KeyConfig,
    Rival,
    SameFolder,
    OpenDocument,
    UpdateFolder,
    OpenExplorer,
    CopySongMd5Hash,
    CopySongSha256Hash,
    SwitchPlaySide,
    OpenReviewReactions,
    AddFavoriteSong,
    AddFavoriteChart,
    AutoplayFolder,
    OpenSkinConfiguration,
    OpenIr,
    SwitchResultScore,
    SwitchSkinSide,
    PreviewRestart,
    PreviewPause,
    PreviewSeekBack,
    PreviewSeekForward,
    PreviewScenario,
    AdjustSkin,
    ShowFps,
    SwitchScreenMode,
    SaveScreenshot,
}

impl KeyboardShortcut {
    pub const DISABLED: i32 = -1;
    const CHORD_COUNT: i32 = 256 * 8;

    pub const ALL: [Self; 32] = [
        Self::Search,
        Self::ModeFilter,
        Self::Sort,
        Self::LnMode,
        Self::NextReplay,
        Self::Options,
        Self::KeyConfig,
        Self::Rival,
        Self::SameFolder,
        Self::OpenDocument,
        Self::UpdateFolder,
        Self::OpenExplorer,
        Self::CopySongMd5Hash,
        Self::CopySongSha256Hash,
        Self::SwitchPlaySide,
        Self::OpenReviewReactions,
        Self::AddFavoriteSong,
        Self::AddFavoriteChart,
        Self::AutoplayFolder,
        Self::OpenSkinConfiguration,
        Self::OpenIr,
        Self::SwitchResultScore,
        Self::SwitchSkinSide,
        Self::PreviewRestart,
        Self::PreviewPause,
        Self::PreviewSeekBack,
        Self::PreviewSeekForward,
        Self::PreviewScenario,
        Self::AdjustSkin,
        Self::ShowFps,
        Self::SwitchScreenMode,
        Self::SaveScreenshot,
    ];

    /// Name in the player profile, default binding, label and the screens where it is active.
    /// Global shortcuts have no screens.
    const fn spec(self) -> (&'static str, i32, &'static str, &'static [MainStateType]) {
        match self {
            Self::Search => ("SEARCH", keys::NUM_0, "Search", &[MusicSelect]),
            Self::ModeFilter => (
                "MODE_FILTER",
                keys::NUM_1,
                "Change mode filter",
                &[MusicSelect],
            ),
            Self::Sort => ("SORT", keys::NUM_2, "Change sort order", &[MusicSelect]),
            Self::LnMode => ("LN_MODE", keys::NUM_3, "Change LN mode", &[MusicSelect]),
            Self::NextReplay => (
                "NEXT_REPLAY",
                keys::NUM_4,
                "Select next replay",
                &[MusicSelect],
            ),
            Self::Options => (
                "OPTIONS",
                keys::NUM_5,
                "Open options (hold)",
                &[MusicSelect],
            ),
            Self::KeyConfig => ("KEY_CONFIG", keys::NUM_6, "Open KeyConfig", &[MusicSelect]),
            Self::Rival => ("RIVAL", keys::NUM_7, "Change rival", &[MusicSelect]),
            Self::SameFolder => (
                "SAME_FOLDER",
                keys::NUM_8,
                "Show songs in the same folder",
                &[MusicSelect],
            ),
            Self::OpenDocument => (
                "OPEN_DOCUMENT",
                keys::NUM_9,
                "Open song document",
                &[MusicSelect],
            ),
            Self::UpdateFolder => (
                "UPDATE_FOLDER",
                keys::F2,
                "Update folder / local table",
                &[MusicSelect],
            ),
            Self::OpenExplorer => (
                "OPEN_EXPLORER",
                keys::F3,
                "Open song folder",
                &[MusicSelect],
            ),
            Self::CopySongMd5Hash => (
                "COPY_SONG_MD5_HASH",
                chord(keys::F3, MASK_CTRL),
                "Copy MD5",
                &[MusicSelect],
            ),
            Self::CopySongSha256Hash => (
                "COPY_SONG_SHA256_HASH",
                chord(keys::F3, MASK_CTRL | MASK_SHIFT),
                "Copy SHA-256",
                &[MusicSelect],
            ),
            Self::SwitchPlaySide => (
                "SWITCH_PLAY_SIDE",
                keys::F5,
                "Switch play side",
                &[MusicSelect],
            ),
            Self::OpenReviewReactions => (
                "OPEN_REVIEW_REACTIONS",
                chord(keys::F8, MASK_CTRL),
                "Open chart reactions",
                &[MusicSelect, Result],
            ),
            Self::AddFavoriteSong => (
                "ADD_FAVORITE_SONG",
                keys::F8,
                "Toggle favorite song",
                &[MusicSelect],
            ),
            Self::AddFavoriteChart => (
                "ADD_FAVORITE_CHART",
                keys::F9,
                "Toggle favorite chart",
                &[MusicSelect],
            ),
            Self::AutoplayFolder => (
                "AUTOPLAY_FOLDER",
                keys::F10,
                "Autoplay folder",
                &[MusicSelect],
            ),
            Self::OpenSkinConfiguration => (
                "OPEN_SKIN_CONFIGURATION",
                keys::F12,
                "Open Skin Configuration",
                &[MusicSelect],
            ),
            Self::OpenIr => (
                "OPEN_IR",
                keys::F11,
                "Open IR page",
                &[MusicSelect, Result, CourseResult],
            ),
            Self::SwitchResultScore => (
                "SWITCH_RESULT_SCORE",
                keys::F7,
                "Switch result score rule",
                &[Result],
            ),
            Self::SwitchSkinSide => (
                "SWITCH_SKIN_SIDE",
                keys::F5,
                "Switch skin configuration side",
                &[SkinConfig],
            ),
            Self::PreviewRestart => (
                "PREVIEW_RESTART",
                keys::F7,
                "Restart skin preview",
                &[SkinConfig],
            ),
            Self::PreviewPause => (
                "PREVIEW_PAUSE",
                keys::F8,
                "Pause / resume skin preview",
                &[SkinConfig],
            ),
            Self::PreviewSeekBack => (
                "PREVIEW_SEEK_BACK",
                keys::F9,
                "Skin preview: back 5 seconds",
                &[SkinConfig],
            ),
            Self::PreviewSeekForward => (
                "PREVIEW_SEEK_FORWARD",
                keys::F10,
                "Skin preview: forward 5 seconds",
                &[SkinConfig],
            ),
            Self::PreviewScenario => (
                "PREVIEW_SCENARIO",
                keys::F11,
                "Skin preview: next scenario",
                &[SkinConfig],
            ),
            Self::AdjustSkin => (
                "ADJUST_SKIN",
                keys::F12,
                "Toggle skin adjustment overlay",
                &[Play],
            ),
            Self::ShowFps => ("SHOW_FPS", keys::F1, "Toggle FPS display", &[]),
            Self::SwitchScreenMode => ("SWITCH_SCREEN_MODE", keys::F4, "Toggle fullscreen", &[]),
            Self::SaveScreenshot => ("SAVE_SCREENSHOT", keys::F6, "Save screenshot", &[]),
        }
    }

    pub const fn name(self) -> &'static str {
        self.spec().0
    }

    pub const fn default_binding(self) -> i32 {
        self.spec().1
    }

    pub const fn label(self) -> &'static str {
        self.spec().2
    }

    const fn screens(self) -> &'static [MainStateType] {
        match self.spec().3 {
            [] => &MainStateType::ALL,
            screens => screens,
        }
    }

    pub fn active_in(self, screen: MainStateType) -> bool {
        self.screens().contains(&screen)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.screens().iter().any(|&screen| other.active_in(screen))
    }

    pub fn scope_label(self) -> &'static str {
        match self.screens() {
            screens if screens.len() == MainStateType::ALL.len() => "Global",
            _ if self == Self::OpenIr => "Select / Result",
            [MusicSelect, ..] => "Music Select",
            [Result, ..] => "Result",
            [SkinConfig, ..] => "Skin Configuration",
            [Play, ..] => "Practice / Autoplay",
            _ => "",
        }
    }

    pub fn is_assignable(self, binding: i32) -> bool {
        if binding == Self::DISABLED {
            return true;
        }
        if !(0..Self::CHORD_COUNT).contains(&binding) {
            return false;
        }
        let key = key(binding);
        let named = keys::name(key).is_some() || is_conversion_key(key);
        if key <= keys::UNKNOWN || is_modifier(key) || key == keys::TAB || !named {
            return false;
        }
        if is_recovery_chord(key, modifiers(binding)) {
            return false;
        }
        if is_digit(key) {
            return ![Play, Result, CourseResult, Config]
                .into_iter()
                .any(|screen| self.active_in(screen));
        }
        // Keys with a fixed function
        !matches!(
            key,
            keys::UP
                | keys::DOWN
                | keys::LEFT
                | keys::RIGHT
                | keys::ENTER
                | keys::FORWARD_DEL
                | keys::ESCAPE
        )
    }
}

serde_by_name!(KeyboardShortcut);

/// Combines a key and its modifiers into a binding.
pub const fn chord(key: i32, modifiers: i32) -> i32 {
    key | (modifiers << 8)
}

pub const fn key(chord: i32) -> i32 {
    chord & 255
}

pub const fn modifiers(chord: i32) -> i32 {
    chord >> 8
}

pub fn is_digit(key: i32) -> bool {
    (keys::NUM_0..=keys::NUM_9).contains(&key)
}

pub fn is_modifier(key: i32) -> bool {
    matches!(
        key,
        keys::SHIFT_LEFT
            | keys::SHIFT_RIGHT
            | keys::CONTROL_LEFT
            | keys::CONTROL_RIGHT
            | keys::ALT_LEFT
            | keys::ALT_RIGHT
            | keys::SYM
    )
}

pub fn is_recovery_chord(key: i32, modifiers: i32) -> bool {
    key == keys::NUM_6 && modifiers & MASK_CTRL != 0
}

/// Until a binding is changed, preserve the old modifier tolerance. Exact chords always win.
pub fn legacy_chord(key: i32, modifiers: i32) -> i32 {
    let copies_hash = key == keys::F3 && modifiers & MASK_CTRL != 0;
    let kept = if copies_hash {
        MASK_CTRL | MASK_SHIFT
    } else {
        0
    };
    chord(key, modifiers & kept)
}

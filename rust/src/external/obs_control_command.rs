use serde::{Deserialize, Serialize};

use crate::MainStateType;
use crate::java_text::{is_blank, utf16_len};

/// A state transition and one OBS action. Field names also accept rian's command configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ObsControlCommand {
    pub timing: String,
    pub action: String,
    target_scene: String,
    pub target_source: String,
    transition_scene: String,
}

impl Default for ObsControlCommand {
    fn default() -> Self {
        Self::new("PLAY_START", "SetScene", "", "")
    }
}

impl ObsControlCommand {
    pub const ACTIONS: [&'static str; 5] = [
        "SetScene",
        "ShowSource",
        "HideSource",
        "StartRecord",
        "StopRecord",
    ];

    pub fn new(timing: &str, action: &str, scene: &str, source: &str) -> Self {
        Self {
            timing: timing.into(),
            action: action.into(),
            target_scene: scene.into(),
            target_source: source.into(),
            transition_scene: scene.into(),
        }
    }

    pub fn target_display(&self) -> &str {
        match self.action.as_str() {
            "SetScene" => &self.transition_scene,
            _ => &self.target_scene,
        }
    }

    pub fn is_valid(&self) -> bool {
        let texts = [
            &self.timing,
            &self.action,
            &self.target_scene,
            &self.target_source,
            &self.transition_scene,
        ];
        let valid_target = match self.action.as_str() {
            "SetScene" => !is_blank(&self.transition_scene),
            "ShowSource" | "HideSource" => {
                !is_blank(&self.target_scene) && !is_blank(&self.target_source)
            }
            action => Self::ACTIONS.contains(&action),
        };
        texts.into_iter().all(|text| utf16_len(text) <= 1024)
            && is_known_timing(&self.timing)
            && valid_target
    }
}

fn is_known_timing(timing: &str) -> bool {
    let state = timing
        .strip_suffix("_START")
        .or_else(|| timing.strip_suffix("_END"));
    state.is_some_and(|state| {
        state == "MAIN" || MainStateType::ALL.iter().any(|known| known.name() == state)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_timing_and_targets() {
        let valid = |timing, action, scene, source| {
            ObsControlCommand::new(timing, action, scene, source).is_valid()
        };
        assert!(!ObsControlCommand::default().is_valid());
        assert!(valid("PLAY_START", "SetScene", "Play", ""));
        assert!(valid("MAIN_END", "StopRecord", "", ""));
        assert!(!valid("MAIN", "StopRecord", "", ""));
        assert!(!valid("MENU_START", "StopRecord", "", ""));
        assert!(!valid("RESULT_END", "HideSource", "Scene", " "));
        assert!(valid("RESULT_END", "ShowSource", "Scene", "Text"));
        assert!(!valid("RESULT_END", "Unknown", "Scene", "Text"));
        assert!(!valid("RESULT_END", "SetScene", &"x".repeat(1025), ""));
    }
}

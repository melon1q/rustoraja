//! スキン

mod custom_objects;
pub mod graph;
pub mod json;
pub mod lr2;
pub mod lua;
pub mod object;
pub mod pomyu_chara_loader;
pub mod property;
#[allow(clippy::module_inception)]
mod skin;
pub mod skin_config;
pub mod skin_customization;
pub mod skin_files;
pub mod skin_header;
pub mod skin_loader;
pub mod skin_property;
pub mod skin_property_mapper;
mod skin_type;
pub mod text;

pub use custom_objects::{CustomEvent, CustomTimer};
pub use object::FloatFormatter;
pub use skin::{Skin, SkinCalls};
pub use skin_config::SkinConfig;
pub use skin_header::SkinHeader;
pub use skin_type::SkinType;

use crate::main_context::KeyConfigSkinState;

/// Loads a skin using the format indicated by its file extension.
pub fn load(
    path: &std::path::Path,
    kind: SkinType,
    property: &skin_config::Property,
    state: crate::main_state::StateRef<'_>,
) -> Option<Skin> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let mut skin = match extension.as_str() {
        "lr2skin" => lr2::load(path, kind, property, state),
        "json" => json::load(path, json::SkinSyntax::Json, kind, property, state),
        "luaskin" => json::load(path, json::SkinSyntax::Lua, kind, property, state),
        _ => None,
    }?;
    if kind == SkinType::KeyConfig {
        skin.state.key_config = Some(key_config_state(&skin, extension == "lr2skin"));
        // LR2 passes a click to every button below the cursor.
        skin.clicks_overlapping_objects = extension == "lr2skin";
    }
    Some(skin)
}

fn key_config_state(skin: &Skin, is_lr2_layout: bool) -> KeyConfigSkinState {
    let draws_shortcuts = skin.objects().iter().any(|object| {
        let conditions = &object.placement().conditions.properties;
        conditions
            .iter()
            .any(|condition| condition.is_id(skin_property::OPTION_KEYCONFIG_SHORTCUT_EDITOR))
    });
    KeyConfigSkinState {
        is_lr2_layout,
        draws_screen: !skin.objects().is_empty(),
        draws_shortcuts,
    }
}

/// Identifies and reads the skin's header for use in configuration screens.
pub fn load_header(path: &std::path::Path, skin_root: &str) -> Option<SkinHeader> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "lr2skin" => lr2::load_header(path, skin_root, &skin_config::Property::default(), None)
            .ok()
            .map(|(header, _)| header),
        "json" => json::load_header(path, json::SkinSyntax::Json),
        "luaskin" => json::load_header(path, json::SkinSyntax::Lua),
        _ => None,
    }
}

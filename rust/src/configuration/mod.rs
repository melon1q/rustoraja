//! キーやスキンの設定画面

mod key_assignment;
mod key_configuration;
mod key_layout;
mod shortcut_editor;
pub mod skin_catalog;
mod skin_configuration;
pub mod skin_item;
mod skin_preview;

pub use key_configuration::KeyConfiguration;
pub use skin_configuration::SkinConfiguration;
pub use skin_preview::SkinPreview;

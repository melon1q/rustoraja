//! JSON と Lua で書かれたスキン

mod builder;
mod loader;
mod model;
mod play_objects;
mod reader;
mod select_objects;

pub use builder::rate_property;
pub use loader::{SkinSyntax, load, load_header};
pub(crate) use reader::string_writer_by_id;

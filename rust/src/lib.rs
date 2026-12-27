//! Rust port of beatoraja, in progress.
//!
//! Modules mirror the Java packages below `bms.player.beatoraja`. See `README.md` for the list of
//! ported files and how parity with the Java originals is checked.

pub mod audio;
pub mod bms;
pub mod input;
pub mod ir;
pub mod pattern;
pub mod play;
pub mod preview;
pub mod select;
pub mod skin;
pub mod song;

mod bms_player_mode;
mod clear_type;
mod java_math;
mod java_random;
mod java_text;
mod json;
mod player_data;
mod player_information;
mod resolution;
mod validatable;

pub use bms_player_mode::{BmsPlayerMode, Mode};
pub use clear_type::ClearType;
pub use player_data::PlayerData;
pub use player_information::PlayerInformation;
pub use resolution::Resolution;
pub use validatable::{Validatable, remove_invalid_elements};

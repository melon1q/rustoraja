//! Rust port of beatoraja, in progress.
//!
//! Modules mirror the Java packages below `bms.player.beatoraja`. See `README.md` for the list of
//! ported files and how parity with the Java originals is checked.

pub mod audio;
pub mod bms;
pub mod external;
pub mod gdx_json;
pub mod input;
pub mod ir;
pub mod pattern;
pub mod play;
pub mod preview;
pub mod select;
pub mod skin;
pub mod song;
pub mod tool;
pub mod video;

pub mod audio_config;
mod bms_player_mode;
mod clear_type;
pub mod config;
mod course_data;
mod ir_config;
mod java_hash;
mod java_math;
mod java_path;
pub mod java_random;
mod java_text;
mod json;
mod main_state_type;
mod play_config;
pub mod play_data_accessor;
pub mod play_mode_config;
mod play_side;
mod player_config;
mod player_data;
mod player_information;
pub mod replay_data;
mod resolution;
mod rule_score_store;
pub mod safe_files;
mod score_data;
mod score_data_log_database_accessor;
pub mod score_data_property;
pub mod score_database_accessor;
mod score_log_database_accessor;
pub mod score_trophies;
mod sqlite_database_accessor;
mod timer_manager;
mod uri;
mod validatable;

pub use audio_config::AudioConfig;
pub use bms_player_mode::{BmsPlayerMode, Mode};
pub use clear_type::ClearType;
pub use config::Config;
pub use course_data::{CourseData, CourseDataConstraint, TrophyData};
pub use ir_config::IrConfig;
pub use main_state_type::MainStateType;
pub use play_config::PlayConfig;
pub use play_data_accessor::PlayDataAccessor;
pub use play_mode_config::PlayModeConfig;
pub use play_side::PlaySide;
pub use player_config::PlayerConfig;
pub use player_data::PlayerData;
pub use player_information::PlayerInformation;
pub use replay_data::ReplayData;
pub use resolution::Resolution;
pub use score_data::{ScoreData, SongTrophy};
pub use score_data_log_database_accessor::ScoreDataLogDatabaseAccessor;
pub use score_data_property::ScoreDataProperty;
pub use score_database_accessor::ScoreDatabaseAccessor;
pub use score_log_database_accessor::{ScoreLog, ScoreLogDatabaseAccessor};
pub use sqlite_database_accessor::is_hex_hash;
pub use timer_manager::TimerManager;
pub use validatable::{Validatable, remove_invalid_elements};

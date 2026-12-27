//! 外部サービスとの連携

pub mod bms_search_accessor;
pub mod discord_webhook;
mod obs_control_command;

pub use obs_control_command::ObsControlCommand;
pub mod score_data_importer;

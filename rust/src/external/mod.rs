//! 外部サービスとの連携

pub mod bms_search_accessor;
pub mod desktop_actions;
pub mod discord_presence;
pub mod discord_webhook;
pub mod obs;
pub mod score_data_importer;
pub mod screen_shot;

pub use obs::ObsControlCommand;

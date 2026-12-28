//! Internet ranking (IR) connections, the data exchanged with them, and the background work with it.

mod data;
mod favorite_update;
mod ir_connection;
pub mod ir_connection_manager;
mod ir_favorite_sync;
mod ir_review_sync;
mod ir_startup;
pub mod ir_worker;
pub mod ir_worker_protocol;
mod isolated_ir_connection;
pub mod ranking_data;
mod ranking_data_cache;
mod response;
mod review;
pub mod review_editor;
mod shared_ranking;
mod values;

pub use data::{
    IrChartData, IrCourseData, IrScoreData, IrScoreSync, IrTableData, IrTableFolder, IrTrophyData,
};
pub use favorite_update::{InvalidFavoriteFlag, IrFavoriteUpdate};
pub use ir_connection::IrConnection;
pub use ir_favorite_sync::{Answer, IrFavoriteSync};
pub use ir_review_sync::IrReviewSync;
pub use ir_startup::{IrStartup, IrStatus};
pub use isolated_ir_connection::IsolatedIrConnection;
pub use ranking_data::{RankingData, RankingTarget};
pub use ranking_data_cache::RankingDataCache;
pub use response::{IrError, IrResult};
pub use review::{InvalidReview, IrReview, IrReviewState};
pub use shared_ranking::SharedRanking;
pub use values::{IrAccount, IrPlayerData, IrVersionInfo};

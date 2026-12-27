//! Internet ranking (IR) value types.

mod favorite_update;
mod response;
mod values;

pub use favorite_update::{InvalidFavoriteFlag, IrFavoriteUpdate};
pub use response::{IrResponse, IrSubmissionResponse, SimpleIrResponse};
pub use values::{IrAccount, IrPlayerData, IrVersionInfo};

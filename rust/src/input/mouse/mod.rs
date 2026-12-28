//! マウス座標とマウススクラッチ

pub mod coordinates;
mod motion_queue;
mod scratch_geometry;
mod scratch_input;
mod scratch_position;

pub use motion_queue::{Batch, MouseMotionQueue};
pub use scratch_geometry::{MouseScratchGeometry, WindowGeometry};
pub use scratch_input::MouseScratch;
pub use scratch_position::MouseScratchPosition;

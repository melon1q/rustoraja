//! コントローラー入力

mod analog_scratch;
pub mod bm_keys;
mod controller_backend;
mod controller_event_queue;
mod device_assignment;

pub use analog_scratch::{AnalogScratch, AnalogScratchAlgorithm, compute_analog_diff};
pub use controller_backend::ControllerBackend;
pub use controller_event_queue::{ControllerEventQueue, Edge, Poll};
pub use device_assignment::assign_devices;

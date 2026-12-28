//! BGA

mod bg_image_processor;
pub mod bga_processor;

pub use bg_image_processor::BgImageProcessor;
pub use bga_processor::{BgaFrame, BgaProcessor, Movie, MovieLoader};

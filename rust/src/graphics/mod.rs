//! 画像と色。描画の方法には依らない(libGDX の `Color`、`Rectangle`、`Pixmap`、`Texture`、`TextureRegion` の役割)

mod color;
mod pixmap;
mod rectangle;
mod texture;

pub use color::Color;
pub use pixmap::Pixmap;
pub use rectangle::Rectangle;
pub use texture::{Texture, TextureRegion};

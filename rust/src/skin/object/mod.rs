//! スキンの部品

mod canvas;
mod float_formatter;
mod number_images;
mod skin_float;
mod skin_graph;
mod skin_image;
mod skin_number;
mod skin_object;
mod skin_slider;
mod skin_source;
mod stretch_type;

/// [`Placement`] を持つ部品の、位置の取り出し方
macro_rules! placed {
    () => {
        fn placement(&self) -> &$crate::skin::object::Placement {
            &self.placement
        }

        fn placement_mut(&mut self) -> &mut $crate::skin::object::Placement {
            &mut self.placement
        }
    };
}
pub(crate) use placed;

pub use canvas::{Blend, Canvas, Outline, Paint, Rotation};
pub use float_formatter::FloatFormatter;
pub use number_images::Align;
pub use skin_float::SkinFloat;
pub use skin_graph::SkinGraph;
pub use skin_image::SkinImage;
pub use skin_number::SkinNumber;
pub use skin_object::{
    Click, ClickType, Conditions, Destination, DestinationEntry, Placement, SkinObject, SkinOffset,
    nudged, offset_center,
};
pub use skin_slider::{Direction, SkinSlider};
pub use skin_source::{Animation, Digits, Frame, Reference, SkinSource, SourceMovie};
pub use stretch_type::StretchType;

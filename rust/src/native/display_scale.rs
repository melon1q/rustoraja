//! Draws in the pixels of the screen on Windows. Without this, Windows would enlarge a smaller
//! picture on a scaled desktop, which blurs it.
//!
//! The size of the game is in pixels, as in Java. What has to stay readable, which is the
//! launcher and the panels over the game, is enlarged by [`display_scale`].

use sdl2::VideoSubsystem;

/// SDL reads this when it opens the video.
pub fn use_pixels() {
    sdl2::hint::set("SDL_WINDOWS_DPI_AWARENESS", "permonitorv2");
}

/// The scale the user chose for a display. Other systems scale the windows on their own.
pub fn display_scale(video: &VideoSubsystem, display: i32) -> f32 {
    if !cfg!(windows) || video.current_video_driver() != "windows" {
        return 1.0;
    }
    let dpi = video.display_dpi(display);
    dpi.map_or(1.0, |(_, horizontal, _)| (horizontal / 96.0).max(1.0))
}

/// The largest scale up to `scale` at which `size` fits into `room`, but at least 1
pub fn fitting_scale(scale: f32, size: (u32, u32), room: (u32, u32)) -> f32 {
    let fits = |size: u32, room: u32| room as f32 / size as f32;
    let largest = fits(size.0, room.0).min(fits(size.1, room.1));
    scale.min(largest).max(1.0)
}

pub fn scaled((width, height): (u32, u32), scale: f32) -> (u32, u32) {
    let scaled = |length: u32| (length as f32 * scale).round().max(1.0) as u32;
    (scaled(width), scaled(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_grow_with_the_scale_only_while_they_fit() {
        let size = (1000, 600);
        assert_eq!(fitting_scale(1.5, size, (3840, 2160)), 1.5);
        assert_eq!(fitting_scale(2.0, size, (1920, 900)), 1.5);
        assert_eq!(fitting_scale(1.5, size, (800, 500)), 1.0);
        assert_eq!(scaled(size, 1.25), (1250, 750));
    }
}

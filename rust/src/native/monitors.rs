use beatoraja::launcher::Monitor;
use sdl2::VideoSubsystem;

/// The connected monitors in SDL's order, where the first one is the primary.
pub fn list(video: &VideoSubsystem) -> Vec<Monitor> {
    (0..video.num_video_displays().unwrap_or(0))
        .filter_map(|index| {
            let bounds = video.display_bounds(index).ok()?;
            let modes = 0..video.num_display_modes(index).unwrap_or(0);
            let mut modes: Vec<_> = modes
                .filter_map(|mode| video.display_mode(index, mode).ok())
                .map(|mode| (mode.w, mode.h))
                .collect();
            modes.dedup();
            Some(Monitor {
                name: video.display_name(index).unwrap_or_default(),
                x: bounds.x(),
                y: bounds.y(),
                width: bounds.width() as i32,
                height: bounds.height() as i32,
                is_primary: index == 0,
                modes,
            })
        })
        .collect()
}

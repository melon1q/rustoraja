//! Maps logical client coordinates to skin coordinates with legacy integer rounding.

pub fn skin_x(x: i32, skin_width: i32, window_width: i32) -> i32 {
    scale(x, skin_width, window_width).unwrap_or(0)
}

/// The skin's Y axis points up, the window's points down.
pub fn skin_y(y: i32, skin_height: i32, window_height: i32) -> i32 {
    scale(y, skin_height, window_height).map_or(0, |scaled| skin_height.wrapping_sub(scaled))
}

fn scale(value: i32, skin: i32, window: i32) -> Option<i32> {
    (window > 0).then(|| (i64::from(value) * i64::from(skin) / i64::from(window)) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `MouseCoordinates` checks of `WindowDiagnosticsTest.java`.
    #[test]
    fn maps_edges_and_degenerate_windows() {
        for (width, height) in [(1280, 720), (1920, 1080), (640, 480)] {
            assert_eq!((skin_x(0, 1280, width), skin_y(0, 720, height)), (0, 720));
            assert_eq!(
                (
                    skin_x(width / 2, 1280, width),
                    skin_y(height / 2, 720, height)
                ),
                (640, 360)
            );
            assert_eq!(
                (skin_x(width, 1280, width), skin_y(height, 720, height)),
                (1280, 0)
            );
        }
        assert_eq!((skin_x(20, 1280, 0), skin_y(20, 720, 0)), (0, 0));
        assert_eq!(
            skin_x(100_000, 100_000, 100_000),
            100_000,
            "multiplication overflow"
        );
    }
}

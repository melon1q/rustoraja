use std::sync::{Mutex, MutexGuard, PoisonError};

/// Everything that defines the coordinate system of a cursor sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowGeometry {
    pub handle: i64,
    pub fullscreen_monitor: i64,
    pub width: i32,
    pub height: i32,
    pub buffer_width: i32,
    pub buffer_height: i32,
    pub window_x: i32,
    pub window_y: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub focused: bool,
    pub iconified: bool,
}

impl WindowGeometry {
    fn is_active(&self) -> bool {
        self.focused
            && !self.iconified
            && self.width > 0
            && self.height > 0
            && self.buffer_width > 0
            && self.buffer_height > 0
    }
}

/// Detects coordinate-system boundaries without allocating per sample or changing movement units.
#[derive(Debug, Default)]
pub struct MouseScratchGeometry(Mutex<Option<WindowGeometry>>);

impl MouseScratchGeometry {
    pub fn invalidate(&self) {
        *self.lock() = None;
    }

    /// Records `geometry` and returns whether the window is active and unchanged since the
    /// previous sample.
    pub fn sample(&self, geometry: WindowGeometry) -> bool {
        // Equal geometries have the same activity, so checking the new one covers both.
        self.lock().replace(geometry) == Some(geometry) && geometry.is_active()
    }

    fn lock(&self) -> MutexGuard<'_, Option<WindowGeometry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Port of `MouseScratchGeometryTest.java`, without its `MouseScratchDiagnostics` part.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::mouse::{Batch, MouseMotionQueue};

    const BASE: WindowGeometry = WindowGeometry {
        handle: 1,
        fullscreen_monitor: 0,
        width: 640,
        height: 480,
        buffer_width: 1280,
        buffer_height: 960,
        window_x: 20,
        window_y: 40,
        scale_x: 2.0,
        scale_y: 2.0,
        focused: true,
        iconified: false,
    };
    const RESIZED: WindowGeometry = WindowGeometry {
        width: 800,
        height: 600,
        buffer_width: 1600,
        buffer_height: 1200,
        ..BASE
    };

    #[track_caller]
    fn assert_primes_once(geometry: &MouseScratchGeometry, sample: WindowGeometry) {
        assert!(
            !geometry.sample(sample),
            "suppress the boundary: {sample:?}"
        );
        assert!(geometry.sample(sample), "accept stable samples: {sample:?}");
    }

    #[test]
    fn every_geometry_change_is_one_boundary() {
        for change in [
            RESIZED,
            WindowGeometry {
                buffer_width: 640,
                buffer_height: 480,
                ..BASE
            },
            WindowGeometry {
                window_x: -1900,
                ..BASE
            },
            WindowGeometry {
                window_y: 50,
                ..BASE
            },
            WindowGeometry {
                scale_x: 1.25,
                ..BASE
            },
            WindowGeometry {
                scale_y: 1.5,
                ..BASE
            },
            WindowGeometry {
                fullscreen_monitor: 7,
                ..BASE
            },
            WindowGeometry { handle: 2, ..BASE },
        ] {
            let geometry = MouseScratchGeometry::default();
            assert_primes_once(&geometry, BASE);
            assert_primes_once(&geometry, change);
            assert_primes_once(&geometry, BASE);
            geometry.invalidate();
            geometry.invalidate();
            assert_primes_once(&geometry, BASE);
        }
    }

    #[test]
    fn inactive_windows_are_never_accepted() {
        for inactive in [
            WindowGeometry {
                focused: false,
                ..BASE
            },
            WindowGeometry {
                iconified: true,
                ..BASE
            },
            WindowGeometry {
                width: 0,
                height: 0,
                buffer_width: 0,
                buffer_height: 0,
                ..BASE
            },
        ] {
            let geometry = MouseScratchGeometry::default();
            assert_primes_once(&geometry, BASE);
            assert!(!geometry.sample(inactive) && !geometry.sample(inactive));
            assert_primes_once(&geometry, BASE);
        }
    }

    #[test]
    fn boundaries_keep_pending_movement() {
        let geometry = MouseScratchGeometry::default();
        let queue = MouseMotionQueue::new();
        let mut batch = Batch::new();
        let add = |sample, x, y| {
            if geometry.sample(sample) {
                queue.add(x, y);
            }
        };
        add(BASE, 1, 1);
        add(BASE, 12, -4);
        queue.drain(&mut batch);
        assert_eq!((batch.dx(), batch.dy()), (&[12][..], &[-4][..]));
        queue.add(6, 2);
        add(RESIZED, -80, -60); // Old cursor center minus the new center.
        assert!(
            queue.is_current(&batch),
            "boundaries don't invalidate drained movement"
        );
        add(RESIZED, -12, 3);
        queue.drain(&mut batch);
        assert_eq!((batch.dx(), batch.dy()), (&[6, -12][..], &[2, 3][..]));
    }
}

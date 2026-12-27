/// Endpoint sampling only: keeps legacy centered deltas and avoids unsupported uncaptured Wayland
/// warps.
#[derive(Debug, Default)]
pub struct MouseScratchPosition {
    /// The last sample: whether it was centered, and its coordinates.
    previous: Option<(bool, i32, i32)>,
    dx: i32,
    dy: i32,
    delivered: bool,
    recenter: bool,
}

impl MouseScratchPosition {
    pub fn sample(
        &mut self,
        centered: bool,
        deliver: bool,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) {
        let origin = match self.previous {
            Some((mode, _, _)) if mode != centered => None,
            _ if centered => Some((width / 2, height / 2)),
            Some((_, x, y)) => Some((x, y)),
            None => None,
        };
        let delta = origin
            .filter(|_| deliver)
            .map(|(ox, oy)| (x.wrapping_sub(ox), y.wrapping_sub(oy)));
        self.delivered = delta.is_some();
        (self.dx, self.dy) = delta.unwrap_or_default();
        self.recenter = centered;
        self.previous = Some((centered, x, y));
    }

    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    pub fn dx(&self) -> i32 {
        self.dx
    }

    pub fn dy(&self) -> i32 {
        self.dy
    }

    pub fn delivered(&self) -> bool {
        self.delivered
    }

    pub fn recenter(&self) -> bool {
        self.recenter
    }
}

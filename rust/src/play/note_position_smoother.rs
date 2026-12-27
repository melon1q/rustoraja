const STABLE_INTERVALS: usize = 8;
const MAX_INTERVAL_ERROR: f64 = 0.15;
const MAX_AVERAGE_ERROR: f64 = 0.03;

/// A bounded phase correction for note geometry, never a gameplay clock.
#[derive(Debug, Default)]
pub struct NotePositionSmoother {
    previous_time: i64,
    clock_origin: i64,
    frame_period: f64,
    offset: f64,
    intervals: [i64; STABLE_INTERVALS],
    /// Zero while the capped mode is not in use.
    capped_fps: i32,
    capped_origin: i64,
    previous_frame_time: i64,
    interval_count: usize,
    interval_index: usize,
    interval_sum: i64,
}

impl NotePositionSmoother {
    pub const MAX_OFFSET_MICROS: i64 = 2_000;

    pub fn reset(&mut self) {
        self.capped_fps = 0;
        self.clear_intervals();
    }

    /// The offset in microseconds for a display that refreshes at `refresh_rate`.
    pub fn sample(&mut self, chart_time: i64, origin: i64, refresh_rate: i32) -> i64 {
        if self.capped_fps != 0 {
            self.reset();
        }
        if refresh_rate <= 0 {
            self.reset();
            return 0;
        }
        self.sample_phase(chart_time, origin, 1_000_000.0 / f64::from(refresh_rate))
    }

    /// The offset in microseconds for a frame rate cap. Stays 0 until the draw cadence is stable.
    pub fn sample_capped(
        &mut self,
        chart_time: i64,
        origin: i64,
        fps: i32,
        frame_time: i64,
    ) -> i64 {
        if fps <= 0 {
            self.reset();
            return 0;
        }
        if fps != self.capped_fps || origin != self.capped_origin {
            self.clear_intervals();
            self.capped_fps = fps;
            self.capped_origin = origin;
            self.previous_frame_time = frame_time;
            return 0;
        }
        let period = 1_000_000.0 / f64::from(fps);
        let interval = frame_time.wrapping_sub(self.previous_frame_time);
        // Several draws can share a render timestamp; only count distinct frames.
        if interval == 0 {
            return round_half_up(self.offset);
        }
        self.previous_frame_time = frame_time;
        if (interval as f64 - period).abs() > period * MAX_INTERVAL_ERROR {
            self.clear_intervals();
            return 0;
        }
        if self.interval_count == STABLE_INTERVALS {
            self.interval_sum -= self.intervals[self.interval_index];
        } else {
            self.interval_count += 1;
        }
        self.intervals[self.interval_index] = interval;
        self.interval_sum += interval;
        self.interval_index = (self.interval_index + 1) % STABLE_INTERVALS;
        let expected_sum = period * STABLE_INTERVALS as f64;
        if self.interval_count < STABLE_INTERVALS
            || (self.interval_sum as f64 - expected_sum).abs() > expected_sum * MAX_AVERAGE_ERROR
        {
            self.reset_phase();
            return 0;
        }
        if chart_time == self.previous_time {
            self.reset_phase(); // A stale skin prepare is not a fresh position sample.
        }
        self.sample_phase(chart_time, origin, period)
    }

    fn clear_intervals(&mut self) {
        self.interval_count = 0;
        self.interval_index = 0;
        self.interval_sum = 0;
        self.reset_phase();
    }

    fn reset_phase(&mut self) {
        self.frame_period = 0.0;
        self.offset = 0.0;
    }

    fn sample_phase(&mut self, chart_time: i64, origin: i64, period: f64) -> i64 {
        let same_clock = period == self.frame_period && origin == self.clock_origin;
        if chart_time == self.previous_time && same_clock {
            return round_half_up(self.offset);
        }
        let delta = chart_time.wrapping_sub(self.previous_time) as f64;
        self.previous_time = chart_time;
        if !same_clock || delta < period * 0.5 || delta > period * 1.5 {
            self.frame_period = period;
            self.clock_origin = origin;
            self.offset = 0.0;
            return 0;
        }
        let limit = (Self::MAX_OFFSET_MICROS as f64).min(period * 0.25);
        self.offset = (self.offset * 0.9 + period - delta).clamp(-limit, limit);
        round_half_up(self.offset)
    }

    /// How far to move a note that lies between two scroll timelines, in pixels.
    pub fn position_offset(
        time: i64,
        offset: i64,
        scroll_start: i64,
        scroll_end: i64,
        section_pixels: f64,
    ) -> f64 {
        if offset == 0 || time <= scroll_start || time >= scroll_end {
            return 0.0;
        }
        // Fade the correction out at either edge; never extrapolate through a STOP or tempo/scroll
        // change.
        let until_edge = time
            .wrapping_sub(scroll_start)
            .min(scroll_end.wrapping_sub(time));
        let limit = until_edge / 2;
        let shift = offset.min(limit).max(-limit);
        -section_pixels * shift as f64 / scroll_end.wrapping_sub(scroll_start) as f64
    }
}

/// `Math.round`: ties go towards positive infinity, unlike [`f64::round`].
fn round_half_up(value: f64) -> i64 {
    let floor = value.floor();
    (if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }) as i64
}

/// Port of `NotePositionSmootherTest.java`, without its `Config` part.
#[cfg(test)]
mod tests {
    use super::*;

    const MAX: i64 = NotePositionSmoother::MAX_OFFSET_MICROS;

    fn jittered_delta(i: i32) -> i64 {
        if i % 2 == 0 { 15_000 } else { 18_333 }
    }

    #[test]
    fn rounds_like_java() {
        for (value, expected) in [
            (0.5, 1),
            (-0.5, 0),
            (-1.5, -1),
            (2.5, 3),
            (0.499_999_999_999_999_94, 0),
            (-1e-20, 0),
        ] {
            assert_eq!(round_half_up(value), expected, "{value}");
        }
    }

    #[test]
    fn reduces_vsync_jitter() {
        let mut smoother = NotePositionSmoother::default();
        let mut time = 100_000;
        let mut previous_draw_time = time;
        let (mut raw_error, mut draw_error) = (0, 0);
        assert_eq!(smoother.sample(time, 0, 60), 0);
        for i in 0..100 {
            let delta = jittered_delta(i);
            time += delta;
            let offset = smoother.sample(time, 0, 60);
            assert!(offset.abs() <= MAX, "offset exceeded cap");
            let draw_time = time + offset;
            assert!(
                draw_time > previous_draw_time,
                "corrected time moved backwards"
            );
            raw_error += (delta - 16_667).abs();
            draw_error += (draw_time - previous_draw_time - 16_667).abs();
            previous_draw_time = draw_time;
        }
        assert!(draw_error < raw_error / 4);

        for (time, expected) in [(10_000, MAX), (24_000, -MAX)] {
            smoother.reset();
            smoother.sample(0, 0, 60);
            assert_eq!(smoother.sample(time, 0, 60), expected);
        }
    }

    #[test]
    fn capped_cadence() {
        let mut smoother = NotePositionSmoother::default();
        let mut time = 100_000;
        let mut draw_time = time;
        let (mut raw_error, mut draw_error) = (0, 0);
        smoother.sample_capped(time, 0, 60, time);
        for i in 0..48 {
            let delta = jittered_delta(i);
            time += delta;
            let offset = smoother.sample_capped(time, 0, 60, time);
            assert_eq!(
                smoother.sample_capped(time, 0, 60, time),
                offset,
                "duplicate draw"
            );
            assert!(offset.abs() <= MAX);
            if i < 8 {
                assert_eq!(offset, 0, "no correction before the cadence is stable");
            } else {
                raw_error += (delta - 16_667).abs();
                draw_error += (time + offset - draw_time - 16_667).abs();
            }
            draw_time = time + offset;
        }
        assert!(draw_error < raw_error / 4);
        time += 33_333;
        assert_eq!(
            smoother.sample_capped(time, 0, 60, time),
            0,
            "dropped frame"
        );
        time += 15_000;
        assert_eq!(
            smoother.sample_capped(time, 0, 60, time),
            0,
            "restarted warmup"
        );
        assert_eq!(smoother.sample_capped(time, 0, 0, time), 0, "unlimited FPS");

        for interval in [11_111, 8_800] {
            // Hold the chart clock near target to prove the gate checks the actual draw cadence.
            smoother.reset();
            for i in 0..24 {
                assert_eq!(smoother.sample_capped(i * 8_333, 0, 120, i * interval), 0);
            }
        }
        assert_eq!(smoother.sample_capped(210_000, 1, 120, 215_000), 0, "seek");
        assert_eq!(
            smoother.sample_capped(225_000, 1, 60, 230_000),
            0,
            "cap change"
        );
        assert_eq!(smoother.sample(230_000, 1, 60), 0, "switch to VSync");
        assert!(
            smoother.sample(245_000, 1, 60) > 0,
            "VSync corrects immediately"
        );
    }

    #[test]
    fn discontinuities_reset_the_correction() {
        let mut smoother = NotePositionSmoother::default();
        smoother.sample(0, 0, 60);
        assert!(smoother.sample(15_000, 0, 60) > 0);
        assert_eq!(smoother.sample(55_000, 0, 60), 0, "missed frame");
        assert_eq!(smoother.sample(70_000, 1, 60), 0, "clock origin changed");
        assert_eq!(smoother.sample(40_000, 1, 60), 0, "backward seek");
        assert_eq!(smoother.sample(55_000, 1, 120), 0, "display rate changed");
        let resumed = smoother.sample(62_500, 1, 120);
        assert!(resumed > 0);
        assert_eq!(
            smoother.sample(62_500, 1, 120),
            resumed,
            "same prepared time"
        );
        assert_eq!(smoother.sample(70_000, 1, 0), 0, "unknown display rate");
        assert_eq!(
            smoother.sample(77_500, 1, 120),
            0,
            "after unknown display rate"
        );
        smoother.reset();
        assert_eq!(smoother.sample(85_000, 1, 120), 0, "after reset");
    }

    #[test]
    fn geometry() {
        for (time, offset, pixels, expected) in [
            (50_000, 2_000, 400.0, -8.0),
            (50_000, -2_000, -400.0, -8.0),
            (50_000, 0, 400.0, 0.0),
            (8_000, 2_000, 400.0, 0.0),
            (110_000, -2_000, 400.0, 0.0),
            (109_000, 2_000, 400.0, -2.0),
        ] {
            let moved =
                NotePositionSmoother::position_offset(time, offset, 10_000, 110_000, pixels);
            assert_eq!(moved, expected, "time {time}, offset {offset}");
        }
    }
}

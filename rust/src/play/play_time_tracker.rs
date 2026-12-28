/// Measures real elapsed microseconds, independently of the speed-adjusted chart timer.
#[derive(Debug, Clone, Default)]
pub struct PlayTimeTracker {
    started_at: Option<i64>,
    previous_time: i64,
    previous_chart_time: i64,
    chart_end: i64,
    elapsed: Option<i64>,
}

impl PlayTimeTracker {
    pub fn start(&mut self, now: i64, chart_time: i64, chart_end: i64) {
        *self = Self {
            started_at: Some(now),
            previous_time: now,
            previous_chart_time: chart_time,
            chart_end,
            elapsed: (chart_time >= chart_end).then_some(0),
        };
    }

    pub fn update(&mut self, now: i64, chart_time: i64) {
        let Some(started_at) = self.started_at.filter(|_| self.elapsed.is_none()) else {
            return;
        };
        if chart_time >= self.chart_end {
            // Interpolate a frame crossing the final note; do not charge its margin portion.
            let chart_span = chart_time - self.previous_chart_time;
            let fraction = if chart_span > 0 {
                (self.chart_end - self.previous_chart_time) as f64 / chart_span as f64
            } else {
                0.0
            };
            let since = (now - self.previous_time) as f64 * fraction.clamp(0.0, 1.0);
            let ended_at = self.previous_time + since as i64;
            self.elapsed = Some((ended_at - started_at).max(0));
        }
        self.previous_time = now;
        self.previous_chart_time = chart_time;
    }

    pub fn stop(&mut self, now: i64, chart_time: i64) {
        self.update(now, chart_time);
        if let Some(started_at) = self.started_at {
            self.elapsed.get_or_insert((now - started_at).max(0));
        }
    }

    /// Milliseconds; `None` means playback has not started.
    pub fn playtime(&self) -> Option<i64> {
        let started_at = self.started_at?;
        let running = (self.previous_time - started_at).max(0);
        Some(self.elapsed.unwrap_or(running) / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_ends_at_the_last_note() {
        let mut tracker = PlayTimeTracker::default();
        assert_eq!(tracker.playtime(), None);
        tracker.start(1_000_000, 0, 5_000_000);
        tracker.update(3_000_000, 2_000_000);
        assert_eq!(tracker.playtime(), Some(2000));
        // At half the speed the chart needs twice the real time.
        tracker.update(11_000_000, 6_000_000);
        assert_eq!(tracker.playtime(), Some(8000));
        tracker.stop(20_000_000, 9_000_000);
        assert_eq!(tracker.playtime(), Some(8000));
    }

    #[test]
    fn a_stopped_play_counts_until_then() {
        let mut tracker = PlayTimeTracker::default();
        tracker.stop(5, 5);
        assert_eq!(tracker.playtime(), None);
        tracker.start(0, 0, 5_000_000);
        tracker.stop(1_500_000, 1_500_000);
        tracker.update(9_000_000, 9_000_000);
        assert_eq!(tracker.playtime(), Some(1500));
    }
}

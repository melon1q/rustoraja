use super::{KeyPressLog, LogLane};

const MICRO: f64 = 1_000_000.0;

/// 密度の種類 / Kind of density
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DensityKind {
    /// 押すたびに1を足し、時定数で指数的に減る / adds 1 per press and decays exponentially
    Instant,
    /// 2段の減衰。押した瞬間に跳ね上がり、なだらかに下がる / two-stage decay that jumps on a press and eases down
    Smooth,
    /// 押下の間隔に1回分を均等に割り振り、遅らせてから減衰させる / spreads each press over its interval, delayed, then decays
    Corrected,
}

/// 対象のレーン / The lanes a computation covers
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneSelection {
    /// 1P/2P 側 / lane side
    pub side: i32,
    /// スキンオフセット。負なら同じ側の全レーンの合計 / skin offset, or negative for all lanes on the side
    pub offset: i32,
}

impl LaneSelection {
    fn contains(self, lane: LogLane) -> bool {
        lane.player == self.side && (self.offset < 0 || lane.offset == self.offset)
    }

    fn members(self, log: &KeyPressLog) -> impl Iterator<Item = bool> {
        (0..log.lane_count())
            .map(move |lane| log.lane(lane).is_some_and(|lane| self.contains(lane)))
    }
}

/// 登録した密度。登録した [`KeyDensityRegistry`] でのみ使える / A registered density, valid in its own registry
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DensityId(usize);

/// 登録した推移 / A registered trend
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrendId(usize);

/// 登録した連打分布 / A registered distribution
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RendaId(usize);

/// 打鍵ログから打鍵密度・密度の推移・連打分布を計算する。スキンが読み込み時に必要な計算を登録し、
/// 描画スレッドが1フレームに1回 [`KeyDensityRegistry::update`] で進める。計算は押下の時刻と経過時間だけで
/// 決まり、フレームレートやフレームの区切り方に左右されない。
///
/// Computes key press density, its trend and the press interval distribution from the key press log.
/// Skins register the computations they need while loading, and the render thread advances them once
/// per frame with [`KeyDensityRegistry::update`]. The results depend only on press times and elapsed
/// time, not on the frame rate or on where frames fall.
#[derive(Debug, Default)]
pub struct KeyDensityRegistry {
    densities: Vec<Density>,
    trends: Vec<Trend>,
    rendas: Vec<Renda>,
    tracked_epoch: Option<u64>,
    /// 次に取り込む押下の通し番号 / Number of the next press to take in
    cursor: u64,
    last_time: Option<i64>,
}

impl KeyDensityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 密度の計算を登録する。 Registers a density.
    ///
    /// - `tau_micro`: 減衰の時定数(us) / decay time constant (us)
    /// - `delay_micro`: [`DensityKind::Corrected`] の遅れ幅(us) / its delay (us)
    pub fn add_density(
        &mut self,
        kind: DensityKind,
        lanes: LaneSelection,
        tau_micro: i64,
        delay_micro: i64,
    ) -> DensityId {
        self.densities.push(Density::new(
            kind,
            lanes,
            tau_micro.max(1),
            delay_micro.max(1),
        ));
        DensityId(self.densities.len() - 1)
    }

    /// 密度の推移を登録する。一定間隔で密度を記録する。
    /// Registers a trend: the density recorded at a fixed interval.
    ///
    /// - `samples`: 記録する数 / number of samples kept
    /// - `interval_micro`: 記録の間隔(us) / sampling interval (us)
    pub fn add_trend(&mut self, source: DensityId, samples: usize, interval_micro: i64) -> TrendId {
        self.trends
            .push(Trend::new(source, samples.max(1), interval_micro.max(1)));
        TrendId(self.trends.len() - 1)
    }

    /// 連打分布を登録する。押下間隔を1秒あたりの連打数に直して区分ごとに数える。
    /// Registers a press interval distribution: intervals converted to presses per second, counted per bin.
    ///
    /// - `min`, `max`: 最小・最大の連打数(1秒あたり) / lowest and highest presses per second
    /// - `fineness`: 1打/秒あたりの区分数 / bins per press per second
    pub fn add_renda(
        &mut self,
        lanes: LaneSelection,
        min: i32,
        max: i32,
        fineness: i32,
    ) -> RendaId {
        self.rendas
            .push(Renda::new(lanes, min, max.max(min + 1), fineness.max(1)));
        RendaId(self.rendas.len() - 1)
    }

    pub fn density(&self, id: DensityId) -> &Density {
        &self.densities[id.0]
    }

    pub fn trend(&self, id: TrendId) -> &Trend {
        &self.trends[id.0]
    }

    pub fn renda(&self, id: RendaId) -> &Renda {
        &self.rendas[id.0]
    }

    /// 新しい押下を取り込み、現在時刻まで計算を進める。描画スレッドで、打鍵ログを取り込んだ後に呼ぶ。
    ///
    /// Takes in new presses and advances every computation to now. Call it on the render thread after
    /// the key press log has been drained.
    ///
    /// `now_micro` はスキンのタイマーと同じ基準の現在時刻(us) / is now on the skin timers' clock (us)
    pub fn update(&mut self, log: &KeyPressLog, now_micro: i64) {
        if self.tracked_epoch != Some(log.epoch()) {
            self.tracked_epoch = Some(log.epoch());
            // 記録が空になってからの押下はすべて新しい世代のもの / every press since the clear belongs to the new epoch
            self.cursor = 0;
            self.densities.iter_mut().for_each(|d| d.configure(log));
            self.trends.iter_mut().for_each(Trend::reset);
            self.rendas.iter_mut().for_each(|r| r.configure(log));
        }
        // 時刻は戻さない(取り込みが遅れた押下は直前の時刻に寄せる) / time never goes back
        let total = log.total_press_count();
        let oldest = total.saturating_sub(KeyPressLog::HISTORY as u64);
        for seq in self.cursor.max(oldest)..total {
            let Some((lane, time)) = log.history(seq) else {
                continue;
            };
            let time = self.last_time.map_or(time, |last| last.max(time));
            self.sample_trends(time);
            self.densities.iter_mut().for_each(|d| d.press(lane, time));
            self.rendas.iter_mut().for_each(|r| r.press(lane, time));
            self.last_time = Some(time);
        }
        self.cursor = total;
        let time = self.last_time.map_or(now_micro, |last| last.max(now_micro));
        self.sample_trends(time);
        self.densities.iter_mut().for_each(|d| d.advance(time));
        self.last_time = Some(time);
    }

    fn sample_trends(&mut self, time: i64) {
        for trend in &mut self.trends {
            trend.sample_until(&mut self.densities[trend.source.0], time);
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DensityLane {
    member: bool,
    /// Instant / Smooth の値 / the value of Instant and Smooth
    value: f64,
    /// Smooth の1段目 / the first stage of Smooth
    drive: f64,
    /// `value` と `drive` の時刻 / the time of `value` and `drive`
    state_time: Option<i64>,
    previous_press: Option<i64>,
}

impl DensityLane {
    fn instant_at(&self, time: i64, tau: f64) -> f64 {
        self.state_time.map_or(0.0, |state_time| {
            self.value * (-((time - state_time).max(0) as f64) / MICRO / tau).exp()
        })
    }

    /// v' = (d - v) / τ, d' = -d / τ を解析的に進める / advances v' = (d - v) / τ, d' = -d / τ exactly
    fn smooth_to(&mut self, time: i64, tau: f64) {
        if let Some(state_time) = self.state_time {
            if time <= state_time {
                return;
            }
            let x = (time - state_time) as f64 / MICRO / tau;
            let e = (-x).exp();
            self.value = (self.value + self.drive * x) * e;
            self.drive *= e;
        }
        self.state_time = Some(time);
    }
}

/// 押下1回分を均等に割り振った区間(秒) / One press spread evenly over a time span (seconds)
#[derive(Debug, Clone, Copy)]
struct Segment {
    start: f64,
    end: f64,
    rate: f64,
}

/// Corrected のフィルタ。全レーンの押下を1つにまとめる / The filter of Corrected, over the presses of all lanes
#[derive(Debug, Clone, Default)]
struct Filter {
    value: f64,
    time: Option<i64>,
    /// まだ入りきっていない区間 / the segments not fully in yet
    segments: Vec<Segment>,
}

impl Filter {
    /// 一様な入力の区間を畳み込んで、指数フィルタを進める / advances the exponential filter over the uniform input segments
    fn advance(&mut self, time: i64, tau: f64) {
        let Some(filtered_time) = self.time else {
            self.time = Some(time);
            return;
        };
        if time <= filtered_time {
            return;
        }
        let from = filtered_time as f64 / MICRO;
        let to = time as f64 / MICRO;
        let mut value = self.value * (-(to - from) / tau).exp();
        for segment in self.segments.iter().rev() {
            let x = segment.start.max(from);
            let y = segment.end.min(to);
            if y > x {
                let kept = (-(to - y) / tau).exp() - (-(to - x) / tau).exp();
                value += segment.rate * tau * kept;
            }
        }
        self.segments.retain(|segment| segment.end > to);
        self.value = value;
        self.time = Some(time);
    }
}

/// 打鍵密度 / Key press density
#[derive(Debug, Clone)]
pub struct Density {
    kind: DensityKind,
    selection: LaneSelection,
    /// 秒 / seconds
    tau: f64,
    delay: f64,
    lanes: Vec<DensityLane>,
    filter: Filter,
    current: f64,
    peak: f64,
    /// 最新とその前の押下の直後の値 / right after the latest press and the one before
    after_press: [Option<f64>; 2],
}

impl Density {
    fn new(kind: DensityKind, selection: LaneSelection, tau_micro: i64, delay_micro: i64) -> Self {
        Self {
            kind,
            selection,
            tau: tau_micro as f64 / MICRO,
            delay: delay_micro as f64 / MICRO,
            lanes: Vec::new(),
            filter: Filter::default(),
            current: 0.0,
            peak: 0.0,
            after_press: [None; 2],
        }
    }

    fn configure(&mut self, log: &KeyPressLog) {
        self.lanes = self
            .selection
            .members(log)
            .map(|member| DensityLane {
                member,
                ..Default::default()
            })
            .collect();
        self.filter = Filter::default();
        self.current = 0.0;
        self.peak = 0.0;
        self.after_press = [None; 2];
    }

    fn press(&mut self, lane: usize, time: i64) {
        let tau = self.tau;
        let Some(lane) = self.lanes.get_mut(lane).filter(|lane| lane.member) else {
            return;
        };
        match self.kind {
            DensityKind::Instant => {
                lane.value = lane.instant_at(time, tau) + 1.0;
                lane.state_time = Some(time);
            }
            DensityKind::Smooth => {
                lane.smooth_to(time, tau);
                lane.drive += 1.0;
                lane.value = lane.value.max(lane.drive);
            }
            DensityKind::Corrected => {
                self.filter.advance(time, tau);
                if let Some(previous) = lane.previous_press {
                    let gap = (time - previous) as f64 / MICRO;
                    let length = gap.max(1e-6).min(self.delay);
                    let end = time as f64 / MICRO + self.delay;
                    self.filter.segments.push(Segment {
                        start: end - length,
                        end,
                        rate: 1.0 / length,
                    });
                }
                lane.previous_press = Some(time);
            }
        }
        self.advance(time);
        self.after_press = [Some(self.current), self.after_press[0]];
    }

    fn advance(&mut self, time: i64) {
        let tau = self.tau;
        let members = self.lanes.iter_mut().filter(|lane| lane.member);
        self.current = match self.kind {
            // `sum()` は -0.0 から始まるので使わない
            DensityKind::Instant => members.fold(0.0, |sum, lane| sum + lane.instant_at(time, tau)),
            DensityKind::Smooth => members.fold(0.0, |sum, lane| {
                lane.smooth_to(time, tau);
                sum + lane.value
            }),
            DensityKind::Corrected => {
                self.filter.advance(time, tau);
                self.filter.value
            }
        };
        self.peak = self.peak.max(self.current);
    }

    /// 現在値 / current value
    pub fn value(&self) -> f64 {
        self.current
    }

    /// プレイ中の最大値 / largest value so far
    pub fn peak(&self) -> f64 {
        self.peak
    }

    /// 最新の押下の直後の値 / the value right after the latest press
    pub fn after_press(&self) -> Option<f64> {
        self.after_press[0]
    }

    /// 最新の1つ前の押下の直後の値 / the value right after the press before the latest
    pub fn after_previous_press(&self) -> Option<f64> {
        self.after_press[1]
    }
}

/// 密度の推移 / Trend of a density
#[derive(Debug, Clone)]
pub struct Trend {
    source: DensityId,
    interval: i64,
    samples: Vec<f64>,
    next: usize,
    sum: f64,
    max: f64,
    max_updated: bool,
    next_time: Option<i64>,
}

impl Trend {
    fn new(source: DensityId, samples: usize, interval: i64) -> Self {
        Self {
            source,
            interval,
            samples: vec![0.0; samples],
            next: 0,
            sum: 0.0,
            max: 0.0,
            max_updated: false,
            next_time: None,
        }
    }

    fn reset(&mut self) {
        *self = Self::new(self.source, self.samples.len(), self.interval);
    }

    fn sample_until(&mut self, source: &mut Density, time: i64) {
        let Some(mut next_time) = self.next_time else {
            self.next_time = Some(time + self.interval);
            return;
        };
        // 長く止まっていた時は、残せる数より古い記録を飛ばす / after a long pause, skip samples that would fall out anyway
        let skip = (time - next_time) / self.interval - self.samples.len() as i64;
        next_time += skip.max(0) * self.interval;
        while next_time <= time {
            source.advance(next_time);
            self.insert(source.value());
            next_time += self.interval;
        }
        self.next_time = Some(next_time);
    }

    fn insert(&mut self, value: f64) {
        self.sum += value - self.samples[self.next];
        self.samples[self.next] = value;
        self.next = (self.next + 1) % self.samples.len();
        self.max_updated = self.max < value;
        if self.max_updated {
            self.max = value;
        }
    }

    /// 残す記録の数 / number of samples kept
    pub fn capacity(&self) -> usize {
        self.samples.len()
    }

    /// `i` 番目の記録(1が最も古い)。範囲外は 0 / sample `i` (1 is the oldest), 0 when out of range
    pub fn sample(&self, i: usize) -> f64 {
        if (1..=self.samples.len()).contains(&i) {
            self.samples[(self.next + i - 1) % self.samples.len()]
        } else {
            0.0
        }
    }

    /// 残している記録の平均(記録前の分は0) / mean of the kept samples (0 before any)
    pub fn average(&self) -> f64 {
        self.sum / self.samples.len() as f64
    }

    /// これまでの最大 / largest sample so far
    pub fn max(&self) -> f64 {
        self.max
    }

    /// 最新の記録が最大を更新したか / whether the latest sample set a new maximum
    pub fn is_max_updated(&self) -> bool {
        self.max_updated
    }
}

/// 連打分布 / Press interval distribution
#[derive(Debug, Clone)]
pub struct Renda {
    selection: LaneSelection,
    min: f64,
    max: f64,
    fineness: f64,
    bins: Vec<u64>,
    peak: u64,
    /// レーン毎の、対象かどうかと前の押下時刻 / whether each lane counts, and its previous press
    lanes: Vec<(bool, Option<i64>)>,
}

impl Renda {
    fn new(selection: LaneSelection, min: i32, max: i32, fineness: i32) -> Self {
        Self {
            selection,
            min: min.into(),
            max: max.into(),
            fineness: fineness.into(),
            bins: vec![0; ((max - min) * fineness + 1) as usize],
            peak: 1,
            lanes: Vec::new(),
        }
    }

    fn configure(&mut self, log: &KeyPressLog) {
        let members = self.selection.members(log);
        self.lanes = members.map(|member| (member, None)).collect();
        self.bins.fill(0);
        self.peak = 1;
    }

    fn press(&mut self, lane: usize, time: i64) {
        let Some((true, previous)) = self.lanes.get_mut(lane) else {
            return;
        };
        // 最初の押下には間隔が無い / the first press has no interval
        if let Some(previous) = previous.replace(time) {
            let bin = self.bin_of(time - previous);
            self.bins[bin] += 1;
            self.peak = self.peak.max(self.bins[bin]);
        }
    }

    /// 押下間隔(us)の区分(0始まり)。ModernChic と同じ区分け / bin (0-based) of an interval, split as ModernChic does
    fn bin_of(&self, interval_micro: i64) -> usize {
        let last = self.bins.len() - 1;
        let interval = interval_micro.max(1) as f64;
        if interval < MICRO / (self.max - 0.5 / self.fineness) {
            return last;
        }
        if interval >= MICRO / (self.min + 0.5 / self.fineness) {
            return 0;
        }
        let bin = (MICRO / interval - self.min + 1.5 / self.fineness) * self.fineness;
        // 負の値は 0 に飽和する / negative values saturate to 0
        ((bin.floor() - 2.0) as usize).min(last)
    }

    /// 区分の数 / number of bins
    pub fn bin_count(&self) -> usize {
        self.bins.len()
    }

    /// `i` 番目の区分の数(1始まり)。範囲外は 0 / count of bin `i` (1-based), 0 when out of range
    pub fn bin(&self, i: usize) -> u64 {
        let bin = i.checked_sub(1).and_then(|i| self.bins.get(i));
        bin.copied().unwrap_or(0)
    }

    /// 区分の最大の数(最小1) / largest bin count (at least 1)
    pub fn peak(&self) -> u64 {
        self.peak
    }
}

/// `KeyDensityRegistryTest.java` の移植
#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::KeyPressRecorder;

    const SEC: i64 = 1_000_000;

    struct Fixture {
        registry: KeyDensityRegistry,
        log: KeyPressLog,
        recorder: KeyPressRecorder,
    }

    impl Fixture {
        fn new(lanes: i32) -> Self {
            Self::with_lanes((0..lanes).map(|offset| LogLane { player: 0, offset }))
        }

        fn with_lanes(lanes: impl IntoIterator<Item = LogLane>) -> Self {
            let mut log = KeyPressLog::new();
            log.configure(lanes);
            let recorder = log.recorder();
            let registry = KeyDensityRegistry::new();
            Self {
                registry,
                log,
                recorder,
            }
        }

        fn density(&mut self, kind: DensityKind, side: i32, offset: i32) -> DensityId {
            let lanes = LaneSelection { side, offset };
            self.registry.add_density(kind, lanes, SEC, 2 * SEC)
        }

        fn value(&self, id: DensityId) -> f64 {
            self.registry.density(id).value()
        }

        fn press(&self, lane: usize, time: i64) {
            self.recorder.record_press(lane, Some(0), time, None, 0);
        }

        fn update(&mut self, now: i64) {
            self.log.drain(0);
            self.registry.update(&self.log, now);
        }

        /// 押下列を、`frame` 間隔の更新で流す / plays presses through updates every `frame` micros
        fn play(&mut self, presses: &[(usize, i64)], until: i64, frame: i64) {
            let mut presses = presses.iter().peekable();
            for now in (0..=until).step_by(frame as usize) {
                while let Some(&(lane, time)) = presses.next_if(|press| press.1 <= now) {
                    self.press(lane, time);
                }
                self.update(now);
            }
        }
    }

    #[track_caller]
    fn assert_close(actual: f64, expected: f64, tolerance: f64) {
        let difference = (actual - expected).abs();
        assert!(
            difference <= tolerance,
            "{actual} is not close to {expected}"
        );
    }

    #[test]
    fn instant_decays_exponentially() {
        let mut f = Fixture::new(1);
        let id = f.density(DensityKind::Instant, 0, 0);
        f.play(&[(0, 0), (0, SEC / 2)], SEC, SEC / 1000);
        let after_second = 1.0 + (-0.5f64).exp();
        let d = f.registry.density(id);
        assert_close(d.value(), (-1f64).exp() + (-0.5f64).exp(), 1e-9);
        assert_close(d.peak(), after_second, 1e-9);
        assert_close(d.after_press().unwrap(), after_second, 1e-9);
        assert_close(d.after_previous_press().unwrap(), 1.0, 1e-9);
    }

    #[test]
    fn results_do_not_depend_on_frames() {
        // 2レーン、速さの変わる押下 / two lanes, presses at changing speeds
        let mut time = 10_000;
        let presses: Vec<_> = (0..120)
            .map(|i| {
                let press = (i % 2, time);
                time += [125_000, 55_000, 260_000][i / 40];
                press
            })
            .collect();
        let until = 25 * SEC;
        let results = [1_000, 4_167, 37_000].map(|frame| {
            let mut f = Fixture::new(2);
            let instant = f.density(DensityKind::Instant, 0, -1);
            let smooth = f.density(DensityKind::Smooth, 0, 0);
            let corrected = f.density(DensityKind::Corrected, 0, -1);
            let trend = f.registry.add_trend(corrected, 50, 16_666);
            f.play(&presses, until, frame);
            f.update(until);
            let peak = f.registry.density(instant).peak();
            let trend = f.registry.trend(trend);
            let values = [instant, smooth, corrected].map(|id| f.value(id));
            (values, [peak, trend.sample(50), trend.average()])
        });
        for result in &results[1..] {
            for i in 0..3 {
                assert_close(result.0[i], results[0].0[i], 1e-6);
                assert_close(result.1[i], results[0].1[i], 1e-6);
            }
        }
    }

    /// ModernChic の looseDecayer を細かい刻みで回す / runs ModernChic's looseDecayer with fine steps
    #[test]
    fn smooth_matches_the_skin() {
        let mut f = Fixture::new(1);
        let id = f.density(DensityKind::Smooth, 0, 0);
        let presses = [0, 200_000, 300_000, 350_000, 1_500_000].map(|time| (0, time));
        f.play(&presses, 3 * SEC, 1_000);
        let (mut value, mut drive) = (0f64, 0f64);
        for now in (0..=3 * SEC).step_by(10) {
            let dt = if now == 0 { 0.0 } else { 1e-5 };
            value = (1.0 - dt) * value + dt * drive;
            drive *= 1.0 - dt;
            for _ in presses.iter().filter(|press| press.1 == now) {
                drive += 1.0;
                value = value.max(drive);
            }
        }
        assert_close(f.value(id), value, 2e-3);
    }

    /// ModernChic の delayedDecayer を時間の刻みで回す(1刻み = 1ms、遅れ = 2000刻み)。
    /// Runs ModernChic's delayedDecayer in time steps (1 step = 1 ms, delay = 2000 steps).
    #[test]
    fn corrected_matches_the_skin() {
        const SIZE: usize = 2000;
        let mut f = Fixture::new(1);
        let id = f.density(DensityKind::Corrected, 0, 0);
        let presses: Vec<_> = (0..60)
            .map(|i| (0, 5_000 + i * if i < 30 { 100_000 } else { 180_000 }))
            .collect();
        let until = 12 * SEC;
        f.play(&presses, until, 1_000);

        let mut delta = [0f64; SIZE];
        let mut value = 0f64;
        let (mut step, mut start, mut pressed) = (1, 1, false);
        let mut presses = presses.iter().peekable();
        for now in (0..=until).step_by(1_000) {
            // decay を先、increment を後(スキンの1フレームの順) / decay first, then increment, as one skin frame does
            value = (1.0 - 0.001) * value + std::mem::take(&mut delta[step % SIZE]);
            if pressed && step - start > SIZE {
                delta.fill(1.0 / SIZE as f64);
                pressed = false;
            }
            step += 1;
            while presses.next_if(|press| press.1 <= now).is_some() {
                if !pressed {
                    pressed = true;
                } else if step == start {
                    delta[(start - 1) % SIZE] += 1.0;
                } else {
                    for i in start..step {
                        delta[(i - 1) % SIZE] += 1.0 / (step - start) as f64;
                    }
                }
                start = step;
            }
        }
        assert_close(f.value(id), value, 0.05 * value.max(1.0));
    }

    #[test]
    fn corrected_settles_at_a_steady_rate() {
        let mut f = Fixture::new(1);
        let id = f.density(DensityKind::Corrected, 0, 0);
        for now in (0..=15 * SEC).step_by(1_000) {
            if now % 100_000 == 0 {
                f.press(0, now);
            }
            f.update(now);
            if now == 2 * SEC - 1_000 {
                assert!(f.value(id) < 1e-9, "nothing comes through before the delay");
            }
        }
        assert_close(f.value(id), 10.0, 0.2);
    }

    #[test]
    fn trend_samples_at_fixed_times() {
        let mut f = Fixture::new(1);
        let density = f.density(DensityKind::Instant, 0, 0);
        let id = f.registry.add_trend(density, 5, 10_000);
        f.update(0); // 最初の記録は 10ms 後 / the first sample is 10 ms later
        f.press(0, 0);
        f.update(55_000);
        let expected = [1, 2, 3, 4, 5].map(|i| (-0.01 * f64::from(i)).exp());
        let t = f.registry.trend(id);
        for (i, expected) in expected.into_iter().enumerate() {
            assert_close(t.sample(i + 1), expected, 1e-9);
        }
        assert_close(t.average(), expected.iter().sum::<f64>() / 5.0, 1e-9);
        assert_close(t.max(), expected[0], 1e-9);
        assert!(
            !t.is_max_updated(),
            "a falling sample does not update the max"
        );
        f.press(0, 58_000);
        f.update(60_000);
        let t = f.registry.trend(id);
        assert!(t.is_max_updated() && t.max() > 1.5);
        f.update(600 * SEC);
        let t = f.registry.trend(id);
        assert!(t.sample(5) < 1e-6 && t.max() > 1.5, "a pause keeps the max");
        assert_eq!((t.sample(0), t.sample(6), t.capacity()), (0.0, 0.0, 5));
    }

    #[test]
    fn renda_counts_intervals() {
        let mut f = Fixture::new(1);
        let lanes = LaneSelection { side: 0, offset: 0 };
        let id = f.registry.add_renda(lanes, 1, 10, 5);
        let r = f.registry.renda(id);
        assert_eq!((r.bin_count(), r.peak()), (46, 1));
        for (interval, bin) in [
            (100_000, 45),
            (50_000, 45),
            (1_000_000, 0),
            (3_000_000, 0),
            (500_000, 4), // ModernChic と同じ区分 / where ModernChic puts it
        ] {
            assert_eq!(r.bin_of(interval), bin, "{interval}");
        }
        for time in [0, 500_000, 1_000_000, 1_100_000] {
            f.press(0, time);
        }
        f.update(2 * SEC);
        let r = f.registry.renda(id);
        assert_eq!((r.bin(5), r.bin(46), r.peak()), (2, 1, 2));
        assert_eq!((0..=47).map(|i| r.bin(i)).sum::<u64>(), 3);
    }

    #[test]
    fn lane_selection_and_reset() {
        let lanes = [(0, 0), (0, 1), (1, 1)];
        let mut f = Fixture::with_lanes(lanes.map(|(player, offset)| LogLane { player, offset }));
        let ids = [(0, -1), (0, 1), (1, 1)]
            .map(|(side, offset)| f.density(DensityKind::Instant, side, offset));
        f.update(0);
        (0..3).for_each(|lane| f.press(lane, 0));
        f.update(0);
        assert_eq!(ids.map(|id| f.value(id)), [2.0, 1.0, 1.0]);

        // 取り込みの遅れた押下は直前の時刻に寄せる / a press taken in late is moved up to the last time
        f.update(SEC);
        f.press(1, SEC / 2);
        f.update(SEC);
        assert_close(f.value(ids[1]), (-1f64).exp() + 1.0, 1e-9);

        f.log.reset();
        f.update(2 * SEC);
        assert_eq!(
            (f.value(ids[0]), f.registry.density(ids[0]).peak()),
            (0.0, 0.0)
        );
    }
}

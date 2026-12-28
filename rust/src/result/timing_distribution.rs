/// 判定タイミングの分布(ミリ秒)
#[derive(Debug, Clone, PartialEq)]
pub struct TimingDistribution {
    counts: Vec<i32>,
    average: f32,
    standard_deviation: f32,
}

impl TimingDistribution {
    /// `-range` から `range` までを数える
    pub fn new(range: usize) -> Self {
        Self {
            counts: vec![0; range * 2 + 1],
            average: 0.0,
            standard_deviation: 0.0,
        }
    }

    /// 0 に対応する [`counts`](Self::counts) の位置
    pub fn center(&self) -> i32 {
        (self.counts.len() / 2) as i32
    }

    /// 数えられる範囲の外は無視する
    pub fn add(&mut self, timing: i32) {
        let index = timing.checked_add(self.center());
        let index = index.and_then(|index| usize::try_from(index).ok());
        if let Some(count) = index.and_then(|index| self.counts.get_mut(index)) {
            *count += 1;
        }
    }

    /// 平均と標準偏差を求める。何も数えていなければ前の値のまま
    pub fn update_statistics(&mut self) {
        let center = self.center();
        let timings = || self.counts.iter().zip(-center..);
        let count: i32 = self.counts.iter().sum();
        if count == 0 {
            return;
        }
        let sum = timings().fold(0_i32, |sum, (&count, timing)| {
            sum.wrapping_add(count.wrapping_mul(timing))
        });
        let average = sum as f32 / count as f32;
        let squares: f32 = timings()
            .map(|(&count, timing)| {
                count as f32 * (timing as f32 - average) * (timing as f32 - average)
            })
            .sum();
        self.average = average;
        self.standard_deviation = f64::from(squares / count as f32).sqrt() as f32;
    }

    /// 測定前の状態に戻す
    pub fn init(&mut self) {
        self.counts.fill(0);
        self.average = f32::MAX;
        self.standard_deviation = -1.0;
    }

    /// 数えた結果を設定する。多すぎる分は使わない
    pub fn set_counts(&mut self, counts: &[i32]) {
        let slots = self.counts.iter_mut().zip(counts);
        slots.for_each(|(slot, count)| *slot = *count);
    }

    pub fn counts(&self) -> &[i32] {
        &self.counts
    }

    pub fn average(&self) -> f32 {
        self.average
    }

    pub fn standard_deviation(&self) -> f32 {
        self.standard_deviation
    }
}

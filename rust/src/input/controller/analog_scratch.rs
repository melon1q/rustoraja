//! アナログ皿の判定

/// 目盛り1つ分の移動量
const TICK_MAX_SIZE: f32 = 0.009;

/// アナログスクラッチ位置(-1<->0<->1)の移動量を目盛りの数にする。右回転が正
pub fn compute_analog_diff(old_value: f32, new_value: f32) -> i32 {
    let mut diff = new_value - old_value;
    if diff > 1.0 {
        diff -= 2.0 + TICK_MAX_SIZE / 2.0;
    } else if diff < -1.0 {
        diff += 2.0 + TICK_MAX_SIZE / 2.0;
    }
    diff /= TICK_MAX_SIZE;
    if diff > 0.0 {
        diff.ceil() as i32
    } else {
        diff.floor() as i32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalogScratchAlgorithm {
    /// 少しでも動けばスクラッチとみなす
    Version1,
    /// 閾値以内に2目盛り動いたらスクラッチとみなす
    Version2,
}

/// 1つの軸のアナログ皿
#[derive(Debug, Clone)]
pub struct AnalogScratch {
    algorithm: AnalogScratchAlgorithm,
    /// アナログ皿の閾値
    threshold: i32,
    /// スクラッチ停止カウンタ
    counter: i64,
    /// (モード2)閾値以内の皿の移動数
    ticks: i32,
    /// アナログスクラッチ位置(-1<->0<->1)
    position: Option<f32>,
    active: bool,
    /// 右回転しているか
    moves_right: bool,
}

impl AnalogScratch {
    pub fn new(algorithm: AnalogScratchAlgorithm, threshold: i32) -> Self {
        Self {
            algorithm,
            threshold,
            counter: 1,
            ticks: 0,
            position: None,
            active: false,
            moves_right: false,
        }
    }

    pub fn reset(&mut self, position: f32) {
        *self = Self {
            position: Some(position),
            ..Self::new(self.algorithm, self.threshold)
        };
    }

    /// 軸の位置を読むたびに呼ぶ。`plus` の向きに回っていれば true
    pub fn input(&mut self, position: f32, plus: bool) -> bool {
        let Some(old) = self.position.filter(|&old| old <= 1.0) else {
            self.position = Some(position);
            self.active = false;
            return false;
        };
        if old != position {
            // アナログスクラッチ位置の移動が発生した場合
            match self.algorithm {
                AnalogScratchAlgorithm::Version1 => {
                    self.moves_right = if old < position {
                        position - old <= 1.0 - position + old
                    } else {
                        old - position > (position + 1.0) - old
                    };
                    self.active = true;
                }
                AnalogScratchAlgorithm::Version2 => self.count_ticks(old, position),
            }
            self.counter = 0;
            self.position = Some(position);
        }
        // Stop Scratching.
        match self.algorithm {
            AnalogScratchAlgorithm::Version1 => {
                if self.counter > self.threshold.into() && self.active {
                    self.active = false;
                    self.counter = 0;
                }
            }
            AnalogScratchAlgorithm::Version2 => {
                if self.counter > self.threshold.wrapping_mul(2).into() {
                    self.active = false;
                    self.ticks = 0;
                    self.counter = 0;
                }
            }
        }
        self.counter += 1;
        self.active && self.moves_right == plus
    }

    fn count_ticks(&mut self, old: f32, position: f32) {
        let ticks = compute_analog_diff(old, position);
        let moves_right = ticks >= 0;
        if self.active && self.moves_right != moves_right {
            // 左回転→右回転の場合(右回転→左回転は値の変更がない)
            self.moves_right = moves_right;
            self.active = false;
            self.ticks = 0;
        } else if !self.active {
            // 移動無し→回転の場合
            if self.ticks == 0 || self.counter <= self.threshold.into() {
                self.ticks += ticks.abs();
            }
            if self.ticks >= 2 {
                self.active = true;
                self.moves_right = moves_right;
            }
        }
    }
}

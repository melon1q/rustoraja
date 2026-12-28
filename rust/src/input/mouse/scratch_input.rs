use crate::play_mode_config::MouseScratchConfig;

/// スクラッチとみなす移動量の、アナログ値の目盛りの数
const TICKS_FOR_SCRATCH: i32 = 2;
/// 動きのない時間を1msずつ進める上限(ms)。それより前の時間はまとめて進める
const MAX_IDLE_STEPS: i64 = 2000;

/// 1つの軸の、循環する移動量
#[derive(Debug, Clone, Copy)]
struct Position {
    domain: i32,
    total: i32,
}

impl Position {
    fn new(distance: i32) -> Self {
        let tick = (distance / TICKS_FOR_SCRATCH).max(1);
        Self {
            domain: 256 * tick,
            total: 0,
        }
    }

    /// 動かして、近い方の向きに数えた移動量を返す
    fn add(&mut self, distance: i32) -> i32 {
        let old = self.total;
        let total = i64::from(old) + i64::from(distance);
        self.total = total.rem_euclid(self.domain.into()) as i32;
        let diff = self.total - old;
        if diff >= self.domain / 2 {
            diff - self.domain
        } else if diff < -self.domain / 2 {
            diff + self.domain
        } else {
            diff
        }
    }

    fn analog_value(self) -> f32 {
        (self.total % 256) as f32 / 128.0 - 1.0
    }
}

#[derive(Debug, Clone, Copy)]
enum Algorithm {
    /// 少しでも動けばスクラッチとみなす
    Version1 { remaining: i64 },
    /// 閾値以内に一定の距離を動いたらスクラッチとみなす
    Version2 {
        positive: Movement,
        negative: Movement,
    },
}

/// 片方の向きに動いた距離と、その向きに動いていない時間(ms)
#[derive(Debug, Clone, Copy, Default)]
struct Movement {
    distance: i32,
    idle: i64,
}

impl Movement {
    fn advance(&mut self, distance: i32, elapsed: i64) {
        if self.distance == 0 {
            self.idle = 0;
        }
        self.distance = (self.distance + distance).max(0);
        self.idle += elapsed;
    }
}

impl Algorithm {
    fn new(config: &MouseScratchConfig) -> Self {
        if config.mouse_scratch_mode == MouseScratchConfig::MOUSE_SCRATCH_VER_1 {
            Self::Version1 { remaining: 0 }
        } else {
            Self::Version2 {
                positive: Movement::default(),
                negative: Movement::default(),
            }
        }
    }
}

/// 1つの軸の判定
#[derive(Debug, Clone, Copy)]
struct Axis {
    position: Position,
    algorithm: Algorithm,
    /// 回っている向き。1、-1、または止まっていれば 0
    direction: i32,
}

impl Axis {
    fn update(&mut self, distance: i32, elapsed: i64, config: &MouseScratchConfig) {
        let diff = self.position.add(distance);
        let duration = i64::from(config.mouse_scratch_time_threshold);
        match &mut self.algorithm {
            Algorithm::Version1 { remaining } => {
                if diff != 0 {
                    *remaining = duration;
                    self.direction = diff.signum();
                } else if *remaining > 0 {
                    *remaining -= elapsed;
                } else {
                    self.direction = 0;
                }
            }
            Algorithm::Version2 { positive, negative } => {
                positive.advance(diff, elapsed);
                negative.advance(-diff, elapsed);
                let scratch = config.mouse_scratch_distance;
                for sign in [1, -1] {
                    let (this, other) = if sign > 0 {
                        (&mut *positive, &mut *negative)
                    } else {
                        (&mut *negative, &mut *positive)
                    };
                    if this.distance > 0 {
                        // 逆回転は短い距離で止める
                        if self.direction == -sign && this.distance >= scratch / 3 {
                            self.direction = 0;
                            *other = Movement::default();
                        }
                        if this.distance > scratch {
                            self.direction = sign;
                            *this = Movement {
                                distance: scratch,
                                idle: 0,
                            };
                        }
                    }
                }
                for (sign, movement) in [(1, positive), (-1, negative)] {
                    if movement.idle >= duration {
                        movement.distance = 0;
                        if self.direction == sign {
                            self.direction = 0;
                        }
                    }
                }
            }
        }
    }
}

/// マウス皿。動いた距離から、4つの向き(右、左、下、上)に回っているかを判定する
///
/// `MouseScratchInput` のうち、ウィンドウに依存しない部分
#[derive(Debug, Clone)]
pub struct MouseScratch {
    config: MouseScratchConfig,
    axes: [Axis; 2],
    /// 最後に進めた時刻(ms)
    last: Option<i64>,
}

impl MouseScratch {
    pub const INPUTS: usize = 4;

    /// マウス皿を使わない設定なら `None`
    pub fn new(config: &MouseScratchConfig) -> Option<Self> {
        let axis = Axis {
            position: Position::new(config.mouse_scratch_distance),
            algorithm: Algorithm::new(config),
            direction: 0,
        };
        config.mouse_scratch_enabled.then(|| Self {
            config: config.clone(),
            axes: [axis; 2],
            last: None,
        })
    }

    /// 動きのないまま、`now` (ms)の直前まで1msずつ進める。状態が変わったら、そこで止めて時刻を返す
    pub fn idle_before(&mut self, now: i64) -> Option<i64> {
        let last = self.last?;
        let mut times = (last + 1).max(now - MAX_IDLE_STEPS)..now;
        times.find(|&time| self.advance(time, (0, 0)))
    }

    /// `now` (ms)まで進め、右と下を正とする移動量を加える。状態が変わったら `true`
    pub fn advance(&mut self, now: i64, (x, y): (i32, i32)) -> bool {
        let elapsed = self.last.map_or(0, |last| (now - last).max(0));
        self.last = Some(self.last.map_or(now, |last| last.max(now)));
        let old = self.active();
        for (axis, distance) in self.axes.iter_mut().zip([x, y]) {
            axis.update(distance, elapsed, &self.config);
        }
        self.active() != old
    }

    /// ウィンドウが入力を受け取らなくなったとき、止まった状態にする。位置は変えない
    pub fn release(&mut self) {
        for axis in &mut self.axes {
            axis.direction = 0;
            axis.algorithm = Algorithm::new(&self.config);
        }
        self.last = None;
    }

    /// それぞれの向きに回っているか
    pub fn active(&self) -> [bool; Self::INPUTS] {
        let [x, y] = self.axes.map(|axis| axis.direction);
        [x > 0, x < 0, y > 0, y < 0]
    }

    /// 鍵盤と、そこに割り当てた向きのアナログ入力の値
    pub fn analog_values(&self) -> impl Iterator<Item = (usize, f32)> + '_ {
        let inputs = self.config.keys.iter().map(|&key| input(key)).enumerate();
        inputs.filter_map(|(lane, input)| {
            let input = input?;
            let value = self.axes[input / 2].position.analog_value();
            Some((lane, if input % 2 == 0 { value } else { -value }))
        })
    }

    /// 回っている向きに割り当てた鍵盤。同じ向きを複数に割り当てたら、最初のものだけを使う
    pub fn pressed_keys(&self) -> impl Iterator<Item = usize> + '_ {
        let active = self.active();
        let keys = &self.config.keys;
        let is_active = move |key| input(key).is_some_and(|input| active[input]);
        (0..keys.len()).filter(move |&i| is_active(keys[i]) && !keys[..i].contains(&keys[i]))
    }

    /// 鍵盤に割り当てていない向きなら使う
    pub fn is_start_pressed(&self) -> bool {
        self.is_control_pressed(self.config.start)
    }

    /// 鍵盤にも START にも割り当てていない向きなら使う
    pub fn is_select_pressed(&self) -> bool {
        self.config.select != self.config.start && self.is_control_pressed(self.config.select)
    }

    fn is_control_pressed(&self, key: i32) -> bool {
        input(key).is_some_and(|input| self.active()[input]) && !self.config.keys.contains(&key)
    }
}

fn input(key: i32) -> Option<usize> {
    let input = usize::try_from(key).ok();
    input.filter(|&input| input < MouseScratch::INPUTS)
}

/// Port of the parts of `MouseMotionQueueTest.java` about the conversion.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bms::model::Mode;

    const VERSIONS: [i32; 2] = [
        MouseScratchConfig::MOUSE_SCRATCH_VER_1,
        MouseScratchConfig::MOUSE_SCRATCH_VER_2,
    ];

    fn config(version: i32) -> MouseScratchConfig {
        MouseScratchConfig {
            keys: vec![0, 1, 2, 3],
            mouse_scratch_enabled: true,
            mouse_scratch_mode: version,
            ..MouseScratchConfig::new(Mode::Beat7K)
        }
    }

    fn keys(scratch: &MouseScratch) -> Vec<usize> {
        scratch.pressed_keys().collect()
    }

    #[test]
    fn reversal_is_not_a_sum() {
        for version in VERSIONS {
            let mut scratch = MouseScratch::new(&config(version)).unwrap();
            assert!(scratch.advance(1000, (20, 20)));
            assert_eq!(keys(&scratch), [0, 2], "right and down are positive");
            assert!(scratch.advance(1000, (-20, -20)));
            assert_eq!(keys(&scratch), [1, 3]);
            assert!(!scratch.advance(1000, (0, 0)), "no time has passed");
        }
    }

    #[test]
    fn versions_stop_at_their_own_boundary() {
        for (version, stop) in VERSIONS.into_iter().zip([1151, 1150]) {
            let mut scratch = MouseScratch::new(&config(version)).unwrap();
            scratch.advance(1000, (20, 20));
            assert_eq!(scratch.idle_before(1100), None);
            assert_eq!(scratch.idle_before(1400), Some(stop));
            assert_eq!(scratch.active(), [false; 4]);
            assert_eq!(scratch.idle_before(1400), None);
        }
    }

    #[test]
    fn axes_are_independent() {
        for version in VERSIONS {
            let mut scratch = MouseScratch::new(&config(version)).unwrap();
            scratch.advance(1000, (20, 20));
            for time in (1010..=1300).step_by(10) {
                while scratch.idle_before(time).is_some() {}
                scratch.advance(time, (20, 0));
            }
            assert_eq!(keys(&scratch), [0]);
        }
    }

    #[test]
    fn a_direction_belongs_to_its_first_assignment() {
        let mut config = config(MouseScratchConfig::MOUSE_SCRATCH_VER_1);
        config.keys = vec![-1, 0, 0, 7];
        (config.start, config.select) = (0, 2);
        let mut scratch = MouseScratch::new(&config).unwrap();
        scratch.advance(0, (1, 1));
        assert_eq!(keys(&scratch), [1]);
        assert!(!scratch.is_start_pressed() && scratch.is_select_pressed());
        let lanes: Vec<_> = scratch.analog_values().map(|(lane, _)| lane).collect();
        assert_eq!(lanes, [1, 2], "every lane scrolls by the position");

        config.keys.fill(-1);
        config.select = 0;
        let mut scratch = MouseScratch::new(&config).unwrap();
        scratch.advance(0, (1, 0));
        assert!(scratch.is_start_pressed() && !scratch.is_select_pressed());
    }

    #[test]
    fn releasing_keeps_the_position() {
        for version in VERSIONS {
            let mut scratch = MouseScratch::new(&config(version)).unwrap();
            scratch.advance(0, (20, 0));
            let values: Vec<_> = scratch.analog_values().collect();
            assert_eq!(values[0], (0, 20.0 / 128.0 - 1.0));
            scratch.release();
            assert_eq!(scratch.active(), [false; 4]);
            assert!(!scratch.advance(5000, (0, 0)));
            assert_eq!(scratch.analog_values().collect::<Vec<_>>(), values);
        }
        let mut config = config(0);
        config.mouse_scratch_enabled = false;
        assert!(MouseScratch::new(&config).is_none());
    }
}

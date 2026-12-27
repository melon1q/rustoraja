use beatoraja::play::key_density_registry::{
    DensityId, DensityKind, LaneSelection, RendaId, TrendId,
};
use beatoraja::play::{KeyDensityRegistry, KeyPressLog, LogLane};

use super::{LIBM_TOLERANCE, Line, b, join, near_bits64s, replay};

/// Java's `Long.MIN_VALUE` for a missing time
const OFF: i64 = i64::MIN;

/// `Math.exp` of the JVM and `f64::exp` differ in the last bit for about one input in 400, and the
/// densities chain many of them. Everything else in this file is compared exactly.
const EXP_TOLERANCE: f64 = if LIBM_TOLERANCE > 0.0 {
    LIBM_TOLERANCE
} else {
    1e-12
};

fn index(value: Option<usize>) -> i64 {
    value.map_or(-1, |value| value as i64)
}

/// The computations every recorded run registers
struct Computations {
    registry: KeyDensityRegistry,
    densities: [DensityId; 6],
    trends: [TrendId; 2],
    rendas: [RendaId; 2],
}

impl Computations {
    fn new(tau: i64, delay: i64) -> Self {
        let kinds = [
            DensityKind::Instant,
            DensityKind::Smooth,
            DensityKind::Corrected,
        ];
        let lanes = |side, offset| LaneSelection { side, offset };
        let mut registry = KeyDensityRegistry::new();
        let densities = [0, 1, 2, 3, 4, 5].map(|i: i32| {
            let lanes = lanes(i % 2, if i < 3 { -1 } else { i - 3 });
            registry.add_density(kinds[i as usize % 3], lanes, tau, delay)
        });
        let trends = [
            registry.add_trend(densities[0], 7, 16_666),
            registry.add_trend(densities[4], 0, 40_000),
        ];
        let rendas = [
            registry.add_renda(lanes(0, -1), 1, 10, 5),
            registry.add_renda(lanes(1, 1), 3, 2, 0),
        ];
        Self {
            registry,
            densities,
            trends,
            rendas,
        }
    }

    fn values(&self) -> Vec<f64> {
        let densities = self.densities.iter().flat_map(|&id| {
            let d = self.registry.density(id);
            let [last, previous] =
                [d.after_press(), d.after_previous_press()].map(|v| v.unwrap_or(f64::NAN));
            [d.value(), d.peak(), last, previous]
        });
        let trends = self.trends.iter().flat_map(|&id| {
            let t = self.registry.trend(id);
            let (oldest, latest) = (t.sample(1), t.sample(t.capacity()));
            let updated = f64::from(b(t.is_max_updated()));
            [oldest, latest, t.average(), t.max(), updated]
        });
        densities.chain(trends).collect()
    }
}

fn lane(log: &KeyPressLog, lane: usize) -> String {
    let position = log.lane(lane).unwrap_or(LogLane {
        player: -1,
        offset: -1,
    });
    let counts = join(0..=KeyPressLog::COUNT_KINDS, |kind| {
        log.count(lane, kind).to_string()
    });
    let slots = join(0..=KeyPressLog::SLOTS, |slot| {
        let values = log
            .press(lane, slot)
            .map_or([OFF, OFF, -1, 0, OFF], |press| {
                [
                    press.time,
                    press.release_time.unwrap_or(OFF),
                    index(press.judge),
                    press.fast_micro,
                    press.interval.unwrap_or(OFF),
                ]
            });
        join(values, |value| value.to_string())
    });
    format!(
        "{} {} {} {} {} {counts} {slots}",
        position.player,
        position.offset,
        log.press_count(lane),
        index(log.latest_slot(lane)),
        log.last_interval(lane).unwrap_or(OFF)
    )
}

/// The only bin in use after two presses `interval` apart
fn renda_bin(line: &Line) -> String {
    let [min, max, fineness] = line.array(0);
    let interval = line.arg(1);
    let mut registry = KeyDensityRegistry::new();
    let id = registry.add_renda(LaneSelection { side: 0, offset: 0 }, min, max, fineness);
    let mut log = KeyPressLog::new();
    log.configure([LogLane {
        player: 0,
        offset: 0,
    }]);
    for time in [0, interval] {
        log.recorder().record_press(0, Some(0), time, None, 0);
    }
    log.drain(0);
    registry.update(&log, interval);
    let renda = registry.renda(id);
    let bin = (0..).find(|&bin| renda.bin(bin) != 0).unwrap();
    format!("{} {bin}", renda.bin_count())
}

#[test]
fn key_press() {
    let mut log = KeyPressLog::new();
    let mut computations = Computations::new(0, 0);
    // Java ignores lane -1; here it cannot be expressed, so it becomes another unknown lane.
    let lane_of = |line: &Line| line.arg::<i64>(0).try_into().unwrap_or(usize::MAX);
    replay(
        "key_press",
        include_str!("../golden/key_press.txt"),
        |line| {
            let recorder = log.recorder();
            let judge = |index| line.arg::<i64>(index).try_into().ok();
            Some(match line.name {
                "configure" => {
                    let lanes = line.list(0).into_iter().zip(line.list(1));
                    log.configure(lanes.map(|(player, offset)| LogLane { player, offset }));
                    let found = [(0, 1), (1, 2), (2, 0)]
                        .map(|(player, offset)| index(log.find_lane(LogLane { player, offset })));
                    let [a, b, c] = found;
                    format!("{} {a} {b} {c}", log.lane_count())
                }
                "drain" => {
                    let dropped = log.dropped_events();
                    let applied = log.drain(line.arg(0));
                    let (total, changes) = (log.total_press_count(), log.change_count());
                    let recent = log.count_presses_after(line.arg(1));
                    format!(
                        "{dropped} {applied} {total} {changes} {} {recent}",
                        log.layout_version()
                    )
                }
                "lane" => lane(&log, lane_of(line)),
                "history" => {
                    let seq: i64 = line.arg(0);
                    let press = u64::try_from(seq).ok().and_then(|seq| log.history(seq));
                    let (lane, time) = press.unzip();
                    format!("{} {}", index(lane), time.unwrap_or(OFF))
                }
                "update" => {
                    computations.registry.update(&log, line.arg(0));
                    near_bits64s(&line.expected, &computations.values(), EXP_TOLERANCE)
                }
                "renda" => {
                    let id = computations.rendas[line.arg::<usize>(0)];
                    let renda = computations.registry.renda(id);
                    let bins = join(0..renda.bin_count() + 2, |bin| renda.bin(bin).to_string());
                    format!("{} {bins}", renda.peak())
                }
                "bin" => renda_bin(line),
                name => {
                    match name {
                        "log_new" => {
                            log = KeyPressLog::new();
                            computations = Computations::new(line.arg(0), line.arg(1));
                        }
                        "log_reset" => log.reset(),
                        "press" => {
                            let key = line.arg::<i64>(1).try_into().ok();
                            let (time, fast) = (line.arg(2), line.arg(4));
                            recorder.record_press(lane_of(line), key, time, judge(3), fast);
                        }
                        "release" => {
                            recorder.record_release(lane_of(line), line.arg(1), line.arg(2))
                        }
                        "deferred" => {
                            recorder.record_deferred_judge(lane_of(line), line.arg(1), line.arg(2));
                        }
                        _ => panic!("unknown line {name}"),
                    }
                    return None;
                }
            })
        },
    );
}

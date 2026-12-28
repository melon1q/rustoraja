//! 打鍵ログを読む `main_state` の関数。値を読む関数をスキンに渡す
//!
//! - side: レーンの 1P/2P 側 (0, 1)
//! - offset: スキンオフセット (0: 皿, 1-9: 鍵盤, 10-99)。どちらも KEYON タイマーと同じ
//! - slot: 1 から `key_log_slots`。押下は通し番号順に 1, 2, ... と入り、一周すると古いものから上書きする
//! - kinds: 種類名、またはその配列(合計になる)
//!
//! 判定値: 0 = 判定なし(空打ち、LN始点)、1 = PGREAT、以降は 判定×2 + (FASTなら0、SLOWなら1)

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Error, Function, Lua, Result, Table, UserData, Value};

use super::current_state::read;
use super::state_api::Exporter;
use super::values::{self, check_int, check_long, check_number, check_text, optional, text, timer};
use crate::main_state::StateRef;
use crate::play::key_density_registry::{DensityId, DensityKind, LaneSelection, RendaId, TrendId};
use crate::play::{KeyDensityRegistry, KeyPress, KeyPressLog, LogLane};

/// 種類名。並びは [`KeyPressLog::count`] の種類
const KINDS: [&str; KeyPressLog::COUNT_KINDS] = [
    "press", "empty", "pg", "gr", "gd", "bd", "pr", "ms", "fast", "slow",
];

/// 打鍵ログ。プレイ画面以外では `None`
fn log(state: StateRef<'_>) -> Option<&KeyPressLog> {
    let play = state.screen.play()?;
    play.parts()?;
    Some(play.key_press_log())
}

fn lane_position(side: &Value, offset: &Value) -> Result<LogLane> {
    Ok(LogLane {
        player: check_int(side)?,
        offset: check_int(offset)?,
    })
}

fn kinds(value: &Value, name: &str) -> Result<Vec<usize>> {
    let kind = |name: String| {
        let kind = KINDS.iter().position(|kind| *kind == name);
        kind.ok_or_else(|| Error::runtime(format!("key_log: unknown kind \"{name}\"")))
    };
    if values::is_string(value) {
        return Ok(vec![kind(text(value))?]);
    }
    let table = value.as_table().ok_or_else(|| {
        Error::runtime(format!(
            "key_log: {name} must be a kind name or an array of kind names"
        ))
    })?;
    let names = table.sequence_values::<Value>();
    let kinds = names.map(|name| kind(check_text(&name?)?));
    let kinds = kinds.collect::<Result<Vec<_>>>()?;
    if kinds.is_empty() {
        return Err(Error::runtime(format!("key_log: {name} is empty")));
    }
    Ok(kinds)
}

fn sum(log: &KeyPressLog, lane: usize, kinds: &[usize]) -> u64 {
    kinds.iter().map(|&kind| log.count(lane, kind)).sum()
}

fn encode_judge(press: &KeyPress) -> usize {
    match press.judge {
        None => 0,
        Some(0) => 1,
        Some(judge) => judge * 2 + usize::from(press.fast_micro <= 0),
    }
}

/// 一つのスロットの値を読む関数を作る
fn slot_reader(exporter: Exporter, name: &str, get: fn(Option<&KeyPress>) -> f64) -> Result<()> {
    exporter.function(name, move |lua, (side, offset, slot): Values| {
        let lane = lane_position(&side, &offset)?;
        let slot = usize::try_from(check_int(&slot)?).ok();
        let slot = slot.and_then(|slot| slot.checked_sub(1));
        lua.create_function(move |_, ()| {
            read(|state| {
                let press = || {
                    let log = log(state)?;
                    log.press(log.find_lane(lane)?, slot?)
                };
                get(press())
            })
        })
    })
}

type Values = (Value, Value, Value);

pub fn export(exporter: Exporter) -> Result<()> {
    exporter.value("key_log_slots", KeyPressLog::SLOTS)?;
    slot_reader(exporter, "key_log_timer", |press| {
        timer(press.map(|press| press.time))
    })?;
    slot_reader(exporter, "key_log_release_timer", |press| {
        timer(press.and_then(|press| press.release_time))
    })?;
    slot_reader(exporter, "key_log_judge", |press| {
        press.map_or(0, encode_judge) as f64
    })?;
    exporter.function("key_log_count", |lua, (side, offset, names): Values| {
        let (lane, kinds) = (lane_position(&side, &offset)?, kinds(&names, "kinds")?);
        lua.create_function(move |_, ()| {
            read(|state| {
                let count = || {
                    let log = log(state)?;
                    Some(sum(log, log.find_lane(lane)?, &kinds))
                };
                count().unwrap_or(0)
            })
        })
    })?;
    exporter.function("key_log_rate", rate)?;
    exporter.function("key_log_hits", |lua, (window, update): (Value, Value)| {
        let window = check_long(&window)? * 1000;
        let update = optional(&update, 0, check_long)? * 1000;
        // 数えた時刻と数
        let last = Cell::new(None::<(i64, usize)>);
        lua.create_function(move |_, ()| {
            read(|state| {
                let Some(log) = log(state) else {
                    last.set(None);
                    return 0;
                };
                let now = state.main.timer.now_micro_time();
                if let Some((time, count)) = last.get()
                    && update > 0
                    && (0..update).contains(&(now - time))
                {
                    return count;
                }
                let count = log.count_presses_after(now - window);
                last.set(Some((now, count)));
                count
            })
        })
    })?;
    exporter.function("key_log_interval", |lua, (side, offset): (Value, Value)| {
        let lane = lane_position(&side, &offset)?;
        lua.create_function(move |_, ()| {
            read(|state| {
                let interval = || {
                    let log = log(state)?;
                    log.last_interval(log.find_lane(lane)?)
                };
                let millis = interval().map(|interval| (interval / 1000).min(i32::MAX.into()));
                millis.unwrap_or(i32::MIN.into())
            })
        })
    })?;
    exporter.function("key_log_total", |lua, (side, offset, scope): Values| {
        let lane = lane_position(&side, &offset)?;
        let scope = optional(&scope, "total".to_owned(), |scope| Ok(text(scope)))?;
        let today = match scope.as_str() {
            "total" => false,
            "today" => true,
            _ => {
                return Err(Error::runtime(format!(
                    "key_log_total: scope must be \"total\" or \"today\": {scope}"
                )));
            }
        };
        lua.create_function(move |_, ()| {
            read(|state| {
                let count = || {
                    let log = log(state)?;
                    let stats = state.screen.play()?.key_press_stats();
                    Some(stats.borrow_mut().count(Some(log), lane, today))
                };
                count().unwrap_or(0).min(i32::MAX.into())
            })
        })
    })?;
    exporter.function(
        "key_log_chatter_timer",
        |lua, (side, offset, threshold): Values| {
            let lane = lane_position(&side, &offset)?;
            let threshold = check_long(&threshold)? * 1000;
            lua.create_function(move |_, ()| {
                read(|state| {
                    let latest = || {
                        let log = log(state)?;
                        let lane = log.find_lane(lane)?;
                        let presses = (0..KeyPressLog::SLOTS).filter_map(|i| log.press(lane, i));
                        let is_chatter = |press: &&KeyPress| {
                            press.interval.is_some_and(|interval| interval < threshold)
                        };
                        presses.filter(is_chatter).map(|press| press.time).max()
                    };
                    timer(latest())
                })
            })
        },
    )?;
    export_densities(exporter)
}

/// レーンの、種類の数の割合を読む関数を作る
fn rate(lua: &Lua, options: Table) -> Result<Function> {
    let scale: Value = options.get("scale")?;
    let scale = optional(&scale, "lane".to_owned(), |scale| Ok(text(scale)))?;
    let is_max_lane = match scale.as_str() {
        "lane" => false,
        "max_lane" => true,
        _ => {
            return Err(Error::runtime(format!(
                "key_log_rate: scale must be \"lane\" or \"max_lane\": {scale}"
            )));
        }
    };
    let position = LogLane {
        player: optional(&options.get("side")?, 0, check_int)?,
        offset: check_int(&options.get("offset")?)?,
    };
    let of: Value = options.get("of")?;
    let of = match of {
        Value::Nil => vec![KeyPressLog::COUNT_PRESS],
        of => kinds(&of, "of")?,
    };
    let kinds = kinds(&options.get("kinds")?, "kinds")?;
    lua.create_function(move |_, ()| {
        read(|state| {
            let rate = || {
                let log = log(state)?;
                let lane = log.find_lane(position)?;
                let is_side = |&lane: &usize| {
                    let position_of = log.lane(lane);
                    position_of.is_some_and(|other| other.player == position.player)
                };
                let whole = if is_max_lane {
                    let lanes = (0..log.lane_count()).filter(is_side);
                    lanes.map(|lane| sum(log, lane, &of)).max()?
                } else {
                    sum(log, lane, &of)
                };
                let rate = sum(log, lane, &kinds) as f32 / whole as f32;
                (whole > 0).then_some(rate.min(1.0))
            };
            rate().unwrap_or(0.0)
        })
    })
}

/// 計算の登録先。プレイ画面以外では、進まない(値が 0 のままの)登録先を使う
#[derive(Clone)]
struct Registry {
    in_play: bool,
    idle: Rc<RefCell<KeyDensityRegistry>>,
}

impl Registry {
    fn with<T>(&self, run: impl FnOnce(&mut KeyDensityRegistry) -> T) -> Result<T> {
        if self.in_play {
            let run = |state: StateRef| {
                let play = state.screen.play();
                play.map(|play| run(&mut play.key_density().borrow_mut()))
            };
            return read(run)?.ok_or_else(|| Error::runtime("key_log: not in play"));
        }
        Ok(run(&mut self.idle.borrow_mut()))
    }
}

type ReadValue = Rc<dyn Fn(&KeyDensityRegistry) -> f64>;

#[derive(Clone, Copy)]
enum Computation {
    Density(DensityId),
    Trend(TrendId),
    Renda(RendaId),
    /// 計算した値から読むだけのもの
    Value,
}

/// スキンに渡す、登録した計算
#[derive(Clone)]
struct Source {
    registry: Registry,
    computation: Computation,
    /// 値として読めるもの
    value: Option<ReadValue>,
}

impl UserData for Source {}

impl Source {
    fn value(&self, value: impl Fn(&KeyDensityRegistry) -> f64 + 'static) -> Self {
        Self {
            registry: self.registry.clone(),
            computation: Computation::Value,
            value: Some(Rc::new(value)),
        }
    }
}

fn source(value: &Value) -> Option<Source> {
    let source = value.as_userdata()?.borrow::<Source>().ok()?;
    Some(source.clone())
}

fn density(value: &Value) -> Result<(Source, DensityId)> {
    let source = source(value);
    let density = source.and_then(|source| match source.computation {
        Computation::Density(id) => Some((source, id)),
        _ => None,
    });
    density.ok_or_else(|| Error::runtime("key_log: expected a density from key_log_density"))
}

fn trend(value: &Value) -> Result<(Source, TrendId)> {
    let source = source(value);
    let trend = source.and_then(|source| match source.computation {
        Computation::Trend(id) => Some((source, id)),
        _ => None,
    });
    trend.ok_or_else(|| Error::runtime("key_log: expected a trend from key_log_trend"))
}

fn renda(value: &Value) -> Result<(Source, RendaId)> {
    let source = source(value);
    let renda = source.and_then(|source| match source.computation {
        Computation::Renda(id) => Some((source, id)),
        _ => None,
    });
    renda.ok_or_else(|| Error::runtime("key_log: expected a distribution from key_log_renda"))
}

/// 値として読むもの
fn readable(value: &Value) -> Result<(Registry, ReadValue)> {
    let source = source(value);
    let readable = source.and_then(|source| Some((source.registry, source.value?)));
    readable
        .ok_or_else(|| Error::runtime("key_log: expected a density, trend or distribution value"))
}

fn micros(value: &Value, default: f64) -> Result<i64> {
    Ok((optional(value, default, check_number)? * 1000.0) as i64)
}

/// 1 から始まる番号
fn sample_index(value: &Value) -> Result<usize> {
    Ok(usize::try_from(check_int(value)?).unwrap_or(0))
}

fn lanes(options: &Table) -> Result<LaneSelection> {
    Ok(LaneSelection {
        side: optional(&options.get("side")?, 0, check_int)?,
        offset: optional(&options.get("offset")?, -1, check_int)?,
    })
}

/// 打鍵密度・密度の推移・連打分布。計算はスキンの読み込み時に登録する
fn export_densities(exporter: Exporter) -> Result<()> {
    let idle = Rc::new(RefCell::new(KeyDensityRegistry::new()));
    let registry = move || {
        let in_play = read(|state| state.screen.play().is_some())?;
        Ok::<_, Error>(Registry {
            in_play,
            idle: Rc::clone(&idle),
        })
    };
    let registry = Rc::new(registry);
    let current = Rc::clone(&registry);
    exporter.function("key_log_density", move |_, options: Table| {
        let kind: Value = options.get("kind")?;
        let kind = match optional(&kind, "instant".to_owned(), check_text)?.as_str() {
            "instant" => DensityKind::Instant,
            "smooth" => DensityKind::Smooth,
            "corrected" => DensityKind::Corrected,
            _ => {
                return Err(Error::runtime(
                    "key_log_density: kind must be \"instant\", \"smooth\" or \"corrected\"",
                ));
            }
        };
        let lanes = lanes(&options)?;
        let tau = micros(&options.get("tau_ms")?, 1000.0)?;
        let delay = micros(&options.get("delay_ms")?, 2000.0)?;
        let registry = current()?;
        let id = registry.with(|registry| registry.add_density(kind, lanes, tau, delay))?;
        Ok(Source {
            registry,
            computation: Computation::Density(id),
            value: Some(Rc::new(move |registry| registry.density(id).value())),
        })
    })?;
    exporter.function("key_log_density_peak", |_, value: Value| {
        let (source, id) = density(&value)?;
        Ok(source.value(move |registry| registry.density(id).peak()))
    })?;
    exporter.function(
        "key_log_density_after_press",
        |_, (value, back, default): Values| {
            let (source, id) = density(&value)?;
            let is_latest = check_int(&back)? == 0;
            let default = optional(&default, 0.0, check_number)?;
            Ok(source.value(move |registry| {
                let density = registry.density(id);
                let value = if is_latest {
                    density.after_press()
                } else {
                    density.after_previous_press()
                };
                value.unwrap_or(default)
            }))
        },
    )?;

    exporter.function("key_log_trend", |_, options: Table| {
        let (source, density) = density(&options.get("density")?)?;
        let samples = optional(&options.get("samples")?, 580, check_int)?;
        let interval = micros(&options.get("interval_ms")?, 16.666)?;
        let samples = usize::try_from(samples).unwrap_or(0).max(1);
        let add =
            |registry: &mut KeyDensityRegistry| registry.add_trend(density, samples, interval);
        let id = source.registry.with(add)?;
        Ok(Source {
            computation: Computation::Trend(id),
            value: None,
            ..source
        })
    })?;
    exporter.function(
        "key_log_trend_sample",
        |_, (value, index): (Value, Value)| {
            let ((source, id), index) = (trend(&value)?, sample_index(&index)?);
            Ok(source.value(move |registry| registry.trend(id).sample(index)))
        },
    )?;
    exporter.function("key_log_trend_avg", |_, value: Value| {
        let (source, id) = trend(&value)?;
        Ok(source.value(move |registry| registry.trend(id).average()))
    })?;
    exporter.function("key_log_trend_max", |_, value: Value| {
        let (source, id) = trend(&value)?;
        Ok(source.value(move |registry| registry.trend(id).max()))
    })?;
    exporter.function("key_log_trend_max_updated", |lua, value: Value| {
        let (source, id) = trend(&value)?;
        lua.create_function(move |_, ()| {
            let registry = &source.registry;
            registry.with(|registry| registry.trend(id).is_max_updated())
        })
    })?;
    exporter.function("key_log_trend_size", |_, value: Value| {
        let (source, id) = trend(&value)?;
        let registry = &source.registry;
        registry.with(|registry| registry.trend(id).capacity())
    })?;

    exporter.function("key_log_renda", move |_, options: Table| {
        let lanes = lanes(&options)?;
        let minimum = optional(&options.get("min")?, 1, check_int)?;
        let maximum = optional(&options.get("max")?, 10, check_int)?;
        let fineness = optional(&options.get("fineness")?, 5, check_int)?;
        let registry = registry()?;
        let add = |registry: &mut KeyDensityRegistry| {
            registry.add_renda(lanes, minimum, maximum, fineness)
        };
        let id = registry.with(add)?;
        Ok(Source {
            registry,
            computation: Computation::Renda(id),
            value: None,
        })
    })?;
    exporter.function("key_log_renda_bin", |_, (value, index): (Value, Value)| {
        let ((source, id), index) = (renda(&value)?, sample_index(&index)?);
        Ok(source.value(move |registry| registry.renda(id).bin(index) as f64))
    })?;
    exporter.function("key_log_renda_rate", |_, (value, index): (Value, Value)| {
        let ((source, id), index) = (renda(&value)?, sample_index(&index)?);
        Ok(source.value(move |registry| {
            let renda = registry.renda(id);
            renda.bin(index) as f64 / renda.peak() as f64
        }))
    })?;
    exporter.function("key_log_renda_peak", |_, value: Value| {
        let (source, id) = renda(&value)?;
        Ok(source.value(move |registry| registry.renda(id).peak() as f64))
    })?;
    exporter.function("key_log_renda_size", |_, value: Value| {
        let (source, id) = renda(&value)?;
        let registry = &source.registry;
        registry.with(|registry| registry.renda(id).bin_count())
    })?;

    exporter.function(
        "key_log_float",
        |lua, (value, scale, bias, minimum): (Value, Value, Value, Value)| {
            let (registry, value) = readable(&value)?;
            let scale = optional(&scale, 1.0, check_number)?;
            let bias = optional(&bias, 0.0, check_number)?;
            let minimum = optional(&minimum, f64::NEG_INFINITY, check_number)?;
            lua.create_function(move |_, ()| {
                let value = registry.with(|registry| value(registry))?;
                Ok(((value + bias) * scale).max(minimum) as f32)
            })
        },
    )?;
    exporter.function("key_log_int", |lua, (value, part, digits): Values| {
        let (registry, value) = readable(&value)?;
        let part = optional(&part, "int".to_owned(), check_text)?;
        let unit = 10f64.powi(optional(&digits, 2, check_int)?);
        let is_fraction = match part.as_str() {
            "int" => false,
            "frac" => true,
            _ => {
                return Err(Error::runtime(format!(
                    "key_log_int: part must be \"int\" or \"frac\": {part}"
                )));
            }
        };
        lua.create_function(move |_, ()| {
            let value = registry.with(|registry| value(registry))?;
            let whole = value.floor();
            Ok(if is_fraction {
                ((value - whole) * unit).floor() as i32
            } else {
                whole as i32
            })
        })
    })?;
    exporter.function("key_log_value_timer", |lua, (value, unit, bias): Values| {
        let (registry, value) = readable(&value)?;
        let unit = check_number(&unit)? * 1000.0;
        let bias = optional(&bias, 0.0, check_number)?;
        lua.create_function(move |_, ()| {
            let value = registry.with(|registry| value(registry))?;
            read(|state| state.main.timer.now_micro_time() - ((value + bias) * unit) as i64)
        })
    })
}

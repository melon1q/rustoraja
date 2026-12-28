//! `main_state` の値と操作

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use mlua::{Error, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, Result, Table, Value, Variadic};

use super::current_state::{change, read};
use super::skin_paths::SkinPaths;
use super::values::{
    self, boolean, check_int, float, int, integer_property, is_number, is_string, number, text,
    timer, timer_micros,
};
use crate::AudioConfig;
use crate::audio::{
    AudioDriver, EffectSettings, EffectTarget, EffectType, EqualizerSettings, SoundFile,
    effect_control, equalizer_control,
};
use crate::input::keyboard::keys;
use crate::main_state::StateRef;
use crate::preview::preview_guard;
use crate::score_data_property::ChartRecords;
use crate::skin::property::{self, BooleanProperty};
use crate::skin::skin_property_mapper::is_timer_writable_by_skin;

/// 番号か名前で引いた項目。見つからなかったことも覚えておく
struct Lookup<T> {
    by_id: fn(i32) -> Option<T>,
    by_name: fn(&str) -> Option<T>,
    ids: RefCell<HashMap<i32, Option<T>>>,
    names: RefCell<HashMap<String, Option<T>>>,
}

impl<T: Clone> Lookup<T> {
    fn new(by_id: fn(i32) -> Option<T>, by_name: fn(&str) -> Option<T>) -> Self {
        Self {
            by_id,
            by_name,
            ids: RefCell::default(),
            names: RefCell::default(),
        }
    }

    fn get(&self, key: &Value) -> Option<T> {
        if is_number(key) {
            let id = int(key);
            let find = || (self.by_id)(id);
            return self.ids.borrow_mut().entry(id).or_insert_with(find).clone();
        }
        if !is_string(key) {
            return None;
        }
        let name = text(key);
        if let Some(property) = self.names.borrow().get(&name) {
            return property.clone();
        }
        let property = (self.by_name)(&name);
        self.names.borrow_mut().insert(name, property.clone());
        property
    }
}

/// スキンプレビュー中に止める、設定・タイマーの変更とイベント
const STATE_WRITE: &str = "lua main_state write";

/// 登録先の表
#[derive(Clone, Copy)]
pub struct Exporter<'a> {
    pub lua: &'a Lua,
    pub table: &'a Table,
}

impl Exporter<'_> {
    pub fn value(self, name: &str, value: impl IntoLua) -> Result<()> {
        self.table.set(name, value)
    }

    pub fn function<A: FromLuaMulti, R: IntoLuaMulti>(
        self,
        name: &str,
        run: impl Fn(&Lua, A) -> Result<R> + 'static,
    ) -> Result<()> {
        self.table.set(name, self.lua.create_function(run)?)
    }

    /// 引数のない、画面を読むだけの関数
    fn reader<R: IntoLuaMulti + 'static>(self, name: &str, run: fn(StateRef) -> R) -> Result<()> {
        self.function(name, move |_, ()| read(run))
    }

    /// 音の設定を読む関数
    fn audio_reader<R: IntoLuaMulti + 'static>(
        self,
        name: &str,
        run: fn(&AudioConfig, Arguments) -> Result<R>,
    ) -> Result<()> {
        self.function(name, move |_, arguments: Values| {
            let arguments = Arguments::from(arguments);
            read(|state| run(&state.main.config.audio, arguments))?
        })
    }

    /// 音の設定を変える関数。引数が正しくないか、スキンプレビュー中なら、`false` を返して何もしない
    fn audio_writer(
        self,
        name: &str,
        prepare: fn(Arguments) -> Result<Option<AudioChange>>,
    ) -> Result<()> {
        self.function(name, move |_, arguments: Values| {
            if preview_guard::blocks(STATE_WRITE) {
                return Ok(false);
            }
            let action = prepare(Arguments::from(arguments))?;
            let is_valid = action.is_some();
            if let Some(action) = action {
                change(move |state| {
                    let audio = std::sync::Arc::clone(&state.main.audio);
                    action(&mut state.main.config.audio, &*audio);
                })?;
            }
            Ok(is_valid)
        })
    }
}

type AudioChange = Box<dyn FnOnce(&mut AudioConfig, &dyn AudioDriver)>;
type Values = (Value, Value, Value);
/// 足りない引数は nil
type Arguments = [Value; 3];

fn slot(value: &Value) -> Result<Option<usize>> {
    index(value, EffectSettings::SLOTS)
}

fn index(value: &Value, count: usize) -> Result<Option<usize>> {
    let index = usize::try_from(check_int(value)?).ok();
    Ok(index.filter(|&index| index < count))
}

/// 整数で `0..=maximum` の数
fn input_index(value: &Value, maximum: usize) -> Option<usize> {
    let number = number(value)?;
    let is_index = number.fract() == 0.0 && (0.0..=maximum as f64).contains(&number);
    is_index.then_some(number as usize)
}

fn key_code(value: &Value) -> Option<i32> {
    if is_number(value) {
        return input_index(value, 255).map(|key| key as i32);
    }
    let name = text(value).to_uppercase();
    let is_label = |key: &i32| keys::name(*key).is_some_and(|label| label.to_uppercase() == name);
    let code = keys::from_constant(&name).or_else(|| (0..=255).rev().find(is_label));
    code.filter(|key| (0..=255).contains(key))
}

/// スキンの元の大きさでのマウスの位置。原点は左下
fn cursor(state: StateRef) -> (f64, f64) {
    let devices = &state.main.devices;
    let (width, height) = devices.screen;
    if width <= 0 || height <= 0 {
        return (0.0, 0.0);
    }
    let position = (
        f64::from(devices.cursor.0),
        f64::from(height - devices.cursor.1),
    );
    let (skin_width, skin_height) = state.main.skin.source_size;
    if skin_width <= 0.0 || skin_height <= 0.0 {
        return position;
    }
    (
        position.0 * f64::from(skin_width) / f64::from(width),
        position.1 * f64::from(skin_height) / f64::from(height),
    )
}

/// プレイ中の譜面の保存記録
fn record(state: StateRef, get: fn(&ChartRecords) -> Option<i32>) -> Option<i32> {
    state.screen.play()?;
    get(state.score().records()?)
}

fn gauge(state: StateRef) -> f64 {
    if let Some(result) = state.screen.result() {
        return result.display_gauge_value(state.main).into();
    }
    let parts = state.play_parts();
    parts.map_or(0.0, |parts| parts.gauge(0).value().into())
}

fn gauge_type(state: StateRef) -> i32 {
    if let Some(result) = state.screen.result() {
        return result.gauge_type();
    }
    let parts = state.play_parts();
    parts.map_or(0, |parts| parts.gauge(0).gauge_type() as i32)
}

pub fn export(exporter: Exporter, paths: &SkinPaths) -> Result<()> {
    export_properties(exporter)?;
    export_timers(exporter)?;
    export_input(exporter)?;
    export_score(exporter)?;
    export_audio_settings(exporter)?;
    export_sounds(exporter, paths)
}

fn export_properties(exporter: Exporter) -> Result<()> {
    let options = Lookup::new(BooleanProperty::from_id, BooleanProperty::from_name);
    exporter.function("option", move |_, key: Value| {
        let property = options.get(&key);
        read(|state| property.is_some_and(|property| property.get(state)))
    })?;
    let integers = Lookup::new(property::integer::by_id, property::integer::by_name);
    let integers = Rc::new(integers);
    let get = move |key: &Value| {
        let property = integers.get(key);
        read(|state| property.map_or(0, |property| integer_property(property(state))))
    };
    let get = Rc::new(get);
    let get_all = Rc::clone(&get);
    exporter.function("number", move |_, key: Value| get(&key))?;
    exporter.function("numbers", move |_, keys: Variadic<Value>| {
        let numbers = keys.iter().map(|key| get_all(key));
        numbers.collect::<Result<Variadic<i32>>>()
    })?;
    let floats = Lookup::new(property::float::by_id, property::float::by_name);
    exporter.function("float_number", move |_, key: Value| {
        let property = floats.get(&key);
        read(|state| property.map_or(0.0, |property| values::float_property(property(state))))
    })?;
    let texts = Lookup::new(property::string::by_id, property::string::by_name);
    exporter.function("text", move |_, key: Value| {
        let property = texts.get(&key);
        read(|state| property.map_or(String::new(), |property| property(state)))
    })?;
    exporter.function("offset", |lua, id: Value| {
        let id = usize::try_from(int(&id)).ok();
        let offset = read(|state| Some(*state.main.offsets.get(id?)?))?;
        let offset = offset.ok_or_else(|| Error::runtime("unknown offset"))?;
        let table = lua.create_table()?;
        for (name, value) in [
            ("x", offset.x),
            ("y", offset.y),
            ("w", offset.w),
            ("h", offset.h),
            ("r", offset.r),
            ("a", offset.a),
        ] {
            table.set(name, value)?;
        }
        Ok(table)
    })?;
    exporter.function("event_index", |_, id: Value| {
        let property = property::integer::image_index_by_id(int(&id));
        read(|state| property.map_or(0, |property| integer_property(property(state))))
    })?;
    exporter.function("event_exec", |_, (id, arg1, arg2): Values| {
        if preview_guard::blocks(STATE_WRITE) {
            return Ok(false);
        }
        let (id, arg1, arg2) = (int(&id), int(&arg1), int(&arg2));
        if !read(|state| state.main.skin_calls.execute_event(id, arg1, arg2))? {
            change(move |state| state.screen.execute_event(state.main, id, arg1, arg2))?;
        }
        Ok(true)
    })?;
    exporter.function("judge", |_, judge: Value| {
        let judge = usize::try_from(int(&judge)).ok();
        let count = |state: StateRef, judge| {
            state.screen.judge_count(judge, true) + state.screen.judge_count(judge, false)
        };
        read(|state| judge.map_or(0, |judge| count(state, judge)))
    })
}

fn export_timers(exporter: Exporter) -> Result<()> {
    exporter.value("timer_off_value", timer(None))?;
    exporter.function("timer", |_, id: Value| {
        read(|state| timer(state.main.timer.get(int(&id))))
    })?;
    exporter.function("timer_is_on", |_, id: Value| {
        read(|state| state.main.timer.is_on(int(&id)))
    })?;
    exporter.function("timer_is_off", |_, id: Value| {
        read(|state| !state.main.timer.is_on(int(&id)))
    })?;
    let elapsed = |id: &Value| {
        read(|state| {
            let timer = &state.main.timer;
            timer
                .get(int(id))
                .map(|time| timer.now_micro_time().wrapping_sub(time))
        })
    };
    exporter.function("timer_elapsed", move |_, id: Value| {
        Ok(elapsed(&id)?.unwrap_or(-1))
    })?;
    exporter.function("timer_elapsed_ms", move |_, id: Value| {
        Ok(elapsed(&id)?.map_or(-1, |time| time / 1000))
    })?;
    exporter.function("timer_elapsed_seconds", move |_, id: Value| {
        Ok(elapsed(&id)?.map_or(-1.0, |time| time as f64 / 1_000_000.0))
    })?;
    exporter.reader("time", |state| state.main.timer.now_micro_time())?;
    exporter.function("set_timer", |_, (id, time): (Value, Value)| {
        if preview_guard::blocks(STATE_WRITE) {
            return Ok(false);
        }
        let id = int(&id);
        if !is_timer_writable_by_skin(id) {
            return Err(Error::runtime(
                "指定されたタイマーはスキンから変更できません",
            ));
        }
        read(|state| state.main.timer.set_custom_timer(id, timer_micros(&time)))?;
        Ok(true)
    })
}

fn export_input(exporter: Exporter) -> Result<()> {
    for (name, is_just) in [("key_pressed", false), ("key_just_pressed", true)] {
        exporter.function(name, move |_, key: Value| {
            let key = key_code(&key);
            read(|state| {
                let devices = &state.main.devices;
                let is_pressed = |key| match is_just {
                    true => devices.is_key_just_pressed(key),
                    false => devices.is_key_pressed(key),
                };
                !devices.is_overlay && key.is_some_and(is_pressed)
            })
        })?;
    }
    for (name, is_just) in [("mouse_pressed", false), ("mouse_just_pressed", true)] {
        exporter.function(name, move |_, button: Value| {
            let button = input_index(&button, 4);
            read(|state| {
                let devices = &state.main.devices;
                let buttons = match is_just {
                    true => &devices.just_pressed_buttons,
                    false => &devices.buttons,
                };
                !devices.is_overlay && button.is_some_and(|button| buttons[button])
            })
        })?;
    }
    exporter.function("input_pressed", |_, key: Value| {
        let key = input_index(&key, crate::input::KeyStates::KEYS - 1);
        read(|state| key.is_some_and(|key| state.main.input.is_pressed(key)))
    })?;
    exporter.reader("start_pressed", |state| {
        state.main.input.is_start_pressed(None)
    })?;
    exporter.reader("select_pressed", |state| {
        state.main.input.is_select_pressed(None)
    })?;
    exporter.reader("mouse_x", |state| cursor(state).0)?;
    exporter.reader("mouse_y", |state| cursor(state).1)?;
    exporter.reader("screen_width", |state| state.main.devices.screen.0)?;
    exporter.reader("screen_height", |state| state.main.devices.screen.1)
}

fn export_score(exporter: Exporter) -> Result<()> {
    exporter.reader("rate", |state| state.score().now_rate())?;
    exporter.reader("exscore", |state| state.score().exscore())?;
    exporter.reader("rate_best", |state| state.score().best().now_rate)?;
    exporter.reader("exscore_best", |state| state.score().best().score)?;
    exporter.reader("clear_best", |state| {
        record(state, |record| Some(record.clear.id()))
    })?;
    exporter.reader("minbp_best", |state| record(state, |record| record.min_bp))?;
    exporter.reader("maxcombo_best", |state| {
        record(state, |record| record.max_combo)
    })?;
    exporter.reader("playcount", |state| {
        record(state, |record| Some(record.play_count))
    })?;
    exporter.reader("clearcount", |state| {
        record(state, |record| Some(record.clear_count))
    })?;
    exporter.reader("rate_rival", |state| {
        let is_available = state.is_target_available();
        is_available.then(|| state.score().rival().rate)
    })?;
    exporter.reader("exscore_rival", |state| {
        let is_available = state.is_target_available();
        is_available.then(|| state.score().rival().score)
    })?;
    exporter.reader("gauge", gauge)?;
    exporter.reader("gauge_type", gauge_type)
}

fn export_audio_settings(exporter: Exporter) -> Result<()> {
    exporter.audio_reader("volume_sys", |config, _| Ok(config.systemvolume))?;
    exporter.audio_reader("volume_key", |config, _| Ok(config.keyvolume))?;
    exporter.audio_reader("volume_bg", |config, _| Ok(config.bgvolume))?;
    exporter.audio_writer("set_volume_sys", |[volume, ..]| {
        let volume = float(&volume);
        Ok(Some(Box::new(move |config, _| {
            config.systemvolume = volume
        })))
    })?;
    exporter.audio_writer("set_volume_key", |[volume, ..]| {
        let volume = float(&volume);
        Ok(Some(Box::new(move |config, _| config.keyvolume = volume)))
    })?;
    exporter.audio_writer("set_volume_bg", |[volume, ..]| {
        let volume = float(&volume);
        Ok(Some(Box::new(move |config, _| config.bgvolume = volume)))
    })?;

    // MASTERイコライザー。バンド番号は0始まり(LR2の EQ#0 - EQ#6 と同じ)、ゲインはdB
    exporter.reader("equalizer_supported", |state| {
        state.main.audio.is_equalizer_supported()
    })?;
    exporter.audio_reader(
        "equalizer_enabled",
        |config, _| Ok(config.equalizer_enabled),
    )?;
    exporter.function("equalizer_bands", |_, ()| Ok(EqualizerSettings::BANDS))?;
    exporter.function("equalizer_frequency", |_, band: Value| {
        let band = index(&band, EqualizerSettings::BANDS)?;
        Ok(band.map(EqualizerSettings::band_frequency))
    })?;
    exporter.audio_reader("equalizer_gain", |config, [band, ..]| {
        let band = index(&band, EqualizerSettings::BANDS)?;
        Ok(band.map_or(0.0, |band| config.equalizer_gain(band)))
    })?;
    exporter.audio_writer("set_equalizer_enabled", |[is_enabled, ..]| {
        let is_enabled = boolean(&is_enabled);
        Ok(Some(Box::new(move |config, driver| {
            equalizer_control::set_enabled(config, Some(driver), is_enabled);
        })))
    })?;
    exporter.audio_writer("set_equalizer_gain", |[band, gain, _]| {
        let (band, gain) = (index(&band, EqualizerSettings::BANDS)?, float(&gain));
        Ok(band.map(|band| -> AudioChange {
            Box::new(move |config, driver| {
                equalizer_control::set_gain(config, Some(driver), band, gain);
            })
        }))
    })?;
    exporter.audio_writer("reset_equalizer", |_| {
        Ok(Some(Box::new(|config, driver| {
            equalizer_control::reset(config, Some(driver));
        })))
    })?;

    // FX#0 - FX#2。スロット番号は0始まり。種類・対象は LR2 のボタンと同じ序数、パラメータは 0 - 100
    exporter.reader("effect_supported", |state| {
        state.main.audio.is_effect_supported()
    })?;
    exporter.function("effect_slots", |_, ()| Ok(EffectSettings::SLOTS))?;
    exporter.audio_reader("effect_enabled", |config, [value, ..]| {
        Ok(slot(&value)?.is_some_and(|slot| config.is_effect_enabled(slot)))
    })?;
    exporter.audio_reader("effect_type", |config, [value, ..]| {
        Ok(slot(&value)?.map(|slot| config.effect_type(slot)))
    })?;
    exporter.audio_reader("effect_target", |config, [value, ..]| {
        Ok(slot(&value)?.map(|slot| config.effect_target(slot)))
    })?;
    exporter.audio_reader("effect_param", |config, [value, param, _]| {
        let param = index(&param, EffectSettings::PARAMS)?;
        let position = slot(&value)?.zip(param);
        Ok(position.map(|(slot, param)| config.effect_param(slot, param)))
    })?;
    exporter.audio_writer("set_effect_enabled", |[value, is_enabled, _]| {
        let is_enabled = boolean(&is_enabled);
        Ok(slot(&value)?.map(|slot| -> AudioChange {
            Box::new(move |config, driver| {
                effect_control::set_enabled(config, Some(driver), slot, is_enabled);
            })
        }))
    })?;
    exporter.audio_writer("set_effect_type", |[value, kind, _]| {
        let position = slot(&value)?.zip(index(&kind, EffectType::ALL.len())?);
        Ok(position.map(|(slot, kind)| -> AudioChange {
            Box::new(move |config, driver| {
                effect_control::set_type(config, Some(driver), slot, kind as i32);
            })
        }))
    })?;
    exporter.audio_writer("set_effect_target", |[value, target, _]| {
        let position = slot(&value)?.zip(index(&target, EffectTarget::ALL.len())?);
        Ok(position.map(|(slot, target)| -> AudioChange {
            Box::new(move |config, driver| {
                effect_control::set_target(config, Some(driver), slot, target as i32);
            })
        }))
    })?;
    exporter.audio_writer("set_effect_param", |[position, param, value]| {
        let position = slot(&position)?.zip(index(&param, EffectSettings::PARAMS)?);
        let value = match position {
            Some(_) => check_int(&value)?,
            None => 0,
        };
        Ok(position.map(|(slot, param)| -> AudioChange {
            Box::new(move |config, driver| {
                effect_control::set_param(config, Some(driver), slot, param, value);
            })
        }))
    })
}

fn export_sounds(exporter: Exporter, paths: &SkinPaths) -> Result<()> {
    let set = |name: &str, run: fn(StateRef, &SoundFile, &Value)| {
        let paths = paths.clone();
        exporter.function(name, move |_, (path, volume): (Value, Value)| {
            if preview_guard::blocks("lua audio") {
                return Ok(false);
            }
            let path = paths.resolve(&text(&path)).map_err(Error::runtime)?;
            let file = SoundFile::from(Path::new(&path));
            read(|state| run(state, &file, &volume))?;
            Ok(true)
        })
    };
    set("audio_play", |state, file, volume| {
        state
            .main
            .audio
            .play_file(file, sound_volume(state, volume), false);
    })?;
    set("audio_loop", |state, file, volume| {
        state
            .main
            .audio
            .play_file(file, sound_volume(state, volume), true);
    })?;
    set("audio_preload", |state, file, _| {
        state.main.audio.play_file(file, 0.0, false);
    })?;
    set("audio_stop", |state, file, _| {
        state.main.audio.stop_file(file)
    })?;
    set("audio_dispose", |state, file, _| {
        state.main.audio.dispose_file(file);
    })
}

fn sound_volume(state: StateRef, volume: &Value) -> f32 {
    let volume = if volume.is_nil() { 1.0 } else { float(volume) };
    state.main.config.audio.systemvolume * volume.clamp(0.0, 2.0)
}

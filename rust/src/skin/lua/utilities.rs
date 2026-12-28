//! `timer_util` と `event_util`

use std::cell::Cell;
use std::rc::Rc;

use mlua::{Function, Lua, Result, Table, Value};

use super::current_state::read;
use super::values::{boolean, int, long, timer, timer_micros};

fn now() -> Result<i64> {
    read(|state| state.main.timer.now_micro_time())
}

pub fn export_timers(lua: &Lua, table: &Table) -> Result<()> {
    // ONになってからの経過時間(マイクロ秒)。OFFなら 0
    let elapsed = |_: &Lua, value: Value| match timer_micros(&value) {
        Some(time) => Ok(now()? - time),
        None => Ok(0),
    };
    table.set("now_timer", lua.create_function(elapsed)?)?;
    let is_on = |_: &Lua, value: Value| Ok(timer_micros(&value).is_some());
    table.set("is_timer_on", lua.create_function(is_on)?)?;
    let is_off = |_: &Lua, value: Value| Ok(timer_micros(&value).is_none());
    table.set("is_timer_off", lua.create_function(is_off)?)?;

    // ID指定のタイマーを観測するタイマー関数を作成する
    let function = |lua: &Lua, id: Value| {
        let id = int(&id);
        lua.create_function(move |_, ()| read(|state| timer(state.main.timer.get(id))))
    };
    table.set("timer_function", lua.create_function(function)?)?;

    // 与えられた関数の結果がtrueになった瞬間にON、falseになった瞬間にOFFになるタイマー関数を作成する
    let observe = |lua: &Lua, function: Function| {
        let time = Cell::new(None);
        lua.create_function(move |_, ()| {
            let is_on = boolean(&function.call::<Value>(())?);
            time.set(match time.get() {
                _ if !is_on => None,
                None => Some(now()?),
                time => time,
            });
            Ok(timer(time.get()))
        })
    };
    table.set("timer_observe_boolean", lua.create_function(observe)?)?;

    // 受動的なタイマーを生成し、タイマー関数と、ON/OFFにするイベント関数を返す
    let passive = |lua: &Lua, ()| {
        let time = Rc::new(Cell::new(None));
        let table = lua.create_table()?;
        let value = Rc::clone(&time);
        let function = move |_: &Lua, ()| Ok(timer(value.get()));
        table.set("timer", lua.create_function(function)?)?;
        let value = Rc::clone(&time);
        let turn_on = move |_: &Lua, ()| {
            if value.get().is_none() {
                value.set(Some(now()?));
            }
            Ok(true)
        };
        table.set("turn_on", lua.create_function(turn_on)?)?;
        let value = Rc::clone(&time);
        let reset = move |_: &Lua, ()| {
            value.set(Some(now()?));
            Ok(true)
        };
        table.set("turn_on_reset", lua.create_function(reset)?)?;
        let turn_off = move |_: &Lua, ()| {
            time.set(None);
            Ok(true)
        };
        table.set("turn_off", lua.create_function(turn_off)?)?;
        Ok(table)
    };
    table.set("new_passive_timer", lua.create_function(passive)?)
}

/// `observed` の結果が `is_on` に当てはまるようになった瞬間に、`action` を実行するイベントを作る関数
fn turn_observer(lua: &Lua, is_on: fn(&Value) -> bool) -> Result<Function> {
    lua.create_function(move |lua, (observed, action): (Function, Function)| {
        let was_on = Cell::new(false);
        lua.create_function(move |_, ()| {
            let is_on = is_on(&observed.call(())?);
            if was_on.replace(is_on) != is_on && is_on {
                action.call::<Value>(())?;
            }
            Ok(true)
        })
    })
}

pub fn export_events(lua: &Lua, table: &Table) -> Result<()> {
    table.set("event_observe_turn_true", turn_observer(lua, boolean)?)?;
    let is_on = |value: &Value| timer_micros(value).is_some();
    table.set("event_observe_timer_on", turn_observer(lua, is_on)?)?;
    let is_off = |value: &Value| timer_micros(value).is_none();
    table.set("event_observe_timer_off", turn_observer(lua, is_off)?)?;

    // タイマーが設定された瞬間に特定の処理を実行するイベントを作成する
    let observe = |lua: &Lua, (timer, action): (Function, Function)| {
        let last = Cell::new(None);
        lua.create_function(move |_, ()| {
            let time = timer_micros(&timer.call(())?);
            if time.is_some() && time != last.get() {
                last.set(time);
                action.call::<Value>(())?;
            }
            Ok(true)
        })
    };
    table.set("event_observe_timer", lua.create_function(observe)?)?;

    // 実行間隔が与えられた値(ミリ秒)以上になるように制限されたイベントを作成する
    let limit = |lua: &Lua, (interval, action): (Value, Function)| {
        let interval = long(&interval);
        let last = Cell::new(None);
        lua.create_function(move |_, ()| {
            let now = now()?;
            if last
                .get()
                .is_none_or(|last| (now - last) / 1000 >= interval)
            {
                last.set(Some(now));
                action.call::<Value>(())?;
            }
            Ok(true)
        })
    };
    table.set("event_min_interval", lua.create_function(limit)?)
}

//! `luajava` を使う古いスキンのための、限られたクラスの代わり

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use mlua::{Error, FromLuaMulti, IntoLuaMulti, Lua, Result, Table, Value, Variadic};

use super::current_state::read;
use super::files::split_lines;
use super::http::{self, Reply};
use super::skin_paths::SkinPaths;
use super::values::{check_int, check_number, check_text, string};
use crate::input::DeviceState;
use crate::input::keyboard::keys;
use crate::preview::preview_guard;

const CLASS_NAME: &str = "__legacy_class";
/// ディレクトリの一覧に載せるファイルの数の上限
const MAX_FILES: usize = 4096;

fn denied(message: impl std::fmt::Display) -> Error {
    Error::runtime(format!("Legacy Lua skin {message}"))
}

fn method<A: FromLuaMulti, R: IntoLuaMulti>(
    lua: &Lua,
    table: &Table,
    name: &str,
    run: impl Fn(&Lua, A) -> Result<R> + 'static,
) -> Result<()> {
    table.set(name, lua.create_function(run)?)
}

/// `luajava` と、メタテーブルを読むだけの `debug` を加える
pub fn install(lua: &Lua, paths: &SkinPaths) -> Result<()> {
    let luajava = lua.create_table()?;
    method(lua, &luajava, "bindClass", |lua, name: Value| {
        let name = check_text(&name)?;
        match name.as_str() {
            "com.badlogic.gdx.Gdx" => gdx(lua),
            "com.badlogic.gdx.Input" => input_class(lua),
            "com.badlogic.gdx.controllers.Controllers" => controllers(lua),
            "com.badlogic.gdx.controllers.Controller" | "java.io.File" => {
                let class = lua.create_table()?;
                class.set(CLASS_NAME, name)?;
                Ok(class)
            }
            _ => Err(denied(format!("class access denied: {name}"))),
        }
    })?;
    let skin = paths.clone();
    method(
        lua,
        &luajava,
        "new",
        move |lua, (class, path): (Value, Value)| {
            let class = class
                .as_table()
                .ok_or_else(|| denied("constructor access denied"))?;
            let name: Option<String> = class.get(CLASS_NAME)?;
            if name.as_deref() != Some("java.io.File") {
                let name = name.unwrap_or_default();
                return Err(denied(format!("constructor access denied: {name}")));
            }
            file(lua, &skin, &check_text(&path)?)
        },
    )?;
    let skin = paths.clone();
    method(
        lua,
        &luajava,
        "newInstance",
        move |lua, (class, argument): (Value, Value)| match check_text(&class)?.as_str() {
            "java.io.File" => file(lua, &skin, &check_text(&argument)?).map(Value::Table),
            "java.net.URL" => url(lua, check_text(&argument)?).map(Value::Table),
            "java.io.InputStreamReader" => Ok(argument),
            "java.io.BufferedReader" if argument.is_table() => Ok(argument),
            "java.io.BufferedReader" => Err(denied("reader access denied")),
            name => Err(denied(format!("constructor access denied: {name}"))),
        },
    )?;
    let debug = lua.create_table()?;
    let globals = lua.globals();
    debug.set("getmetatable", globals.get::<Value>("getmetatable")?)?;
    let loaded: Table = globals.get::<Table>("package")?.get("loaded")?;
    for (name, table) in [("luajava", luajava), ("debug", debug)] {
        loaded.set(name, &table)?;
        globals.set(name, table)?;
    }
    Ok(())
}

fn file(lua: &Lua, paths: &SkinPaths, path: &str) -> Result<Table> {
    file_at(lua, paths, paths.resolve(path).map_err(Error::runtime)?)
}

fn file_at(lua: &Lua, paths: &SkinPaths, path: PathBuf) -> Result<Table> {
    let table = lua.create_table()?;
    let text = path.to_string_lossy().replace('\\', "/");
    let to_string = lua.create_function(move |lua, _: Value| string(lua, &text))?;
    let metatable = lua.create_table()?;
    metatable.set("__tostring", &to_string)?;
    table.set_metatable(Some(metatable))?;
    table.set("getPath", to_string)?;
    let name = path.file_name().unwrap_or_default();
    let name = name.to_string_lossy().into_owned();
    method(lua, &table, "getName", move |lua, _: Value| {
        string(lua, &name)
    })?;
    // 使うときにもう一度、リンクに変わっていないかを確かめる
    let checked = |paths: &SkinPaths, path: &Path| paths.resolve(&path.to_string_lossy());
    for (name, test) in [
        ("isFile", Path::is_file as fn(&Path) -> bool),
        ("isDirectory", Path::is_dir),
    ] {
        let (skin, path) = (paths.clone(), path.clone());
        method(lua, &table, name, move |_, _: Value| {
            let path = checked(&skin, &path).map_err(Error::runtime)?;
            Ok(test(&path))
        })?;
    }
    let (skin, directory) = (paths.clone(), path.clone());
    method(lua, &table, "mkdir", move |_, _: Value| {
        let path = checked(&skin, &directory);
        Ok(path.is_ok_and(|path| {
            preview_guard::blocks("lua file write") || fs::create_dir(path).is_ok()
        }))
    })?;
    let skin = paths.clone();
    method(lua, &table, "listFiles", move |lua, _: Value| {
        let list = || -> io::Result<Vec<PathBuf>> {
            let directory = checked(&skin, &path).map_err(io::Error::other)?;
            let entries = fs::read_dir(directory)?;
            let files = entries.map(|entry| Ok(entry?.path()));
            let files = files.collect::<io::Result<Vec<_>>>()?;
            let files = files.into_iter().filter(|file| !file.is_symlink());
            Ok(files.collect())
        };
        let files = list().ok().filter(|files| files.len() <= MAX_FILES);
        let Some(files) = files else { return Ok(None) };
        let files = files.into_iter().map(|path| file_at(lua, &skin, path));
        let files = files.collect::<Result<Vec<_>>>()?;
        lua.create_sequence_from(files).map(Some)
    })?;
    Ok(table)
}

struct Connection {
    url: String,
    timeout: Duration,
    max_bytes: usize,
    reply: Option<Reply>,
}

impl Connection {
    /// 初めて要るときに読み込む
    fn reply(&mut self) -> Result<&mut Reply> {
        if self.reply.is_none() {
            let reply = http::fetch_any(&self.url, self.timeout, self.max_bytes);
            let reply = reply.map_err(|error| denied(format!("HTTP connection failed: {error}")));
            self.reply = Some(reply?);
        }
        Ok(self.reply.as_mut().expect("just read"))
    }
}

fn url(lua: &Lua, url: String) -> Result<Table> {
    let connection = Rc::new(RefCell::new(Connection {
        url,
        timeout: http::timeout(http::DEFAULT_TIMEOUT_MS),
        max_bytes: http::DEFAULT_MAX_BYTES,
        reply: None,
    }));
    let table = lua.create_table()?;
    method(lua, &table, "openConnection", move |lua, _: Value| {
        open_connection(lua, &connection)
    })?;
    Ok(table)
}

fn open_connection(lua: &Lua, connection: &Rc<RefCell<Connection>>) -> Result<Table> {
    let table = lua.create_table()?;
    let shared = Rc::clone(connection);
    method(
        lua,
        &table,
        "setResponseLimitBytes",
        move |_, (_, limit): (Value, Value)| {
            let limit = http::checked_limit(check_number(&limit)?);
            shared.borrow_mut().max_bytes = limit.map_err(Error::external)?;
            Ok(())
        },
    )?;
    method(
        lua,
        &table,
        "setRequestMethod",
        |_, (_, name): (Value, Value)| match check_text(&name)?.as_str() {
            "GET" => Ok(()),
            name => Err(denied(format!("HTTP method denied: {name}"))),
        },
    )?;
    let shared = Rc::clone(connection);
    method(
        lua,
        &table,
        "setConnectTimeout",
        move |_, (_, timeout): (Value, Value)| {
            shared.borrow_mut().timeout = http::timeout(check_int(&timeout)?);
            Ok(())
        },
    )?;
    let shared = Rc::clone(connection);
    method(lua, &table, "connect", move |_, _: Value| {
        shared.borrow_mut().reply().map(|_| ())
    })?;
    let shared = Rc::clone(connection);
    method(lua, &table, "getResponseCode", move |_, _: Value| {
        Ok(shared.borrow_mut().reply()?.status)
    })?;
    let shared = Rc::clone(connection);
    method(lua, &table, "getInputStream", move |lua, _: Value| {
        let mut connection = shared.borrow_mut();
        let reply = connection.reply()?;
        if reply.status >= 400 {
            return Err(denied(format!(
                "HTTP read failed: HTTP status {}",
                reply.status
            )));
        }
        let body = http::body_text(&std::mem::take(&mut reply.body));
        lines(lua, &body)
    })?;
    Ok(table)
}

fn lines(lua: &Lua, body: &str) -> Result<Table> {
    let lines = split_lines(body).into_iter().map(str::to_owned);
    let lines = Rc::new(RefCell::new(lines.collect::<VecDeque<_>>()));
    let table = lua.create_table()?;
    let shared = Rc::clone(&lines);
    method(lua, &table, "close", move |_, _: Value| {
        shared.borrow_mut().clear();
        Ok(())
    })?;
    method(lua, &table, "readLine", move |_, _: Value| {
        Ok(lines.borrow_mut().pop_front())
    })?;
    Ok(table)
}

fn devices<T>(run: impl FnOnce(&DeviceState) -> T) -> Result<T> {
    read(|state| run(&state.main.devices))
}

fn last_int(arguments: &[Value]) -> Result<i32> {
    check_int(arguments.last().unwrap_or(&Value::Nil))
}

fn gdx(lua: &Lua) -> Result<Table> {
    let graphics = lua.create_table()?;
    method(lua, &graphics, "getWidth", |_, _: Value| {
        devices(|devices| devices.screen.0)
    })?;
    method(lua, &graphics, "getHeight", |_, _: Value| {
        devices(|devices| devices.screen.1)
    })?;
    let input = lua.create_table()?;
    method(
        lua,
        &input,
        "isKeyPressed",
        |_, arguments: Variadic<Value>| {
            let key = last_int(&arguments)?;
            // -1 はどれかのキー
            devices(|devices| devices.is_key_pressed(key) || key == -1 && !devices.keys.is_empty())
        },
    )?;
    method(
        lua,
        &input,
        "isKeyJustPressed",
        |_, arguments: Variadic<Value>| {
            let key = last_int(&arguments)?;
            devices(|devices| devices.is_key_just_pressed(key))
        },
    )?;
    method(
        lua,
        &input,
        "isButtonPressed",
        |_, arguments: Variadic<Value>| {
            let button = usize::try_from(last_int(&arguments)?).ok();
            devices(|devices| {
                let button = button.and_then(|button| devices.buttons.get(button));
                button.copied().unwrap_or(false)
            })
        },
    )?;
    type Reading = fn(&DeviceState) -> i32;
    let numbers: [(&str, Reading); 4] = [
        ("getX", |devices| devices.cursor.0),
        ("getY", |devices| devices.cursor.1),
        ("getDeltaX", |devices| devices.cursor_delta.0),
        ("getDeltaY", |devices| devices.cursor_delta.1),
    ];
    for (name, get) in numbers {
        method(lua, &input, name, move |_, _: Value| devices(get))?;
    }
    let table = lua.create_table()?;
    table.set("graphics", graphics)?;
    table.set("input", input)?;
    Ok(table)
}

fn input_class(lua: &Lua) -> Result<Table> {
    let metatable = lua.create_table()?;
    method(
        lua,
        &metatable,
        "__index",
        |_, (_, name): (Value, Value)| {
            let name = check_text(&name)?;
            let constant = keys::from_constant(&name.to_uppercase());
            Ok(constant.or_else(|| keys::from_name(&name)))
        },
    )?;
    let names = lua.create_table()?;
    names.set_metatable(Some(metatable))?;
    let buttons = lua.create_table()?;
    let names_of_buttons = ["LEFT", "RIGHT", "MIDDLE", "BACK", "FORWARD"];
    for (button, name) in names_of_buttons.into_iter().enumerate() {
        buttons.set(name, button)?;
    }
    let table = lua.create_table()?;
    table.set("Keys", names)?;
    table.set("Buttons", buttons)?;
    Ok(table)
}

fn controllers(lua: &Lua) -> Result<Table> {
    let table = lua.create_table()?;
    method(lua, &table, "getControllers", |lua, _: Value| {
        let result = lua.create_table()?;
        result.set("size", devices(|devices| devices.controllers.len())?)?;
        method(lua, &result, "first", |lua, _: Value| {
            let name = devices(|devices| Some(devices.controllers.first()?.name.clone()))?;
            name.map(|name| controller(lua, name)).transpose()
        })?;
        Ok(result)
    })?;
    Ok(table)
}

fn controller(lua: &Lua, name: String) -> Result<Table> {
    let table = lua.create_table()?;
    let own_name = name.clone();
    method(
        lua,
        &table,
        "getButton",
        move |_, arguments: Variadic<Value>| {
            let button = last_int(&arguments)?;
            devices(|devices| {
                let mut controllers = devices.controllers.iter();
                let controller = controllers.find(|controller| controller.name == own_name);
                controller.is_some_and(|controller| controller.buttons.contains(&button))
            })
        },
    )?;
    method(lua, &table, "getName", move |lua, _: Value| {
        string(lua, &name)
    })?;
    Ok(table)
}

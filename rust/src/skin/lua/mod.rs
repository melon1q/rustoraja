//! スキンのスクリプト

mod current_state;
mod files;
mod http;
mod io;
mod key_log_api;
mod legacy;
mod runtime_api;
mod skin_paths;
mod state_api;
mod utilities;
pub mod values;

pub(crate) use files::split_lines;

use std::fs;
use std::path::Path;

use mlua::{
    Error, Function, IntoLuaMulti, Lua, LuaOptions, MultiValue, Result, StdLib, Table, Value,
};

use self::skin_paths::SkinPaths;
use self::state_api::Exporter;
use super::property::{
    BooleanProperty, Event, FloatProperty, IntegerProperty, StringProperty, TimerProperty, Writer,
};
use super::skin_config::Property;
use super::skin_files::{self, FileMap};
use super::skin_header::SkinHeader;
use crate::main_state::StateRef;

/// 機能をまとめて入れるモジュール
const MODULES: [&str; 3] = ["main_state", "timer_util", "event_util"];

/// `os` のうち、スキンに使わせない関数
const UNSAFE_OS: [&str; 6] = ["execute", "exit", "getenv", "remove", "rename", "tmpname"];

/// 一つのスキンのスクリプトを動かすもの
///
/// スクリプトは画面を読めるが、画面を変える操作は、今の描画の準備が終わってから実行する
pub struct SkinLua {
    lua: Lua,
    paths: SkinPaths,
    /// 機能をモジュールに入れず、そのままグローバル変数にするか
    is_global: bool,
    /// ファイルを変えたり、他のプログラムを動かしたりさせないか
    is_sandboxed: bool,
}

/// スクリプトの関数。画面と一緒に呼ぶ
#[derive(Clone)]
struct Script {
    /// 関数は Lua を生かしておかない
    _lua: Lua,
    function: Function,
}

impl Script {
    fn call(&self, state: StateRef, arguments: impl IntoLuaMulti) -> Option<Value> {
        match current_state::enter(state, || self.function.call(arguments)) {
            Ok(value) => Some(value),
            Err(error) => {
                log::warn!("Lua実行時の例外 : {error}");
                None
            }
        }
    }
}

impl SkinLua {
    pub fn new(is_global: bool) -> Result<Self> {
        Self::create(is_global, false)
    }

    /// ヘッダーを調べるためのもの。スキンのディレクトリを読むことしかできない
    pub fn sandboxed(is_global: bool) -> Result<Self> {
        Self::create(is_global, true)
    }

    fn create(is_global: bool, is_sandboxed: bool) -> Result<Self> {
        let mut libraries = StdLib::COROUTINE
            | StdLib::TABLE
            | StdLib::STRING
            | StdLib::BIT
            | StdLib::MATH
            | StdLib::PACKAGE;
        if !is_sandboxed {
            libraries |= StdLib::OS;
        }
        let this = Self {
            lua: Lua::new_with(libraries, LuaOptions::default())?,
            paths: SkinPaths::default(),
            is_global,
            is_sandboxed,
        };
        this.replace_globals()?;
        this.replace_loaders()?;
        io::install(&this.lua, &this.paths, is_sandboxed)?;
        if !is_sandboxed {
            legacy::install(&this.lua, &this.paths)?;
        }
        if !is_global {
            // ヘッダ読み込み時に require("main_state") だけでエラーになると面倒なので、空のテーブルを入れておく
            for module in MODULES {
                this.set_module(module, this.lua.create_table()?)?;
            }
        }
        Ok(this)
    }

    fn replace_globals(&self) -> Result<()> {
        let globals = self.lua.globals();
        globals.set("_VERSION", "Luaj-jse 3.0.2")?;
        // 数の表記を LuaJ に合わせる。`..` での結合は Lua のまま
        let to_string: Function = globals.get("tostring")?;
        let function = self.lua.create_function(move |lua, value: Value| {
            if let Value::Integer(_) | Value::Number(_) = value {
                return values::string(lua, &values::text(&value));
            }
            to_string.call(value)
        })?;
        globals.set("tostring", function)?;
        if let Some(os) = globals.get::<Option<Table>>("os")? {
            for name in UNSAFE_OS {
                os.set(name, Value::Nil)?;
            }
        }
        Ok(())
    }

    fn package(&self) -> Result<Table> {
        self.lua.globals().get("package")
    }

    fn set_module(&self, name: &str, table: Table) -> Result<()> {
        self.package()?.get::<Table>("loaded")?.set(name, table)
    }

    /// `require` などのファイルの読み込み。隔離していれば、スキンのディレクトリの中だけを読む
    fn replace_loaders(&self) -> Result<()> {
        let lua = &self.lua;
        let paths = self.paths.clone();
        let is_sandboxed = self.is_sandboxed;
        let locate = move |path: &str| {
            if is_sandboxed {
                paths.locate(path).ok()
            } else {
                Some(Path::new(path).to_path_buf())
            }
        };
        let locate = std::rc::Rc::new(locate);
        let package = self.package()?;
        package.set("loadlib", Value::Nil)?;
        package.set("cpath", "")?;
        let searchers: Table = package.get("searchers")?;
        for index in 3..=searchers.raw_len() {
            searchers.set(index, Value::Nil)?;
        }
        let find = std::rc::Rc::clone(&locate);
        let find = move |name: &str, templates: &str| {
            let name = name.replace('.', std::path::MAIN_SEPARATOR_STR);
            let templates = templates.split(';').filter(|template| !template.is_empty());
            let mut tried = String::new();
            for path in templates.map(|template| template.replace('?', &name)) {
                if find(&path).is_some_and(|path| path.is_file()) {
                    return std::result::Result::Ok(path);
                }
                tried += &format!("\n\tno file '{path}'");
            }
            Err(tried)
        };
        let find = std::rc::Rc::new(find);
        let search = std::rc::Rc::clone(&find);
        let function =
            lua.create_function(move |lua, (name, path): (String, String)| {
                match search(&name, &path) {
                    Ok(path) => path.into_lua_multi(lua),
                    Err(message) => io::failure(lua, &message),
                }
            })?;
        package.set("searchpath", function)?;
        let load = std::rc::Rc::clone(&locate);
        let function = lua.create_function(move |lua, name: String| {
            let package: Table = lua.globals().get("package")?;
            match find(&name, &package.get::<String>("path")?) {
                Ok(path) => {
                    let file = load(&path).unwrap_or_default();
                    (load_file(lua, &file, &path)?, path).into_lua_multi(lua)
                }
                Err(message) => message.into_lua_multi(lua),
            }
        })?;
        searchers.set(2, function)?;

        let globals = lua.globals();
        let load = move |lua: &Lua, path: &str| {
            let denied = || Error::runtime(format!("Lua sandbox access denied: {path}"));
            load_file(lua, &locate(path).ok_or_else(denied)?, path)
        };
        let loader = load.clone();
        let function = lua.create_function(move |lua, arguments: MultiValue| {
            let path = values::check_text(arguments.front().unwrap_or(&Value::Nil))?;
            let function = match loader(lua, &path) {
                Ok(function) => function,
                Err(error) => return io::failure(lua, &error.to_string()),
            };
            if let Some(Value::Table(environment)) = arguments.get(2) {
                function.set_environment(environment.clone())?;
            }
            function.into_lua_multi(lua)
        })?;
        globals.set("loadfile", function)?;
        let function = lua.create_function(move |lua, path: Value| {
            load(lua, &values::check_text(&path)?)?.call::<MultiValue>(())
        })?;
        globals.set("dofile", function)
    }

    /// スキンのファイルのあるディレクトリ
    pub fn set_directory(&self, directory: &Path) -> Result<()> {
        self.paths.set_root(directory);
        let directory = skin_paths::absolute(directory);
        let directory = directory.display();
        let package = self.package()?;
        let path = if self.is_sandboxed {
            format!("{directory}/?.lua;{directory}/?/init.lua")
        } else {
            format!("{};{directory}/?.lua", package.get::<String>("path")?)
        };
        package.set("path", path)
    }

    /// 画面を読む機能と、タイマーやイベントを作る機能を加える
    pub fn export_state(&self) -> Result<()> {
        let globals = self.lua.globals();
        let module = |name| -> Result<Table> {
            if self.is_global {
                return Ok(globals.clone());
            }
            let table = self.lua.create_table()?;
            self.set_module(name, table.clone())?;
            Ok(table)
        };
        let table = module(MODULES[0])?;
        let exporter = Exporter {
            lua: &self.lua,
            table: &table,
        };
        let allows_effects = !self.is_sandboxed;
        state_api::export(exporter, &self.paths)?;
        key_log_api::export(exporter)?;
        files::export(&self.lua, &table, &self.paths, allows_effects)?;
        http::export(&self.lua, &table, allows_effects)?;
        runtime_api::export(exporter, allows_effects)?;
        utilities::export_timers(&self.lua, &module(MODULES[1])?)?;
        utilities::export_events(&self.lua, &module(MODULES[2])?)
    }

    /// 選んだ設定を、グローバル変数 `skin_config` に入れる。
    /// Lua スキンは、これが nil ならヘッダーだけを返せばよい
    pub fn export_skin_config(
        &self,
        header: &SkinHeader,
        property: &Property,
        directory: &Path,
        files: &FileMap,
    ) -> Result<()> {
        let lua = &self.lua;
        let table = lua.create_table()?;
        let paths = lua.create_table()?;
        for file in &property.file {
            if let Some(name) = &file.name {
                paths.set(name.as_str(), file.path.as_deref())?;
            }
        }
        table.set("file_path", paths)?;
        let (directory, files) = (directory.to_path_buf(), files.clone());
        let get_path = move |_: &Lua, path: Value| {
            let path = skin_files::resolve_in(&directory, &values::text(&path), &files);
            Ok(path.to_string_lossy().into_owned())
        };
        table.set("get_path", lua.create_function(get_path)?)?;

        let (options, enabled) = (lua.create_table()?, lua.create_table()?);
        for option in &header.options {
            let selected = option.selected_option();
            options.set(option.name.as_str(), selected)?;
            enabled.push(selected)?;
        }
        table.set("option", options)?;
        table.set("enabled_options", enabled)?;

        let offsets = lua.create_table()?;
        for offset in &header.offsets {
            let mut stored = property.offset.iter();
            let stored = stored.find(|stored| stored.name.as_ref() == Some(&offset.name));
            let stored = stored.cloned().unwrap_or_default();
            let values = lua.create_table()?;
            for (name, value) in [
                ("x", stored.x),
                ("y", stored.y),
                ("w", stored.w),
                ("h", stored.h),
                ("r", stored.r),
                ("a", stored.a),
            ] {
                values.set(name, value)?;
            }
            offsets.set(offset.name.as_str(), values)?;
        }
        table.set("offset", offsets)?;

        // 保存値がなければデフォルト値
        let numbers = lua.create_table()?;
        for number in &header.numbers {
            let mut stored = property.number.iter();
            let stored = stored.find(|stored| stored.name.as_ref() == Some(&number.name));
            let value = stored.map_or(number.default, |stored| number.clamp(stored.value));
            numbers.set(number.name.as_str(), value)?;
        }
        table.set("number", numbers)?;
        lua.globals().set("skin_config", table)
    }

    /// ファイルを実行した結果
    pub fn run_file(&self, state: Option<StateRef>, path: &Path) -> Result<Value> {
        let name = path.to_string_lossy();
        if self.is_sandboxed {
            self.paths.locate(&name).map_err(Error::runtime)?;
        }
        let function = load_file(&self.lua, path, &name)?;
        match state {
            Some(state) => current_state::enter(state, || function.call(())),
            None => function.call(()),
        }
    }

    fn compile(&self, script: &str) -> Option<Script> {
        match self.lua.load(script).into_function() {
            Ok(function) => Some(self.script(function)),
            Err(error) => {
                log::warn!("Lua解析時の例外 : {error}");
                None
            }
        }
    }

    fn compile_expression(&self, script: &str) -> Option<Script> {
        self.compile(&format!("return {script}"))
    }

    fn script(&self, function: Function) -> Script {
        Script {
            _lua: self.lua.clone(),
            function,
        }
    }

    pub fn boolean_script(&self, script: &str) -> Option<BooleanProperty> {
        self.compile_expression(script).map(boolean)
    }

    pub fn boolean_function(&self, function: Function) -> BooleanProperty {
        boolean(self.script(function))
    }

    pub fn integer_script(&self, script: &str) -> Option<IntegerProperty> {
        self.compile_expression(script).map(integer)
    }

    pub fn integer_function(&self, function: Function) -> IntegerProperty {
        integer(self.script(function))
    }

    pub fn float_script(&self, script: &str) -> Option<FloatProperty> {
        self.compile_expression(script).map(float)
    }

    pub fn float_function(&self, function: Function) -> FloatProperty {
        float(self.script(function))
    }

    pub fn string_script(&self, script: &str) -> Option<StringProperty> {
        self.compile_expression(script).map(string)
    }

    pub fn string_function(&self, function: Function) -> StringProperty {
        string(self.script(function))
    }

    /// 関数を返すスクリプトならその関数を、そうでなければスクリプト自体を、毎フレーム呼ぶ
    pub fn timer_script(&self, script: &str, state: Option<StateRef>) -> Option<TimerProperty> {
        let script = self.compile_expression(script)?;
        let result = match state {
            Some(state) => current_state::enter(state, || script.function.call(())),
            None => script.function.call(()),
        };
        match result {
            Ok(Value::Function(function)) => Some(self.timer_function(function)),
            Ok(_) => Some(timer(script)),
            Err(error) => {
                log::warn!("Lua解析時の例外 : {error}");
                None
            }
        }
    }

    pub fn timer_function(&self, function: Function) -> TimerProperty {
        timer(self.script(function))
    }

    pub fn event_script(&self, script: &str) -> Option<Event> {
        self.compile(script).map(event)
    }

    pub fn event_function(&self, function: Function) -> Event {
        event(self.script(function))
    }

    pub fn float_writer_script(&self, script: &str) -> Option<Writer<f32>> {
        self.compile(script).map(writer)
    }

    pub fn float_writer_function(&self, function: Function) -> Writer<f32> {
        writer(self.script(function))
    }

    pub fn string_writer_script(&self, script: &str) -> Option<Writer<String>> {
        self.compile(script).map(writer)
    }

    pub fn string_writer_function(&self, function: Function) -> Writer<String> {
        writer(self.script(function))
    }
}

/// `name` はエラーに出すパス
fn load_file(lua: &Lua, path: &Path, name: &str) -> Result<Function> {
    let source = fs::read(path);
    let source = source.map_err(|error| Error::runtime(format!("load {name}: {error}")))?;
    let mut source = source.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&source);
    if source.starts_with(b"#") {
        let end = source.iter().position(|&byte| byte == b'\n');
        source = &source[end.unwrap_or(source.len())..];
    }
    // コンパイル済みのものは読まない
    if source.starts_with(b"\x1b") {
        return Err(Error::runtime(format!("load {name}: not a text chunk")));
    }
    let chunk = lua.load(source).set_name(format!("@{name}"));
    chunk.into_function()
}

fn boolean(script: Script) -> BooleanProperty {
    BooleanProperty::from_function(move |state| {
        let value = script.call(state, ());
        value.is_some_and(|value| values::boolean(&value))
    })
}

fn integer(script: Script) -> IntegerProperty {
    std::rc::Rc::new(move |state| {
        let value = script.call(state, ());
        let value = value.map_or(0, |value| values::int(&value));
        (value != i32::MIN).then_some(value)
    })
}

fn float(script: Script) -> FloatProperty {
    std::rc::Rc::new(move |state| {
        let value = script.call(state, ());
        let value = value.map_or(0.0, |value| values::float(&value));
        (value.to_bits() != 1).then_some(value)
    })
}

fn string(script: Script) -> StringProperty {
    std::rc::Rc::new(move |state| {
        let value = script.call(state, ());
        value.map_or(String::new(), |value| values::text(&value))
    })
}

fn timer(script: Script) -> TimerProperty {
    TimerProperty::Function(std::rc::Rc::new(move |state| {
        values::timer_micros(&script.call(state, ())?)
    }))
}

/// 引数はいつも一つだけ渡す
fn event(script: Script) -> Event {
    Event::from_function(move |state, argument, _| {
        script.call(state.as_ref(), argument);
    })
}

fn writer<T: mlua::IntoLua + 'static>(script: Script) -> Writer<T> {
    std::rc::Rc::new(move |state, value| {
        script.call(state.as_ref(), value);
    })
}

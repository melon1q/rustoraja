//! スキンのディレクトリの外に出られない `io`

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use mlua::{
    AnyUserData, Error, Function, IntoLuaMulti, Lua, MultiValue, Result, UserData, UserDataMethods,
    Value, Variadic,
};

use super::skin_paths::SkinPaths;
use super::values::{self, check_text, text};
use crate::preview::{PreviewSandbox, preview_guard};

/// 開いたファイル。内容はメモリーに置き、書き込みはすぐにファイルにも反映する
#[derive(Default)]
struct Contents {
    data: Vec<u8>,
    position: usize,
    is_writable: bool,
    /// 書き込みは、位置に関わらず最後に加える
    is_appending: bool,
    storage: Storage,
}

/// 書き込みを残す先
#[derive(Default)]
enum Storage {
    /// メモリーの上だけ
    #[default]
    None,
    File(File),
    /// スキンプレビューの仮想ファイル
    Preview(Arc<PreviewSandbox>, PathBuf),
}

impl Contents {
    fn memory() -> Self {
        Self {
            is_writable: true,
            ..Self::default()
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if !self.is_writable {
            return Err(io::Error::other("file is not writable"));
        }
        if self.is_appending {
            self.position = self.data.len();
        }
        if let Storage::File(file) = &mut self.storage {
            file.seek(SeekFrom::Start(self.position as u64))?;
            file.write_all(bytes)?;
        }
        let end = self.position + bytes.len();
        if self.data.len() < end {
            self.data.resize(end, 0);
        }
        self.data[self.position..end].copy_from_slice(bytes);
        self.position = end;
        self.store();
        Ok(())
    }

    /// 仮想ファイルの内容を置き換える
    fn store(&self) {
        if let Storage::Preview(sandbox, path) = &self.storage {
            sandbox.write_file(path, &self.data);
        }
    }

    fn rest(&self) -> &[u8] {
        self.data.get(self.position..).unwrap_or_default()
    }

    fn read_bytes(&mut self, count: usize) -> Option<Vec<u8>> {
        let rest = self.rest();
        let bytes = rest[..count.min(rest.len())].to_vec();
        self.position += bytes.len();
        (!bytes.is_empty()).then_some(bytes)
    }

    /// `\r` は、改行を残さないときだけ取り除く
    fn read_line(&mut self, keeps_end: bool) -> Option<Vec<u8>> {
        let rest = self.rest();
        if rest.is_empty() {
            return None;
        }
        let end = rest.iter().position(|&byte| byte == b'\n');
        let mut line = rest[..end.map_or(rest.len(), |end| end + 1)].to_vec();
        self.position += line.len();
        if !keeps_end {
            line.retain(|byte| !matches!(byte, b'\r' | b'\n'));
        }
        (end.is_some() || !line.is_empty()).then_some(line)
    }

    fn read_number(&mut self) -> Option<f64> {
        let rest = self.rest();
        let blank = rest.iter().take_while(|byte| byte.is_ascii_whitespace());
        let start = blank.count();
        let is_number = |byte: &&u8| byte.is_ascii_hexdigit() || b"xX+-.".contains(byte);
        let length = rest[start..].iter().take_while(is_number).count();
        let text = String::from_utf8_lossy(&rest[start..start + length]).into_owned();
        self.position += start + length;
        values::parse_number(&text)
    }

    fn read(&mut self, lua: &Lua, format: &Value) -> Result<Value> {
        let string = |bytes: Option<Vec<u8>>| match bytes {
            Some(bytes) => lua.create_string(bytes).map(Value::String),
            None => Ok(Value::Nil),
        };
        if let Value::Integer(_) | Value::Number(_) = format {
            let count = usize::try_from(values::long(format)).unwrap_or(0);
            if count == 0 && !self.rest().is_empty() {
                return string(Some(Vec::new()));
            }
            return string(self.read_bytes(count));
        }
        match text(format).trim_start_matches('*').chars().next() {
            Some('n') => Ok(self.read_number().map_or(Value::Nil, Value::Number)),
            Some('l') => string(self.read_line(false)),
            Some('L') => string(self.read_line(true)),
            Some('a') => {
                let length = self.rest().len();
                string(Some(self.read_bytes(length).unwrap_or_default()))
            }
            _ => Err(Error::runtime("bad argument: invalid format")),
        }
    }

    fn seek(&mut self, whence: &str, offset: i64) -> io::Result<usize> {
        let base = match whence {
            "set" => 0,
            "cur" => self.position,
            "end" => self.data.len(),
            _ => return Err(io::Error::other(format!("invalid seek option: {whence}"))),
        };
        let position = (base as i64).saturating_add(offset).max(0);
        self.position = position as usize;
        Ok(self.position)
    }
}

/// 閉じたら `None`
struct ScriptFile(RefCell<Option<Contents>>);

impl ScriptFile {
    fn with<T>(&self, run: impl FnOnce(&mut Contents) -> Result<T>) -> Result<T> {
        match &mut *self.0.borrow_mut() {
            Some(contents) => run(contents),
            None => Err(Error::runtime("attempt to use a closed file")),
        }
    }

    /// 最初に読めなかった書式で止める
    fn read(&self, lua: &Lua, formats: &[Value]) -> Result<MultiValue> {
        self.with(|contents| {
            if formats.is_empty() {
                let line = Value::String(lua.create_string("*l")?);
                return Ok(MultiValue::from_vec(vec![contents.read(lua, &line)?]));
            }
            let mut results = Vec::new();
            for format in formats {
                results.push(contents.read(lua, format)?);
                if results.last().is_some_and(Value::is_nil) {
                    break;
                }
            }
            Ok(MultiValue::from_vec(results))
        })
    }

    fn write(&self, values: &[Value]) -> Result<io::Result<()>> {
        for value in values {
            let written = if let Value::String(text) = value {
                self.with(|contents| Ok(contents.write(&text.as_bytes())))?
            } else {
                let text = check_text(value)?;
                self.with(|contents| Ok(contents.write(text.as_bytes())))?
            };
            if written.is_err() {
                return Ok(written);
            }
        }
        Ok(Ok(()))
    }
}

/// 失敗は、nil と理由にして返す
fn result(lua: &Lua, result: io::Result<impl IntoLuaMulti>) -> Result<MultiValue> {
    match result {
        Ok(value) => value.into_lua_multi(lua),
        Err(error) => failure(lua, &error.to_string()),
    }
}

pub fn failure(lua: &Lua, message: &str) -> Result<MultiValue> {
    (Value::Nil, message).into_lua_multi(lua)
}

fn lines(file: AnyUserData, formats: Vec<Value>, closes: bool, lua: &Lua) -> Result<Function> {
    file.borrow::<ScriptFile>()?.with(|_| Ok(()))?;
    lua.create_function(move |lua, ()| {
        let file = file.borrow::<ScriptFile>()?;
        let values = file.read(lua, &formats)?;
        if closes && values.front().is_none_or(Value::is_nil) {
            file.0.take();
        }
        Ok(values)
    })
}

impl UserData for ScriptFile {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("read", |lua, file, formats: Variadic<Value>| {
            file.read(lua, &formats)
        });
        methods.add_function(
            "write",
            |lua, (file, values): (AnyUserData, Variadic<Value>)| {
                let written = file.borrow::<ScriptFile>()?.write(&values)?;
                result(lua, written.map(|()| file))
            },
        );
        methods.add_function(
            "lines",
            |lua, (file, formats): (AnyUserData, Variadic<Value>)| {
                lines(file, formats.to_vec(), false, lua)
            },
        );
        methods.add_method("seek", |lua, file, (whence, offset): (Value, Value)| {
            let whence = values::optional(&whence, "cur".to_owned(), check_text)?;
            let offset = values::optional(&offset, 0, values::check_long)?;
            let position = file.with(|contents| Ok(contents.seek(&whence, offset)))?;
            result(lua, position)
        });
        methods.add_method("flush", |_, file, ()| file.with(|_| Ok(true)));
        methods.add_method("setvbuf", |_, _, _: MultiValue| Ok(true));
        methods.add_method("close", |_, file, ()| {
            file.with(|_| Ok(()))?;
            file.0.take();
            Ok(true)
        });
        methods.add_meta_method("__tostring", |_, file, ()| {
            let is_open = file.0.borrow().is_some();
            Ok(if is_open { "file" } else { "file (closed)" })
        });
    }
}

/// プレビュー中のファイルの内容。仮想ファイル、本物のファイルの順に探す
pub fn read_preview(sandbox: &PreviewSandbox, path: &std::path::Path) -> Option<Vec<u8>> {
    sandbox.read_file(path).or_else(|| fs::read(path).ok())
}

/// `is_sandboxed` なら、書き込みはどこにも残さない
fn open(paths: &SkinPaths, is_sandboxed: bool, name: &str, mode: &str) -> io::Result<Contents> {
    let kind = mode.chars().next();
    let (is_reading, is_appending) = (kind == Some('r'), kind == Some('a'));
    if !matches!(
        mode.trim_end_matches('b'),
        "r" | "w" | "a" | "r+" | "w+" | "a+"
    ) {
        let is_known = matches!(mode, "rb+" | "wb+" | "ab+");
        if !is_known {
            return Err(io::Error::other(format!("invalid mode: {mode}")));
        }
    }
    let path = if is_sandboxed {
        paths.locate(name)
    } else {
        paths.resolve(name)
    };
    let path = path.map_err(io::Error::other)?;
    if let Some(sandbox) = preview_guard::current().filter(|_| !is_sandboxed) {
        let existing = if is_reading || is_appending {
            read_preview(&sandbox, &path)
        } else {
            None
        };
        if is_reading && existing.is_none() {
            return Err(io::Error::other(format!("Lua file not found: {name}")));
        }
        let data = existing.unwrap_or_default();
        let is_writable = !is_reading || mode.contains('+');
        let contents = Contents {
            position: if is_appending { data.len() } else { 0 },
            data,
            is_writable,
            is_appending,
            storage: if is_writable {
                Storage::Preview(sandbox, path)
            } else {
                Storage::None
            },
        };
        contents.store();
        return Ok(contents);
    }
    if is_reading && !path.is_file() {
        return Err(io::Error::other(format!("Lua file not found: {name}")));
    }
    let mut contents = Contents {
        is_writable: !is_reading || mode.contains('+'),
        ..Contents::default()
    };
    if is_reading {
        contents.data = fs::read(&path)?;
    }
    if is_sandboxed || !contents.is_writable {
        return Ok(contents);
    }
    if let Some(parent) = path.parent().filter(|_| !is_reading) {
        fs::create_dir_all(parent)?;
    }
    if is_appending && path.is_file() {
        contents.data = fs::read(&path)?;
        contents.position = contents.data.len();
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(!is_reading);
    options.truncate(kind == Some('w'));
    contents.storage = Storage::File(options.open(path)?);
    Ok(contents)
}

/// 既定の入出力
const INPUT: &str = "skin.io.input";
const OUTPUT: &str = "skin.io.output";

pub fn install(lua: &Lua, paths: &SkinPaths, is_sandboxed: bool) -> Result<()> {
    let io = lua.create_table()?;
    let create =
        |lua: &Lua, contents| lua.create_userdata(ScriptFile(RefCell::new(Some(contents))));
    // 標準入出力は、どこにもつながらないファイルにする
    for name in ["stdin", "stdout", "stderr"] {
        io.set(name, create(lua, Contents::memory())?)?;
    }
    lua.set_named_registry_value(INPUT, io.get::<Value>("stdin")?)?;
    lua.set_named_registry_value(OUTPUT, io.get::<Value>("stdout")?)?;

    let paths = paths.clone();
    let open = Rc::new(move |lua: &Lua, name: &Value, mode: &str| {
        Ok::<_, mlua::Error>(match open(&paths, is_sandboxed, &check_text(name)?, mode) {
            Ok(contents) => Ok(create(lua, contents)?),
            Err(error) => Err(error),
        })
    });
    let opener = Rc::clone(&open);
    let function = lua.create_function(move |lua, (name, mode): (Value, Value)| {
        let mode = values::optional(&mode, "r".to_owned(), check_text)?;
        result(lua, opener(lua, &name, &mode)?)
    })?;
    io.set("open", function)?;

    let opener = Rc::clone(&open);
    let function = lua.create_function(move |lua, (name, formats): (Value, Variadic<Value>)| {
        if name.is_nil() {
            return lines(lua.named_registry_value(INPUT)?, Vec::new(), false, lua);
        }
        let file = opener(lua, &name, "r")?.map_err(Error::external)?;
        lines(file, formats.to_vec(), true, lua)
    })?;
    io.set("lines", function)?;

    for (name, key, mode) in [("input", INPUT, "r"), ("output", OUTPUT, "w")] {
        let opener = Rc::clone(&open);
        let function = lua.create_function(move |lua, file: Value| {
            match &file {
                Value::Nil => {}
                Value::UserData(_) => lua.set_named_registry_value(key, file)?,
                name => {
                    let file = opener(lua, name, mode)?.map_err(Error::external)?;
                    lua.set_named_registry_value(key, file)?;
                }
            }
            lua.named_registry_value::<Value>(key)
        })?;
        io.set(name, function)?;
    }

    let function = lua.create_function(|lua, formats: Variadic<Value>| {
        let file: AnyUserData = lua.named_registry_value(INPUT)?;
        file.borrow::<ScriptFile>()?.read(lua, &formats)
    })?;
    io.set("read", function)?;
    let function = lua.create_function(|lua, values: Variadic<Value>| {
        let file: AnyUserData = lua.named_registry_value(OUTPUT)?;
        let written = file.borrow::<ScriptFile>()?.write(&values)?;
        result(lua, written.map(|()| file))
    })?;
    io.set("write", function)?;
    let function = lua.create_function(|lua, file: Option<AnyUserData>| {
        let file = match file {
            Some(file) => file,
            None => lua.named_registry_value(OUTPUT)?,
        };
        file.borrow::<ScriptFile>()?.0.take();
        Ok(true)
    })?;
    io.set("close", function)?;
    let function = lua.create_function(move |lua, ()| create(lua, Contents::memory()))?;
    io.set("tmpfile", function)?;
    let function =
        lua.create_function(|lua, _: MultiValue| failure(lua, "Lua io.popen is not allowed"))?;
    io.set("popen", function)?;
    let function = lua.create_function(|_, value: Value| {
        let file = value
            .as_userdata()
            .and_then(|data| data.borrow::<ScriptFile>().ok());
        Ok(file.map(|file| {
            if file.0.borrow().is_some() {
                "file"
            } else {
                "closed file"
            }
        }))
    })?;
    io.set("type", function)?;
    lua.globals().set("io", io)
}

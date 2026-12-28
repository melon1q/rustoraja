//! `main_state` のファイル操作

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use mlua::{Lua, Result, Table, Value};
use regex::Regex;

use super::io::read_preview;
use super::skin_paths::SkinPaths;
use super::values::{check_text, text};
use crate::preview::preview_guard;

fn resolve(paths: &SkinPaths, path: &Value) -> io::Result<PathBuf> {
    paths.resolve(&text(path)).map_err(io::Error::other)
}

/// `BufferedReader.readLine` と同じ区切りの行
pub fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(end) = rest.find(['\r', '\n']) else {
            lines.push(rest);
            break;
        };
        lines.push(&rest[..end]);
        let length = if rest[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        rest = &rest[end + length..];
    }
    lines
}

fn write(paths: &SkinPaths, path: &Value, text: &str, is_appending: bool) -> io::Result<()> {
    let path = resolve(paths, path)?;
    if let Some(sandbox) = preview_guard::current() {
        let existing = is_appending.then(|| read_preview(&sandbox, &path));
        let mut data = existing.flatten().unwrap_or_default();
        data.extend_from_slice(text.as_bytes());
        sandbox.write_file(&path, &data);
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true);
    if is_appending {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Lua の `%` を正規表現の `\` にする
fn regex(pattern: &str) -> String {
    let mut regex = String::new();
    let mut is_escaped = false;
    for c in pattern.chars() {
        if is_escaped {
            regex.push('\\');
            regex.push(c);
            is_escaped = false;
        } else if c == '%' {
            is_escaped = true;
        } else {
            regex.push(c);
        }
    }
    if is_escaped {
        regex.push('%');
    }
    regex
}

/// ディレクトリの中のパス。`pattern` があれば、当てはまる部分だけ
fn list(paths: &SkinPaths, path: &Value, pattern: &Value) -> io::Result<(String, usize)> {
    let pattern = Some(text(pattern)).filter(|text| !pattern.is_nil() && !text.is_empty());
    let pattern = pattern.map(|pattern| Regex::new(&regex(&pattern)));
    let pattern = pattern.transpose().map_err(io::Error::other)?;
    let directory = check_text(path).map_err(|error| io::Error::other(error.to_string()))?;
    let directory = paths.resolve(&directory).map_err(io::Error::other)?;
    let (mut names, mut count) = (String::new(), 0);
    for entry in fs::read_dir(directory)? {
        let path = entry?.path().to_string_lossy().replace('\\', "/");
        let name = match &pattern {
            Some(pattern) => pattern.find(&path).map(|found| found.as_str()),
            None => Some(path.as_str()),
        };
        if let Some(name) = name {
            names += name;
            names.push('\n');
            count += 1;
        }
    }
    Ok((names, count))
}

pub fn export(
    lua: &Lua,
    table: &Table,
    paths: &SkinPaths,
    allows_external_effects: bool,
) -> Result<()> {
    let set = |name: &str, run: fn(&SkinPaths, &Value) -> io::Result<bool>| {
        let paths = paths.clone();
        let function = move |_: &Lua, path: Value| Ok(run(&paths, &path).unwrap_or(false));
        table.set(name, lua.create_function(function)?)
    };
    set("file_mkdir", |paths, path| {
        let path = resolve(paths, path)?;
        // 仮想ファイルにはディレクトリが要らない
        if preview_guard::blocks("lua file write") {
            return Ok(true);
        }
        fs::create_dir_all(path).map(|()| true)
    })?;
    set("file_clear", |paths, path| {
        write(paths, path, "", false).map(|()| true)
    })?;
    let delete: fn(&SkinPaths, &Value) -> io::Result<bool> = |paths, path| {
        let path = resolve(paths, path)?;
        Ok(!preview_guard::blocks("lua file write")
            && path.is_file()
            && fs::remove_file(path).is_ok())
    };
    let refuse: fn(&SkinPaths, &Value) -> io::Result<bool> = |_, _| Ok(false);
    set(
        "file_delete",
        if allows_external_effects {
            delete
        } else {
            refuse
        },
    )?;

    let skin = paths.clone();
    let exists = move |_: &Lua, path: Value| {
        let path = skin.resolve(&text(&path)).map_err(mlua::Error::runtime)?;
        let sandbox = preview_guard::current();
        Ok(path.exists() || sandbox.is_some_and(|sandbox| sandbox.has_file(&path)))
    };
    table.set("file_exists", lua.create_function(exists)?)?;

    for (name, is_appending) in [("file_write", false), ("file_append", true)] {
        let paths = paths.clone();
        let function = move |_: &Lua, (path, contents): (Value, Value)| {
            Ok(write(&paths, &path, &text(&contents), is_appending).is_ok())
        };
        table.set(name, lua.create_function(function)?)?;
    }

    let skin = paths.clone();
    let function = move |_: &Lua, (path, pattern): (Value, Value)| {
        Ok(list(&skin, &path, &pattern).unwrap_or_default())
    };
    table.set("file_list", lua.create_function(function)?)?;

    let skin = paths.clone();
    let read = move |path: &Value| {
        let path = resolve(&skin, path)?;
        let written = preview_guard::current().and_then(|sandbox| sandbox.read_file(&path));
        match written {
            Some(data) => String::from_utf8(data).map_err(io::Error::other),
            None => fs::read_to_string(path),
        }
    };
    let read = std::rc::Rc::new(read);
    let reader = std::rc::Rc::clone(&read);
    let function = move |lua: &Lua, path: Value| {
        lua.create_sequence_from(split_lines(&reader(&path).unwrap_or_default()))
    };
    table.set("file_read_lines", lua.create_function(function)?)?;
    let function =
        move |_: &Lua, path: Value| Ok(split_lines(&read(&path).unwrap_or_default()).len());
    table.set("file_count_lines", lua.create_function(function)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_helpers() {
        assert_eq!(split_lines("a\r\nb\rc\n\nd"), ["a", "b", "c", "", "d"]);
        assert_eq!(split_lines("a\n"), ["a"]);
        assert_eq!(regex("[^/]+%.png%"), "[^/]+\\.png%");
    }
}

//! スキンのデータを、JSON と Lua の表の両方から読む

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mlua::{Function, Table, Value};

use super::super::lua::{SkinLua, values};
use super::super::property::{
    self, BooleanProperty, Event, FloatProperty, IntegerProperty, StringProperty, TimerProperty,
    Writer, string::StringWriter,
};
use super::super::skin_files::{self, FileMap};
use crate::gdx_json::JsonValue;
use crate::main_state::StateRef;

/// 読むときの環境
pub struct Reader<'a> {
    pub lua: Option<&'a SkinLua>,
    pub state: Option<StateRef<'a>>,
    /// 選んだオプション
    pub options: &'a BTreeSet<i32>,
    /// 選んだファイル
    pub files: &'a FileMap,
    /// 読んでいるファイル
    pub path: PathBuf,
}

/// スキンのデータの一部
///
/// 読んだ結果の `None` は「値がない」で、元の値を残す
pub trait Model: Sized {
    /// 配列に条件や、他のファイルを書けるか
    const IS_CONDITIONAL_IN_ARRAY: bool = false;

    /// 型の合わない値ならエラー
    fn from_json(value: &JsonValue, reader: &Reader) -> Result<Option<Self>, String>;

    fn from_lua(value: &Value, reader: &Reader) -> Option<Self>;

    /// 配列の中の `null`
    fn null_element() -> Option<Self> {
        None
    }
}

fn mismatch<T>(value: &JsonValue) -> Result<T, String> {
    let kind = std::any::type_name::<T>();
    Err(format!("Unable to convert value to {kind}: {value:?}"))
}

impl Model for i32 {
    fn from_json(value: &JsonValue, _: &Reader) -> Result<Option<Self>, String> {
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::Long(_) | JsonValue::Double(_) => Ok(value.as_i32()),
            JsonValue::String(text) => text.parse().map(Some).or_else(|_| mismatch(value)),
            _ => mismatch(value),
        }
    }

    fn from_lua(value: &Value, _: &Reader) -> Option<Self> {
        Some(values::int(value))
    }
}

impl Model for f32 {
    fn from_json(value: &JsonValue, _: &Reader) -> Result<Option<Self>, String> {
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::Long(_) | JsonValue::Double(_) => Ok(value.as_f32()),
            JsonValue::String(text) => {
                let number = crate::java_text::parse_float(text);
                number.map_or_else(|| mismatch(value), |number| Ok(Some(number)))
            }
            _ => mismatch(value),
        }
    }

    fn from_lua(value: &Value, _: &Reader) -> Option<Self> {
        Some(values::float(value))
    }
}

impl Model for bool {
    fn from_json(value: &JsonValue, _: &Reader) -> Result<Option<Self>, String> {
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::Bool(value) => Ok(Some(*value)),
            JsonValue::Long(_) | JsonValue::Double(_) => Ok(Some(false)),
            JsonValue::String(text) => Ok(Some(text.eq_ignore_ascii_case("true"))),
            _ => mismatch(value),
        }
    }

    fn from_lua(value: &Value, _: &Reader) -> Option<Self> {
        Some(values::boolean(value))
    }
}

impl Model for String {
    fn from_json(value: &JsonValue, _: &Reader) -> Result<Option<Self>, String> {
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::Array(_) | JsonValue::Object(_) => mismatch(value),
            _ => Ok(value.as_string()),
        }
    }

    fn from_lua(value: &Value, _: &Reader) -> Option<Self> {
        Some(values::text(value))
    }

    fn null_element() -> Option<Self> {
        Some(Self::new())
    }
}

impl<T: Model> Model for Option<T> {
    fn from_json(value: &JsonValue, reader: &Reader) -> Result<Option<Self>, String> {
        T::from_json(value, reader).map(Some)
    }

    fn from_lua(value: &Value, reader: &Reader) -> Option<Self> {
        Some(T::from_lua(value, reader))
    }
}

/// 表の値。番号の順に並べ、番号でないものは名前の順に後ろに付ける
fn table_values(table: &Table) -> Vec<Value> {
    let (mut numbered, mut named) = (Vec::new(), Vec::new());
    for (key, value) in table.pairs::<Value, Value>().flatten() {
        match key {
            Value::Integer(index) => numbered.push((index, value)),
            key => named.push((values::text(&key), value)),
        }
    }
    numbered.sort_by_key(|(index, _)| *index);
    named.sort_by(|(a, _), (b, _)| a.cmp(b));
    let numbered = numbered.into_iter().map(|(_, value)| value);
    numbered
        .chain(named.into_iter().map(|(_, value)| value))
        .collect()
}

impl<T: Model> Model for Vec<T> {
    fn from_json(value: &JsonValue, reader: &Reader) -> Result<Option<Self>, String> {
        if T::IS_CONDITIONAL_IN_ARRAY {
            return reader.conditional_items(value).map(Some);
        }
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::Array(items) => {
                let items = items.iter().map(|item| T::from_json(item, reader));
                let items = items.map(|item| Ok(item?.or_else(T::null_element)));
                let items = items.collect::<Result<Vec<_>, String>>()?;
                Ok(Some(items.into_iter().flatten().collect()))
            }
            _ => mismatch(value),
        }
    }

    fn from_lua(value: &Value, reader: &Reader) -> Option<Self> {
        let items = value.as_table().map(table_values).unwrap_or_default();
        let items = items.iter().map(|item| T::from_lua(item, reader));
        Some(
            items
                .filter_map(|item| item.or_else(T::null_element))
                .collect(),
        )
    }
}

/// 番号で引くもの、名前で引くもの、スクリプト、関数の順に、値の読み方
struct Lookup<T> {
    by_id: fn(i32) -> Option<T>,
    by_name: fn(&str) -> Option<T>,
    /// JSON では名前を使えず、いつもスクリプトとして読む
    is_named_only_in_lua: bool,
    /// Lua では番号を使えない
    is_numbered_only_in_json: bool,
    by_script: fn(&SkinLua, &str, &Reader) -> Option<T>,
    by_function: fn(&SkinLua, Function) -> T,
}

impl<T> Lookup<T> {
    fn json(&self, value: &JsonValue, reader: &Reader) -> Option<T> {
        if value.is_number() {
            return (self.by_id)(value.as_i32()?);
        }
        let JsonValue::String(text) = value else {
            return None;
        };
        let named = if self.is_named_only_in_lua {
            None
        } else {
            (self.by_name)(text)
        };
        named.or_else(|| (self.by_script)(reader.lua?, text, reader))
    }

    fn lua(&self, value: &Value, reader: &Reader) -> Option<T> {
        if let Value::Function(function) = value {
            return Some((self.by_function)(reader.lua?, function.clone()));
        }
        if values::is_number(value) && !self.is_numbered_only_in_json {
            return (self.by_id)(values::int(value));
        }
        if !values::is_string(value) {
            return None;
        }
        let name = values::text(value);
        (self.by_name)(&name).or_else(|| (self.by_script)(reader.lua?, &name, reader))
    }
}

macro_rules! property_model {
    ($type:ty, $lookup:expr) => {
        impl Model for $type {
            fn from_json(value: &JsonValue, reader: &Reader) -> Result<Option<Self>, String> {
                Ok($lookup.json(value, reader))
            }

            fn from_lua(value: &Value, reader: &Reader) -> Option<Self> {
                $lookup.lua(value, reader)
            }
        }
    };
}

const BOOLEAN: Lookup<BooleanProperty> = Lookup {
    by_id: BooleanProperty::from_id,
    by_name: BooleanProperty::from_name,
    is_named_only_in_lua: false,
    is_numbered_only_in_json: false,
    by_script: |lua, script, _| lua.boolean_script(script),
    by_function: SkinLua::boolean_function,
};
property_model!(BooleanProperty, BOOLEAN);

const INTEGER: Lookup<IntegerProperty> = Lookup {
    by_id: property::integer::by_id,
    by_name: property::integer::by_name,
    is_named_only_in_lua: false,
    is_numbered_only_in_json: false,
    by_script: |lua, script, _| lua.integer_script(script),
    by_function: SkinLua::integer_function,
};
property_model!(IntegerProperty, INTEGER);

const FLOAT: Lookup<FloatProperty> = Lookup {
    by_id: property::float::rate_by_id,
    by_name: property::float::rate_by_name,
    is_named_only_in_lua: false,
    is_numbered_only_in_json: false,
    by_script: |lua, script, _| lua.float_script(script),
    by_function: SkinLua::float_function,
};
property_model!(FloatProperty, FLOAT);

const STRING: Lookup<StringProperty> = Lookup {
    by_id: property::string::by_id,
    by_name: property::string::by_name,
    is_named_only_in_lua: false,
    is_numbered_only_in_json: false,
    by_script: |lua, script, _| lua.string_script(script),
    by_function: SkinLua::string_function,
};
property_model!(StringProperty, STRING);

const TIMER: Lookup<TimerProperty> = Lookup {
    by_id: TimerProperty::from_id,
    by_name: |_| None,
    is_named_only_in_lua: false,
    is_numbered_only_in_json: false,
    by_script: |lua, script, reader| lua.timer_script(script, reader.state),
    by_function: SkinLua::timer_function,
};
property_model!(TimerProperty, TIMER);

const EVENT: Lookup<Event> = Lookup {
    by_id: |id| Some(Event::from_id(id)),
    by_name: Event::from_name,
    is_named_only_in_lua: true,
    is_numbered_only_in_json: false,
    by_script: |lua, script, _| lua.event_script(script),
    by_function: SkinLua::event_function,
};
property_model!(Event, EVENT);

const FLOAT_WRITER: Lookup<Writer<f32>> = Lookup {
    by_id: property::float::rate_writer_by_id,
    by_name: property::float::rate_writer_by_name,
    is_named_only_in_lua: true,
    is_numbered_only_in_json: false,
    by_script: |lua, script, _| lua.float_writer_script(script),
    by_function: SkinLua::float_writer_function,
};
property_model!(Writer<f32>, FLOAT_WRITER);

/// 書く先を、書くときの画面から選ぶ
fn string_writer(writer: StringWriter) -> Writer<String> {
    Rc::new(move |state, text: String| {
        let bound = writer.bind(state.as_ref());
        if let Some(bound) = bound {
            bound.write(state, &text);
        }
    })
}

pub fn string_writer_by_id(id: i32) -> Option<Writer<String>> {
    StringWriter::from_id(id).map(string_writer)
}

const STRING_WRITER: Lookup<Writer<String>> = Lookup {
    by_id: string_writer_by_id,
    by_name: |name| StringWriter::from_name(name).map(string_writer),
    is_named_only_in_lua: false,
    is_numbered_only_in_json: true,
    by_script: |lua, script, _| lua.string_writer_script(script),
    by_function: SkinLua::string_writer_function,
};
property_model!(Writer<String>, STRING_WRITER);

/// 描く条件。オプションの番号か、画面から決まる条件
#[derive(Clone)]
pub enum DestinationOption {
    Id(i32),
    Property(BooleanProperty),
}

impl Model for DestinationOption {
    fn from_json(value: &JsonValue, reader: &Reader) -> Result<Option<Self>, String> {
        if value.is_number() {
            return Ok(value.as_i32().map(Self::Id));
        }
        Ok(BOOLEAN.json(value, reader).map(Self::Property))
    }

    fn from_lua(value: &Value, reader: &Reader) -> Option<Self> {
        if values::is_number(value) {
            return Some(Self::Id(values::int(value)));
        }
        BOOLEAN.lua(value, reader).map(Self::Property)
    }
}

/// 代わりのフォント。パスだけを書いてもよい
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontFallback {
    pub path: String,
    pub font_type: i32,
}

impl Model for FontFallback {
    const IS_CONDITIONAL_IN_ARRAY: bool = true;

    fn from_json(value: &JsonValue, _: &Reader) -> Result<Option<Self>, String> {
        let JsonValue::Object(members) = value else {
            let path = value.as_string().unwrap_or_default();
            return Ok(Some(Self { path, font_type: 0 }));
        };
        let first = || {
            let (_, first) = members.first()?;
            first.is_string().then_some(first)
        };
        let path = value.get("path").or_else(|| value.get("value"));
        let path = path.or_else(first).and_then(JsonValue::as_string);
        let font_type = value.get("type").and_then(JsonValue::as_i32);
        Ok(Some(Self {
            path: path.unwrap_or_default(),
            font_type: font_type.unwrap_or(0),
        }))
    }

    fn from_lua(value: &Value, _: &Reader) -> Option<Self> {
        if values::is_string(value) {
            let path = values::text(value);
            return Some(Self { path, font_type: 0 });
        }
        let Some(table) = value.as_table() else {
            return Some(Self::default());
        };
        let get = |name: &str| table.get::<Value>(name).unwrap_or(Value::Nil);
        let (path, font_type) = (get("path"), get("type"));
        let path = values::is_string(&path).then(|| values::text(&path));
        Some(Self {
            path: path.unwrap_or_default(),
            font_type: values::int(&font_type),
        })
    }
}

impl Reader<'_> {
    fn is_enabled(&self, option: &JsonValue) -> bool {
        let Some(option) = option.as_i32().filter(|_| option.is_number()) else {
            return false;
        };
        if option >= 0 {
            self.options.contains(&option)
        } else {
            !self.options.contains(&option.wrapping_neg())
        }
    }

    /// `if` の条件:
    /// - `901`: 901 が有効
    /// - `[901, 911]`: 901 と 911 が有効
    /// - `[[901, 902], 911]`: 901 か 902 が有効で、911 が有効
    /// - `-901`: 901 が無効
    fn test(&self, condition: Option<&JsonValue>) -> bool {
        match condition {
            None => true,
            Some(JsonValue::Array(all)) => all.iter().all(|condition| match condition {
                JsonValue::Array(any) => any.iter().any(|option| self.is_enabled(option)),
                option => self.is_enabled(option),
            }),
            Some(option) => self.is_enabled(option),
        }
    }

    /// 条件の合う最初の枝の値
    pub fn branch<'v>(&self, branches: &'v [JsonValue]) -> Option<&'v JsonValue> {
        let mut branches = branches.iter();
        let branch = branches.find(|branch| self.test(branch.get("if")))?;
        branch.get("value")
    }

    /// `include` に書いた別のファイルを読む
    pub fn include<T: Model>(&self, value: &JsonValue) -> Result<Option<T>, String> {
        let name = value.get("include").and_then(JsonValue::as_string);
        let directory = self.path.parent().unwrap_or(Path::new("")).display();
        let path = format!("{directory}/{}", name.unwrap_or_default());
        let path = skin_files::resolve(&path, self.files);
        if !path.exists() {
            return Ok(None);
        }
        let value = parse_file(&path)?;
        let reader = Reader { path, ..*self };
        T::from_json(&value, &reader)
    }

    fn conditional_items<T: Model>(&self, value: &JsonValue) -> Result<Vec<T>, String> {
        let include = |value| {
            let items = self.include::<Vec<T>>(value)?;
            Ok::<_, String>(items.unwrap_or_default())
        };
        let is_include =
            |value: &JsonValue| matches!(value, JsonValue::Object(_)) && value.has("include");
        let mut result = Vec::new();
        match value {
            JsonValue::Array(items) => {
                for item in items {
                    let is_object = matches!(item, JsonValue::Object(_));
                    let (value, values) = (item.get("value"), item.get("values"));
                    if is_object && item.has("if") && (value.is_some() || values.is_some()) {
                        if !self.test(item.get("if")) {
                            continue;
                        }
                        if let Some(value) = value {
                            result.extend(T::from_json(value, self)?);
                        }
                        if let Some(values) = values {
                            result.extend(self.conditional_items(values)?);
                        }
                    } else if is_include(item) {
                        result.extend(include(item)?);
                    } else {
                        result.extend(T::from_json(item, self)?);
                    }
                }
            }
            value if is_include(value) => result = include(value)?,
            JsonValue::Object(_) => result.extend(T::from_json(value, self)?),
            _ => {}
        }
        Ok(result)
    }
}

/// UTF-8 の JSON ファイル
pub fn parse_file(path: &Path) -> Result<JsonValue, String> {
    let text = fs::read(path).map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&text);
    JsonValue::parse(&text).map_err(|error| format!("{} : {error}", path.display()))
}

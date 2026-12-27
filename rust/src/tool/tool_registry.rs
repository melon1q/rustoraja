//! `tools/` フォルダの外部ツール。Reads metadata only. Discovery never launches commands or grants approval.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::{env, fmt};

use log::warn;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::strict_json;
use crate::bms::model::to_hex;
use crate::java_path;
use crate::java_text::utf16_len;

pub const DIRECTORY: &str = "tools";
pub const MANIFEST: &str = "tool.json";

const MAX_MANIFEST: u64 = 1 << 20;
const MAX_LIBRARY: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Persistent,
    OnDemand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub version: String,
    /// マニフェストがあるディレクトリ(絶対パス)
    pub directory: PathBuf,
    pub lifecycle: Lifecycle,
    pub protocols: BTreeSet<i32>,
    pub capabilities: BTreeMap<String, BTreeSet<i32>>,
    pub command: Vec<String>,
    pub gui: Option<Vec<String>>,
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({} {})", self.name, self.id, self.version)
    }
}

/// 見つかったツールと、使えない場合はその理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub tool: Result<Tool, String>,
}

impl Tool {
    /// どちらも対応しているプロトコルのうち、最新のもの
    pub fn select_protocol(&self, supported: &[i32]) -> Option<i32> {
        let supported = supported.iter().copied();
        supported.filter(|it| self.protocols.contains(it)).max()
    }

    pub fn supports(&self, capability: &str, version: i32) -> bool {
        let versions = self.capabilities.get(capability);
        versions.is_some_and(|versions| versions.contains(&version))
    }

    /// 設定に保存する登録名
    pub fn registration(&self) -> String {
        format!("{DIRECTORY}/{}", self.id)
    }
}

/// 外部ツールの ID として使える名前か
pub fn is_valid_id(id: &str) -> bool {
    let is_alphanumeric = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut bytes = id.bytes();
    id.len() <= 64
        && bytes.next().is_some_and(is_alphanumeric)
        && bytes.all(|c| is_alphanumeric(c) || matches!(c, b'.' | b'_' | b'-'))
}

/// マニフェストで使う OS の名前
pub const fn current_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Java で書かれたツールを動かす Java。`JAVA_HOME` になければ `PATH` から探す
fn host_java() -> Option<PathBuf> {
    let name = format!("java{}", env::consts::EXE_SUFFIX);
    let home = env::var_os("JAVA_HOME").map(|home| Path::new(&home).join("bin"));
    let path = env::var_os("PATH").unwrap_or_default();
    let mut directories = home.into_iter().chain(env::split_paths(&path));
    directories.find_map(|directory| {
        let java = java_path::absolute(&directory.join(&name));
        java.is_file().then_some(java)
    })
}

/// コマンドの実行ファイルを絶対パスにする。`${java}` は `java` に置き換わる
pub fn resolve(directory: &Path, value: &Value, java: Option<&Path>) -> io::Result<Vec<String>> {
    let values = value
        .as_array()
        .filter(|list| (1..=64).contains(&list.len()));
    let values = values
        .ok_or_else(|| invalid("Invalid command array"))?
        .iter();
    let argument = |value: &Value| {
        let text = value.as_str();
        let text = text.filter(|text| utf16_len(text) <= 4096 && !text.contains('\0'));
        text.map(str::to_owned)
            .ok_or_else(|| invalid("Invalid command argument"))
    };
    let mut command = values.map(argument).collect::<io::Result<Vec<_>>>()?;
    let executable = command[0].as_str();
    if executable.trim().is_empty() {
        return Err(invalid("Missing executable"));
    }
    let resolved = if matches!(executable, "${java}" | "java") {
        Some(
            java.ok_or_else(|| invalid("Java executable not found"))?
                .into(),
        )
    } else if Path::new(executable).is_absolute() {
        None
    } else {
        let local = java_path::normalize(&directory.join(executable));
        if !local.starts_with(directory) {
            return Err(invalid("Executable outside tool directory"));
        }
        (executable.contains(['/', '\\']) || local.is_file()).then_some(local)
    };
    if let Some(resolved) = resolved {
        command[0] = resolved.to_string_lossy().into_owned();
    }
    Ok(command)
}

fn text<'a>(node: &'a Value, key: &str, max: usize) -> io::Result<&'a str> {
    let text = node.get(key).and_then(Value::as_str);
    text.filter(|text| !text.trim().is_empty() && utf16_len(text) <= max)
        .ok_or_else(|| invalid(format!("Invalid {key}")))
}

fn int(value: &Value) -> Option<i32> {
    value.as_i64()?.try_into().ok()
}

fn versions(list: Option<&Value>) -> io::Result<BTreeSet<i32>> {
    let list = list.and_then(Value::as_array);
    let list = list.filter(|list| (1..=16).contains(&list.len()));
    let list = list.ok_or_else(|| invalid("Missing or invalid version list"))?;
    let version = |item| int(item).filter(|&version| version >= 1);
    let versions = list.iter().map(version).collect::<Option<_>>();
    versions.ok_or_else(|| invalid("Invalid version"))
}

/// Opens a regular file, but not through a link.
fn open_regular(path: &Path) -> Option<File> {
    let is_file = path.symlink_metadata().ok()?.is_file();
    is_file.then(|| File::open(path).ok()).flatten()
}

fn is_library_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".jar") else {
        return false;
    };
    let mut bytes = stem.bytes();
    stem.len() <= 101
        && bytes.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && bytes.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Only inspect host libraries declared by this provider. Never execute probing commands.
fn check_host_libraries(directory: &Path, libraries: &Value) -> io::Result<()> {
    let libraries = libraries.as_object();
    let libraries = libraries.filter(|libraries| (1..=8).contains(&libraries.len()));
    let libraries = libraries.ok_or_else(|| invalid("Invalid hostLibraries"))?;
    let lib = java_path::normalize(&directory.join("../../lib"));
    for (name, hash) in libraries {
        let is_hash = |hash: &&str| {
            hash.len() == 64 && hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        };
        let hash = hash.as_str().filter(is_hash);
        let hash = hash.filter(|_| is_library_name(name));
        let hash = hash.ok_or_else(|| invalid("Invalid host library declaration"))?;
        let file = open_regular(&lib.join(name));
        let file = file.ok_or_else(|| invalid(format!("Missing lib/{name}")))?;
        let mut digest = Sha256::new();
        if io::copy(&mut file.take(MAX_LIBRARY + 1), &mut digest)? > MAX_LIBRARY {
            return Err(invalid(format!("Oversized lib/{name}")));
        }
        if to_hex(&digest.finalize()) != hash {
            return Err(invalid(format!("Unsupported lib/{name} (SHA-256)")));
        }
    }
    Ok(())
}

/// `tools/<id>` のマニフェストを読む
pub fn load(directory: &Path) -> io::Result<Tool> {
    load_with(directory, false)
}

fn load_with(directory: &Path, inspect_libraries: bool) -> io::Result<Tool> {
    let directory = java_path::normalize(&java_path::absolute(directory));
    let parent = directory
        .parent()
        .filter(|parent| parent.ends_with(DIRECTORY));
    let shown = directory.display();
    let parent = parent.ok_or_else(|| invalid(format!("Expected tools/<id>: {shown}")))?;
    if directory.is_symlink() || parent.is_symlink() {
        return Err(invalid(format!("Linked tool directory: {shown}")));
    }
    let id = directory.file_name().unwrap_or_default().to_string_lossy();
    if !is_valid_id(&id) {
        return Err(invalid(format!("Invalid tool id: {id}")));
    }
    let path = directory.join(MANIFEST);
    let mut bytes = Vec::new();
    if let Some(file) = open_regular(&path) {
        file.take(MAX_MANIFEST + 1).read_to_end(&mut bytes)?;
    }
    if bytes.is_empty() || bytes.len() as u64 > MAX_MANIFEST {
        let path = path.display();
        return Err(invalid(format!("Missing or oversized manifest: {path}")));
    }
    let root = strict_json::parse(&bytes)?;
    if root.get("manifestVersion").and_then(int) != Some(1) {
        return Err(invalid("Unsupported manifestVersion"));
    }
    let name = text(&root, "name", 256)?;
    let version = text(&root, "version", 64)?;
    // Discovery supplies launcher diagnostics. The child rechecks before class loading.
    if let Some(libraries) = root.get("hostLibraries").filter(|_| inspect_libraries) {
        check_host_libraries(&directory, libraries)?;
    }
    let declared = root.get("capabilities").and_then(Value::as_object);
    let declared = declared.filter(|declared| !declared.is_empty());
    let declared: &Map<_, _> = declared.ok_or_else(|| invalid("Missing capabilities"))?;
    let capabilities = declared
        .iter()
        .map(|(key, list)| Ok((key.clone(), versions(Some(list))?)))
        .collect::<io::Result<BTreeMap<_, _>>>()?;
    let generates_previews = capabilities
        .get("preview.generate")
        .is_some_and(|versions| versions.contains(&1));
    let is_old_brewer = id == "bmsbrewer"
        && name == "BMSBrewer"
        && root.get("id").is_none()
        && root.get("lifecycle").is_none()
        && generates_previews;
    let lifecycle = if is_old_brewer {
        Lifecycle::OnDemand
    } else {
        if text(&root, "id", 64)? != id {
            return Err(invalid("Tool id mismatch"));
        }
        match text(&root, "lifecycle", 32)? {
            "persistent" => Lifecycle::Persistent,
            "on-demand" => Lifecycle::OnDemand,
            _ => return Err(invalid("Unknown lifecycle")),
        }
    };
    let rpc = &root["rpc"];
    let protocols = versions(rpc.get("protocol"))?;
    let java = host_java();
    let command = resolve(&directory, &rpc["command"][current_os()], java.as_deref())?;
    let gui = root.get("gui").and_then(|gui| gui.get(current_os()));
    let gui = gui.map(|gui| resolve(&directory, gui, java.as_deref()));
    Ok(Tool {
        name: name.into(),
        version: version.into(),
        lifecycle,
        protocols,
        capabilities,
        command,
        gui: gui.and_then(|gui| gui.inspect_err(|error| warn!("{id} GUI: {error}")).ok()),
        id: id.into_owned(),
        directory,
    })
}

/// `root` の `tools` フォルダにあるツールを ID の順に返す
pub fn discover(root: &Path) -> io::Result<Vec<Entry>> {
    let base = root.join(DIRECTORY);
    let is_directory = |path: &Path| path.symlink_metadata().is_ok_and(|it| it.is_dir());
    if !is_directory(&base) {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let (id, path) = (entry.file_name(), entry.path());
        let Some(id) = id.to_str().filter(|id| is_valid_id(id)) else {
            continue;
        };
        if is_directory(&path) && path.join(MANIFEST).symlink_metadata().is_ok() {
            entries.push(Entry {
                id: id.into(),
                tool: load_with(&path, true).map_err(|error| error.to_string()),
            });
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn executables_are_resolved_in_the_tool_directory() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("tool"), "").unwrap();
        let java = Path::new("/jdk/bin/java");
        let resolve = |value: Value, java| resolve(root.path(), &value, java);
        let local = root.path().join("tool").display().to_string();
        assert_eq!(resolve(json!(["tool", "a"]), None).unwrap(), [&local, "a"]);
        assert_eq!(resolve(json!(["./tool"]), None).unwrap(), [local]);
        assert_eq!(resolve(json!(["other"]), None).unwrap(), ["other"]);
        assert_eq!(resolve(json!(["/bin/ls"]), None).unwrap(), ["/bin/ls"]);
        let command = resolve(json!(["${java}", "${java}"]), Some(java)).unwrap();
        assert_eq!(command, ["/jdk/bin/java", "${java}"]);
        for bad in [
            json!(["../tool"]),
            json!([" "]),
            json!([]),
            json!("tool"),
            json!([1]),
            json!(["a\0"]),
            json!(["${java}"]),
        ] {
            assert!(resolve(bad.clone(), None).is_err(), "{bad}");
        }
    }
}

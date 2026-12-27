//! 外部ツールの起動と確認。Launch only from an explicitly selected registration, never from scanning.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use log::warn;
use serde_json::{Value, json};

use super::tool_process::{Listener, ToolProcess};
use super::tool_registry::{self, Lifecycle, Tool};
use crate::{Config, java_path};

/// プレビューの作成に使えるツールを読む
pub fn preview(directory: &Path) -> io::Result<Tool> {
    let tool = tool_registry::load(directory)?;
    require(&tool, "preview.generate", Lifecycle::OnDemand)?;
    Ok(tool)
}

pub fn require(tool: &Tool, capability: &str, lifecycle: Lifecycle) -> io::Result<()> {
    let is_compatible = tool.lifecycle == lifecycle
        && tool.select_protocol(&[1]).is_some()
        && tool.supports(capability, 1);
    if is_compatible {
        return Ok(());
    }
    let id = &tool.id;
    Err(io::Error::other(format!(
        "Incompatible tool: {id} / {capability}"
    )))
}

fn command(tool: &Tool, command: &[String]) -> Command {
    let mut process = Command::new(&command[0]);
    process.args(&command[1..]).current_dir(&tool.directory);
    process
}

pub fn launch_gui(tool: &Tool) -> io::Result<Child> {
    let gui = tool.gui.as_ref();
    let gui = gui.ok_or_else(|| io::Error::other("GUI unavailable"))?;
    let mut process = command(tool, gui);
    process.stdin(Stdio::null());
    process.stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

pub fn start(
    tool: &Tool,
    capability: &str,
    lifecycle: Lifecycle,
    environment: &[(&str, &OsStr)],
    listener: impl Listener + 'static,
) -> io::Result<ToolProcess> {
    require(tool, capability, lifecycle)?;
    let mut process = command(tool, &tool.command);
    process.envs(environment.iter().copied());
    process.stdin(Stdio::piped());
    let process = process
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    ToolProcess::new(&tool.id, process, listener)
}

/// 用途
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Preview,
    Download,
}

impl Purpose {
    const fn requirements(self) -> (&'static str, Lifecycle) {
        match self {
            Self::Preview => ("preview.generate", Lifecycle::OnDemand),
            Self::Download => ("song.download", Lifecycle::Persistent),
        }
    }
}

pub fn is_compatible(tool: &Tool, purpose: Purpose) -> bool {
    let (capability, lifecycle) = purpose.requirements();
    require(tool, capability, lifecycle).is_ok()
}

/// 選ばれたプレビュー作成ツールが使えなければ、ログに残す
pub fn warn_if_unavailable(root: &Path, config: &Config) {
    let provider = config.preview_provider();
    let directory = root.join(tool_registry::DIRECTORY).join(provider);
    let result = if provider.is_empty() {
        Err(io::Error::other("No provider selected"))
    } else {
        preview(&directory).map(drop)
    };
    if let Err(error) = result {
        warn!("Preview {provider}: {error}");
    }
}

/// 設定で選ばれたダウンローダー
pub fn selected_downloader(root: &Path, config: &Config) -> Option<Tool> {
    let id = config.downloader();
    if id.is_empty() {
        return None;
    }
    let entries = tool_registry::discover(root);
    let entries = entries.inspect_err(|error| warn!("External tools: {error}"));
    let entry = entries.ok()?.into_iter().find(|entry| entry.id == id)?;
    let tool = entry.tool.ok()?;
    is_compatible(&tool, Purpose::Download).then_some(tool)
}

struct Ignore;

impl Listener for Ignore {
    fn notification(&self, _: &str, _: &Value) {}
}

/// Explicit, short diagnostic. Does not subscribe to library updates or submit jobs.
///
/// `mode`: プレビューの作り方
pub fn check(tool: &Tool, purpose: Purpose, roots: &[String], mode: &str) -> io::Result<()> {
    let (capability, lifecycle) = purpose.requirements();
    let mut params = json!({"protocolVersion": 1, "host": {"name": "beatoraja"}});
    let mut environment = Vec::new();
    if purpose == Purpose::Download {
        params["bmsRoots"] = absolute_roots(roots);
        environment.push(("BEATORAJA_DOWNLOADER_PROTOCOL", OsStr::new("1")));
    }
    let timeout = Duration::from_secs(10);
    let process = start(tool, capability, lifecycle, &environment, Ignore)?;
    let result = process.request("initialize", Some(params), timeout);
    let result = result.map_err(io::Error::other)?;
    let is_supported = match purpose {
        Purpose::Preview => supports_preview(&result, mode),
        Purpose::Download => is_positive(&result["maxConcurrent"]),
    };
    if !is_supported {
        return Err(io::Error::other("Incompatible initialize response"));
    }
    process.shutdown(timeout)
}

/// 楽曲ルートを絶対パスにした JSON の配列
pub(crate) fn absolute_roots(roots: &[String]) -> Value {
    let roots = roots.iter().filter(|root| !root.trim().is_empty());
    let absolute = |root: &String| java_path::normalize(&java_path::absolute(Path::new(root)));
    let roots = roots.map(|root| absolute(root).to_string_lossy().into_owned());
    roots.collect::<Vec<_>>().into()
}

fn is_positive(value: &Value) -> bool {
    value.as_f64().is_some_and(|value| value >= 1.0)
}

/// Diagnostics and playback must negotiate the same version, format and mode.
pub fn supports_preview(result: &Value, mode: &str) -> bool {
    let contains =
        |list: &Value, value: &Value| list.as_array().is_some_and(|list| list.contains(value));
    contains(&result["capabilities"]["preview.generate"], &json!(1))
        && result["protocolVersion"].as_i64() == Some(1)
        && is_positive(&result["maxConcurrent"])
        && contains(&result["audioFormats"], &json!("wav"))
        && contains(&result["generationModes"], &json!(mode))
}

//! Finds the Java IR plugins in `ir/` and what is needed to run them.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::{env, fs};

use beatoraja::ir::ir_connection_manager;
use beatoraja::ir::ir_worker::JavaWorker;

/// Built by `ir-worker/build.ps1` next to the program
const WORKER: &str = "ir-worker.jar";
const JAVA: &str = if cfg!(windows) { "java.exe" } else { "java" };
const MIN_JAVA: u32 = 17;

static PROBLEM: OnceLock<String> = OnceLock::new();

/// Why no IR is available
pub fn problem() -> &'static str {
    PROBLEM.get().map_or("No IR is available.", String::as_str)
}

/// Registers the plugins of `root`. Must run before the player settings are read, because an
/// account is valid only if its IR is known.
pub fn register(root: &Path) {
    if let Err(problem) = register_plugins(root) {
        // Playing without an IR is nothing to warn about.
        let has_plugins = !JavaWorker::plugins_in(&root.join("ir")).is_empty();
        let level = { has_plugins.then_some(log::Level::Warn) }.unwrap_or(log::Level::Info);
        log::log!(level, "{problem}");
        let _ = PROBLEM.set(problem);
    }
}

fn register_plugins(root: &Path) -> Result<(), String> {
    let directory = root.join("ir");
    let plugins = JavaWorker::plugins_in(&directory);
    if plugins.is_empty() {
        let directory = directory.display();
        return Err(format!("There is no IR plugin (.jar) in {directory}."));
    }
    let executable = env::current_exe().map_err(|error| error.to_string())?;
    let worker = executable.with_file_name(WORKER);
    if !worker.is_file() {
        return Err(format!(
            "{WORKER}, which runs the IR plugins, is missing next to the program."
        ));
    }
    let java = java_candidates(root).into_iter().find(|java| {
        let version = version(java);
        log::info!("{} is Java {version:?}", java.display());
        version.is_some_and(|version| version >= MIN_JAVA)
    });
    let java = java.ok_or_else(|| {
        format!("The IR plugins need Java {MIN_JAVA} or later in jre, JAVA_HOME or PATH.")
    })?;
    let worker = JavaWorker {
        java,
        application: vec![worker],
        plugins,
    };
    ir_connection_manager::register_java_plugins(&worker)
        .map_err(|error| format!("The IR plugins could not be read: {error}"))?;
    if ir_connection_manager::names().is_empty() {
        return Err("The plugins in the ir folder contain no IR.".into());
    }
    Ok(())
}

/// The runtime distributed with the Java version comes first.
fn java_candidates(root: &Path) -> Vec<PathBuf> {
    let homes = [
        Some(root.join("jre")),
        env::var_os("JAVA_HOME").map(PathBuf::from),
    ];
    let homes = homes.into_iter().flatten().map(|home| home.join("bin"));
    let path = env::var_os("PATH").unwrap_or_default();
    let directories = homes.chain(env::split_paths(&path));
    let mut candidates: Vec<_> = directories
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(JAVA))
        .filter(|java| java.is_file())
        .collect();
    let mut seen = Vec::new();
    candidates.retain(|java| {
        let is_new = !seen.contains(java);
        seen.push(java.clone());
        is_new
    });
    candidates
}

/// Reads the `release` file of the runtime. A launcher outside of a runtime is asked instead.
fn version(java: &Path) -> Option<u32> {
    let home = java.parent().and_then(Path::parent);
    let release = home.and_then(|home| fs::read_to_string(home.join("release")).ok());
    let release = release.as_deref().and_then(|release| {
        let mut lines = release.lines();
        parse_version(lines.find_map(|line| line.strip_prefix("JAVA_VERSION="))?)
    });
    release.or_else(|| {
        let output = Command::new(java).arg("-version").output().ok()?;
        // `java version "1.8.0_503"`, after possible notes about JAVA_TOOL_OPTIONS
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        let mut lines = text.lines();
        parse_version(lines.find_map(|line| Some(line.split_once(" version ")?.1))?)
    })
}

/// `"21.0.1"` is 21, `"1.8.0_503"` is 8
fn parse_version(version: &str) -> Option<u32> {
    let mut numbers = version
        .trim_start_matches('"')
        .split(|character: char| !character.is_ascii_digit())
        .map(|number| number.parse().ok());
    match numbers.next()?? {
        1 => numbers.next()?,
        major => Some(major),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        let version = |text| parse_version(text);
        assert_eq!(version("\"21.0.1\""), Some(21));
        assert_eq!(version("\"17\" 2021-09-14 LTS"), Some(17));
        assert_eq!(version("\"26-ea\" 2026-03-17"), Some(26));
        assert_eq!(version("\"1.8.0_503\""), Some(8));
        assert_eq!(version("unknown"), None);
    }

    #[test]
    fn missing_plugins_are_reported() {
        let root = tempfile::tempdir().unwrap();
        let problem = register_plugins(root.path()).unwrap_err();
        assert!(problem.contains("no IR plugin"), "{problem}");
    }
}

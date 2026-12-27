//! Tool manifests. The fixtures are deliberately inert.

use std::env;
use std::fs;

use beatoraja::Config;
use beatoraja::download;
use beatoraja::tool::external_tool_manager::{self, Purpose, is_compatible};
use beatoraja::tool::tool_registry::{self, Lifecycle, current_os, discover};
use serde_json::{Value, json};

fn dripper() -> Value {
    json!({
        "manifestVersion": 1, "id": "bmsdripper", "name": "BMSDripper", "version": "0.1.0",
        "lifecycle": "persistent",
        "capabilities": {"song.download": [1], "library.notify": [1]},
        "rpc": {"protocol": [1, 2], "command": {current_os(): ["/bin/drip", "--stdio"]}},
        "gui": {current_os(): ["drip-gui"]},
    })
}

/// Without an ID and a lifecycle, as in its first version
fn brewer() -> Value {
    json!({
        "manifestVersion": 1, "name": "BMSBrewer", "version": "1.0.0",
        "capabilities": {"preview.generate": [1]},
        "rpc": {"protocol": [1], "command": {current_os(): ["./brew", "--stdio"]}},
    })
}

#[test]
fn manifests() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let write = |path: &str, manifest: &Value| {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, manifest.to_string()).unwrap();
    };
    let error = |index: usize| discover(root).unwrap()[index].tool.clone().unwrap_err();
    assert!(discover(root).unwrap().is_empty());
    write("downloader/bmsdripper/tool.json", &dripper());
    write("tools/legacy/downloader.json", &dripper());
    write("tools/Bad_ID/tool.json", &dripper());
    assert!(discover(root).unwrap().is_empty());
    assert!(download::discover(&root.join("downloader")).is_empty());
    let outside = tool_registry::load(&root.join("downloader/bmsdripper"));
    assert!(outside.unwrap_err().to_string().contains("tools/<id>"));

    let mut requiring = brewer();
    requiring["hostLibraries"] = json!({
        "jbms-parser.jar": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    });
    write("tools/bmsbrewer/tool.json", &requiring);
    write("tools/bmsdripper/tool.json", &dripper());
    assert!(error(0).contains("Missing lib/jbms-parser.jar"));
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/jbms-parser.jar"), "wrong").unwrap();
    assert!(error(0).contains("SHA-256"));
    fs::write(root.join("lib/jbms-parser.jar"), "abc").unwrap();
    assert!(discover(root).unwrap()[0].tool.is_ok());

    write("tools/bmsbrewer/tool.json", &brewer());
    let entries = discover(root).unwrap();
    assert_eq!(entries.len(), 2);
    let tool = entries[1].tool.clone().unwrap();
    assert_eq!(tool.lifecycle, Lifecycle::Persistent);
    assert_eq!(tool.select_protocol(&[1, 2, 3]), Some(2));
    assert_eq!(tool.select_protocol(&[3]), None);
    assert_eq!(tool.command, ["/bin/drip", "--stdio"]);
    assert_eq!(tool.gui.clone().unwrap(), ["drip-gui"]);
    assert!(tool.supports("library.notify", 1) && !tool.supports("library.notify", 2));
    assert!(is_compatible(&tool, Purpose::Download) && !is_compatible(&tool, Purpose::Preview));
    assert_eq!(
        download::find(&root.join("tools"), "bmsdripper"),
        Some(tool.clone())
    );
    assert_eq!(download::find(&root.join("tools"), "bmsbrewer"), None);
    let mut config = Config::default();
    config.set_downloader("bmsdripper");
    let selected = external_tool_manager::selected_downloader(root, &config);
    assert_eq!(selected, Some(tool));

    let brewer_directory = root.join("tools/bmsbrewer");
    let preview = external_tool_manager::preview(&brewer_directory).unwrap();
    let executable = brewer_directory.join("brew").display().to_string();
    assert_eq!(preview.command, [&executable, "--stdio"]);
    let mut modern = brewer();
    modern["id"] = "bmsbrewer".into();
    modern["lifecycle"] = "on-demand".into();
    write("tools/bmsbrewer/tool.json", &modern);
    let again = external_tool_manager::preview(&brewer_directory).unwrap();
    assert_eq!(again, preview);
    for (pointer, value) in [
        ("/lifecycle", json!("persistent")),
        ("/lifecycle", json!("other")),
        ("/id", json!("other")),
        ("/manifestVersion", json!(2)),
        ("/name", json!(" ")),
        ("/capabilities", json!({})),
        ("/capabilities/preview.generate", json!([2])),
        ("/capabilities/preview.generate", json!([0])),
        ("/rpc/protocol", json!([2])),
        ("/rpc/protocol", json!([])),
        ("/rpc/command", json!({})),
    ] {
        let mut bad = modern.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        write("tools/bmsbrewer/tool.json", &bad);
        let result = external_tool_manager::preview(&brewer_directory);
        assert!(result.is_err(), "{bad}");
    }
    fs::write(root.join("tools/bmsdripper/tool.json"), "{").unwrap();
    assert!(!error(1).is_empty());
}

/// 不正な gui はツール自体を無効にしない
#[test]
fn guis_are_optional() {
    let directory = tempfile::tempdir().unwrap();
    let tool = directory.path().join("tools/bmsdripper");
    fs::create_dir_all(&tool).unwrap();
    for gui in [
        json!("gui"),
        json!({"none": ["gui"]}),
        json!({current_os(): ["../x/gui"]}),
    ] {
        let mut manifest = dripper();
        manifest["gui"] = gui;
        fs::write(tool.join("tool.json"), manifest.to_string()).unwrap();
        assert_eq!(tool_registry::load(&tool).unwrap().gui, None);
    }
}

#[cfg(unix)]
#[test]
fn links_are_refused() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let real = root.join("bmsdripper");
    fs::create_dir_all(root.join("tools/linked")).unwrap();
    fs::create_dir(&real).unwrap();
    fs::write(real.join("tool.json"), dripper().to_string()).unwrap();
    let link = |to, from: &str| std::os::unix::fs::symlink(to, root.join(from)).unwrap();
    link(real.clone(), "tools/bmsdripper");
    link(real.join("tool.json"), "tools/linked/tool.json");
    let entries = discover(root).unwrap();
    assert_eq!(entries.len(), 1);
    let error = entries[0].tool.clone().unwrap_err();
    assert!(error.contains("Missing or oversized manifest"), "{error}");
}

/// `${java}` と `java` は同じ Java に置き換わる
#[test]
fn java_tools() {
    let path = env::var_os("PATH").unwrap_or_default();
    let has_java = env::var_os("JAVA_HOME").is_some()
        || env::split_paths(&path).any(|directory| directory.join("java").is_file());
    if !has_java {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let tool = directory.path().join("tools/bmsdripper");
    fs::create_dir_all(&tool).unwrap();
    let mut manifest = dripper();
    manifest["rpc"]["command"][current_os()] = json!(["java", "-version"]);
    manifest["gui"][current_os()] = json!(["${java}", "-version"]);
    fs::write(tool.join("tool.json"), manifest.to_string()).unwrap();
    let tool = tool_registry::load(&tool).unwrap();
    assert!(tool.command[0].starts_with('/') || cfg!(windows));
    assert_eq!(Some(tool.command), tool.gui);
}

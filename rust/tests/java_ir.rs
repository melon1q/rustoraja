//! Runs an IR plugin written in Java with the worker that `ir-worker/build.ps1` builds. Needs the
//! path of that JAR in `BEATORAJA_IR_WORKER`, and `java`, `javac` and `jar` of a JDK in `PATH`.

use std::path::Path;
use std::process::Command;
use std::{env, fs};

use beatoraja::ir::ir_worker::JavaWorker;
use beatoraja::ir::{IrAccount, IrChartData, IrScoreData, ir_connection_manager};

/// Uses what plugins refer to besides `IRConnection`. Plugins are searched below `bms.player.beatoraja.ir`. Writes what it receives to a file.
const PLUGIN: &str = r#"
package bms.player.beatoraja.ir.example;

import java.nio.file.*;
import bms.player.beatoraja.*;
import bms.player.beatoraja.ir.*;

public class ExampleIRConnection implements IRConnection {
    public static final String NAME = "例 IR";
    public static final String HOME = "https://example.com/";

    private static void write(String line) {
        try {
            Files.writeString(Path.of(System.getenv("EXAMPLE_IR_LOG")), line + "\n",
                    StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    private static <T> IRResponse<T> response(boolean succeeded, T data) {
        return new IRResponse<>() {
            public boolean isSucceeded() { return succeeded; }
            public String getMessage() { return succeeded ? "" : "refused"; }
            public T getData() { return data; }
        };
    }

    public IRResponse<IRPlayerData> register(IRAccount account) { return login(account); }

    public IRResponse<IRPlayerData> login(IRAccount account) {
        System.out.println("output of a plugin");
        write("login " + account.id + " " + MainController.getVersion());
        return response(account.password.equals("secret"), new IRPlayerData(account.id, "名前", "九段"));
    }

    public IRResponse<IRPlayerData[]> getRivals() {
        return response(true, new IRPlayerData[] { new IRPlayerData("rival", "ライバル", "") });
    }

    public IRResponse<IRTableData[]> getTableDatas() { return response(true, new IRTableData[0]); }

    public IRResponse<IRScoreData[]> getPlayData(IRPlayerData player, IRChartData chart) {
        ScoreData score = new ScoreData();
        score.setSha256(chart.sha256);
        score.setPlayer("rival");
        score.setNotes(10);
        score.setEpg(7);
        score.setClear(ClearType.Hard.id);
        return response(true, new IRScoreData[] { new IRScoreData(score) });
    }

    public IRResponse<IRScoreData[]> getCoursePlayData(IRPlayerData player, IRCourseData course) {
        return response(true, new IRScoreData[0]);
    }

    public IRResponse<Object> sendPlayData(IRChartData chart, IRScoreData score) {
        write("send " + chart.title + " " + score.sha256 + " " + score.getExscore());
        MainLoader.putIllegalSong(chart.sha256);
        return response(true, null);
    }

    public IRResponse<Object> sendCoursePlayData(IRCourseData course, IRScoreData score) {
        return response(false, null);
    }

    public String getSongURL(IRChartData chart) { return HOME + chart.sha256; }
    public String getCourseURL(IRCourseData course) { return null; }
    public String getPlayerURL(IRPlayerData player) { return null; }
}
"#;

fn run(command: &mut Command) {
    let status = command.status().unwrap();
    assert!(status.success(), "{command:?}: {status}");
}

fn build_plugin(worker: &Path, folder: &Path) {
    let source = folder.join("ExampleIRConnection.java");
    let classes = folder.join("classes");
    fs::write(&source, PLUGIN).unwrap();
    fs::create_dir(folder.join("ir")).unwrap();
    let mut javac = Command::new("javac");
    javac.args(["-encoding", "UTF-8", "--release", "17", "-proc:none", "-cp"]);
    run(javac.arg(worker).arg("-d").arg(&classes).arg(&source));
    let mut jar = Command::new("jar");
    jar.arg("cf").arg(folder.join("ir/example.JAR"));
    run(jar.arg("-C").arg(&classes).arg("."));
}

#[test]
fn plugin_is_used() {
    let Some(worker) = env::var_os("BEATORAJA_IR_WORKER") else {
        eprintln!("skipped: BEATORAJA_IR_WORKER is not set");
        return;
    };
    let worker = std::path::absolute(worker).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().join("空白 と 日本語");
    fs::create_dir(&folder).unwrap();
    build_plugin(&worker, &folder);
    let log = folder.join("log.txt");
    // The only test of this program, so no other thread reads the environment.
    unsafe { env::set_var("EXAMPLE_IR_LOG", &log) };

    ir_connection_manager::register_java_plugins(&JavaWorker {
        java: "java".into(),
        application: vec![worker],
        plugins: JavaWorker::plugins_in(&folder.join("ir")),
    })
    .unwrap();
    assert_eq!(ir_connection_manager::names(), ["例 IR"]);
    let home = ir_connection_manager::home_url("例 IR");
    assert_eq!(home.as_deref(), Some("https://example.com/"));
    assert!(!log.exists(), "discovery must not connect");

    let ir = ir_connection_manager::connect("例 IR").unwrap();
    let account = |password: &str| IrAccount {
        id: Some("user".into()),
        password: Some(password.into()),
        name: Some(String::new()),
    };
    let error = ir.login(&account("wrong")).unwrap_err();
    assert_eq!(error.message(), "refused");
    let player = ir.login(&account("secret")).unwrap();
    assert_eq!(player.id.as_deref(), Some("user"));
    assert_eq!(player.name.as_deref(), Some("名前"));
    let rival = ir.rivals().unwrap().remove(0);
    assert_eq!(rival.name.as_deref(), Some("ライバル"));

    let chart = IrChartData {
        title: "曲".into(),
        sha256: "ab".repeat(32),
        ..IrChartData::default()
    };
    let scores = ir.play_data(None, Some(&chart)).unwrap();
    assert_eq!((scores[0].notes, scores[0].epg), (10, 7));
    let score = IrScoreData {
        sha256: chart.sha256.clone(),
        epg: 3,
        egr: 1,
        ..scores[0].clone()
    };
    ir.send_play_data(&chart, &score).unwrap();
    let url = ir.song_url(&chart).unwrap();
    assert_eq!(url, format!("https://example.com/{}", chart.sha256));
    ir.close();

    let received = fs::read_to_string(&log).unwrap();
    let login = "login user beatoraja 0.9.0";
    let expected = format!("{login}\n{login}\nsend 曲 {} 7\n", chart.sha256);
    assert_eq!(received, expected);
}

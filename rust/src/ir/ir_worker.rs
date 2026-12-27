//! IR worker プロセス。
//!
//! Java で書かれた IR プラグインは、Java 版の `IRWorkerMain` を [`JavaWorker`] で起動して使う。
//! [`serve`] は Rust の [`IrConnection`] を同じプロトコルで公開する。

use std::ffi::OsString;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use std::{env, thread};

use super::ir_connection_manager::IrMetadata;
use super::ir_worker_protocol::{Discovery, Method, Request, Response};
use super::{IrConnection, IrError, IrResult, IrScoreData};
use crate::gdx_json;

const WORKER_CLASS: &str = "bms.player.beatoraja.ir.IRWorkerMain";
const PLUGIN_CLASSPATH: &str = "beatoraja.ir.classpath";
/// Bounds discovery independently of potentially large rival score responses.
const MAX_METADATA: u64 = 1024 * 1024;

/// Java 版の IR worker の起動方法
#[derive(Debug, Clone)]
pub struct JavaWorker {
    pub java: PathBuf,
    /// Java 版の beatoraja と、それが使うライブラリ
    pub application: Vec<PathBuf>,
    /// IR プラグイン
    pub plugins: Vec<PathBuf>,
}

impl JavaWorker {
    /// `directory` (通常は `ir`) にある jar を名前の順に集める
    pub fn plugins_in(directory: &std::path::Path) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(directory).into_iter().flatten().flatten();
        let is_jar = |path: &PathBuf| {
            let extension = path.extension().unwrap_or_default();
            extension.eq_ignore_ascii_case("jar")
        };
        let mut plugins: Vec<_> = entries.map(|entry| entry.path()).filter(is_jar).collect();
        plugins.sort();
        plugins
    }

    /// `argument`: IR の名前、または `--metadata`
    pub fn start(&self, argument: &str) -> io::Result<Child> {
        let join = |paths: &mut dyn Iterator<Item = &PathBuf>| {
            env::join_paths(paths).map_err(io::Error::other)
        };
        let mut plugins = OsString::from(format!("-D{PLUGIN_CLASSPATH}="));
        plugins.push(join(&mut self.plugins.iter())?);
        let classpath = join(&mut self.application.iter().chain(&self.plugins))?;
        Command::new(&self.java)
            .arg(plugins)
            .arg("-cp")
            .arg(classpath)
            .args([WORKER_CLASS, argument])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    }

    /// Plugin classes are discovered in a short-lived worker.
    pub fn discover(&self, timeout: Duration) -> io::Result<Vec<IrMetadata>> {
        if self.plugins.is_empty() {
            return Ok(Vec::new());
        }
        let mut process = self.start("--metadata")?;
        let metadata = read_metadata(&mut process, timeout);
        // 正常に終わっていれば失敗する
        let _ = process.kill();
        process.wait()?;
        metadata
    }
}

fn read_metadata(process: &mut Child, timeout: Duration) -> io::Result<Vec<IrMetadata>> {
    let deadline = Instant::now() + timeout;
    drop(process.stdin.take());
    let output = process.stdout.take();
    let output = output.ok_or_else(|| io::Error::other("The worker has no pipes"))?;
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = output.take(MAX_METADATA + 1).read_to_end(&mut bytes);
        // 時間切れなら受け取る側がもういない
        let _ = sender.send(result.map(|_| bytes));
    });
    let bytes = receiver.recv_timeout(timeout).map_err(io::Error::other)??;
    if bytes.len() as u64 > MAX_METADATA {
        return Err(io::Error::other("IR metadata exceeds 1 MiB"));
    }
    let status = loop {
        if let Some(status) = process.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(5));
    };
    if !status.success() {
        return Err(io::Error::other("IR metadata worker failed"));
    }
    let discovery: Discovery =
        gdx_json::from_str(&String::from_utf8_lossy(&bytes)).map_err(io::Error::other)?;
    let connections = discovery.connections;
    let connections = connections.ok_or_else(|| io::Error::other("Missing IR metadata"))?;
    let metadata = connections.into_iter().flatten().filter_map(|metadata| {
        Some(IrMetadata {
            name: metadata.name?,
            home: metadata.home,
        })
    });
    Ok(metadata.collect())
}

/// `input` の要求に1行ずつ応答する。`input` が終わったら戻る
pub fn serve(
    connection: &dyn IrConnection,
    input: impl BufRead,
    mut output: impl Write,
) -> io::Result<()> {
    for line in input.lines() {
        let response = match gdx_json::from_str::<Request>(&line?) {
            Ok(request) => handle(connection, request),
            Err(error) => Response::error(format!("Invalid IR worker request : {error}")),
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

fn handle(connection: &dyn IrConnection, request: Request) -> Response {
    let method = request.method;
    let response = respond(connection, request);
    response.unwrap_or_else(|error| Response {
        review_unsupported: matches!(method, Method::GetReview | Method::SetReview)
            && matches!(error, IrError::Unsupported(_)),
        ..Response::error(error.message())
    })
}

fn respond(connection: &dyn IrConnection, request: Request) -> IrResult<Response> {
    fn wrap<T>(values: Vec<T>) -> Vec<Option<T>> {
        values.into_iter().map(Some).collect()
    }
    fn required<T>(value: Option<T>) -> IrResult<T> {
        value.ok_or_else(|| IrError::failed("IR worker method error : missing argument"))
    }
    let text = |text: Option<String>| Response {
        succeeded: text.is_some(),
        text,
        ..Response::default()
    };
    let scores = |scores: Vec<IrScoreData>| Response {
        scores: wrap(scores),
        ..Response::succeeded()
    };
    let player = request.player.as_ref();
    Ok(match request.method {
        Method::Register => Response {
            player: Some(connection.register(&required(request.account)?)?),
            ..Response::succeeded()
        },
        Method::Login => Response {
            player: Some(connection.login(&required(request.account)?)?),
            ..Response::succeeded()
        },
        Method::GetRivals => Response {
            players: wrap(connection.rivals()?),
            ..Response::succeeded()
        },
        Method::GetTableDatas => Response {
            tables: wrap(connection.table_data()?),
            ..Response::succeeded()
        },
        Method::GetPlayData if request.chart.is_some() => {
            scores(connection.play_data(player, request.chart.as_ref())?)
        }
        Method::GetPlayData => {
            let sync = connection.play_data_since(player, request.score_revision)?;
            Response {
                score_revision: sync.score_revision,
                has_more: sync.has_more,
                ..scores(sync.scores)
            }
        }
        Method::GetCoursePlayData => {
            scores(connection.course_play_data(player, &required(request.course)?)?)
        }
        Method::SendPlayData => {
            connection.send_play_data(&required(request.chart)?, &required(request.score)?)?;
            Response::succeeded()
        }
        Method::SendCoursePlayData => {
            let (course, score) = (required(request.course)?, required(request.score)?);
            connection.send_course_play_data(&course, &score)?;
            Response::succeeded()
        }
        Method::GetReview => {
            let state =
                connection.review(&required(request.review_sha256)?, request.review_ln_mode)?;
            Response {
                review_state: state.as_ref().map(Into::into),
                ..Response::succeeded()
            }
        }
        Method::SetReview => {
            let review = required(request.review)?.to_review();
            let state = connection.set_review(&review.map_err(IrError::Failed)?)?;
            Response {
                review_state: state.as_ref().map(Into::into),
                ..Response::succeeded()
            }
        }
        Method::GetSongUrl => text(connection.song_url(&required(request.chart)?)),
        Method::GetCourseUrl => text(connection.course_url(&required(request.course)?)),
        Method::GetPlayerUrl => text(connection.player_url(&required(request.player)?)),
        Method::GetVersionInfo => Response {
            version: connection.version_info(&request.current_version.unwrap_or_default())?,
            ..Response::succeeded()
        },
        Method::GetIllegalSongs => Response {
            illegal_songs: wrap(connection.illegal_songs()?),
            ..Response::succeeded()
        },
    })
}

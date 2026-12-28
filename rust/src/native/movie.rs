//! A bounded, asynchronous FFmpeg video decoder. The game continues even if
//! FFmpeg is absent or a particular video cannot be decoded.
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use beatoraja::graphics::{Pixmap, Texture};
use beatoraja::play::bga::{Movie, MovieLoader};
use beatoraja::song::SongResource;

const FPS: i64 = 30;

fn command(name: &str) -> Command {
    let mut command = Command::new(name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

pub fn loader() -> MovieLoader {
    Arc::new(|resource| Ok(Box::new(Video::open(resource)?) as Box<dyn Movie>))
}

struct Decoder {
    process: Child,
    frames: Option<mpsc::Receiver<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
}

impl Decoder {
    fn start(path: &Path, width: u32, height: u32) -> io::Result<Self> {
        let filter = format!("scale={width}:{height},fps={FPS}");
        let mut process = command("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args([
                "-an", "-sn", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdout = process
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("No FFmpeg pipe"))?;
        let (send, frames) = mpsc::sync_channel(3);
        let size = width as usize * height as usize * 4;
        let reader = thread::spawn(move || {
            loop {
                let mut bytes = vec![0; size];
                if stdout.read_exact(&mut bytes).is_err() || send.send(bytes).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            process,
            frames: Some(frames),
            reader: Some(reader),
        })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.frames.take();
        let _ = self.process.kill();
        let _ = self.process.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

struct Video {
    path: PathBuf,
    _temporary: Option<tempfile::NamedTempFile>,
    width: u32,
    height: u32,
    decoder: Option<Decoder>,
    start: i64,
    index: i64,
    looped: bool,
    current: Option<Texture>,
}

impl Video {
    fn open(resource: &SongResource) -> io::Result<Self> {
        let temporary = if resource.local_path().is_none() {
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(&resource.read()?)?;
            Some(file)
        } else {
            None
        };
        let path = resource
            .local_path()
            .map(Path::to_path_buf)
            .or_else(|| temporary.as_ref().map(|file| file.path().to_owned()))
            .ok_or(io::ErrorKind::NotFound)?;
        let output = command("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height",
                "-of",
                "csv=p=0:s=x",
                "-i",
            ])
            .arg(&path)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        let dimensions = String::from_utf8_lossy(&output.stdout);
        let (width, height) = dimensions
            .trim()
            .split_once('x')
            .ok_or_else(|| io::Error::other("Invalid video dimensions"))?;
        let (width, height) = (width.parse::<u32>().ok(), height.parse::<u32>().ok());
        let (Some(width), Some(height)) = (width.filter(|&n| n > 0), height.filter(|&n| n > 0))
        else {
            return Err(io::Error::other("Invalid video dimensions"));
        };
        let scale = (1920.0 / width as f32).min(1080.0 / height as f32).min(1.0);
        let (width, height) = (
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
        );
        Ok(Self {
            path,
            _temporary: temporary,
            width,
            height,
            decoder: None,
            start: 0,
            index: -1,
            looped: false,
            current: None,
        })
    }
}

impl Movie for Video {
    fn play(&mut self, time: i64, is_looped: bool) {
        self.stop();
        self.start = time;
        self.looped = is_looped;
        self.decoder = Decoder::start(&self.path, self.width, self.height).ok();
    }

    fn frame(&mut self, time: i64) -> Option<Texture> {
        let target = time.saturating_sub(self.start).max(0).saturating_mul(FPS) / 1000;
        let mut restart = false;
        if let Some(decoder) = &self.decoder {
            if let Some(frames) = &decoder.frames {
                let mut latest = None;
                // Never block the render thread; skip decoded frames only when
                // the playback clock has moved past them.
                while self.index < target {
                    match frames.try_recv() {
                        Ok(bytes) => {
                            self.index += 1;
                            latest = Some(bytes);
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            restart = self.looped;
                            break;
                        }
                    }
                }
                if let Some(bytes) = latest {
                    self.current =
                        Pixmap::from_rgba(self.width, self.height, bytes).map(Texture::new);
                }
            }
        }
        if restart {
            self.start = time;
            self.index = -1;
            self.decoder.take();
            self.decoder = Decoder::start(&self.path, self.width, self.height).ok();
        }
        self.current.clone()
    }

    fn stop(&mut self) {
        self.decoder.take();
        self.current = None;
        self.index = -1;
    }
}

//! Desktop integration: opening pages and files, and copying images. Text goes through the
//! clipboard of the window.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use url::Url;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Paths are arguments, never script source.
const MAC_IMAGE_SCRIPT: &str = "
ObjC.import('AppKit');
function run(argv) {
	var data = $.NSData.dataWithContentsOfFile($(argv[0]));
	if (!data || data.isNil()) throw new Error('Cannot read screenshot');
	var image = $.NSImage.alloc.initWithData(data);
	if (!image || image.isNil()) throw new Error('Invalid screenshot');
	var tiff = image.TIFFRepresentation;
	if (!tiff || tiff.isNil()) throw new Error('Cannot convert screenshot');
	var board = $.NSPasteboard.generalPasteboard;
	board.clearContents;
	if (!board.setDataForType(data, $.NSPasteboardTypePNG)
			|| !board.setDataForType(tiff, $.NSPasteboardTypeTIFF))
		throw new Error('Clipboard write failed');
}
";
const WINDOWS_IMAGE_SCRIPT: &str = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
    $image = [System.Drawing.Image]::FromFile($env:BEATORAJA_IMAGE); \
    [System.Windows.Forms.Clipboard]::SetImage($image)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Mac,
    Windows,
    Other,
}

const PLATFORM: Platform = if cfg!(target_os = "macos") {
    Platform::Mac
} else if cfg!(windows) {
    Platform::Windows
} else {
    Platform::Other
};

/// Encodes only raw path brackets at the browser boundary, preserving all other URL components.
fn browser_uri(uri: &str) -> io::Result<String> {
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message);
    let parsed = Url::parse(uri).map_err(|error| invalid(&error.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(invalid("Only HTTP(S) browser URLs are supported"));
    }
    let Some(authority) = uri.find("://").map(|index| index + 3) else {
        return Err(invalid("The URL has no host"));
    };
    let end = |start: usize, stops: &[char]| {
        uri[start..]
            .find(stops)
            .map_or(uri.len(), |index| start + index)
    };
    let start = end(authority, &['/', '?', '#']);
    let end = end(start, &['?', '#']);
    let path = uri[start..end].replace('[', "%5B").replace(']', "%5D");
    Ok(format!("{}{path}{}", &uri[..start], &uri[end..]))
}

fn command(program: &str, arguments: &[&OsStr]) -> Command {
    let mut command = Command::new(program);
    command.args(arguments);
    command
}

fn open_command(platform: Platform, target: &OsStr) -> Command {
    match platform {
        Platform::Mac => command("/usr/bin/open", &[target]),
        Platform::Windows => {
            let handler = OsStr::new("url.dll,FileProtocolHandler");
            command("rundll32", &[handler, target])
        }
        Platform::Other => command("xdg-open", &[target]),
    }
}

fn copy_command(platform: Platform, path: &Path) -> io::Result<Command> {
    let arguments = |texts: &[&str]| texts.iter().map(OsString::from).collect::<Vec<_>>();
    Ok(match platform {
        Platform::Mac => {
            let mut command = Command::new("/usr/bin/osascript");
            command
                .args(arguments(&["-l", "JavaScript", "-e", MAC_IMAGE_SCRIPT]))
                .arg(path);
            command
        }
        Platform::Windows => {
            let mut command = Command::new("powershell");
            command
                .args(arguments(&["-NoProfile", "-STA", "-Command"]))
                .arg(WINDOWS_IMAGE_SCRIPT)
                .env("BEATORAJA_IMAGE", path);
            command
        }
        Platform::Other if std::env::var_os("WAYLAND_DISPLAY").is_some() => {
            let mut command = Command::new("wl-copy");
            command
                .args(arguments(&["--type", "image/png"]))
                .stdin(std::fs::File::open(path)?);
            command
        }
        Platform::Other => {
            let mut command = Command::new("xclip");
            command
                .args(arguments(&[
                    "-selection",
                    "clipboard",
                    "-t",
                    "image/png",
                    "-i",
                ]))
                .arg(path);
            command
        }
    })
}

/// Waits for the helper, but not longer than `timeout`.
fn run(command: &mut Command, timeout: Duration) -> io::Result<()> {
    let mut process = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let result = wait(&mut process, timeout);
    if result.is_err() {
        // It may have ended in the meantime.
        let _ = process.kill();
        let _ = process.wait();
    }
    result
}

fn wait(process: &mut Child, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        match process.try_wait()? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => {
                return Err(io::Error::other(format!(
                    "Desktop helper ended with {status}"
                )));
            }
            None if Instant::now() > deadline => return Err(io::ErrorKind::TimedOut.into()),
            None => thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn report(action: &str, result: io::Result<()>) -> bool {
    if let Err(error) = &result {
        log::warn!("{action} failed: {error}");
    }
    result.is_ok()
}

/// Opens a page in the browser. Only HTTP(S) URLs are accepted.
pub fn open_uri(uri: &str) -> bool {
    let result = browser_uri(uri)
        .and_then(|uri| run(&mut open_command(PLATFORM, OsStr::new(&uri)), TIMEOUT));
    report("Browser launch", result)
}

/// Opens a file or folder with the program it belongs to.
pub fn open_path(path: &Path) -> bool {
    let result = path
        .canonicalize()
        .and_then(|path| run(&mut open_command(PLATFORM, path.as_os_str()), TIMEOUT));
    report("File/folder launch", result)
}

/// Copies a saved PNG. A failure does not invalidate the saved screenshot.
pub fn copy_image(path: &Path) -> bool {
    let result = std::path::absolute(path).and_then(|path| {
        if !path.is_file() {
            return Err(io::ErrorKind::NotFound.into());
        }
        run(&mut copy_command(PLATFORM, &path)?, TIMEOUT)
    });
    report("Screenshot clipboard copy", result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_path_brackets_are_encoded() {
        for (uri, expected) in [
            (
                "https://a.test/x[1]/y?z=[2]#[3]",
                "https://a.test/x%5B1%5D/y?z=[2]#[3]",
            ),
            ("http://[::1]:80/[a]", "http://[::1]:80/%5Ba%5D"),
            ("HTTPS://a.test?q=[1]", "HTTPS://a.test?q=[1]"),
            ("https://a.test/%5B", "https://a.test/%5B"),
        ] {
            assert_eq!(browser_uri(uri).unwrap(), expected);
        }
        for uri in ["file:///etc/passwd", "javascript:alert(1)", "a.test", ""] {
            assert!(browser_uri(uri).is_err(), "{uri}");
        }
    }

    #[test]
    fn helpers_get_paths_as_arguments() {
        let path = Path::new("/a b/$(x).png");
        for platform in [Platform::Mac, Platform::Windows, Platform::Other] {
            let command = open_command(platform, path.as_os_str());
            assert_eq!(command.get_args().last(), Some(path.as_os_str()));
        }
        let command = copy_command(Platform::Mac, path).unwrap();
        assert_eq!(command.get_args().last(), Some(path.as_os_str()));
    }

    #[cfg(unix)]
    #[test]
    fn helpers_are_bounded() {
        let limit = Duration::from_millis(100);
        assert!(run(&mut Command::new("true"), limit * 50).is_ok());
        assert!(run(&mut Command::new("false"), limit * 50).is_err());
        let start = Instant::now();
        let error = run(Command::new("sleep").arg("10"), limit).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

use std::fmt::{Display, Write};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use beatoraja::song::resource_resolver::Lookup;
use beatoraja::song::{DirectoryLookup, FolderLookup, SongResource, archive, song_utils};

use crate::chart_dump::hash;
use crate::{Line, replay};

fn result<T: Display>(result: io::Result<T>) -> String {
    let value = result.map(|value| value.to_string());
    value.unwrap_or_else(|error| {
        // `cargo test -- --nocapture` tells why something failed
        eprintln!("{error}");
        "error".into()
    })
}

fn optional(result: io::Result<Option<String>>) -> String {
    self::result(result.map(|value| value.unwrap_or_else(|| "null".into())))
}

fn text(bytes: &[u8]) -> String {
    let content: String = bytes.iter().map(|&byte| char::from(byte)).collect();
    format!("{}:{}", bytes.len(), hash(&content))
}

fn collect(root: &Path, directory: &Path, files: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(root, &path, files);
        } else {
            let name = path.strip_prefix(root).unwrap().display().to_string();
            files.push((name, text(&fs::read(&path).unwrap())));
        }
    }
}

fn files(directory: &Path) -> String {
    let mut files = Vec::new();
    collect(directory, directory, &mut files);
    // Java compares UTF-16, which gives the same order for these names
    files.sort();
    let lines = files
        .into_iter()
        .map(|(name, text)| format!("{name} {text}\n"));
    hash(&lines.collect::<String>())
}

struct Archive {
    directory: tempfile::TempDir,
    file: PathBuf,
}

impl Archive {
    fn new(line: &Line) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join(format!("s.{}", line.args[0]));
        fs::write(&file, BASE64_URL_SAFE_NO_PAD.decode(line.args[1]).unwrap()).unwrap();
        Self { directory, file }
    }

    fn contents(&self) -> String {
        result(archive::read_contents(&self.file).map(|contents| {
            let root = contents.root_directory.unwrap_or_else(|| "null".into());
            let entries = hash(&contents.entries.join("\n"));
            format!("{entries}/{}/{root}", contents.entries.len())
        }))
    }

    fn entries(&self) -> String {
        let contents = archive::read_contents(&self.file);
        let (entries, shared) = match contents {
            Ok(contents) => (contents.entries, contents.root_directory),
            Err(_) => (
                ["file1.txt", "set/chart.bms"].map(String::from).into(),
                None,
            ),
        };
        let root = self.directory.path().display().to_string();
        let relative = |path: &str| path.strip_prefix(&root).unwrap().to_string();
        let mut all = String::new();
        for entry in entries {
            let is_metadata = entry.starts_with("__") || entry.starts_with("._");
            let shared = shared.as_deref().filter(|_| !is_metadata);
            let path = archive::virtual_path(&self.file, &entry, shared).unwrap();
            let resource = SongResource::from(&*path);
            let _ = writeln!(
                all,
                "{}|{}|{}|{}|{}|{}|{}|{}",
                relative(path.to_str().unwrap()),
                relative(&resource.display_path()),
                resource.name(),
                result(resource.exists()),
                result(resource.size()),
                result(archive::read_entry(&path).map(|content| text(&content))),
                result(resource.open_stream().and_then(|mut stream| {
                    let mut content = Vec::new();
                    stream.read_to_end(&mut content)?;
                    Ok(text(&content))
                })),
                archive::is_chart_entry(&entry)
            );
        }
        hash(&all)
    }

    fn lookup(&self, line: &Line) -> String {
        let path = self.directory.path().join(line.args[0]);
        let start = SongResource::from(&*path);
        let parent = start.parent();
        let lookup = DirectoryLookup::new(parent.clone());
        let children = start.list().map(|children| {
            let children = children.iter();
            let children =
                children.map(|child| format!("{}{},", child.name(), child.is_directory()));
            children.collect::<String>()
        });
        let mut out = format!(
            "{}|{}|{}|{}|{}\n",
            start.name(),
            parent.name(),
            result(start.exists()),
            result(parent.exists()),
            result(children)
        );
        for query in line.args[1].split('|') {
            let resolved = start.resolve(query).and_then(|resolved| {
                let exists = resolved.exists()?;
                Ok(format!("{}|{exists}", resolved.name()))
            });
            let _ = writeln!(
                out,
                "{}|{}|{}|{}",
                result(resolved),
                result(lookup.exists(query)),
                optional(lookup.fallback(query)),
                optional(lookup.find(query))
            );
        }
        hash(&out)
    }

    fn extract(&self, line: &Line) -> String {
        let target = self.directory.path().join("out");
        fs::create_dir(&target).unwrap();
        let extract = || {
            let chart = archive::virtual_path(&self.file, line.args[0], None)?;
            let active: archive::Active = Arc::new(|| true);
            let chart = archive::extract_chart_with_audio(&chart, &target, line.arg(1), active)?;
            let chart = chart.strip_prefix(&target).unwrap().display();
            Ok(format!("{chart}|{}", files(&target)))
        };
        result(extract())
    }

    fn expand(&self) -> String {
        let expanded = archive::expand_to_song_directory(&self.file).map(|expanded| {
            let directory = self.directory.path();
            let expanded = expanded.strip_prefix(directory).unwrap().display();
            format!("{expanded}|{}", files(directory))
        });
        format!("{} {}", result(expanded), u8::from(self.file.exists()))
    }
}

#[test]
fn song_files() {
    let mut archive = None;
    let mut directory = tempfile::tempdir().unwrap();
    let mut lookups = None;
    let null = |value: Option<String>| value.unwrap_or_else(|| "null".into());
    replay(
        "song_files",
        include_str!("../golden/song_files.txt"),
        |line| {
            let current = archive.as_ref();
            match line.name {
                "archive" => {
                    let new = Archive::new(line);
                    let contents = new.contents();
                    archive = Some(new);
                    return Some(contents);
                }
                "entries" => return current.map(Archive::entries),
                "lookup" => return current.map(|archive| archive.lookup(line)),
                "extract" => return current.map(|archive| archive.extract(line)),
                "expand" => return current.map(Archive::expand),
                "path" => {
                    let path = Path::new(line.args[0]);
                    let archive_path = archive::archive_path(path);
                    return Some(format!(
                        "{} {} {} {}",
                        u8::from(archive::is_virtual_path(path)),
                        null(archive_path.map(|path| path.display().to_string())),
                        match archive::entry_name(path) {
                            Some(name) if name.is_empty() => "\"\"".into(),
                            name => null(name),
                        },
                        SongResource::from(path).display_path()
                    ));
                }
                "virtual" => {
                    let root = line.args[0].replace('"', "");
                    let root = (root != "null").then_some(&*root);
                    let path = Path::new("/s/a.zip");
                    let show =
                        |path: io::Result<PathBuf>| result(path.map(|p| p.display().to_string()));
                    return Some(format!(
                        "{} {}",
                        show(archive::virtual_path(path, line.args[1], root)),
                        show(archive::virtual_root(path, root))
                    ));
                }
                "directory" => {
                    directory = tempfile::tempdir().unwrap();
                    lookups = None;
                }
                "file" => {
                    let path = directory.path().join(line.args[0]);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, [1]).unwrap();
                }
                "local" => {
                    let path = directory.path();
                    let (folder, plain) = lookups.get_or_insert_with(|| {
                        let plain = DirectoryLookup::new(SongResource::local(path));
                        (FolderLookup::new(path.into()), plain)
                    });
                    let query = &line.args[0].replace('"', "");
                    return Some(format!(
                        "{} {} {} {} {} {}",
                        result(folder.exists(query)),
                        optional(folder.fallback(query)),
                        optional(folder.find(query)),
                        u8::from(folder.exists_ignoring_case(query)),
                        result(plain.exists(query)),
                        optional(plain.fallback(query))
                    ));
                }
                "crc" => {
                    let roots = ["/songs", "/more/songs", "/songs/in/side", "relative"];
                    let roots: Vec<_> = roots[..line.arg(1)]
                        .iter()
                        .map(ToString::to_string)
                        .collect();
                    let path = line.args[0].replace('"', "");
                    return Some(song_utils::crc32(&path, &roots, "/app"));
                }
                "illegal" => {
                    let hashes = song_utils::ILLEGAL_SONGS;
                    return Some(format!("{} {}", hashes.len(), hash(&hashes.concat())));
                }
                name => panic!("unknown line {name}"),
            }
            None
        },
    );
}

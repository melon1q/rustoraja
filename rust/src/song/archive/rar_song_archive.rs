//! RAR implementation backed by the crate `rars`.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rars::{Archive, ArchiveMember, ArchiveMemberDetail, ArchiveReadOptions, ArchiveReader};

use super::song_archive::{Entry, OpenArchive, OutputLimit, normalize_entry_name};
use crate::bms::model::Encoding;

const MAX_DICTIONARY_SIZE: u64 = 256 * 1024 * 1024;

struct RarSongArchive {
    archive: Archive,
    entries: Vec<Entry>,
}

fn options() -> ArchiveReadOptions<'static> {
    ArchiveReadOptions::new().with_max_rar50_dictionary_bytes(MAX_DICTIONARY_SIZE)
}

/// The size of the window that the header of a RAR5 or RAR7 file declares
fn dictionary_size(compression_info: u64) -> u64 {
    let is_version_7 = compression_info & 0x3F == 1;
    let exponent = compression_info >> 10 & if is_version_7 { 0x1F } else { 0x0F };
    let size = 0x20000 << exponent;
    if is_version_7 {
        size + size / 32 * (compression_info >> 15 & 0x1F)
    } else {
        size
    }
}

fn validate(member: &ArchiveMember, archive: &Path) -> io::Result<()> {
    let meta = &member.meta;
    let is_dictionary_too_large = match member.detail {
        ArchiveMemberDetail::Rar50Plus {
            compression_info, ..
        } => !meta.is_directory && dictionary_size(compression_info) > MAX_DICTIONARY_SIZE,
        _ => false,
    };
    let problem = if meta.is_redirection {
        "RAR links are not supported"
    } else if is_dictionary_too_large {
        "RAR dictionary is too large"
    } else if meta.is_encrypted {
        "Password protected RAR entries are not supported"
    } else if meta.is_split_before || meta.is_split_after {
        "Split RAR archives are not supported"
    } else {
        return Ok(());
    };
    Err(io::Error::other(format!(
        "{problem}: {}",
        archive.display()
    )))
}

fn decode_name(name: &[u8]) -> String {
    match str::from_utf8(name) {
        Ok(name) => name.into(),
        Err(_) => Encoding::Ms932.decode_to_string(name),
    }
}

pub(super) fn open(path: &Path) -> io::Result<Box<dyn OpenArchive>> {
    let archive = ArchiveReader::read_path_with_options(path, options()).map_err(|error| {
        use rars::ErrorKind::{BadPassword, Io, PasswordRequired, SourceChanged};
        let problem = match error.kind() {
            BadPassword | PasswordRequired => "Password protected RAR archives are not supported",
            Io | SourceChanged => "Unable to read RAR archive",
            _ => "RAR archive has broken headers",
        };
        io::Error::other(format!("{problem}: {}: {error}", path.display()))
    })?;
    let mut entries = Vec::new();
    for member in archive.members() {
        validate(&member, path)?;
        entries.push(Entry {
            name: decode_name(&member.meta.name),
            is_directory: member.meta.is_directory,
            size: member.meta.unpacked_size,
        });
    }
    Ok(Box::new(RarSongArchive { archive, entries }))
}

impl OpenArchive for RarSongArchive {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn matches(&self, entry: &Entry, name: &str) -> bool {
        normalize_entry_name(&entry.name).is_some_and(|entry| entry == name)
    }

    fn reader(&self, index: usize) -> io::Result<Box<dyn Read>> {
        let reader = self.archive.open_member(index, options());
        Ok(Box::new(reader.map_err(io::Error::other)?))
    }

    fn extract(&self, targets: Vec<Option<PathBuf>>, limit: &Arc<OutputLimit>) -> io::Result<()> {
        if !self.archive.has_solid_flag() {
            return self.copy_entries(targets, limit);
        }
        // Decodes everything once, because the files of a solid archive depend on the previous ones.
        let mut targets = targets.into_iter();
        let open = |_: &_| -> rars::Result<Box<dyn Write>> {
            Ok(match targets.next().flatten() {
                Some(target) => Box::new(limit.create(&target)?),
                None => Box::new(io::sink()),
            })
        };
        self.archive
            .extract_to_with_options(options(), open)
            .map_err(io::Error::other)
    }
}

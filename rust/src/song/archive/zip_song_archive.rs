//! ZIP implementation, including CP932 fallback for legacy Japanese archives.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flate2::Crc;
use flate2::read::DeflateDecoder;

use super::song_archive::{Entry, OpenArchive, OutputLimit};
use crate::bms::model::Encoding;

const END_SIGNATURE: &[u8] = b"PK\x05\x06";
const END_SIZE: usize = 22;
const ZIP64_LOCATOR_SIZE: usize = 20;
const HEADER_SIZE: usize = 46;
const LOCAL_HEADER_SIZE: usize = 30;

const FLAG_ENCRYPTED: u16 = 1;
const FLAG_UTF8: u16 = 1 << 11;

const STORED: u16 = 0;
const DEFLATED: u16 = 8;

const EXTRA_ZIP64: u16 = 0x0001;
const EXTRA_UNICODE_NAME: u16 = 0x7075;

/// Where the content of an entry is
struct Location {
    method: u16,
    is_encrypted: bool,
    header: u64,
    compressed_size: u64,
}

struct ZipSongArchive {
    file: File,
    entries: Vec<Entry>,
    locations: Vec<Location>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Invalid ZIP: {message}"),
    )
}

/// Reads little-endian numbers from a header
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn bytes(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let (bytes, rest) = self
            .0
            .split_at_checked(length)
            .ok_or_else(|| invalid("a header is cut off"))?;
        self.0 = rest;
        Ok(bytes)
    }

    fn number<const N: usize>(&mut self) -> io::Result<u64> {
        let mut number = [0; 8];
        number[..N].copy_from_slice(self.bytes(N)?);
        Ok(u64::from_le_bytes(number))
    }

    fn u16(&mut self) -> io::Result<u16> {
        Ok(self.number::<2>()? as u16)
    }

    fn u32(&mut self) -> io::Result<u32> {
        Ok(self.number::<4>()? as u32)
    }

    fn u64(&mut self) -> io::Result<u64> {
        self.number::<8>()
    }
}

fn read_at(mut file: &File, position: u64, length: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(position))?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The headers of all entries, the central directory, and how much data comes before the archive
fn read_directory(file: &File) -> io::Result<(Vec<u8>, u64)> {
    let length = file.metadata()?.len();
    // The end record is followed by a comment of at most 65535 bytes.
    let tail_length = length.min((ZIP64_LOCATOR_SIZE + END_SIZE + usize::from(u16::MAX)) as u64);
    let tail = read_at(file, length - tail_length, tail_length as usize)?;
    let ends = tail.windows(END_SIGNATURE.len()).enumerate().rev();
    let end = ends
        .filter(|(_, bytes)| *bytes == END_SIGNATURE)
        .map(|(position, _)| position)
        .find(|&position| {
            let comment = tail.get(position + END_SIZE - 2..position + END_SIZE);
            comment.is_some_and(|size| {
                let comment = usize::from(u16::from_le_bytes([size[0], size[1]]));
                position + END_SIZE + comment == tail.len()
            })
        })
        .ok_or_else(|| invalid("no end of the central directory"))?;
    let mut fields = Fields(&tail[end + 12..]);
    let mut size = u64::from(fields.u32()?);
    let mut offset = u64::from(fields.u32()?);
    let mut directory_end = length - tail_length + end as u64;
    let locator = end
        .checked_sub(ZIP64_LOCATOR_SIZE)
        .map(|start| &tail[start..end])
        .filter(|locator| locator.starts_with(b"PK\x06\x07"));
    if let Some(locator) = locator {
        let position = Fields(&locator[8..]).u64()?;
        let record = read_at(file, position, 56)?;
        if record.starts_with(b"PK\x06\x06") {
            let mut fields = Fields(&record[40..]);
            size = fields.u64()?;
            offset = fields.u64()?;
            directory_end = position;
        }
    }
    let start = directory_end
        .checked_sub(size)
        .ok_or_else(|| invalid("bad size of the central directory"))?;
    let base = start
        .checked_sub(offset)
        .ok_or_else(|| invalid("bad offset of the central directory"))?;
    let size = usize::try_from(size).map_err(|_| invalid("the central directory is too large"))?;
    Ok((read_at(file, start, size)?, base))
}

struct Header<'a> {
    made_by_dos: bool,
    flags: u16,
    location: Location,
    size: u64,
    name: &'a [u8],
    extra: &'a [u8],
}

fn extra_field(extra: &[u8], id: u16) -> Option<Fields<'_>> {
    let mut extra = Fields(extra);
    loop {
        let found = extra.u16().ok()?;
        let length = extra.u16().ok()?;
        let content = extra.bytes(length.into()).ok()?;
        if found == id {
            return Some(Fields(content));
        }
    }
}

fn read_header<'a>(fields: &mut Fields<'a>) -> io::Result<Header<'a>> {
    let mut fixed = Fields(fields.bytes(HEADER_SIZE)?);
    if fixed.bytes(4)? != b"PK\x01\x02" {
        return Err(invalid("bad header"));
    }
    let made_by = fixed.u16()?;
    fixed.bytes(2)?; // version needed
    let flags = fixed.u16()?;
    let method = fixed.u16()?;
    fixed.bytes(8)?; // time, date, CRC
    let mut compressed_size = u64::from(fixed.u32()?);
    let mut size = u64::from(fixed.u32()?);
    let name_length = fixed.u16()?;
    let extra_length = fixed.u16()?;
    let comment_length = fixed.u16()?;
    fixed.bytes(8)?; // disk, attributes
    let mut header = u64::from(fixed.u32()?);
    let name = fields.bytes(name_length.into())?;
    let extra = fields.bytes(extra_length.into())?;
    fields.bytes(comment_length.into())?;
    if let Some(mut large) = extra_field(extra, EXTRA_ZIP64) {
        for value in [&mut size, &mut compressed_size, &mut header] {
            if *value == u64::from(u32::MAX) {
                *value = large.u64()?;
            }
        }
    }
    Ok(Header {
        made_by_dos: made_by >> 8 == 0,
        flags,
        location: Location {
            method,
            is_encrypted: flags & FLAG_ENCRYPTED != 0,
            header,
            compressed_size,
        },
        size,
        name,
        extra,
    })
}

/// The name in an archive that is not plain UTF-8
fn legacy_name(header: &Header) -> io::Result<String> {
    if header.flags & FLAG_UTF8 != 0 {
        return Ok(String::from_utf8_lossy(header.name).into_owned());
    }
    let name = Encoding::Ms932.decode_to_string(header.name);
    if name.contains(char::REPLACEMENT_CHARACTER) {
        return Err(invalid("an entry name is neither UTF-8 nor CP932"));
    }
    if let Some(mut unicode) = extra_field(header.extra, EXTRA_UNICODE_NAME) {
        let mut crc = Crc::new();
        crc.update(header.name);
        let is_current = unicode.bytes(1).is_ok() && unicode.u32().is_ok_and(|n| n == crc.sum());
        if is_current {
            return Ok(String::from_utf8_lossy(unicode.0).into_owned());
        }
    }
    Ok(if header.made_by_dos && !name.contains('/') {
        name.replace('\\', "/")
    } else {
        name
    })
}

pub(super) fn open(archive: &Path) -> io::Result<Box<dyn OpenArchive>> {
    let file = File::open(archive)?;
    let (directory, base) = read_directory(&file)?;
    let mut fields = Fields(&directory);
    let mut headers = Vec::new();
    while !fields.0.is_empty() {
        let mut header = read_header(&mut fields)?;
        header.location.header = header.location.header.saturating_add(base);
        headers.push(header);
    }
    // The original reads such archives with another library, which assumes CP932.
    let is_legacy = headers.iter().any(|header| {
        let location = &header.location;
        str::from_utf8(header.name).is_err()
            || location.is_encrypted
            || !matches!(location.method, STORED | DEFLATED)
    });
    let mut entries = Vec::with_capacity(headers.len());
    let mut locations = Vec::with_capacity(headers.len());
    for header in headers {
        let name = if is_legacy {
            legacy_name(&header)?
        } else {
            String::from_utf8_lossy(header.name).into_owned()
        };
        entries.push(Entry {
            is_directory: name.ends_with('/'),
            name,
            size: header.size,
        });
        locations.push(header.location);
    }
    Ok(Box::new(ZipSongArchive {
        file,
        entries,
        locations,
    }))
}

impl OpenArchive for ZipSongArchive {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn matches(&self, entry: &Entry, name: &str) -> bool {
        entry.name == name
    }

    fn reader(&self, index: usize) -> io::Result<Box<dyn Read>> {
        let location = &self.locations[index];
        let name = &self.entries[index].name;
        if location.is_encrypted {
            let message = format!("Password protected ZIP entries are not supported: {name}");
            return Err(io::Error::other(message));
        }
        let header = read_at(&self.file, location.header, LOCAL_HEADER_SIZE)?;
        if !header.starts_with(b"PK\x03\x04") {
            return Err(invalid("bad local header"));
        }
        let mut lengths = Fields(&header[26..]);
        let skipped = u64::from(lengths.u16()?) + u64::from(lengths.u16()?);
        let mut file = self.file.try_clone()?;
        let start = location.header + LOCAL_HEADER_SIZE as u64 + skipped;
        file.seek(SeekFrom::Start(start))?;
        let content = file.take(location.compressed_size);
        match location.method {
            STORED => Ok(Box::new(content)),
            DEFLATED => Ok(Box::new(DeflateDecoder::new(content))),
            method => Err(io::Error::other(format!(
                "Unsupported ZIP compression method {method}: {name}"
            ))),
        }
    }

    fn extract(&self, targets: Vec<Option<PathBuf>>, limit: &Arc<OutputLimit>) -> io::Result<()> {
        self.copy_entries(targets, limit)
    }
}

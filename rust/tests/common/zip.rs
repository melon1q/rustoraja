use std::fs;
use std::io::Write;
use std::path::Path;

/// A zip file without compression, with the names and contents of its files.
pub fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let (mut files, mut directory) = (Vec::new(), Vec::new());
    for (name, content) in entries {
        let offset = files.len() as u32;
        // Version, flags, method, time, date, CRC, sizes and the lengths of the name and the rest
        let mut entry = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0];
        let mut crc = flate2::Crc::new();
        crc.update(content);
        let size = content.len() as u32;
        entry.extend([crc.sum(), size, size].map(u32::to_le_bytes).concat());
        entry.extend((name.len() as u16).to_le_bytes());
        entry.extend([0, 0]);
        files.extend(b"PK\x03\x04");
        files.extend(&entry);
        files.extend(name.as_bytes());
        files.extend(*content);
        directory.extend(b"PK\x01\x02\x14\x00");
        directory.extend(&entry);
        directory.extend([0; 10]);
        directory.extend(offset.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let count = (entries.len() as u16).to_le_bytes();
    let mut file = fs::File::create(path).unwrap();
    file.write_all(&files).unwrap();
    file.write_all(&directory).unwrap();
    file.write_all(b"PK\x05\x06\0\0\0\0").unwrap();
    file.write_all(&[count, count].concat()).unwrap();
    let sizes = [directory.len() as u32, files.len() as u32];
    file.write_all(&sizes.map(u32::to_le_bytes).concat())
        .unwrap();
    file.write_all(&[0, 0]).unwrap();
}

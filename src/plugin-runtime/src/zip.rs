use std::io::Read as _;
use std::ops::Range;

use flate2::Crc;
use flate2::read::DeflateDecoder;

use crate::archive::{UnpackLimits, UnpackProblem, UnpackProblemKind};

const END_RECORD: usize = 22;
const MAX_COMMENT: usize = 65_535;
const FILE_TYPE: usize = 0o170000;
const REGULAR: usize = 0o100000;
const FOLDER: usize = 0o040000;

/// One entry of a zip whose path hasn't been checked yet.
pub(crate) struct ZipEntry<'a> {
    pub path: &'a str,
    pub size: usize,
    method: usize,
    crc: u32,
    packed: &'a [u8],
}

struct Header<'a> {
    entry: ZipEntry<'a>,
    file_type: usize,
    next: usize,
}

fn damaged() -> UnpackProblem {
    UnpackProblem::new(UnpackProblemKind::NotAnArchive, "")
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    let field = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes(field.try_into().ok()?)))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(field.try_into().ok()?))
}

fn size_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(bytes, at)?).ok()
}

fn directory(bytes: &[u8]) -> Option<(usize, Range<usize>)> {
    let last = bytes.len().checked_sub(END_RECORD)?;
    let end = (last.saturating_sub(MAX_COMMENT)..=last)
        .rev()
        .find(|&at| bytes[at..].starts_with(b"PK\x05\x06"))?;
    let count = u16_at(bytes, end + 10)?;
    let start = size_at(bytes, end + 16)?;
    let stop = start.checked_add(size_at(bytes, end + 12)?)?;
    (stop <= end).then_some((count, start..stop))
}

fn header_at<'a>(bytes: &'a [u8], directory: &Range<usize>, at: usize) -> Option<Header<'a>> {
    let header = bytes.get(at..directory.end)?;
    let name_end = 46 + u16_at(header, 28)?;
    let next = name_end + u16_at(header, 30)? + u16_at(header, 32)?;
    let encrypted = u16_at(header, 8)? & 1 != 0;
    if !header.starts_with(b"PK\x01\x02") || next > header.len() || encrypted {
        return None;
    }
    let local = bytes.get(size_at(header, 42)?..directory.start)?;
    if !local.starts_with(b"PK\x03\x04") {
        return None;
    }
    let data = 30 + u16_at(local, 26)? + u16_at(local, 28)?;
    let entry = ZipEntry {
        path: std::str::from_utf8(&header[46..name_end]).ok()?,
        size: size_at(header, 24)?,
        method: u16_at(header, 10)?,
        crc: u32_at(header, 16)?,
        packed: local.get(data..data.checked_add(size_at(header, 20)?)?)?,
    };
    Some(Header {
        entry,
        file_type: u16_at(header, 40)? & FILE_TYPE,
        next: at + next,
    })
}

/// Lists a zip's entries, refusing links, special files and more than `limits` allow.
pub(crate) fn zip_entries(
    bytes: &[u8],
    limits: UnpackLimits,
) -> Result<Vec<ZipEntry<'_>>, UnpackProblem> {
    let (count, directory) = directory(bytes)
        .filter(|(count, _)| *count > 0)
        .ok_or_else(damaged)?;
    let mut entries = Vec::new();
    let (mut at, mut files, mut total) = (directory.start, 0_usize, 0_u64);
    for _ in 0..count {
        let header = header_at(bytes, &directory, at).ok_or_else(damaged)?;
        at = header.next;
        if ![0, REGULAR, FOLDER].contains(&header.file_type) {
            return Err(UnpackProblem::new(
                UnpackProblemKind::Link,
                header.entry.path,
            ));
        }
        if !header.entry.is_folder() {
            files += 1;
            total += header.entry.size as u64;
        }
        entries.push(header.entry);
    }
    if files > limits.files || total > limits.bytes {
        return Err(UnpackProblem::new(UnpackProblemKind::TooLarge, ""));
    }
    Ok(entries)
}

impl ZipEntry<'_> {
    pub fn is_folder(&self) -> bool {
        self.path.ends_with('/')
    }

    pub fn read(&self) -> Result<Vec<u8>, UnpackProblem> {
        let mut data = Vec::new();
        match self.method {
            0 => data.extend_from_slice(self.packed),
            8 => {
                DeflateDecoder::new(self.packed)
                    .take(self.size as u64 + 1)
                    .read_to_end(&mut data)
                    .map_err(|_| damaged())?;
            }
            _ => return Err(damaged()),
        }
        let mut crc = Crc::new();
        crc.update(&data);
        if data.len() != self.size || crc.sum() != self.crc {
            return Err(damaged());
        }
        Ok(data)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write as _;

    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    use super::*;

    const LIMITS: UnpackLimits = UnpackLimits {
        bytes: 1000,
        files: 2,
    };

    pub(crate) fn zip_of(files: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (path, data, mode) in files {
            let mut crc = Crc::new();
            crc.update(data);
            let mut deflate = DeflateEncoder::new(Vec::new(), Compression::default());
            deflate.write_all(data).unwrap();
            let packed = deflate.finish().unwrap();
            let mut shared = vec![20, 0, 0, 0, 8, 0, 0, 0, 0, 0];
            for field in [crc.sum(), packed.len() as u32, data.len() as u32] {
                shared.extend(field.to_le_bytes());
            }
            shared.extend((path.len() as u16).to_le_bytes());
            shared.extend([0, 0]);

            let local = out.len() as u32;
            directory.extend(b"PK\x01\x02\x14\x03");
            directory.extend(&shared);
            directory.extend([0; 6]);
            directory.extend((mode << 16).to_le_bytes());
            directory.extend(local.to_le_bytes());
            directory.extend(path.as_bytes());

            out.extend(b"PK\x03\x04");
            out.extend(&shared);
            out.extend(path.as_bytes());
            out.extend(packed);
        }
        let start = out.len() as u32;
        out.extend(&directory);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((directory.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    fn refused(bytes: &[u8]) -> UnpackProblemKind {
        zip_entries(bytes, LIMITS)
            .and_then(|entries| {
                entries
                    .iter()
                    .map(ZipEntry::read)
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect_err("refused")
            .kind
    }

    #[test]
    fn a_zip_reads_back_and_a_damaged_or_hostile_one_is_refused() {
        let text = "a line of text, ".repeat(20);
        let good = zip_of(&[
            ("a/", b"", 0o040755),
            ("a/b.txt", text.as_bytes(), 0o100644),
        ]);
        let entries = zip_entries(&good, LIMITS).unwrap();
        assert!(entries[0].is_folder());
        assert_eq!(entries[1].path, "a/b.txt");
        assert_eq!(entries[1].read().unwrap(), text.as_bytes());

        let link = zip_of(&[("link", b"/etc/passwd", 0o120777)]);
        assert_eq!(refused(&link), UnpackProblemKind::Link);
        let many = zip_of(&[("a", b"", 0), ("b", b"", 0), ("c", b"", 0)]);
        assert_eq!(refused(&many), UnpackProblemKind::TooLarge);
        let big = zip_of(&[("a", &[0; 1001], 0)]);
        assert_eq!(refused(&big), UnpackProblemKind::TooLarge);

        let mut understated = zip_of(&[("a", &[0; 900], 0)]);
        let at = understated
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .unwrap();
        understated[at + 24..at + 28].copy_from_slice(&10_u32.to_le_bytes());
        assert_eq!(refused(&understated), UnpackProblemKind::NotAnArchive);

        let mut wrong_sum = good.clone();
        let at = wrong_sum
            .windows(4)
            .rposition(|w| w == b"PK\x01\x02")
            .unwrap();
        wrong_sum[at + 16] ^= 1;
        assert_eq!(refused(&wrong_sum), UnpackProblemKind::NotAnArchive);

        for cut in 0..good.len() {
            assert_eq!(refused(&good[..cut]), UnpackProblemKind::NotAnArchive);
        }
    }
}

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use flate2::read::GzDecoder;

fn reserved_on_windows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

const FORBIDDEN_CHARS: &str = "\\:*?\"<>|";
const MAX_PATH_BYTES: usize = 1024;
const MAX_LONG_NAME_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnpackLimits {
    pub bytes: u64,
    pub files: usize,
}

pub const PROGRAM_DOWNLOAD_LIMITS: UnpackLimits = UnpackLimits {
    bytes: 1 << 30,
    files: 16_384,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnpackProblemKind {
    NotAnArchive,
    Truncated,
    BadPath,
    Link,
    TooLarge,
    Write,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnpackProblem {
    pub kind: UnpackProblemKind,
    pub path: String,
}

impl UnpackProblem {
    pub fn new(kind: UnpackProblemKind, path: impl Into<String>) -> Self {
        Self {
            kind,
            path: path.into(),
        }
    }
}

/// Validates a relative `/`-separated package entry path against portable + Windows rules.
pub fn good_package_path(path: &str) -> bool {
    if path.is_empty()
        || path.len() > MAX_PATH_BYTES
        || path.starts_with('/')
        || path.ends_with('/')
    {
        return false;
    }
    for part in path.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.len() > 255
            || part
                .bytes()
                .any(|b| b < 0x20 || b == 0x7F || FORBIDDEN_CHARS.as_bytes().contains(&b))
            || part.ends_with('.')
            || part.ends_with(' ')
            || reserved_on_windows(part)
        {
            return false;
        }
    }
    true
}

/// Tracks claimed paths and byte/file limits for one archive to block collisions and bombs.
#[derive(Debug)]
pub struct UnpackClaims {
    limits: UnpackLimits,
    total_bytes: u64,
    files: HashSet<String>,
    folders: HashSet<String>,
}

impl UnpackClaims {
    pub fn new(limits: UnpackLimits) -> Self {
        Self {
            limits,
            total_bytes: 0,
            files: HashSet::new(),
            folders: HashSet::new(),
        }
    }

    pub fn folder(&mut self, path: &str) -> Result<(), UnpackProblem> {
        if !good_package_path(path) {
            return Err(UnpackProblem::new(UnpackProblemKind::BadPath, path));
        }
        self.register_parents(path)?;
        let lower = path.to_ascii_lowercase();
        if self.files.contains(&lower) {
            return Err(UnpackProblem::new(UnpackProblemKind::BadPath, path));
        }
        self.folders.insert(lower);
        Ok(())
    }

    pub fn file(&mut self, path: &str, size: u64) -> Result<(), UnpackProblem> {
        if !good_package_path(path) {
            return Err(UnpackProblem::new(UnpackProblemKind::BadPath, path));
        }
        self.register_parents(path)?;
        let lower = path.to_ascii_lowercase();
        if self.files.contains(&lower) || self.folders.contains(&lower) {
            return Err(UnpackProblem::new(UnpackProblemKind::BadPath, path));
        }
        if self.files.len() >= self.limits.files {
            return Err(UnpackProblem::new(UnpackProblemKind::TooLarge, path));
        }
        let next_total = self
            .total_bytes
            .checked_add(size)
            .ok_or_else(|| UnpackProblem::new(UnpackProblemKind::TooLarge, path))?;
        if next_total > self.limits.bytes {
            return Err(UnpackProblem::new(UnpackProblemKind::TooLarge, path));
        }
        self.total_bytes = next_total;
        self.files.insert(lower);
        Ok(())
    }

    fn register_parents(&mut self, path: &str) -> Result<(), UnpackProblem> {
        let mut idx = 0;
        while let Some(rel) = path[idx..].find('/') {
            let end = idx + rel;
            let parent_lower = path[..end].to_ascii_lowercase();
            if self.files.contains(&parent_lower) {
                return Err(UnpackProblem::new(UnpackProblemKind::BadPath, path));
            }
            self.folders.insert(parent_lower);
            idx = end + 1;
        }
        Ok(())
    }
}

fn read_exact_or_eof(r: &mut impl Read, buf: &mut [u8]) -> Result<usize, io::Error> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

fn header_checksum_ok(header: &[u8; 512]) -> bool {
    let Some(expected) = parse_octal(&header[148..156]) else {
        return false;
    };
    let mut unsigned_sum = 0u64;
    let mut signed_sum = 0i64;
    for (i, &b) in header.iter().enumerate() {
        let byte = if (148..156).contains(&i) { b' ' } else { b };
        unsigned_sum += u64::from(byte);
        signed_sum += i64::from(byte as i8);
    }
    unsigned_sum == expected || (signed_sum >= 0 && signed_sum as u64 == expected)
}

fn parse_octal(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|&b| (b & 0x80) != 0) {
        return None;
    }
    let trimmed = field
        .iter()
        .copied()
        .take_while(|&b| b != 0)
        .collect::<Vec<_>>();
    let s = std::str::from_utf8(&trimmed).ok()?.trim();
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(s, 8).ok()
}

fn cstr_utf8(field: &[u8]) -> Option<String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    std::str::from_utf8(&field[..end]).ok().map(str::to_owned)
}

fn parse_pax_path(data: &[u8]) -> Option<String> {
    let mut pos = 0;
    while pos < data.len() {
        let space = data[pos..].iter().position(|&b| b == b' ')?;
        let len_str = std::str::from_utf8(&data[pos..pos + space]).ok()?;
        let rec_len: usize = len_str.parse().ok()?;
        if rec_len == 0 || pos + rec_len > data.len() {
            return None;
        }
        let rec = &data[pos + space + 1..pos + rec_len];
        let body = rec.strip_suffix(b"\n").unwrap_or(rec);
        if let Some(val) = body.strip_prefix(b"path=") {
            return std::str::from_utf8(val).ok().map(str::to_owned);
        }
        pos += rec_len;
    }
    None
}

fn normalize_tar_path(raw: &str, is_dir: bool) -> Option<String> {
    let mut s = raw;
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    if is_dir {
        s = s.strip_suffix('/').unwrap_or(s);
    }
    if s.is_empty() || s == "." {
        return is_dir.then(String::new);
    }
    Some(s.to_owned())
}

fn skip_padding(r: &mut impl Read, size: u64) -> Result<(), UnpackProblem> {
    let rem = (size % 512) as usize;
    if rem == 0 {
        return Ok(());
    }
    let pad = 512 - rem;
    let mut scratch = [0u8; 512];
    match read_exact_or_eof(r, &mut scratch[..pad]) {
        Ok(n) if n == pad => Ok(()),
        _ => Err(UnpackProblem::new(UnpackProblemKind::Truncated, "")),
    }
}

/// Unpacks a gzip-compressed tar archive into `into`, refusing traversal, links, collisions, and bombs.
pub fn unpack_tar_gz(
    archive: &Path,
    into: &Path,
    limits: UnpackLimits,
) -> Result<(), UnpackProblem> {
    let file =
        File::open(archive).map_err(|_| UnpackProblem::new(UnpackProblemKind::NotAnArchive, ""))?;
    let mut gz = GzDecoder::new(file);
    if gz.header().is_none() {
        return Err(UnpackProblem::new(UnpackProblemKind::NotAnArchive, ""));
    }

    let mut claims = UnpackClaims::new(limits);
    let mut header = [0u8; 512];
    let mut saw_entry = false;
    let mut zero_blocks = 0usize;
    let mut pending_long_name: Option<String> = None;
    let mut pending_pax_path: Option<String> = None;
    let mut copy_buf = [0u8; 8192];

    loop {
        let n = match read_exact_or_eof(&mut gz, &mut header) {
            Ok(n) => n,
            Err(_) => {
                let kind = if saw_entry {
                    UnpackProblemKind::Truncated
                } else {
                    UnpackProblemKind::NotAnArchive
                };
                return Err(UnpackProblem::new(kind, ""));
            }
        };
        if n == 0 {
            if !saw_entry {
                return Err(UnpackProblem::new(UnpackProblemKind::NotAnArchive, ""));
            }
            if zero_blocks >= 1 {
                break;
            }
            return Err(UnpackProblem::new(UnpackProblemKind::Truncated, ""));
        }
        if n < 512 {
            let kind = if saw_entry {
                UnpackProblemKind::Truncated
            } else {
                UnpackProblemKind::NotAnArchive
            };
            return Err(UnpackProblem::new(kind, ""));
        }

        if header.iter().all(|&b| b == 0) {
            zero_blocks += 1;
            if zero_blocks >= 2 {
                break;
            }
            continue;
        }
        zero_blocks = 0;

        if !header_checksum_ok(&header) {
            return Err(UnpackProblem::new(UnpackProblemKind::NotAnArchive, ""));
        }
        let Some(size) = parse_octal(&header[124..136]) else {
            return Err(UnpackProblem::new(UnpackProblemKind::TooLarge, ""));
        };
        let mode = parse_octal(&header[100..108]).unwrap_or(0o644);
        let entry_type = header[156];

        if entry_type == b'L' || entry_type == b'x' || entry_type == b'g' {
            if size as usize > MAX_LONG_NAME_BYTES {
                return Err(UnpackProblem::new(UnpackProblemKind::TooLarge, ""));
            }
            let mut meta = vec![0u8; size as usize];
            match read_exact_or_eof(&mut gz, &mut meta) {
                Ok(got) if got == meta.len() => {}
                _ => return Err(UnpackProblem::new(UnpackProblemKind::Truncated, "")),
            }
            skip_padding(&mut gz, size)?;
            if entry_type == b'L' {
                let Some(s) = cstr_utf8(&meta) else {
                    return Err(UnpackProblem::new(UnpackProblemKind::BadPath, ""));
                };
                pending_long_name = Some(s);
            } else if entry_type == b'x' {
                pending_pax_path = parse_pax_path(&meta);
            }
            saw_entry = true;
            continue;
        }

        let raw_path = if let Some(p) = pending_pax_path.take() {
            pending_long_name = None;
            p
        } else if let Some(p) = pending_long_name.take() {
            p
        } else {
            let Some(name) = cstr_utf8(&header[0..100]) else {
                return Err(UnpackProblem::new(UnpackProblemKind::BadPath, ""));
            };
            let prefix = cstr_utf8(&header[345..500]).unwrap_or_default();
            if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            }
        };

        saw_entry = true;

        match entry_type {
            b'1' | b'2' | b'3' | b'4' | b'6' => {
                return Err(UnpackProblem::new(UnpackProblemKind::Link, raw_path));
            }
            b'5' => {
                if size > 0 {
                    return Err(UnpackProblem::new(
                        UnpackProblemKind::NotAnArchive,
                        raw_path,
                    ));
                }
                let Some(norm) = normalize_tar_path(&raw_path, true) else {
                    return Err(UnpackProblem::new(UnpackProblemKind::BadPath, raw_path));
                };
                if !norm.is_empty() {
                    claims.folder(&norm)?;
                    let dest = into.join(&norm);
                    fs::create_dir_all(&dest)
                        .map_err(|_| UnpackProblem::new(UnpackProblemKind::Write, &norm))?;
                }
            }
            b'0' | 0 => {
                let Some(norm) = normalize_tar_path(&raw_path, false) else {
                    return Err(UnpackProblem::new(UnpackProblemKind::BadPath, raw_path));
                };
                claims.file(&norm, size)?;
                let dest = into.join(&norm);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|_| UnpackProblem::new(UnpackProblemKind::Write, &norm))?;
                }
                let mut out = File::create(&dest)
                    .map_err(|_| UnpackProblem::new(UnpackProblemKind::Write, &norm))?;
                let mut remaining = size;
                while remaining > 0 {
                    let want = copy_buf.len().min(remaining as usize);
                    let got = match gz.read(&mut copy_buf[..want]) {
                        Ok(0) => {
                            return Err(UnpackProblem::new(UnpackProblemKind::Truncated, &norm));
                        }
                        Ok(k) => k,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => {
                            return Err(UnpackProblem::new(UnpackProblemKind::Truncated, &norm));
                        }
                    };
                    out.write_all(&copy_buf[..got])
                        .map_err(|_| UnpackProblem::new(UnpackProblemKind::Write, &norm))?;
                    remaining -= got as u64;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let perms = if (mode & 0o100) != 0 { 0o755 } else { 0o644 };
                    let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(perms));
                }
                #[cfg(not(unix))]
                let _ = mode;
                skip_padding(&mut gz, size)?;
            }
            _ => {
                return Err(UnpackProblem::new(
                    UnpackProblemKind::NotAnArchive,
                    raw_path,
                ));
            }
        }
    }

    if !saw_entry {
        return Err(UnpackProblem::new(UnpackProblemKind::NotAnArchive, ""));
    }
    const MAX_TRAILING_GZIP_BYTES: usize = 64 * 1024;
    let mut trail = [0u8; 4096];
    let mut trailing_bytes = 0usize;
    loop {
        match gz.read(&mut trail) {
            Ok(0) => break,
            Ok(n) => {
                trailing_bytes = trailing_bytes.saturating_add(n);
                if trailing_bytes > MAX_TRAILING_GZIP_BYTES {
                    return Err(UnpackProblem::new(UnpackProblemKind::TooLarge, ""));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(UnpackProblem::new(UnpackProblemKind::Truncated, "")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestEntry {
        path: String,
        data: Vec<u8>,
        kind: u8,
        mode: u32,
        prefix: String,
    }

    impl TestEntry {
        fn file(path: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
            Self {
                path: path.into(),
                data: data.into(),
                kind: b'0',
                mode: 0o644,
                prefix: String::new(),
            }
        }
    }

    fn write_octal(hdr: &mut [u8], at: usize, width: usize, val: u64) {
        let s = format!("{:0>w$o}", val, w = width - 1);
        hdr[at..at + width - 1].copy_from_slice(&s.as_bytes()[..width - 1]);
    }

    fn tar_header(e: &TestEntry) -> [u8; 512] {
        let mut h = [0u8; 512];
        let name_bytes = e.path.as_bytes();
        let n = name_bytes.len().min(100);
        h[..n].copy_from_slice(&name_bytes[..n]);
        write_octal(&mut h, 100, 8, u64::from(e.mode));
        write_octal(&mut h, 108, 8, 0);
        write_octal(&mut h, 116, 8, 0);
        write_octal(&mut h, 124, 12, e.data.len() as u64);
        write_octal(&mut h, 136, 12, 0);
        h[156] = e.kind;
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let pfx = e.prefix.as_bytes();
        h[345..345 + pfx.len()].copy_from_slice(pfx);
        h[148..156].copy_from_slice(b"        ");
        let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
        let sum_str = format!("{sum:06o}");
        h[148..154].copy_from_slice(sum_str.as_bytes());
        h[154] = 0;
        h[155] = b' ';
        h
    }

    fn build_tar(entries: &[TestEntry], end_blocks: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for e in entries {
            out.extend_from_slice(&tar_header(e));
            out.extend_from_slice(&e.data);
            let pad = (512 - e.data.len() % 512) % 512;
            out.resize(out.len() + pad, 0);
        }
        if end_blocks {
            out.resize(out.len() + 1024, 0);
        }
        out
    }

    fn gzip_bytes(data: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    fn pax_record(key: &str, value: &str) -> Vec<u8> {
        let rec = format!(" {key}={value}\n");
        let mut len = rec.len() + 1;
        while format!("{len}").len() + rec.len() != len {
            len += 1;
        }
        format!("{len}{rec}").into_bytes()
    }

    struct ArchiveFixture {
        root: PathBuf,
    }

    impl ArchiveFixture {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "hikari-archive-test-{tag}-{}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("into")).unwrap();
            Self { root }
        }

        fn unpack(&self, bytes: &[u8], limits: UnpackLimits) -> Result<(), UnpackProblem> {
            let into = self.root.join("into");
            let _ = fs::remove_dir_all(&into);
            fs::create_dir_all(&into).unwrap();
            let arc = self.root.join("a.tar.gz");
            fs::write(&arc, bytes).unwrap();
            unpack_tar_gz(&arc, &into, limits)
        }

        fn fail_kind(&self, bytes: &[u8], limits: UnpackLimits) -> UnpackProblemKind {
            self.unpack(bytes, limits).unwrap_err().kind
        }

        fn read(&self, rel: &str) -> String {
            fs::read_to_string(self.root.join("into").join(rel)).unwrap()
        }

        fn expect_nothing_outside(&self) {
            let mut names: Vec<String> = fs::read_dir(&self.root)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            assert_eq!(names, vec!["a.tar.gz", "into"]);
        }
    }

    impl Drop for ArchiveFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    const DEFAULT_LIMITS: UnpackLimits = UnpackLimits {
        bytes: 1 << 20,
        files: 100,
    };

    // parity: ArchiveTest.FilesFoldersAndLongNamesUnpack
    #[test]
    fn files_folders_and_long_names_unpack() {
        let f = ArchiveFixture::new("ok");
        let deep = format!("{}/{}.txt", "d".repeat(60), "e".repeat(60));
        let mut long_bytes = deep.as_bytes().to_vec();
        long_bytes.push(0);
        let tar = build_tar(
            &[
                TestEntry {
                    path: "./bin/".into(),
                    data: Vec::new(),
                    kind: b'5',
                    mode: 0o755,
                    prefix: String::new(),
                },
                TestEntry {
                    path: "bin/tool".into(),
                    data: b"#!/bin/sh\n".to_vec(),
                    kind: b'0',
                    mode: 0o755,
                    prefix: String::new(),
                },
                TestEntry::file("lib/readme.txt", "hello"),
                TestEntry {
                    path: "tail.txt".into(),
                    data: b"in ustar".to_vec(),
                    kind: b'0',
                    mode: 0o644,
                    prefix: "nested/prefix".into(),
                },
                TestEntry {
                    path: "././@LongLink".into(),
                    data: long_bytes,
                    kind: b'L',
                    mode: 0o644,
                    prefix: String::new(),
                },
                TestEntry::file("cut", "long via gnu"),
                TestEntry {
                    path: "PaxHeaders/x".into(),
                    data: pax_record("path", "pax/name.txt"),
                    kind: b'x',
                    mode: 0o644,
                    prefix: String::new(),
                },
                TestEntry::file("ignored", "long via pax"),
            ],
            true,
        );
        f.unpack(&gzip_bytes(&tar), DEFAULT_LIMITS).unwrap();
        assert_eq!(f.read("bin/tool"), "#!/bin/sh\n");
        assert_eq!(f.read("lib/readme.txt"), "hello");
        assert_eq!(f.read("nested/prefix/tail.txt"), "in ustar");
        assert_eq!(f.read(&deep), "long via gnu");
        assert_eq!(f.read("pax/name.txt"), "long via pax");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let tool_mode = fs::metadata(f.root.join("into/bin/tool"))
                .unwrap()
                .permissions()
                .mode();
            let readme_mode = fs::metadata(f.root.join("into/lib/readme.txt"))
                .unwrap()
                .permissions()
                .mode();
            assert_ne!(tool_mode & 0o100, 0);
            assert_eq!(readme_mode & 0o100, 0);
        }
    }

    // parity: ArchiveTest.PathsThatClimbOutOrAreAbsoluteAreRefused
    #[test]
    fn paths_that_climb_out_or_are_absolute_are_refused() {
        let f = ArchiveFixture::new("badpath");
        for path in [
            "../evil",
            "a/../../evil",
            "/etc/evil",
            "a//b",
            "C:evil",
            "a\\..\\evil",
            "con/x",
            "trailing.",
            "a/./b",
        ] {
            let tar = build_tar(&[TestEntry::file(path, "x")], true);
            assert_eq!(
                f.fail_kind(&gzip_bytes(&tar), DEFAULT_LIMITS),
                UnpackProblemKind::BadPath,
                "path {path}"
            );
            f.expect_nothing_outside();
        }
        let pax_bad = build_tar(
            &[
                TestEntry {
                    path: "PaxHeaders/x".into(),
                    data: pax_record("path", "../../evil"),
                    kind: b'x',
                    mode: 0o644,
                    prefix: String::new(),
                },
                TestEntry::file("fine", "x"),
            ],
            true,
        );
        assert_eq!(
            f.fail_kind(&gzip_bytes(&pax_bad), DEFAULT_LIMITS),
            UnpackProblemKind::BadPath
        );
        f.expect_nothing_outside();
    }

    // parity: ArchiveTest.LinksAndSpecialFilesAreRefused
    #[test]
    fn links_and_special_files_are_refused() {
        let f = ArchiveFixture::new("links");
        for kind in *b"12346" {
            let tar = build_tar(
                &[TestEntry {
                    path: "link".into(),
                    data: Vec::new(),
                    kind,
                    mode: 0o644,
                    prefix: String::new(),
                }],
                true,
            );
            assert_eq!(
                f.fail_kind(&gzip_bytes(&tar), DEFAULT_LIMITS),
                UnpackProblemKind::Link
            );
        }
        f.expect_nothing_outside();
    }

    // parity: ArchiveTest.RepeatedOrClashingPathsAreRefused
    #[test]
    fn repeated_or_clashing_paths_are_refused() {
        let f = ArchiveFixture::new("clashes");
        for entries in [
            vec![TestEntry::file("Tool", "a"), TestEntry::file("tool", "b")],
            vec![TestEntry::file("tool", "a"), TestEntry::file("tool/x", "b")],
            vec![TestEntry::file("tool/x", "a"), TestEntry::file("tool", "b")],
            vec![
                TestEntry::file("tool", "a"),
                TestEntry {
                    path: "tool".into(),
                    data: Vec::new(),
                    kind: b'5',
                    mode: 0o755,
                    prefix: String::new(),
                },
            ],
        ] {
            let tar = build_tar(&entries, true);
            assert_eq!(
                f.fail_kind(&gzip_bytes(&tar), DEFAULT_LIMITS),
                UnpackProblemKind::BadPath
            );
        }
    }

    // parity: ArchiveTest.TooMuchIsRefusedBeforeItIsWritten
    #[test]
    fn too_much_is_refused_before_written() {
        let f = ArchiveFixture::new("limits");
        let big = build_tar(&[TestEntry::file("big", vec![b'x'; 2000])], true);
        assert_eq!(
            f.fail_kind(
                &gzip_bytes(&big),
                UnpackLimits {
                    bytes: 1000,
                    files: 10
                }
            ),
            UnpackProblemKind::TooLarge
        );
        assert!(!f.root.join("into/big").exists());

        let two = build_tar(
            &[
                TestEntry::file("a", vec![b'x'; 600]),
                TestEntry::file("b", vec![b'x'; 600]),
            ],
            true,
        );
        assert_eq!(
            f.fail_kind(
                &gzip_bytes(&two),
                UnpackLimits {
                    bytes: 1000,
                    files: 10
                }
            ),
            UnpackProblemKind::TooLarge
        );

        let three_files = build_tar(
            &[
                TestEntry::file("a", "1"),
                TestEntry::file("b", "2"),
                TestEntry::file("c", "3"),
            ],
            true,
        );
        assert_eq!(
            f.fail_kind(
                &gzip_bytes(&three_files),
                UnpackLimits {
                    bytes: 1000,
                    files: 2
                }
            ),
            UnpackProblemKind::TooLarge
        );

        let mut base256 = build_tar(&[TestEntry::file("huge", "")], true);
        base256[124] = 0x80;
        assert_ne!(
            f.fail_kind(&gzip_bytes(&base256), DEFAULT_LIMITS),
            UnpackProblemKind::Write
        );
    }

    // parity: ArchiveTest.CutOrBrokenInputIsRefused
    #[test]
    fn cut_or_broken_input_is_refused() {
        let f = ArchiveFixture::new("broken");
        let mut seed = 7u64;
        let mut noise = vec![0u8; 5000];
        for b in &mut noise {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *b = (seed >> 33) as u8;
        }
        let whole = gzip_bytes(&build_tar(
            &[TestEntry::file("a", noise), TestEntry::file("b", "y")],
            true,
        ));
        assert_eq!(
            f.fail_kind(&whole[..whole.len() / 2], DEFAULT_LIMITS),
            UnpackProblemKind::Truncated
        );
        assert_eq!(
            f.fail_kind(b"not gzip at all", DEFAULT_LIMITS),
            UnpackProblemKind::NotAnArchive
        );
        assert_eq!(
            f.fail_kind(&gzip_bytes(&vec![b'z'; 1024]), DEFAULT_LIMITS),
            UnpackProblemKind::NotAnArchive
        );
        assert_eq!(
            f.fail_kind(&gzip_bytes(b""), DEFAULT_LIMITS),
            UnpackProblemKind::NotAnArchive
        );
        let mut bad_sum = build_tar(&[TestEntry::file("a", "x")], true);
        bad_sum[0] = b'b';
        assert_eq!(
            f.fail_kind(&gzip_bytes(&bad_sum), DEFAULT_LIMITS),
            UnpackProblemKind::NotAnArchive
        );
    }

    // parity: ArchiveTest.MangledArchivesNeverWriteOutsideTheTarget
    #[test]
    fn mangled_archives_never_write_outside_target() {
        let f = ArchiveFixture::new("mangled");
        let clean = build_tar(
            &[
                TestEntry {
                    path: "bin/".into(),
                    data: Vec::new(),
                    kind: b'5',
                    mode: 0o755,
                    prefix: String::new(),
                },
                TestEntry {
                    path: "bin/tool".into(),
                    data: vec![b't'; 3000],
                    kind: b'0',
                    mode: 0o755,
                    prefix: String::new(),
                },
                TestEntry {
                    path: "PaxHeaders/x".into(),
                    data: pax_record("path", "doc/a.txt"),
                    kind: b'x',
                    mode: 0o644,
                    prefix: String::new(),
                },
                TestEntry::file("x", "doc"),
                TestEntry::file("lib/b", "b"),
            ],
            true,
        );
        let mut seed = 1226u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 16) as usize
        };
        for round in 0..200 {
            let mut mangled = clean.clone();
            let flips = 1 + (next() % 8);
            for _ in 0..flips {
                let idx = next() % mangled.len();
                mangled[idx] = (next() & 0xFF) as u8;
            }
            if round % 5 == 0 {
                let new_len = next() % mangled.len();
                mangled.truncate(new_len);
            }
            let _ = f.unpack(&gzip_bytes(&mangled), DEFAULT_LIMITS);
            f.expect_nothing_outside();
        }
    }

    #[test]
    fn trailing_gzip_bomb_after_tar_eof_is_refused() {
        let f = ArchiveFixture::new("trailing-bomb");
        let mut tar = build_tar(&[TestEntry::file("ok.txt", "hello")], true);
        tar.extend(std::iter::repeat_n(0u8, 128 * 1024));
        let err = f
            .unpack(&gzip_bytes(&tar), DEFAULT_LIMITS)
            .expect_err("trailing uncompressed data past 64 KiB must be refused");
        assert_eq!(err.kind, UnpackProblemKind::TooLarge);
    }
}

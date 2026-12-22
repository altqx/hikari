use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use hikari_file_port::{PermitId, WriteOptions, WriteOutcome, write_atomic};

use crate::collector::CollectorOutput;

/// Marker filename written into folders and ZIP archives whenever a collection is incomplete.
pub const INCOMPLETE_LABEL: &str = "INCOMPLETE.txt";

/// Unique across launches: a sandbox gives every launch the same process id.
fn temp_number() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    now.wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed))
}

fn replace_file(path: &Path, bytes: &[u8]) -> bool {
    let permit = PermitId(temp_number());
    let never = AtomicBool::new(false);
    write_atomic(permit, path, bytes, &never, &WriteOptions::default()) == WriteOutcome::Written
}

fn make_link(target: &Path, at: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, at)
    }
    #[cfg(windows)]
    {
        // Windows requires Developer Mode or elevation for symlinks; fall back to a hard link.
        std::os::windows::fs::symlink_file(target, at).or_else(|_| fs::hard_link(target, at))
    }
}

fn replace_link(target: &Path, at: &Path) -> bool {
    let temp = at.with_file_name(format!(
        ".hikari-link-{}-{}",
        std::process::id(),
        temp_number()
    ));
    if make_link(target, &temp).is_err() {
        return false;
    }
    let placed = fs::rename(&temp, at).is_ok();
    if !placed {
        let _ = fs::remove_file(&temp);
    }
    placed
}

/// Whether something is at `path`, also a link whose target is missing.
pub fn is_taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// The `names` that `folder` already holds, which a run would replace.
pub fn existing_files<'a>(folder: &Path, names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut existing: Vec<String> = Vec::new();
    for name in names {
        if is_taken(&folder.join(name)) && !existing.iter().any(|n| n == name) {
            existing.push(name.to_owned());
        }
    }
    existing
}

/// Folder sink implementing [`CollectorOutput`] without writing through existing symlinks.
pub struct FolderCollectorOutput {
    folder: PathBuf,
    folder_failed: bool,
}

impl FolderCollectorOutput {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            folder_failed: false,
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

fn is_safe_output_name(name: &str) -> bool {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == "."
        || name == ".."
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn same_file(a: &Path, b: &Path) -> bool {
    let Ok(ca) = fs::canonicalize(a) else {
        return false;
    };
    let Ok(cb) = fs::canonicalize(b) else {
        return false;
    };
    ca == cb
}

impl CollectorOutput for FolderCollectorOutput {
    fn open(&mut self) -> bool {
        if !self.folder.exists() && fs::create_dir_all(&self.folder).is_err() {
            self.folder_failed = true;
            return false;
        }
        true
    }

    fn folder_failed(&self) -> bool {
        self.folder_failed
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> bool {
        if !is_safe_output_name(name) {
            return false;
        }
        replace_file(&self.folder.join(name), bytes)
    }

    fn link(&mut self, name: &str, target: &str) -> bool {
        if !is_safe_output_name(name) {
            return false;
        }
        let at = self.folder.join(name);
        let target_path = Path::new(target);
        let Ok(abs_target) = fs::canonicalize(target_path).or_else(|_| {
            std::env::current_dir().map(|cwd| {
                if target_path.is_absolute() {
                    target_path.to_path_buf()
                } else {
                    cwd.join(target_path)
                }
            })
        }) else {
            return false;
        };
        if same_file(&at, &abs_target) {
            return true;
        }
        replace_link(&abs_target, &at)
    }

    fn label(&mut self, utf8_text: &str) -> bool {
        replace_file(&self.folder.join(INCOMPLETE_LABEL), utf8_text.as_bytes())
    }

    fn unlabel(&mut self) -> bool {
        let path = self.folder.join(INCOMPLETE_LABEL);
        if !path.exists() {
            return true;
        }
        fs::remove_file(&path).is_ok()
    }

    fn commit(&mut self) -> bool {
        true
    }

    fn discard(&mut self) {}
}

struct ZipEntry {
    name: Vec<u8>,
    crc: u32,
    compressed: u32,
    size: u32,
    offset: u32,
}

/// PKZIP archive sink implementing [`CollectorOutput`]; an existing archive is replaced only by a
/// successful `commit`.
pub struct ZipCollectorOutput {
    archive: PathBuf,
    folder_failed: bool,
    entries: Vec<ZipEntry>,
    bytes: Vec<u8>,
    dos_time: u16,
    dos_date: u16,
}

impl ZipCollectorOutput {
    pub fn new(archive: impl Into<PathBuf>) -> Self {
        Self {
            archive: archive.into(),
            folder_failed: false,
            entries: Vec::new(),
            bytes: Vec::new(),
            dos_time: 0,
            dos_date: (46 << 9) | (1 << 5) | 1,
        }
    }

    fn add_entry(&mut self, utf8_name: &[u8], data: &[u8]) -> bool {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        if encoder.write_all(data).is_err() {
            return false;
        }
        let Ok(deflated) = encoder.finish() else {
            return false;
        };
        let (Ok(compressed), Ok(size), Ok(offset)) = (
            u32::try_from(deflated.len()),
            u32::try_from(data.len()),
            u32::try_from(self.bytes.len()),
        ) else {
            return false;
        };
        let entry = ZipEntry {
            name: utf8_name.to_vec(),
            crc: crc32fast::hash(data),
            compressed,
            size,
            offset,
        };
        let header = &mut self.bytes;
        header.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        header.extend_from_slice(&20u16.to_le_bytes());
        header.extend_from_slice(&0x0800u16.to_le_bytes());
        header.extend_from_slice(&8u16.to_le_bytes());
        header.extend_from_slice(&self.dos_time.to_le_bytes());
        header.extend_from_slice(&self.dos_date.to_le_bytes());
        header.extend_from_slice(&entry.crc.to_le_bytes());
        header.extend_from_slice(&entry.compressed.to_le_bytes());
        header.extend_from_slice(&entry.size.to_le_bytes());
        header.extend_from_slice(&(utf8_name.len() as u16).to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(utf8_name);
        header.extend_from_slice(&deflated);
        self.entries.push(entry);
        true
    }
}

impl CollectorOutput for ZipCollectorOutput {
    fn open(&mut self) -> bool {
        if let Some(parent) = self.archive.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
            && fs::create_dir_all(parent).is_err()
        {
            self.folder_failed = true;
            return false;
        }
        self.entries.clear();
        self.bytes.clear();
        true
    }

    fn folder_failed(&self) -> bool {
        self.folder_failed
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> bool {
        if !is_safe_output_name(name) {
            return false;
        }
        self.add_entry(name.as_bytes(), bytes)
    }

    fn link(&mut self, _name: &str, _target: &str) -> bool {
        false
    }

    fn label(&mut self, utf8_text: &str) -> bool {
        self.add_entry(INCOMPLETE_LABEL.as_bytes(), utf8_text.as_bytes())
    }

    fn unlabel(&mut self) -> bool {
        false
    }

    fn commit(&mut self) -> bool {
        let Ok(directory_offset) = u32::try_from(self.bytes.len()) else {
            return false;
        };
        let mut directory = Vec::new();
        for e in &self.entries {
            directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            directory.extend_from_slice(&20u16.to_le_bytes());
            directory.extend_from_slice(&20u16.to_le_bytes());
            directory.extend_from_slice(&0x0800u16.to_le_bytes());
            directory.extend_from_slice(&8u16.to_le_bytes());
            directory.extend_from_slice(&self.dos_time.to_le_bytes());
            directory.extend_from_slice(&self.dos_date.to_le_bytes());
            directory.extend_from_slice(&e.crc.to_le_bytes());
            directory.extend_from_slice(&e.compressed.to_le_bytes());
            directory.extend_from_slice(&e.size.to_le_bytes());
            directory.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u32.to_le_bytes());
            directory.extend_from_slice(&e.offset.to_le_bytes());
            directory.extend_from_slice(&e.name);
        }
        let mut end = Vec::with_capacity(22);
        end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&(self.entries.len() as u16).to_le_bytes());
        end.extend_from_slice(&(self.entries.len() as u16).to_le_bytes());
        end.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        end.extend_from_slice(&directory_offset.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());

        self.bytes.extend_from_slice(&directory);
        self.bytes.extend_from_slice(&end);
        replace_file(&self.archive, &self.bytes)
    }

    fn discard(&mut self) {
        self.entries.clear();
        self.bytes.clear();
    }
}

use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::Compression;
use flate2::write::DeflateEncoder;

use crate::collector::CollectorOutput;

/// Marker filename written into folders and ZIP archives whenever a collection is incomplete.
pub const INCOMPLETE_LABEL: &str = "INCOMPLETE.txt";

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
        let path = self.folder.join(name);
        if fs::symlink_metadata(&path).is_ok() && fs::remove_file(&path).is_err() {
            return false;
        }
        let Ok(mut file) = File::create(&path) else {
            return false;
        };
        file.write_all(bytes).is_ok() && file.flush().is_ok()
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
        if fs::symlink_metadata(&at).is_ok() && fs::remove_file(&at).is_err() {
            return false;
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&abs_target, &at).is_ok()
        }
        #[cfg(windows)]
        {
            // Windows requires Developer Mode or elevation for symlinks; fall back to a hard link.
            std::os::windows::fs::symlink_file(&abs_target, &at)
                .or_else(|_| fs::hard_link(&abs_target, &at))
                .is_ok()
        }
    }

    fn label(&mut self, utf8_text: &str) -> bool {
        let path = self.folder.join(INCOMPLETE_LABEL);
        let Ok(mut file) = File::create(&path) else {
            return false;
        };
        file.write_all(utf8_text.as_bytes()).is_ok() && file.flush().is_ok()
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

static ZIP_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Atomic PKZIP archive sink implementing [`CollectorOutput`] via `flate2` + `crc32fast`.
pub struct ZipCollectorOutput {
    archive: PathBuf,
    temp_path: Option<PathBuf>,
    file: Option<File>,
    folder_failed: bool,
    entries: Vec<ZipEntry>,
    offset: u32,
    dos_time: u16,
    dos_date: u16,
}

impl ZipCollectorOutput {
    pub fn new(archive: impl Into<PathBuf>) -> Self {
        Self {
            archive: archive.into(),
            temp_path: None,
            file: None,
            folder_failed: false,
            entries: Vec::new(),
            offset: 0,
            dos_time: 0,
            dos_date: (46 << 9) | (1 << 5) | 1,
        }
    }

    fn add_entry(&mut self, utf8_name: &[u8], data: &[u8]) -> bool {
        let Some(ref mut file) = self.file else {
            return false;
        };
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        if encoder.write_all(data).is_err() {
            return false;
        }
        let Ok(deflated) = encoder.finish() else {
            return false;
        };
        let crc = crc32fast::hash(data);
        let entry = ZipEntry {
            name: utf8_name.to_vec(),
            crc,
            compressed: deflated.len() as u32,
            size: data.len() as u32,
            offset: self.offset,
        };
        let mut header = Vec::with_capacity(30 + utf8_name.len());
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
        if file.write_all(&header).is_err() || file.write_all(&deflated).is_err() {
            return false;
        }
        self.offset = self
            .offset
            .wrapping_add((header.len() + deflated.len()) as u32);
        self.entries.push(entry);
        true
    }
}

impl Drop for ZipCollectorOutput {
    fn drop(&mut self) {
        self.discard();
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
        let seq = ZIP_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = self.archive.file_name().unwrap_or_default().to_os_string();
        temp_name.push(format!(".hikari-tmp-{}-{seq}", std::process::id()));
        let temp_path = self.archive.with_file_name(temp_name);
        let Ok(file) = File::create(&temp_path) else {
            return false;
        };
        self.file = Some(file);
        self.temp_path = Some(temp_path);
        self.entries.clear();
        self.offset = 0;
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
        let Some(mut file) = self.file.take() else {
            return false;
        };
        let Some(temp_path) = self.temp_path.take() else {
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
        end.extend_from_slice(&self.offset.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());

        let wrote = file.write_all(&directory).is_ok()
            && file.write_all(&end).is_ok()
            && file.flush().is_ok();
        drop(file);
        if !wrote {
            let _ = fs::remove_file(&temp_path);
            return false;
        }
        #[cfg(windows)]
        if self.archive.exists() {
            let _ = fs::remove_file(&self.archive);
        }
        if fs::rename(&temp_path, &self.archive).is_err() {
            let _ = fs::remove_file(&temp_path);
            return false;
        }
        true
    }

    fn discard(&mut self) {
        self.file.take();
        if let Some(temp_path) = self.temp_path.take() {
            let _ = fs::remove_file(&temp_path);
        }
    }
}

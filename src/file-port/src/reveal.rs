use std::path::{Path, PathBuf};
use std::process::Command;

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

/// Platform folder-reveal service injected at L4 (`hikari-os-hooks` on Windows, D-Bus on Linux).
pub trait FolderRevealer: Send + Sync {
    fn reveal_in_folder(&self, path: &Path);
}

/// Injectable freedesktop `org.freedesktop.FileManager1` transport so tests never touch the session bus.
pub trait FileManagerBus: Send + Sync {
    fn is_connected(&self) -> bool;
    fn show_items(&self, uris: &[String], startup_id: &str) -> Result<(), String>;
}

/// Returns the containing folder of `path`, or `path` itself when it has no directory separator.
pub fn containing_folder(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let folder = match normalized.rfind('/') {
        Some(at) if at > 0 => &normalized[..at],
        Some(_) => "/",
        None => normalized.as_str(),
    };
    let result = if folder.is_empty() {
        normalized.as_str()
    } else {
        folder
    };
    if cfg!(windows) {
        result.replace('/', "\\")
    } else {
        result.to_owned()
    }
}

/// Percent-encodes an absolute local path as a `file://` URI matching `QUrl::fromLocalFile`.
pub fn file_uri_for_path(path: &Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let raw = abs.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !raw.starts_with('/') {
        uri.push('/');
    }
    for byte in raw.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'/' | b'-'
                    | b'_'
                    | b'.'
                    | b'~'
                    | b':'
                    | b'('
                    | b')'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b'@'
            );
        if keep {
            uri.push(*byte as char);
        } else {
            uri.push('%');
            uri.push(HEX_UPPER[(byte >> 4) as usize] as char);
            uri.push(HEX_UPPER[(byte & 0x0f) as usize] as char);
        }
    }
    uri
}

/// Decodes a `file://` URI back into a local path string.
pub fn path_from_file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            decoded.push((hi << 4) | lo);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Calls `bus.show_items` for `path`, falling back to `fallback(containing_folder)` when disconnected or on error.
pub fn select_in_folder_with(path: &Path, bus: &dyn FileManagerBus, fallback: impl FnOnce(&Path)) {
    let folder = PathBuf::from(containing_folder(&path.to_string_lossy()));
    if !bus.is_connected() {
        fallback(&folder);
        return;
    }
    let uri = file_uri_for_path(path);
    if bus.show_items(&[uri], "").is_err() {
        fallback(&folder);
    }
}

/// Linux `org.freedesktop.FileManager1` caller backed by `gdbus`.
#[derive(Debug, Default)]
pub struct GdbusFileManagerBus;

impl FileManagerBus for GdbusFileManagerBus {
    fn is_connected(&self) -> bool {
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
    }

    fn show_items(&self, uris: &[String], startup_id: &str) -> Result<(), String> {
        let escaped_uris = uris
            .iter()
            .map(|u| format!("'{}'", u.replace('\\', "\\\\").replace('\'', "\\'")))
            .collect::<Vec<_>>()
            .join(", ");
        let uris_arg = format!("[{escaped_uris}]");
        let output = Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--timeout",
                "10",
                "--dest",
                "org.freedesktop.FileManager1",
                "--object-path",
                "/org/freedesktop/FileManager1",
                "--method",
                "org.freedesktop.FileManager1.ShowItems",
                &uris_arg,
                startup_id,
            ])
            .output()
            .map_err(|err| err.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
        }
    }
}

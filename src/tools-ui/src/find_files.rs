use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use hikari_document::{DocumentSession, SubtitleDocument, atomic_write};
use hikari_hss::{IncludeError, IncludeResolver};
use hikari_hss_session::{FsIncludeResolver, HSS_EXTENSION, HssBinding, IncludeSource, open_hss};
use hikari_text_encoding::{
    LegacyTextPlatform, decode_legacy_text, encode_utf8, legacy_detect_charset,
};
use hikari_tools::{FileWrite, replace_keeps_file_bytes};
use hikari_workspace::nearest_project_root;

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";
const UNICODE_ENCODINGS: [&str; 5] = ["UTF-8", "UTF-16LE", "UTF-16BE", "UTF-32LE", "UTF-32BE"];

pub(crate) struct FindFiles {
    backup_folder: Option<PathBuf>,
    copies_of_this_run: BTreeSet<String>,
}

impl FindFiles {
    pub fn new(backup_folder: Option<PathBuf>) -> Self {
        Self {
            backup_folder,
            copies_of_this_run: BTreeSet::new(),
        }
    }

    pub fn read(&self, path: &Path) -> Option<String> {
        text_with_its_line_ends(&regular_file_bytes(path)?)
    }

    pub fn back_up(&mut self, path: &Path) -> bool {
        let Some(folder) = self.backup_folder.clone() else {
            return true;
        };
        let (Some(bytes), Some(name)) = (regular_file_bytes(path), path.file_name()) else {
            return false;
        };
        let copy = folder.join(self.unused_copy_name(name));
        atomic_write(&copy, &bytes, Some(path)).is_ok()
    }

    pub fn rewriting_damages(&self, path: &Path) -> bool {
        regular_file_bytes(path)
            .is_some_and(|bytes| !bytes.is_empty() && ExactEncoding::of(&bytes).is_none())
    }

    pub fn write(&self, path: &Path, text: &str) -> FileWrite {
        let Some(encoding) = regular_file_bytes(path)
            .as_deref()
            .and_then(ExactEncoding::of)
        else {
            return FileWrite::Failed;
        };
        let keeps_encoding = replace_keeps_file_bytes(path.to_string_lossy().as_bytes());
        let (bytes, written) = match encoding {
            ExactEncoding::Named(name) if keeps_encoding => match encoded_exactly(text, &name) {
                Some(bytes) => (bytes, FileWrite::Written),
                None => (utf8_with_bom(text), FileWrite::WrittenAsUtf8),
            },
            _ => (utf8_with_bom(text), FileWrite::Written),
        };
        if overwrite(path, &bytes) {
            written
        } else {
            FileWrite::Failed
        }
    }

    pub fn read_native(&self, path: &Path) -> Option<DocumentSession> {
        let bytes = regular_file_bytes(path)?;
        let name = path.file_name()?.to_string_lossy();
        let project = nearest_project_root(path);
        let source = IncludeSource {
            root_path: &name,
            resolver: &IncludesOnly(FsIncludeResolver::new(path, project.as_deref())),
            unsaved: false,
            folder: path.parent(),
        };
        let document = SubtitleDocument::new(open_hss(&bytes, Some(source)).document);
        Some(DocumentSession::new(document, false))
    }

    pub fn write_native(&self, path: &Path, document: &SubtitleDocument) -> bool {
        let save = HssBinding::of(document).and_then(|binding| binding.encode(document).ok());
        is_regular_file(path) && save.is_some_and(|save| overwrite(path, &save.bytes))
    }

    fn unused_copy_name(&mut self, name: &OsStr) -> String {
        let name = Path::new(name);
        let stem = name.file_stem().unwrap_or_default().to_string_lossy();
        let extension = name
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .unwrap_or_default();
        let mut copy = format!("{stem}{extension}");
        let mut number = 2;
        while !self.copies_of_this_run.insert(copy.to_lowercase()) {
            copy = format!("{stem} ({number}){extension}");
            number += 1;
        }
        copy
    }
}

/// Leaves the fonts and graphics a file names unread; a save keeps their entries as they are.
struct IncludesOnly(FsIncludeResolver);

impl IncludeResolver for IncludesOnly {
    fn load(&self, path: &str) -> Result<Vec<u8>, IncludeError> {
        let extension = Path::new(path).extension();
        if extension.is_some_and(|e| e.eq_ignore_ascii_case(HSS_EXTENSION)) {
            self.0.load(path)
        } else {
            Err(IncludeError::NotFound(path.to_owned()))
        }
    }
}

fn overwrite(path: &Path, bytes: &[u8]) -> bool {
    OpenOptions::new().write(true).open(path).is_ok() && atomic_write(path, bytes, None).is_ok()
}

fn text_with_its_line_ends(bytes: &[u8]) -> Option<String> {
    decode_legacy_text(bytes, LegacyTextPlatform::Linux)
}

fn utf8_with_bom(text: &str) -> Vec<u8> {
    [UTF8_BOM, text.as_bytes()].concat()
}

fn encoded_exactly(text: &str, encoding: &str) -> Option<Vec<u8>> {
    encode_utf8(text.as_bytes(), encoding)
        .filter(|encoded| encoded.unencodable.is_empty())
        .map(|encoded| encoded.bytes)
}

enum ExactEncoding {
    Utf8WithBom,
    Named(String),
}

impl ExactEncoding {
    fn of(original: &[u8]) -> Option<Self> {
        if let Some(text) = original.strip_prefix(UTF8_BOM) {
            return std::str::from_utf8(text)
                .is_ok()
                .then_some(Self::Utf8WithBom);
        }
        let text = text_with_its_line_ends(original)?;
        UNICODE_ENCODINGS
            .into_iter()
            .map(str::to_owned)
            .chain([legacy_detect_charset(original)])
            .find(|name| encoded_exactly(&text, name).as_deref() == Some(original))
            .map(Self::Named)
    }
}

pub(crate) fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

fn regular_file_bytes(path: &Path) -> Option<Vec<u8>> {
    if !is_regular_file(path) {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_with_bom(text: &str) -> Vec<u8> {
        let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
        units.flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn every_replaced_file_keeps_its_original_bytes_in_the_backup_folder() {
        let root = std::env::temp_dir().join(format!("hikari-find-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let backups = root.join("ReplaceBackup");
        let originals = [
            ("one/a.ass", "a.ass", utf16_with_bom("Zażółć 字幕")),
            ("two/A.ass", "A (2).ass", b"second".to_vec()),
            ("two/a.srt", "a.srt", b"third".to_vec()),
        ];
        for (path, _, bytes) in &originals {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            fs::write(path, bytes).expect("original");
        }
        fs::create_dir_all(&backups).expect("backups");
        fs::write(backups.join("a.ass"), "from an earlier run").expect("old copy");

        let mut files = FindFiles::new(Some(backups.clone()));
        for (path, copy, bytes) in &originals {
            let path = root.join(path);
            let text = files.read(&path).expect("text");
            assert!(files.back_up(&path));
            assert_eq!(files.write(&path, &format!("{text}!")), FileWrite::Written);
            assert_eq!(&fs::read(backups.join(copy)).expect("copy"), bytes);
        }
        assert_eq!(
            fs::read(root.join("one/a.ass")).expect("written"),
            "\u{FEFF}Zażółć 字幕!".as_bytes()
        );

        for (original, with_new_text) in [
            (b"plain\r\n".to_vec(), FileWrite::Written),
            (utf8_with_bom("Zażółć\n"), FileWrite::Written),
            (utf16_with_bom("字幕\r\n"), FileWrite::Written),
            (
                b"\x82\xB1\x82\xF1\x82\xC9\x82\xBF\x82\xCD\x90\xA2\x8A\x45\r\n".to_vec(),
                FileWrite::WrittenAsUtf8,
            ),
        ] {
            let path = root.join("notes.TXT");
            fs::write(&path, &original).expect("original");
            let text = files.read(&path).expect("text");
            assert_eq!(files.write(&path, &text), FileWrite::Written);
            assert_eq!(fs::read(&path).expect("written"), original);
            assert_eq!(files.write(&path, &format!("{text}é字😀")), with_new_text);
            assert_eq!(files.read(&path), Some(format!("{text}é字😀")));
        }

        let missing = root.join("gone.ass");
        assert!(!files.back_up(&missing));
        assert_eq!(files.write(&missing, "text"), FileWrite::Failed);
        assert!(!missing.exists());
        fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn a_file_with_bytes_that_would_change_is_left_untouched() {
        let root = std::env::temp_dir().join(format!("hikari-find-bytes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("folder");
        let files = FindFiles::new(None);
        let cut_off_character = ["字幕 cat".as_bytes(), b"\xE5\xAD"].concat();
        let odd_utf16 = [utf16_with_bom("cat"), vec![0x41]].concat();
        let other_escape_for_latin = b"\x1B$B;zKk\x1B(J cat\x1B(B\r\n".to_vec();
        for original in [cut_off_character, odd_utf16, other_escape_for_latin] {
            for name in ["a.txt", "a.ass", "a.srt"] {
                let path = root.join(name);
                fs::write(&path, &original).expect("original");
                assert!(files.rewriting_damages(&path));
                assert_eq!(files.write(&path, "dog"), FileWrite::Failed);
                assert_eq!(fs::read(&path).expect("file"), original);
            }
        }
        fs::remove_dir_all(&root).expect("clean up");
    }
}

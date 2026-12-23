use crate::binding::{IncludeSource, UnsupportedEdit};
use crate::draft::Draft;
use crate::reconcile::text;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    AttachmentKind, HashedFile, HssHeader, IncludeError, MAX_TOTAL_INCLUDED_BYTES, attachment_file,
};
use hikari_subtitle::{AttachedFile, Section, SectionKind, SharedLine, attached_files};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

const KINDS: [AttachmentKind; 2] = [AttachmentKind::Font, AttachmentKind::Graphic];

/// A font or graphic a save adds, to write beside the `.hss`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedFile {
    /// Relative to the `.hss`, with `/` between folders.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// What is on disk where an added file would go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOnDisk {
    Free,
    SameBytes,
    /// Something else, or something that can't be read.
    Taken,
}

impl NameOnDisk {
    pub fn find(path: &Path, bytes: &[u8]) -> Self {
        match fs::read(path) {
            Ok(held) if held == bytes => Self::SameBytes,
            Err(_)
                if fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound) =>
            {
                Self::Free
            }
            _ => Self::Taken,
        }
    }
}

/// Why a `font-file:` or `graphic-file:` isn't in the Document. The entry stays in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFile {
    pub path: String,
    pub error: IncludeError,
}

#[derive(Debug)]
struct Loaded {
    kind: AttachmentKind,
    entry: HashedFile,
    name: String,
    sha256: String,
}

/// The fonts and graphics as the file was opened.
#[derive(Debug, Default)]
pub(crate) struct Attachments {
    loaded: Vec<Loaded>,
    pub missing: Vec<MissingFile>,
    unsaved: bool,
    sections: Vec<Arc<Section<SharedLine>>>,
}

fn entries(header: &HssHeader, kind: AttachmentKind) -> &Vec<HashedFile> {
    match kind {
        AttachmentKind::Font => &header.font_files,
        AttachmentKind::Graphic => &header.graphic_files,
    }
}

fn entries_mut(header: &mut HssHeader, kind: AttachmentKind) -> &mut Vec<HashedFile> {
    match kind {
        AttachmentKind::Font => &mut header.font_files,
        AttachmentKind::Graphic => &mut header.graphic_files,
    }
}

fn sections(document: &SubtitleDocument) -> impl Iterator<Item = &Arc<Section<SharedLine>>> {
    let sections = document.parts().sections.iter();
    sections.filter(|s| matches!(s.kind, SectionKind::Fonts | SectionKind::Graphics))
}

impl Attachments {
    /// Reads the files the header names, from where includes may come, and attaches them to `document`.
    ///
    /// When `source` is unsaved, their entries leave the header, so that a save writes them like any added file.
    pub(crate) fn load(
        header: &mut HssHeader,
        source: Option<&IncludeSource<'_>>,
        document: &mut SubtitleDocument,
    ) -> Self {
        let mut out = Self {
            unsaved: source.is_some_and(|source| source.unsaved),
            ..Self::default()
        };
        let mut room = MAX_TOTAL_INCLUDED_BYTES;
        for kind in KINDS {
            for entry in entries(header, kind).clone() {
                let bytes = match source {
                    Some(source) => source.resolver.load(&entry.path),
                    None => Err(IncludeError::NotFound(entry.path.clone())),
                };
                let bytes = bytes.and_then(|bytes| match room.checked_sub(bytes.len()) {
                    Some(left) => {
                        room = left;
                        Ok(bytes)
                    }
                    None => Err(IncludeError::ByteLimitExceeded {
                        limit: MAX_TOTAL_INCLUDED_BYTES,
                    }),
                });
                match bytes {
                    Ok(bytes) => {
                        let name = file_name(&entry.path).to_owned();
                        document.add_attachment(kind, name.as_bytes(), &bytes);
                        if out.unsaved {
                            entries_mut(header, kind).retain(|held| *held != entry);
                            header.meta.edited = true;
                            continue;
                        }
                        out.loaded.push(Loaded {
                            kind,
                            entry,
                            name,
                            sha256: attachment_file(kind, "", &bytes).sha256,
                        });
                    }
                    Err(error) => out.missing.push(MissingFile {
                        path: entry.path.clone(),
                        error,
                    }),
                }
            }
        }
        out.sections = sections(document).cloned().collect();
        out
    }

    fn unchanged(&self, document: &SubtitleDocument) -> bool {
        let mut now = sections(document);
        self.sections
            .iter()
            .all(|was| now.next().is_some_and(|now| Arc::ptr_eq(was, now)))
            && now.next().is_none()
    }

    pub(crate) fn holds(&self, path: &str) -> bool {
        self.loaded.iter().any(|loaded| loaded.entry.path == path)
    }

    /// Writes the header's entries for the files `document` holds and gives the ones to add. Missing files keep theirs.
    ///
    /// After a move, an entry stays only when its path leads to the same bytes from the new folder.
    pub(crate) fn reconcile(
        &self,
        hss: &mut Draft,
        document: &SubtitleDocument,
        left_out: &dyn Fn(&AttachedFile) -> bool,
        moved: bool,
        on_disk: &dyn Fn(&str, &[u8]) -> NameOnDisk,
    ) -> Vec<AddedFile> {
        if !self.unsaved && !moved && self.unchanged(document) {
            return Vec::new();
        }
        let mut kept = vec![false; self.loaded.len()];
        let mut added: Vec<(AttachmentKind, HashedFile, Vec<u8>)> = Vec::new();
        let files = attached_files(document.parts()).into_iter();
        for file in files.filter(|file| !left_out(file)) {
            let name = text(&file.name);
            let hashed = attachment_file(file.kind, &name, &file.bytes);
            let held = self.loaded.iter().enumerate().position(|(at, loaded)| {
                !kept[at]
                    && loaded.kind == file.kind
                    && loaded.name == name
                    && loaded.sha256 == hashed.sha256
                    && (!moved || on_disk(&loaded.entry.path, &file.bytes) == NameOnDisk::SameBytes)
            });
            match held {
                Some(at) => kept[at] = true,
                None => added.push((file.kind, hashed, file.bytes)),
            }
        }
        let mut header = hss.header.clone();
        for (loaded, _) in self.loaded.iter().zip(&kept).filter(|(_, kept)| !**kept) {
            let entries = entries_mut(&mut header, loaded.kind);
            if let Some(at) = entries.iter().position(|entry| *entry == loaded.entry) {
                entries.remove(at);
            }
        }
        let mut files: Vec<AddedFile> = Vec::new();
        for (kind, mut file, bytes) in added {
            let entries = entries_mut(&mut header, kind);
            let names = [
                file.path.clone(),
                with_suffix(&file.path, &file.sha256[..8]),
                with_suffix(&file.path, &file.sha256),
            ];
            let usable = names.iter().find(|name| {
                let lower = name.to_lowercase();
                let named_for_another = entries.iter().any(|entry| {
                    entry.path.to_lowercase() == lower
                        && (entry.path != **name || entry.sha256 != file.sha256)
                });
                !named_for_another && on_disk(name, &bytes) != NameOnDisk::Taken
            });
            file.path = usable.unwrap_or(&names[2]).clone();
            if !entries.contains(&file) {
                entries.push(file.clone());
            }
            if !files.iter().any(|added| added.path == file.path) {
                files.push(AddedFile {
                    path: file.path,
                    bytes,
                });
            }
        }
        if header != hss.header {
            header.meta.edited = true;
            hss.header = header;
        }
        files
    }
}

/// Whether `read_back` names the same files as `written`.
pub(crate) fn lost_files(written: &HssHeader, read_back: &HssHeader) -> Option<UnsupportedEdit> {
    let kept = KINDS
        .iter()
        .all(|kind| entries(written, *kind) == entries(read_back, *kind));
    (!kept).then_some(UnsupportedEdit::AttachmentsNotKept)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn with_suffix(path: &str, suffix: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, extension)) => format!("{stem}-{suffix}.{extension}"),
        None => format!("{path}-{suffix}"),
    }
}

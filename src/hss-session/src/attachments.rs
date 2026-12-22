use crate::binding::{IncludeSource, UnsupportedEdit};
use crate::draft::Draft;
use crate::reconcile::text;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    AttachmentKind, HashedFile, HssHeader, IncludeError, MAX_TOTAL_INCLUDED_BYTES, attachment_file,
};
use hikari_subtitle::{Section, SectionKind, SharedLine, attached_files};
use std::sync::Arc;

const KINDS: [AttachmentKind; 2] = [AttachmentKind::Font, AttachmentKind::Graphic];

/// A font or graphic a save adds, to write beside the `.hss`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedFile {
    /// Relative to the `.hss`, with `/` between folders.
    pub path: String,
    pub bytes: Vec<u8>,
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
    pub(crate) fn load(
        header: &HssHeader,
        source: Option<&IncludeSource<'_>>,
        document: &mut SubtitleDocument,
    ) -> Self {
        let mut out = Self::default();
        let mut room = MAX_TOTAL_INCLUDED_BYTES;
        for kind in KINDS {
            for entry in entries(header, kind) {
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
                        out.loaded.push(Loaded {
                            kind,
                            entry: entry.clone(),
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

    /// Writes the header's entries for the files `document` holds and gives the ones to add. Missing files keep theirs.
    pub(crate) fn reconcile(
        &self,
        hss: &mut Draft,
        document: &SubtitleDocument,
        on_disk: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Vec<AddedFile> {
        if self.unchanged(document) {
            return Vec::new();
        }
        let mut kept = vec![false; self.loaded.len()];
        let mut added: Vec<(AttachmentKind, HashedFile, Vec<u8>)> = Vec::new();
        for file in attached_files(document.parts()) {
            let name = text(&file.name);
            let hashed = attachment_file(file.kind, &name, &file.bytes);
            let held = self.loaded.iter().enumerate().position(|(at, loaded)| {
                !kept[at]
                    && loaded.kind == file.kind
                    && loaded.name == name
                    && loaded.sha256 == hashed.sha256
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
        let mut files = Vec::new();
        for (kind, mut file, bytes) in added {
            let entries = entries_mut(&mut header, kind);
            if entries.contains(&file) {
                continue;
            }
            let path = file.path.to_lowercase();
            let named = entries
                .iter()
                .any(|entry| entry.path.to_lowercase() == path);
            if named || on_disk(&file.path).is_some_and(|held| held != bytes) {
                file.path = with_suffix(&file.path, &file.sha256[..8]);
            }
            entries.push(file.clone());
            files.push(AddedFile {
                path: file.path,
                bytes,
            });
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

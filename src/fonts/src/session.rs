use std::collections::HashSet;
use std::sync::Arc;

use hikari_seams::{FontEnvironment, MemoryFont, MemoryFontSource};
use sha2::{Digest, Sha256};

use crate::service::{FontAttachment, FontServiceEnvironment};
use crate::sfnt::font_names;

/// Computes the raw SHA-256 digest of `bytes`.
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Computes the lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = sha256_bytes(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// `fonts` with their digests; hashing is slow for large fonts, so call it off the UI thread.
pub fn memory_fonts(
    fonts: impl IntoIterator<Item = FontAttachment>,
    source: MemoryFontSource,
) -> Vec<MemoryFont> {
    fonts
        .into_iter()
        .filter(|f| !f.bytes.is_empty())
        .map(|f| MemoryFont {
            sha256: sha256_bytes(&f.bytes),
            face_names: font_names(&f.bytes).into(),
            name: f.name,
            source,
            bytes: f.bytes,
        })
        .collect()
}

/// Session-scoped pool of non-system fonts (document and MKV attachments, Project folders, external folder).
///
/// Publishes immutable, SHA-256-deduplicated [`FontEnvironment`] snapshots with a monotonic
/// `generation` key so renderers and overlay caches invalidate only when the effective font bytes
/// or the installed fonts change (`#1660`, OVERLAY-9).
#[derive(Clone, Debug)]
pub struct SessionFonts {
    generation: u64,
    external: Vec<MemoryFont>,
    document: Vec<MemoryFont>,
    video: Arc<[MemoryFont]>,
    project: Arc<[MemoryFont]>,
    snapshot: Arc<FontEnvironment>,
}

impl Default for SessionFonts {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionFonts {
    pub fn new() -> Self {
        Self {
            generation: 0,
            external: Vec::new(),
            document: Vec::new(),
            video: Arc::from([]),
            project: Arc::from([]),
            snapshot: Arc::new(FontEnvironment {
                generation: 0,
                memory_fonts: Arc::from([]),
            }),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn snapshot(&self) -> Arc<FontEnvironment> {
        Arc::clone(&self.snapshot)
    }

    /// The external folder's fonts, including those another tier has too.
    pub fn external_fonts(&self) -> &[MemoryFont] {
        &self.external
    }

    /// Replaces the external directory font pool and advances `generation` if the effective set changed.
    /// The same fonts read again keep the bytes already held.
    pub fn set_external_fonts(&mut self, fonts: Vec<MemoryFont>) -> bool {
        let same = |a: &MemoryFont, b: &MemoryFont| a.sha256 == b.sha256 && a.name == b.name;
        if self.external.len() == fonts.len()
            && self.external.iter().zip(&fonts).all(|(a, b)| same(a, b))
        {
            return false;
        }
        self.external = fonts;
        self.rebuild()
    }

    /// Replaces the ASS document attachment font pool and advances `generation` if changed.
    pub fn set_document_attachments(&mut self, fonts: Vec<FontAttachment>) -> bool {
        self.document = memory_fonts(fonts, MemoryFontSource::DocumentAttachment);
        self.rebuild()
    }

    /// Replaces the fonts of the active window's Project and advances `generation` if changed.
    pub fn set_project_fonts(&mut self, fonts: Arc<[MemoryFont]>) -> bool {
        if Arc::ptr_eq(&self.project, &fonts) || (self.project.is_empty() && fonts.is_empty()) {
            return false;
        }
        self.project = fonts;
        self.rebuild()
    }

    /// Replaces the fonts attached to the shown video (`#1660`) and advances `generation` if changed.
    pub fn set_video_fonts(&mut self, fonts: Arc<[MemoryFont]>) -> bool {
        if Arc::ptr_eq(&self.video, &fonts) || (self.video.is_empty() && fonts.is_empty()) {
            return false;
        }
        self.video = fonts;
        self.rebuild()
    }

    /// Advances `generation` for the same fonts, because the installed fonts were read again.
    pub fn installed_fonts_reloaded(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.snapshot = Arc::new(FontEnvironment {
            generation: self.generation,
            memory_fonts: Arc::clone(&self.snapshot.memory_fonts),
        });
    }

    /// Builds a [`FontServiceEnvironment`] view from the current deduplicated snapshot.
    pub fn to_service_environment(
        &self,
        system_fonts: bool,
        default_family: impl Into<String>,
    ) -> FontServiceEnvironment {
        let mut attachments = Vec::new();
        let mut external_fonts = Vec::new();
        for font in self.snapshot.memory_fonts.iter() {
            let item = FontAttachment {
                name: font.name.clone(),
                bytes: Arc::clone(&font.bytes),
            };
            match font.source {
                MemoryFontSource::ExternalDirectory => external_fonts.push(item),
                MemoryFontSource::DocumentAttachment
                | MemoryFontSource::MkvAttachment
                | MemoryFontSource::ProjectFolder => {
                    attachments.push(item);
                }
            }
        }
        FontServiceEnvironment {
            generation: self.generation,
            system_fonts,
            default_family: default_family.into(),
            attachments,
            external_fonts,
        }
    }

    fn rebuild(&mut self) -> bool {
        let mut seen = HashSet::new();
        let mut merged = Vec::with_capacity(
            self.document.len() + self.video.len() + self.project.len() + self.external.len(),
        );
        for font in self
            .document
            .iter()
            .chain(self.video.iter())
            .chain(self.project.iter())
            .chain(self.external.iter())
        {
            if seen.insert(font.sha256) {
                merged.push(font.clone());
            }
        }
        if self.snapshot.memory_fonts.len() == merged.len()
            && self
                .snapshot
                .memory_fonts
                .iter()
                .zip(merged.iter())
                .all(|(a, b)| a.sha256 == b.sha256 && a.name == b.name && a.source == b.source)
        {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.snapshot = Arc::new(FontEnvironment {
            generation: self.generation,
            memory_fonts: Arc::from(merged),
        });
        true
    }
}

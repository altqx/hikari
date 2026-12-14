use crate::save_as::HSS_EXTENSION;
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    AttachmentKind, HssDiagnostic, HssDiagnosticKind, ImportError, ImportOptions, encode_hss,
    import_ass,
};
use hikari_subtitle::{Record, SectionKind};
use std::path::{Path, PathBuf};

const PROJECT_GARBAGE: &str = "[Aegisub Project Garbage]";
const CARRIED_GARBAGE_KEYS: [&str; 8] = [
    "Video File",
    "Audio File",
    "Keyframes File",
    "Timecodes File",
    "Automation Scripts",
    "Export Filters",
    "Video AR Mode",
    "Video AR Value",
];

/// ASS data that Convert to .hss leaves behind, for the bar to list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotCarried {
    ViewState { key: String },
    HikariSection,
    DuplicateStyle { name: String },
}

/// A font or graphic decoded from the `.ass`, to write beside the `.hss`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertFile {
    pub kind: AttachmentKind,
    pub path: PathBuf,
    pub exists: bool,
    pub bytes: Vec<u8>,
}

/// The paths of the one commit that, in a Repository, removes the `.ass` and adds what Convert wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertCommit {
    pub removed: PathBuf,
    pub added: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ConvertPlan {
    pub source: PathBuf,
    pub target: PathBuf,
    pub target_exists: bool,
    pub hss: Vec<u8>,
    pub files: Vec<ConvertFile>,
    pub not_carried: Vec<NotCarried>,
    pub diagnostics: Vec<HssDiagnostic>,
    pub commit: ConvertCommit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    NoFileName,
    Import(ImportError),
}

fn not_carried(ass: &[u8], diagnostics: &[HssDiagnostic]) -> Vec<NotCarried> {
    let loaded = load_ass(ass);
    let source = &loaded.document.source;
    let mut out = Vec::new();
    for section in loaded.document.sections.iter() {
        match section.kind {
            SectionKind::Hikari => out.push(NotCarried::HikariSection),
            SectionKind::Unknown
                if String::from_utf8_lossy(&section.header)
                    .trim()
                    .eq_ignore_ascii_case(PROJECT_GARBAGE) =>
            {
                out.extend(section.records.iter().filter_map(|record| {
                    let key = match record {
                        Record::Property(p) => String::from_utf8_lossy(&p.key).into_owned(),
                        Record::Opaque(o) => {
                            let raw = o.inserted.as_deref().unwrap_or_else(|| {
                                let start = o.span.offset.min(source.len());
                                &source[start..(start + o.span.length).min(source.len())]
                            });
                            let line = String::from_utf8_lossy(raw);
                            line.split_once(':')?.0.to_owned()
                        }
                        _ => return None,
                    };
                    let key = key.trim().to_owned();
                    let carried = CARRIED_GARBAGE_KEYS
                        .iter()
                        .any(|k| k.eq_ignore_ascii_case(&key));
                    (!carried && !key.is_empty()).then_some(NotCarried::ViewState { key })
                }));
            }
            _ => {}
        }
    }
    out.extend(diagnostics.iter().filter_map(|d| match &d.kind {
        HssDiagnosticKind::DuplicateStyle { name } => {
            Some(NotCarried::DuplicateStyle { name: name.clone() })
        }
        _ => None,
    }));
    out
}

/// Plans Convert to .hss for the `.ass` at `source`: `x.hss` beside `x.ass`, with no file written.
pub fn plan_convert(
    source: &Path,
    ass: &[u8],
    exists: &dyn Fn(&Path) -> bool,
) -> Result<ConvertPlan, ConvertError> {
    let file_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or(ConvertError::NoFileName)?;
    let imported = import_ass(
        ass,
        &ImportOptions {
            source_filename: Some(&file_name),
            seed: None,
        },
    )
    .map_err(ConvertError::Import)?;

    let target = source.with_extension(HSS_EXTENSION);
    let folder = source.parent().unwrap_or_else(|| Path::new(""));
    let files: Vec<ConvertFile> = imported
        .attachments
        .into_iter()
        .map(|a| {
            let path = folder.join(&a.rel_path);
            ConvertFile {
                kind: a.kind,
                exists: exists(&path),
                path,
                bytes: a.bytes,
            }
        })
        .collect();
    let mut added = vec![target.clone()];
    added.extend(files.iter().map(|f| f.path.clone()));

    Ok(ConvertPlan {
        source: source.to_path_buf(),
        target_exists: exists(&target),
        hss: encode_hss(&imported.document),
        not_carried: not_carried(ass, &imported.diagnostics),
        diagnostics: imported.diagnostics,
        commit: ConvertCommit {
            removed: source.to_path_buf(),
            added,
        },
        target,
        files,
    })
}

/// Plans Convert to .hss for an open `.ass` Document, unsaved edits included.
pub fn plan_convert_document(
    source: &Path,
    document: &SubtitleDocument,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<ConvertPlan, ConvertError> {
    plan_convert(
        source,
        &encode_ass(document.parts(), SaveOptions::default()),
        exists,
    )
}

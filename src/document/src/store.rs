use crate::document_files::{ProjectGarbageEdit, apply_project_garbage_edits};
use crate::session::{SaveSnapshot, SubtitleDocument};
use crate::state::{ContentId, DocumentId, PermitId, WriteOutcome};
use hikari_ass::SaveOptions;
use hikari_subtitle::{Document, DocumentParts, SharedLine, SubtitleFormat};
use std::path::PathBuf;

pub const ACTIVE_LINE_KEY: &[u8] = b"Active Line";
pub const LAYOUT_KEY: &[u8] = b"Layout";

/// Snapshot and destination prepared on the UI thread for an off-thread save.
#[derive(Debug, Clone)]
pub struct SavePlan {
    pub document: DocumentId,
    pub generation: u64,
    pub snapshot: SaveSnapshot,
    pub destination: PathBuf,
    pub save_as: bool,
    pub options: SaveOptions,
    pub generator_version: Option<Vec<u8>>,
    pub active_line: Option<Vec<u8>>,
    pub layout: Option<Vec<u8>>,
    pub project_garbage: Vec<ProjectGarbageEdit>,
}

/// Terminal result of a background save write, delivered to the UI thread for `apply_save_completion`.
#[derive(Debug)]
pub struct SaveCompletion {
    pub permit: PermitId,
    pub document: DocumentId,
    pub generation: u64,
    pub content: ContentId,
    pub destination: PathBuf,
    pub save_as: bool,
    pub outcome: WriteOutcome,
    pub written_bytes: Option<Vec<u8>>,
    pub active_line: Option<Vec<u8>>,
    pub layout: Option<Vec<u8>>,
}

/// The plan's snapshot with its Active Line, layout and project garbage applied, if it carries any.
pub fn document_with_save_extras(plan: &SavePlan) -> Option<SubtitleDocument> {
    let (active_line, layout) = (plan.active_line.as_deref(), plan.layout.as_deref());
    with_save_extras(
        &plan.snapshot.parts,
        active_line,
        layout,
        &plan.project_garbage,
    )
}

pub(crate) fn with_save_extras(
    parts: &DocumentParts<SharedLine>,
    active_line: Option<&[u8]>,
    layout: Option<&[u8]>,
    project_garbage: &[ProjectGarbageEdit],
) -> Option<SubtitleDocument> {
    if parts.format != SubtitleFormat::Ass
        || (active_line.is_none() && layout.is_none() && project_garbage.is_empty())
    {
        return None;
    }
    let mut doc = Document::new(parts.clone());
    let mut garbage = project_garbage.to_vec();
    if let Some(row) = active_line {
        doc.set_script_info(ACTIVE_LINE_KEY, row.to_vec());
        garbage.push(ProjectGarbageEdit {
            key: ACTIVE_LINE_KEY.to_vec(),
            value: Some(row.to_vec()),
        });
    }
    if let Some(layout) = layout {
        doc.set_hikari_property(LAYOUT_KEY, layout.to_vec());
    }
    apply_project_garbage_edits(&mut doc, garbage);
    Some(doc)
}

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hikari_document::{
    Command, CommandRefusal, DocumentId, DocumentSession, DocumentTime, Line, LineId, SharedLine,
    SubtitleDocument,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai_review::{AiReview, ItemKind, ReviewChange};
use crate::swarm::{LineField, LineFieldMask, SwarmScope};

/// Field-level delta for a single subtitle [`Line`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineFieldPatch {
    pub text: Option<Vec<u8>>,
    pub tags: Option<Vec<u8>>,
    pub translation: Option<Vec<u8>>,
    pub style: Option<Vec<u8>>,
    pub start: Option<DocumentTime>,
    pub end: Option<DocumentTime>,
    pub layer: Option<i64>,
    pub actor: Option<Vec<u8>>,
    pub effect: Option<Vec<u8>>,
    pub comment: Option<bool>,
    pub margin_left: Option<i64>,
    pub margin_right: Option<i64>,
    pub margin_vertical: Option<i64>,
    pub unconfirmed: Option<bool>,
}

impl LineFieldPatch {
    pub fn touched_fields(&self) -> LineFieldMask {
        let mut mask = LineFieldMask::EMPTY;
        if self.text.is_some() {
            mask = mask.union(LineFieldMask::TEXT);
        }
        if self.tags.is_some() {
            mask = mask.union(LineFieldMask::TAGS);
        }
        if self.translation.is_some() {
            mask = mask.union(LineFieldMask::TRANSLATION);
        }
        if self.style.is_some() {
            mask = mask.union(LineFieldMask::STYLE);
        }
        if self.start.is_some() {
            mask = mask.union(LineFieldMask::START);
        }
        if self.end.is_some() {
            mask = mask.union(LineFieldMask::END);
        }
        if self.layer.is_some() {
            mask = mask.union(LineFieldMask::LAYER);
        }
        if self.actor.is_some() {
            mask = mask.union(LineFieldMask::ACTOR);
        }
        if self.effect.is_some() {
            mask = mask.union(LineFieldMask::EFFECT);
        }
        if self.comment.is_some() {
            mask = mask.union(LineFieldMask::COMMENT);
        }
        if self.margin_left.is_some()
            || self.margin_right.is_some()
            || self.margin_vertical.is_some()
        {
            mask = mask.union(LineFieldMask::MARGINS);
        }
        if self.unconfirmed.is_some() {
            mask = mask.union(LineFieldMask::UNCONFIRMED);
        }
        mask
    }
}

/// Splits leading ASS override blocks (`{\an8\pos(1,2)}...`) from the dialogue text body.
pub fn split_leading_ass_tags(raw: &[u8]) -> (&[u8], &[u8]) {
    let mut pos = 0;
    while pos < raw.len() && raw[pos] == b'{' {
        let Some(rel_close) = raw[pos + 1..].iter().position(|&b| b == b'}') else {
            break;
        };
        pos = pos + 1 + rel_close + 1;
    }
    (&raw[..pos], &raw[pos..])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwarmPatchOp {
    SetLineFields {
        line: LineId,
        fields: LineFieldPatch,
    },
    InsertLine {
        after: Option<LineId>,
        line: Line,
    },
    DeleteLine {
        line: LineId,
    },
    SetHssBlock {
        block_id: String,
        source: String,
    },
    WriteHonyaFile {
        relative_path: String,
        content: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmPatch {
    pub worker_id: String,
    pub worker_label: String,
    pub lease: SwarmScope,
    pub document: DocumentId,
    pub base_revision: u64,
    pub name: String,
    pub ops: Vec<SwarmPatchOp>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConflictTarget {
    LineField { line: u64, field: LineField },
    LineExistence { line: u64 },
    HssBlock { block_id: String },
    FilePath { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictEntry {
    pub target: ConflictTarget,
    pub conflicting_worker: String,
    pub conflicting_lease: String,
    pub conflicting_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeConflict {
    pub code: String,
    pub document: u64,
    pub worker: String,
    pub lease: String,
    pub base_revision: u64,
    pub current_revision: u64,
    pub conflicts: Vec<ConflictEntry>,
    pub message: String,
}

impl MergeConflict {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({ "code": self.code }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmMergeOutcome {
    pub revision: u64,
    pub rebased: bool,
    pub review_change_id: Option<u64>,
    pub inserted_lines: Vec<LineId>,
    pub staged_file_ids: Vec<u64>,
}

#[derive(Debug, Clone)]
struct CommittedWrite {
    revision: u64,
    worker_id: String,
    lease_label: String,
    touched: BTreeSet<ConflictTarget>,
    review_change_id: Option<u64>,
}

/// Deterministic non-overlapping patch rebaser for concurrent `$swarm` workers.
#[derive(Default)]
pub struct SwarmMerger {
    commits: BTreeMap<DocumentId, Vec<CommittedWrite>>,
    hss_blocks: BTreeMap<(DocumentId, String), String>,
    owned_lines: HashMap<String, BTreeSet<(DocumentId, LineId)>>,
    logical_revisions: BTreeMap<DocumentId, u64>,
    snapshots: BTreeMap<(DocumentId, u64), SubtitleDocument>,
    observed_review_revisions: BTreeMap<(DocumentId, u64), u64>,
}

impl std::fmt::Debug for SwarmMerger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwarmMerger")
            .field("commits", &self.commits.len())
            .field("hss_blocks", &self.hss_blocks.len())
            .field("owned_lines", &self.owned_lines.len())
            .field("logical_revisions", &self.logical_revisions)
            .field("snapshots", &self.snapshots.len())
            .finish()
    }
}

impl SwarmMerger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn hss_block(&self, document: DocumentId, block_id: &str) -> Option<&str> {
        self.hss_blocks
            .get(&(document, block_id.to_owned()))
            .map(String::as_str)
    }

    pub fn owned_lines(&self, worker_id: &str) -> Option<&BTreeSet<(DocumentId, LineId)>> {
        self.owned_lines.get(worker_id)
    }

    /// Captures the current document snapshot and known `AiReview` changes at `session.revision()`
    /// so later rebases detect direct non-review edits and ignore pre-`base_revision` review changes.
    pub fn observe_revision(
        &mut self,
        document: DocumentId,
        session: &DocumentSession,
        review: &AiReview,
    ) {
        let rev = self.effective_revision(document, session);
        self.snapshots
            .entry((document, rev))
            .or_insert_with(|| session.document().clone());
        for change in review.changes(document) {
            self.observed_review_revisions
                .entry((document, change.id))
                .or_insert(rev);
        }
    }

    /// Validates scope, detects `(line, field)` / block / path conflicts since `base_revision`,
    /// rebases disjoint writes onto the latest revision, and records per-worker [`ReviewChange`]s.
    pub fn apply_patch(
        &mut self,
        session: &mut DocumentSession,
        review: &mut AiReview,
        patch: &SwarmPatch,
        extra_excludes: &[String],
    ) -> Result<SwarmMergeOutcome, Box<MergeConflict>> {
        let current_revision = self.effective_revision(patch.document, session);
        self.validate_patch_scope(patch, session, extra_excludes, current_revision)?;

        if patch.base_revision > current_revision {
            return Err(Box::new(MergeConflict {
                code: "merge_conflict".to_owned(),
                document: patch.document.0,
                worker: patch.worker_id.clone(),
                lease: patch.lease.label(),
                base_revision: patch.base_revision,
                current_revision,
                conflicts: Vec::new(),
                message: format!(
                    "Patch base revision {} is ahead of current revision {}.",
                    patch.base_revision, current_revision
                ),
            }));
        }

        let desired = collect_patch_targets(patch);
        let mut conflicts = Vec::new();
        if patch.base_revision < current_revision {
            self.collect_conflicts(
                patch.document,
                patch.base_revision,
                current_revision,
                &desired,
                session,
                review,
                &mut conflicts,
            );
        }
        if !conflicts.is_empty() {
            return Err(Box::new(MergeConflict {
                code: "merge_conflict".to_owned(),
                document: patch.document.0,
                worker: patch.worker_id.clone(),
                lease: patch.lease.label(),
                base_revision: patch.base_revision,
                current_revision,
                message: format!(
                    "Merge conflict for worker \"{}\" ({}): {} overlapping target(s) modified between revisions {} and {}.",
                    patch.worker_id,
                    patch.lease.label(),
                    conflicts.len(),
                    patch.base_revision,
                    current_revision
                ),
                conflicts,
            }));
        }

        self.validate_line_existence(patch, session, current_revision)?;

        let has_doc_ops = patch.ops.iter().any(|op| {
            matches!(
                op,
                SwarmPatchOp::SetLineFields { .. }
                    | SwarmPatchOp::InsertLine { .. }
                    | SwarmPatchOp::DeleteLine { .. }
            )
        });
        let has_non_doc_ops = patch.ops.iter().any(|op| {
            matches!(
                op,
                SwarmPatchOp::SetHssBlock { .. } | SwarmPatchOp::WriteHonyaFile { .. }
            )
        });

        let mut inserted_lines = Vec::new();
        let mut review_change_id = None;
        let strip_text_tags = matches!(
            &patch.lease,
            SwarmScope::LineField(lf)
                if lf.covers_field(LineField::Text) && !lf.covers_field(LineField::Tags)
        );

        if has_doc_ops {
            let before = session.document().clone();
            let previous = session.content_id();
            self.snapshots
                .entry((patch.document, current_revision))
                .or_insert_with(|| before.clone());
            let ops = patch.ops.clone();
            let mut touches = BTreeSet::new();
            for op in &ops {
                match op {
                    SwarmPatchOp::SetLineFields { line, .. }
                    | SwarmPatchOp::DeleteLine { line } => {
                        touches.insert(*line);
                    }
                    SwarmPatchOp::InsertLine {
                        after: Some(after_id),
                        ..
                    } => {
                        touches.insert(*after_id);
                    }
                    _ => {}
                }
            }
            let mut created_ids = Vec::new();

            let command = Command::new(
                patch.name.clone().into_bytes(),
                session.revision(),
                touches,
                false,
                |doc: &mut SubtitleDocument| {
                    let mut changed = false;
                    for op in ops {
                        match op {
                            SwarmPatchOp::SetLineFields { line, fields } => {
                                let Some(existing) = doc.line(line) else {
                                    return false;
                                };
                                let mut updated = (**existing).clone();
                                apply_field_patch(&mut updated, &fields, strip_text_tags);
                                if doc.replace_line(SharedLine::new(updated)) {
                                    changed = true;
                                }
                            }
                            SwarmPatchOp::InsertLine { after, line } => {
                                let inserted = match after {
                                    Some(after_id) => {
                                        doc.insert_line_after(after_id, &SharedLine::new(line))
                                    }
                                    None => doc.append_line(&SharedLine::new(line)),
                                };
                                if let Some(new_id) = inserted {
                                    created_ids.push(new_id);
                                    changed = true;
                                } else {
                                    return false;
                                }
                            }
                            SwarmPatchOp::DeleteLine { line } => {
                                if doc.remove_line(line) {
                                    changed = true;
                                }
                            }
                            SwarmPatchOp::SetHssBlock { .. }
                            | SwarmPatchOp::WriteHonyaFile { .. } => {}
                        }
                    }
                    changed
                },
            );

            if let Err(refusal) = session.run_keeping_marks(command) {
                return Err(Box::new(refusal_to_conflict(
                    patch,
                    current_revision,
                    refusal,
                )));
            }

            let changes_before = review.changes(patch.document).len();
            review.record(
                patch.document,
                &patch.worker_id,
                &patch.worker_label,
                &patch.name,
                &before,
                previous,
                session,
            );
            let changes_after = review.changes(patch.document);
            if changes_after.len() > changes_before {
                review_change_id = changes_after.last().map(|c| c.id);
            }
            if !created_ids.is_empty() {
                let entry = self.owned_lines.entry(patch.worker_id.clone()).or_default();
                for id in &created_ids {
                    entry.insert((patch.document, *id));
                }
                inserted_lines = created_ids;
            }
        }

        let mut staged_file_ids = Vec::new();
        for op in &patch.ops {
            match op {
                SwarmPatchOp::SetHssBlock { block_id, source } => {
                    self.hss_blocks
                        .insert((patch.document, block_id.clone()), source.clone());
                }
                SwarmPatchOp::WriteHonyaFile {
                    relative_path,
                    content,
                } => {
                    if let SwarmScope::HonyaFiles(hf) = &patch.lease
                        && let Ok(real) = hf.validate_write_path(relative_path, extra_excludes)
                    {
                        let before_bytes = std::fs::read(&real).ok();
                        let id = review.stage_file(
                            &patch.worker_id,
                            &patch.worker_label,
                            real.to_string_lossy().into_owned(),
                            relative_path.clone(),
                            before_bytes,
                            content.clone(),
                        );
                        staged_file_ids.push(id);
                    }
                }
                _ => {}
            }
        }

        let new_revision = if has_doc_ops {
            let next = session.revision().max(current_revision + 1);
            self.logical_revisions.insert(patch.document, next);
            next
        } else if has_non_doc_ops {
            let next = current_revision + 1;
            self.logical_revisions.insert(patch.document, next);
            next
        } else {
            current_revision
        };

        if let Some(cid) = review_change_id {
            self.observed_review_revisions
                .insert((patch.document, cid), new_revision);
        }
        self.snapshots
            .insert((patch.document, new_revision), session.document().clone());
        self.commits
            .entry(patch.document)
            .or_default()
            .push(CommittedWrite {
                revision: new_revision,
                worker_id: patch.worker_id.clone(),
                lease_label: patch.lease.label(),
                touched: desired,
                review_change_id,
            });

        Ok(SwarmMergeOutcome {
            revision: new_revision,
            rebased: patch.base_revision < current_revision,
            review_change_id,
            inserted_lines,
            staged_file_ids,
        })
    }

    fn effective_revision(&self, document: DocumentId, session: &DocumentSession) -> u64 {
        self.logical_revisions
            .get(&document)
            .copied()
            .unwrap_or(0)
            .max(session.revision())
    }

    fn validate_patch_scope(
        &self,
        patch: &SwarmPatch,
        session: &DocumentSession,
        extra_excludes: &[String],
        current_revision: u64,
    ) -> Result<(), Box<MergeConflict>> {
        let violation = |msg: String| {
            Box::new(MergeConflict {
                code: "scope_violation".to_owned(),
                document: patch.document.0,
                worker: patch.worker_id.clone(),
                lease: patch.lease.label(),
                base_revision: patch.base_revision,
                current_revision,
                conflicts: Vec::new(),
                message: msg,
            })
        };

        for op in &patch.ops {
            match (&patch.lease, op) {
                (SwarmScope::ReadOnly, _) => {
                    return Err(violation(
                        "ReadOnly worker cannot submit document or file patches.".to_owned(),
                    ));
                }
                (SwarmScope::LineField(lf), SwarmPatchOp::SetLineFields { line, fields }) => {
                    if lf.document_id() != patch.document {
                        return Err(violation(
                            "Patch document does not match LineFieldScope.".to_owned(),
                        ));
                    }
                    if !lf.covers_line(*line) {
                        return Err(violation(format!(
                            "Line {} is outside LineFieldScope.",
                            line.0
                        )));
                    }
                    let touched = fields.touched_fields();
                    if !lf.fields.contains_all(touched) {
                        return Err(violation(format!(
                            "Line {} touches fields outside LineFieldScope ({}).",
                            line.0,
                            patch.lease.label()
                        )));
                    }
                }
                (SwarmScope::LineField(_), _) => {
                    return Err(violation(
                        "LineFieldScope only permits SetLineFields operations.".to_owned(),
                    ));
                }
                (SwarmScope::SignBlock(sb), SwarmPatchOp::InsertLine { line, .. }) => {
                    if sb.document_id() != patch.document {
                        return Err(violation(
                            "Patch document does not match SignBlockScope.".to_owned(),
                        ));
                    }
                    if !sb.may_insert {
                        return Err(violation(
                            "SignBlockScope does not allow inserting lines.".to_owned(),
                        ));
                    }
                    let style = String::from_utf8_lossy(line.style.as_slice());
                    if !sb.allows_style(&style) {
                        return Err(violation(format!(
                            "Inserted style \"{style}\" is outside SignBlockScope."
                        )));
                    }
                    if !sb.allows_time(
                        line.start.value.microseconds() / 1000,
                        line.end.value.microseconds() / 1000,
                    ) {
                        return Err(violation(
                            "Inserted line timing is outside SignBlockScope time range.".to_owned(),
                        ));
                    }
                }
                (SwarmScope::SignBlock(sb), SwarmPatchOp::SetLineFields { line, fields }) => {
                    if sb.document_id() != patch.document {
                        return Err(violation(
                            "Patch document does not match SignBlockScope.".to_owned(),
                        ));
                    }
                    let owns_line = self
                        .owned_lines
                        .get(&patch.worker_id)
                        .is_some_and(|set| set.contains(&(patch.document, *line)));
                    if !(sb.may_edit_own_lines && owns_line) {
                        return Err(violation(format!(
                            "SignBlockScope worker \"{}\" cannot modify unowned line {}.",
                            patch.worker_id, line.0
                        )));
                    }
                    if let Some(ref style_bytes) = fields.style {
                        let style = String::from_utf8_lossy(style_bytes);
                        if !sb.allows_style(&style) {
                            return Err(violation(format!(
                                "Updated style \"{style}\" is outside SignBlockScope."
                            )));
                        }
                    }
                    if sb.time_range.is_some() && (fields.start.is_some() || fields.end.is_some()) {
                        let existing = session.document().line(*line);
                        let start_ms = fields
                            .start
                            .or_else(|| existing.map(|l| l.start.value))
                            .map(|t| t.microseconds() / 1000);
                        let end_ms = fields
                            .end
                            .or_else(|| existing.map(|l| l.end.value))
                            .map(|t| t.microseconds() / 1000);
                        match (start_ms, end_ms) {
                            (Some(s), Some(e)) if sb.allows_time(s, e) => {}
                            _ => {
                                return Err(violation(
                                    "Updated line timing is outside SignBlockScope time range."
                                        .to_owned(),
                                ));
                            }
                        }
                    }
                }
                (SwarmScope::SignBlock(sb), SwarmPatchOp::SetHssBlock { block_id, .. }) => {
                    if sb.document_id() != patch.document {
                        return Err(violation(
                            "Patch document does not match SignBlockScope.".to_owned(),
                        ));
                    }
                    if !sb.allows_block(block_id) {
                        return Err(violation(format!(
                            "HSS block \"{block_id}\" is outside SignBlockScope."
                        )));
                    }
                }
                (SwarmScope::SignBlock(sb), SwarmPatchOp::DeleteLine { line }) => {
                    if sb.document_id() != patch.document {
                        return Err(violation(
                            "Patch document does not match SignBlockScope.".to_owned(),
                        ));
                    }
                    let owns_line = self
                        .owned_lines
                        .get(&patch.worker_id)
                        .is_some_and(|set| set.contains(&(patch.document, *line)));
                    if !(sb.may_edit_own_lines && owns_line) {
                        return Err(violation(format!(
                            "SignBlockScope worker \"{}\" cannot delete unowned line {}.",
                            patch.worker_id, line.0
                        )));
                    }
                }
                (SwarmScope::SignBlock(_), SwarmPatchOp::WriteHonyaFile { .. }) => {
                    return Err(violation(
                        "SignBlockScope cannot write Honya files.".to_owned(),
                    ));
                }
                (
                    SwarmScope::HonyaFiles(hf),
                    SwarmPatchOp::WriteHonyaFile { relative_path, .. },
                ) => {
                    hf.validate_write_path(relative_path, extra_excludes)
                        .map_err(|v| violation(v.message))?;
                }
                (SwarmScope::HonyaFiles(_), _) => {
                    return Err(violation(
                        "HonyaFilesScope only permits WriteHonyaFile operations.".to_owned(),
                    ));
                }
                (SwarmScope::MuxOutput(_), _) => {
                    return Err(violation(
                        "MuxOutput scope cannot submit subtitle document patches.".to_owned(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn validate_line_existence(
        &self,
        patch: &SwarmPatch,
        session: &DocumentSession,
        current_revision: u64,
    ) -> Result<(), Box<MergeConflict>> {
        let mut missing = Vec::new();
        for op in &patch.ops {
            match op {
                SwarmPatchOp::SetLineFields { line, .. } | SwarmPatchOp::DeleteLine { line } => {
                    if session.document().line(*line).is_none() {
                        missing.push(*line);
                    }
                }
                SwarmPatchOp::InsertLine {
                    after: Some(after_id),
                    ..
                } if session.document().line(*after_id).is_none() => {
                    missing.push(*after_id);
                }
                _ => {}
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        let conflicts = missing
            .iter()
            .map(|id| ConflictEntry {
                target: ConflictTarget::LineExistence { line: id.0 },
                conflicting_worker: "document".to_owned(),
                conflicting_lease: "document".to_owned(),
                conflicting_revision: current_revision,
            })
            .collect();
        Err(Box::new(MergeConflict {
            code: "merge_conflict".to_owned(),
            document: patch.document.0,
            worker: patch.worker_id.clone(),
            lease: patch.lease.label(),
            base_revision: patch.base_revision,
            current_revision,
            conflicts,
            message: format!(
                "Target or anchor line {} no longer exists at revision {}.",
                missing[0].0, current_revision
            ),
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_conflicts(
        &self,
        document: DocumentId,
        base_revision: u64,
        current_revision: u64,
        desired: &BTreeSet<ConflictTarget>,
        session: &DocumentSession,
        review: &AiReview,
        out: &mut Vec<ConflictEntry>,
    ) {
        let mut recorded_change_ids = BTreeSet::new();
        let mut committed_after_base = BTreeSet::new();
        let mut max_committed_rev = 0u64;
        if let Some(history) = self.commits.get(&document) {
            for commit in history {
                if let Some(cid) = commit.review_change_id {
                    recorded_change_ids.insert(cid);
                }
                max_committed_rev = max_committed_rev.max(commit.revision);
                if commit.revision <= base_revision {
                    continue;
                }
                for target in &commit.touched {
                    committed_after_base.insert(target.clone());
                }
                for target in desired {
                    if targets_collide(target, &commit.touched) {
                        out.push(ConflictEntry {
                            target: target.clone(),
                            conflicting_worker: commit.worker_id.clone(),
                            conflicting_lease: commit.lease_label.clone(),
                            conflicting_revision: commit.revision,
                        });
                    }
                }
            }
        }

        if let Some(base_doc) = self.snapshots.get(&(document, base_revision)) {
            let live_diff = diff_documents_targets(base_doc, session.document());
            let mut review_after_base: Vec<(&ReviewChange, BTreeSet<ConflictTarget>)> = Vec::new();
            for change in review.changes(document) {
                if recorded_change_ids.contains(&change.id) {
                    continue;
                }
                if self
                    .observed_review_revisions
                    .get(&(document, change.id))
                    .is_some_and(|&rev| rev <= base_revision)
                {
                    continue;
                }
                review_after_base.push((change, targets_from_review_change(change)));
            }
            for target in desired {
                if targets_collide(target, &committed_after_base) {
                    continue;
                }
                if targets_collide(target, &live_diff) {
                    if let Some((change, _)) = review_after_base
                        .iter()
                        .rev()
                        .find(|(_, touched)| targets_collide(target, touched))
                    {
                        out.push(ConflictEntry {
                            target: target.clone(),
                            conflicting_worker: change.caller.clone(),
                            conflicting_lease: "external".to_owned(),
                            conflicting_revision: current_revision,
                        });
                    } else {
                        out.push(ConflictEntry {
                            target: target.clone(),
                            conflicting_worker: "direct_edit".to_owned(),
                            conflicting_lease: "document".to_owned(),
                            conflicting_revision: current_revision,
                        });
                    }
                }
            }
            return;
        }

        let mut accounted_external = false;
        for change in review.changes(document) {
            if recorded_change_ids.contains(&change.id) {
                continue;
            }
            if self
                .observed_review_revisions
                .get(&(document, change.id))
                .is_some_and(|&rev| rev <= base_revision)
            {
                continue;
            }
            accounted_external = true;
            let touched = targets_from_review_change(change);
            for target in desired {
                if targets_collide(target, &touched) {
                    out.push(ConflictEntry {
                        target: target.clone(),
                        conflicting_worker: change.caller.clone(),
                        conflicting_lease: "external".to_owned(),
                        conflicting_revision: current_revision,
                    });
                }
            }
        }

        if session.revision() > max_committed_rev && !accounted_external && out.is_empty() {
            for target in desired {
                if matches!(
                    target,
                    ConflictTarget::LineField { .. } | ConflictTarget::LineExistence { .. }
                ) {
                    out.push(ConflictEntry {
                        target: target.clone(),
                        conflicting_worker: "direct_edit".to_owned(),
                        conflicting_lease: "document".to_owned(),
                        conflicting_revision: current_revision,
                    });
                }
            }
        }
    }
}

fn diff_documents_targets(
    before_doc: &SubtitleDocument,
    after_doc: &SubtitleDocument,
) -> BTreeSet<ConflictTarget> {
    let mut out = BTreeSet::new();
    let before_map: BTreeMap<u64, &Line> = before_doc.lines().map(|l| (l.id.0, &**l)).collect();
    let after_map: BTreeMap<u64, &Line> = after_doc.lines().map(|l| (l.id.0, &**l)).collect();
    for (&id, before) in &before_map {
        match after_map.get(&id) {
            None => {
                out.insert(ConflictTarget::LineExistence { line: id });
            }
            Some(after) => {
                for field in diff_line_fields(before, after).to_fields() {
                    out.insert(ConflictTarget::LineField { line: id, field });
                }
            }
        }
    }
    for &id in after_map.keys() {
        if !before_map.contains_key(&id) {
            out.insert(ConflictTarget::LineExistence { line: id });
        }
    }
    out
}

fn targets_collide(target: &ConflictTarget, committed: &BTreeSet<ConflictTarget>) -> bool {
    if committed.contains(target) {
        return true;
    }
    match target {
        ConflictTarget::LineField { line, .. } => {
            committed.contains(&ConflictTarget::LineExistence { line: *line })
        }
        ConflictTarget::LineExistence { line } => committed.iter().any(|c| {
            matches!(
                c,
                ConflictTarget::LineField { line: l, .. } | ConflictTarget::LineExistence { line: l }
                if l == line
            )
        }),
        _ => false,
    }
}

fn collect_patch_targets(patch: &SwarmPatch) -> BTreeSet<ConflictTarget> {
    let mut out = BTreeSet::new();
    for op in &patch.ops {
        match op {
            SwarmPatchOp::SetLineFields { line, fields } => {
                for field in fields.touched_fields().to_fields() {
                    out.insert(ConflictTarget::LineField {
                        line: line.0,
                        field,
                    });
                }
            }
            SwarmPatchOp::DeleteLine { line } => {
                out.insert(ConflictTarget::LineExistence { line: line.0 });
            }
            SwarmPatchOp::InsertLine { .. } => {}
            SwarmPatchOp::SetHssBlock { block_id, .. } => {
                out.insert(ConflictTarget::HssBlock {
                    block_id: block_id.clone(),
                });
            }
            SwarmPatchOp::WriteHonyaFile { relative_path, .. } => {
                out.insert(ConflictTarget::FilePath {
                    path: relative_path.replace('\\', "/").to_ascii_lowercase(),
                });
            }
        }
    }
    out
}

fn targets_from_review_change(change: &ReviewChange) -> BTreeSet<ConflictTarget> {
    let mut out = BTreeSet::new();
    for item in &change.items {
        if item.kind != ItemKind::Line {
            continue;
        }
        match (&item.before, &item.after) {
            (Some(before), Some(after)) => {
                for field in diff_line_fields(before, after).to_fields() {
                    out.insert(ConflictTarget::LineField {
                        line: item.line.0,
                        field,
                    });
                }
            }
            (Some(_), None) | (None, Some(_)) => {
                out.insert(ConflictTarget::LineExistence { line: item.line.0 });
            }
            (None, None) => {}
        }
    }
    out
}

fn diff_line_fields(before: &Line, after: &Line) -> LineFieldMask {
    let mut mask = LineFieldMask::EMPTY;
    let (b_tags, b_body) = split_leading_ass_tags(&before.text);
    let (a_tags, a_body) = split_leading_ass_tags(&after.text);
    if b_body != a_body {
        mask = mask.union(LineFieldMask::TEXT);
    }
    if b_tags != a_tags {
        mask = mask.union(LineFieldMask::TAGS);
    }
    if before.translation() != after.translation() {
        mask = mask.union(LineFieldMask::TRANSLATION);
    }
    if before.style != after.style {
        mask = mask.union(LineFieldMask::STYLE);
    }
    if before.start.value != after.start.value {
        mask = mask.union(LineFieldMask::START);
    }
    if before.end.value != after.end.value {
        mask = mask.union(LineFieldMask::END);
    }
    if before.layer.value != after.layer.value {
        mask = mask.union(LineFieldMask::LAYER);
    }
    if before.actor != after.actor {
        mask = mask.union(LineFieldMask::ACTOR);
    }
    if before.effect != after.effect {
        mask = mask.union(LineFieldMask::EFFECT);
    }
    if before.comment != after.comment {
        mask = mask.union(LineFieldMask::COMMENT);
    }
    if before.margin_left.value != after.margin_left.value
        || before.margin_right.value != after.margin_right.value
        || before.margin_vertical.value != after.margin_vertical.value
    {
        mask = mask.union(LineFieldMask::MARGINS);
    }
    if before.unconfirmed != after.unconfirmed {
        mask = mask.union(LineFieldMask::UNCONFIRMED);
    }
    mask
}

fn apply_field_patch(line: &mut Line, patch: &LineFieldPatch, strip_text_tags: bool) {
    match (&patch.tags, &patch.text) {
        (Some(new_tags), Some(new_text)) => {
            let (_, body) = split_leading_ass_tags(new_text);
            let mut merged = Vec::with_capacity(new_tags.len() + body.len());
            merged.extend_from_slice(new_tags);
            merged.extend_from_slice(body);
            line.text = merged;
        }
        (Some(new_tags), None) => {
            let (_, existing_body) = split_leading_ass_tags(&line.text);
            let mut merged = Vec::with_capacity(new_tags.len() + existing_body.len());
            merged.extend_from_slice(new_tags);
            merged.extend_from_slice(existing_body);
            line.text = merged;
        }
        (None, Some(new_text)) => {
            let (new_tags, new_body) = split_leading_ass_tags(new_text);
            if strip_text_tags || new_tags.is_empty() {
                let (existing_tags, _) = split_leading_ass_tags(&line.text);
                let mut merged = Vec::with_capacity(existing_tags.len() + new_body.len());
                merged.extend_from_slice(existing_tags);
                merged.extend_from_slice(new_body);
                line.text = merged;
            } else {
                line.text = new_text.clone();
            }
        }
        (None, None) => {}
    }

    if let Some(ref translation) = patch.translation {
        line.set_translation(translation.clone());
    }
    if let Some(ref style) = patch.style {
        line.style = style.as_slice().into();
    }
    if let Some(start) = patch.start {
        line.start.value = start;
    }
    if let Some(end) = patch.end {
        line.end.value = end;
    }
    if let Some(layer) = patch.layer {
        line.layer.value = layer;
    }
    if let Some(ref actor) = patch.actor {
        line.actor = actor.clone();
    }
    if let Some(ref effect) = patch.effect {
        line.effect = effect.clone();
    }
    if let Some(comment) = patch.comment {
        line.comment = comment;
    }
    if let Some(ml) = patch.margin_left {
        line.margin_left.value = ml;
    }
    if let Some(mr) = patch.margin_right {
        line.margin_right.value = mr;
    }
    if let Some(mv) = patch.margin_vertical {
        line.margin_vertical.value = mv;
    }
    if let Some(unconfirmed) = patch.unconfirmed {
        line.unconfirmed = unconfirmed;
    }
}

fn refusal_to_conflict(
    patch: &SwarmPatch,
    current_revision: u64,
    refusal: CommandRefusal,
) -> MergeConflict {
    MergeConflict {
        code: "merge_conflict".to_owned(),
        document: patch.document.0,
        worker: patch.worker_id.clone(),
        lease: patch.lease.label(),
        base_revision: patch.base_revision,
        current_revision,
        conflicts: Vec::new(),
        message: format!("Document refused swarm patch: {refusal:?}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_review::ReviewTarget;
    use crate::swarm::{HonyaFilesScope, LineFieldScope, SignBlockScope};
    use hikari_ass::load_ass;
    use hikari_document::DEFAULT_ASS_SCRIPT;

    fn sample_session() -> DocumentSession {
        let script = concat!(
            "[Script Info]\r\n",
            "ScriptType: v4.00+\r\n",
            "\r\n",
            "[V4+ Styles]\r\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n",
            "Style: Default,Arial,40,&H00FFFFFF,&H00000000,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n",
            "Style: Sign,Arial,36,&H00FFFFFF,&H00000000,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\r\n",
            "\r\n",
            "[Events]\r\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
            "Dialogue: 0,0:00:01.00,0:00:03.00,Default,Hero,0,0,0,,{\\an8}Konnichiwa\r\n",
            "Dialogue: 0,0:00:04.00,0:00:06.00,Default,Villain,0,0,0,,Matte\r\n",
        );
        let loaded = load_ass(script.as_bytes());
        DocumentSession::new(SubtitleDocument::new(loaded.document), false)
    }

    #[test]
    fn concurrent_translator_and_typesetter_disjoint_writes_rebase_into_per_worker_review() {
        let mut session = sample_session();
        let mut review = AiReview::new();
        let mut merger = SwarmMerger::new();
        let doc_id = DocumentId(1);
        let base_rev = session.revision();
        let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let line1 = lines[0];
        let line2 = lines[1];

        let typesetter_style_patch = SwarmPatch {
            worker_id: "swarm:ep04:ts-1".to_owned(),
            worker_label: "Typesetter (ts-1)".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([line1.0]),
                line_range: None,
                fields: LineFieldMask::STYLE.union(LineFieldMask::TAGS),
            }),
            document: doc_id,
            base_revision: base_rev,
            name: "Typeset line 1 tags and style".to_owned(),
            ops: vec![SwarmPatchOp::SetLineFields {
                line: line1,
                fields: LineFieldPatch {
                    style: Some(b"Sign".to_vec()),
                    tags: Some(b"{\\an8\\pos(640,120)\\blur1.2}".to_vec()),
                    ..LineFieldPatch::default()
                },
            }],
        };

        let translator_patch = SwarmPatch {
            worker_id: "swarm:ep04:tl-1".to_owned(),
            worker_label: "Translator (tl-1)".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([line1.0, line2.0]),
                line_range: None,
                fields: LineFieldMask::TEXT,
            }),
            document: doc_id,
            base_revision: base_rev,
            name: "Translate dialogue lines".to_owned(),
            ops: vec![
                SwarmPatchOp::SetLineFields {
                    line: line1,
                    fields: LineFieldPatch {
                        text: Some(b"Hello there".to_vec()),
                        ..LineFieldPatch::default()
                    },
                },
                SwarmPatchOp::SetLineFields {
                    line: line2,
                    fields: LineFieldPatch {
                        text: Some(b"Hold on".to_vec()),
                        ..LineFieldPatch::default()
                    },
                },
            ],
        };

        let mut new_sign = Line {
            style: b"Sign".as_slice().into(),
            text: b"{\\pos(200,150)}BAKERY".to_vec(),
            ..Line::default()
        };
        new_sign.start.value = DocumentTime::from_milliseconds(10_000).expect("10s");
        new_sign.end.value = DocumentTime::from_milliseconds(12_000).expect("12s");

        let sign_insert_patch = SwarmPatch {
            worker_id: "swarm:ep04:ts-2".to_owned(),
            worker_label: "Sign Typesetter (ts-2)".to_owned(),
            lease: SwarmScope::SignBlock(SignBlockScope {
                document: 1,
                blocks: BTreeSet::from(["sign-bakery".to_owned()]),
                allowed_styles: BTreeSet::from(["Sign".to_owned()]),
                time_range: Some((8_000, 15_000)),
                may_insert: true,
                may_edit_own_lines: true,
            }),
            document: doc_id,
            base_revision: base_rev,
            name: "Insert bakery sign".to_owned(),
            ops: vec![
                SwarmPatchOp::InsertLine {
                    after: Some(line2),
                    line: new_sign,
                },
                SwarmPatchOp::SetHssBlock {
                    block_id: "sign-bakery".to_owned(),
                    source: "sign sign-bakery { style = Sign }".to_owned(),
                },
            ],
        };

        let out_ts1 = merger
            .apply_patch(&mut session, &mut review, &typesetter_style_patch, &[])
            .expect("ts-1 applies");
        assert!(!out_ts1.rebased);

        let out_tl1 = merger
            .apply_patch(&mut session, &mut review, &translator_patch, &[])
            .expect("tl-1 rebases cleanly over ts-1");
        assert!(out_tl1.rebased);

        let out_ts2 = merger
            .apply_patch(&mut session, &mut review, &sign_insert_patch, &[])
            .expect("ts-2 inserts sign cleanly over both");
        assert!(out_ts2.rebased);
        assert_eq!(out_ts2.inserted_lines.len(), 1);

        let final_line1 = session.document().line(line1).expect("line1");
        assert_eq!(final_line1.style.as_slice(), b"Sign");
        assert_eq!(
            final_line1.text,
            b"{\\an8\\pos(640,120)\\blur1.2}Hello there"
        );
        let final_line2 = session.document().line(line2).expect("line2");
        assert_eq!(final_line2.text, b"Hold on");
        let inserted = session
            .document()
            .line(out_ts2.inserted_lines[0])
            .expect("inserted sign");
        assert_eq!(inserted.text, b"{\\pos(200,150)}BAKERY");
        assert_eq!(
            merger.hss_block(doc_id, "sign-bakery"),
            Some("sign sign-bakery { style = Sign }")
        );

        let changes = review.changes(doc_id);
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0].caller, "Typesetter (ts-1)");
        assert_eq!(changes[1].caller, "Translator (tl-1)");
        assert_eq!(changes[2].caller, "Sign Typesetter (ts-2)");

        assert!(
            review
                .undo(
                    doc_id,
                    &mut session,
                    ReviewTarget {
                        change: out_ts2.review_change_id,
                        ..ReviewTarget::default()
                    },
                    false,
                )
                .expect("undo ts-2")
        );
        assert!(session.document().line(out_ts2.inserted_lines[0]).is_none());
        assert_eq!(
            session.document().line(line1).expect("line1 kept").text,
            b"{\\an8\\pos(640,120)\\blur1.2}Hello there"
        );
    }

    #[test]
    fn overlapping_line_field_and_hss_block_writes_return_structured_merge_conflict() {
        let mut session = sample_session();
        let mut review = AiReview::new();
        let mut merger = SwarmMerger::new();
        let doc_id = DocumentId(1);
        let base_rev = session.revision();
        let line1 = session.document().lines().next().expect("line1").id;

        let worker_a = SwarmPatch {
            worker_id: "tl-a".to_owned(),
            worker_label: "Translator A".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([line1.0]),
                line_range: None,
                fields: LineFieldMask::TEXT,
            }),
            document: doc_id,
            base_revision: base_rev,
            name: "Worker A text".to_owned(),
            ops: vec![SwarmPatchOp::SetLineFields {
                line: line1,
                fields: LineFieldPatch {
                    text: Some(b"Good morning".to_vec()),
                    ..LineFieldPatch::default()
                },
            }],
        };

        let worker_b = SwarmPatch {
            worker_id: "tl-b".to_owned(),
            worker_label: "Translator B".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([line1.0]),
                line_range: None,
                fields: LineFieldMask::TEXT,
            }),
            document: doc_id,
            base_revision: base_rev,
            name: "Worker B text".to_owned(),
            ops: vec![SwarmPatchOp::SetLineFields {
                line: line1,
                fields: LineFieldPatch {
                    text: Some(b"Hey there".to_vec()),
                    ..LineFieldPatch::default()
                },
            }],
        };

        let rev_after_a = merger
            .apply_patch(&mut session, &mut review, &worker_a, &[])
            .expect("worker A succeeds")
            .revision;

        let conflict = merger
            .apply_patch(&mut session, &mut review, &worker_b, &[])
            .expect_err("overlapping write must conflict");
        assert_eq!(conflict.code, "merge_conflict");
        assert_eq!(conflict.base_revision, base_rev);
        assert_eq!(conflict.current_revision, rev_after_a);
        assert_eq!(conflict.conflicts.len(), 1);
        assert_eq!(
            conflict.conflicts[0].target,
            ConflictTarget::LineField {
                line: line1.0,
                field: LineField::Text,
            }
        );
        assert_eq!(conflict.conflicts[0].conflicting_worker, "tl-a");
        assert_eq!(conflict.conflicts[0].conflicting_revision, rev_after_a);
        assert_eq!(
            session.document().line(line1).expect("line1").text,
            b"{\\an8}Good morning",
            "worker A's edit must not be clobbered"
        );

        let block_a = SwarmPatch {
            worker_id: "ts-a".to_owned(),
            worker_label: "TS A".to_owned(),
            lease: SwarmScope::SignBlock(SignBlockScope {
                document: 1,
                blocks: BTreeSet::from(["sign-1".to_owned()]),
                allowed_styles: BTreeSet::new(),
                time_range: None,
                may_insert: true,
                may_edit_own_lines: true,
            }),
            document: doc_id,
            base_revision: rev_after_a,
            name: "Block A".to_owned(),
            ops: vec![SwarmPatchOp::SetHssBlock {
                block_id: "sign-1".to_owned(),
                source: "sign-a".to_owned(),
            }],
        };
        let block_b = SwarmPatch {
            worker_id: "ts-b".to_owned(),
            worker_label: "TS B".to_owned(),
            lease: SwarmScope::SignBlock(SignBlockScope {
                document: 1,
                blocks: BTreeSet::from(["sign-1".to_owned()]),
                allowed_styles: BTreeSet::new(),
                time_range: None,
                may_insert: true,
                may_edit_own_lines: true,
            }),
            document: doc_id,
            base_revision: rev_after_a,
            name: "Block B".to_owned(),
            ops: vec![SwarmPatchOp::SetHssBlock {
                block_id: "sign-1".to_owned(),
                source: "sign-b".to_owned(),
            }],
        };
        merger
            .apply_patch(&mut session, &mut review, &block_a, &[])
            .expect("block A commits");
        let block_conflict = merger
            .apply_patch(&mut session, &mut review, &block_b, &[])
            .expect_err("colliding HSS block must conflict");
        assert_eq!(block_conflict.code, "merge_conflict");
        assert_eq!(
            block_conflict.conflicts[0].target,
            ConflictTarget::HssBlock {
                block_id: "sign-1".to_owned()
            }
        );
        assert_eq!(merger.hss_block(doc_id, "sign-1"), Some("sign-a"));
    }

    #[test]
    fn honya_files_scope_enforces_ai_exclude_and_symlink_confinement() {
        let root = std::env::temp_dir().join(format!("hikari-honya-scope-{}", std::process::id()));
        let project = root.join("project");
        let outside = root.join("outside");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::create_dir_all(&outside).expect("outside dir");
        std::fs::write(outside.join("secret.md"), "secret").expect("secret");

        let scope = HonyaFilesScope {
            project_dir: project.to_string_lossy().into_owned(),
            allowed_paths: BTreeSet::from([
                "GLOSSARY.md".to_owned(),
                ".env.local".to_owned(),
                "escape.md".to_owned(),
                "dangling.md".to_owned(),
            ]),
        };

        assert!(scope.validate_write_path("GLOSSARY.md", &[]).is_ok());
        assert!(
            scope
                .validate_write_path("../outside/secret.md", &[])
                .is_err()
        );
        assert!(scope.validate_write_path(".env.local", &[]).is_err());
        assert!(
            scope
                .validate_write_path("GLOSSARY.md", &["*.md".to_owned()])
                .is_err()
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.md"), project.join("escape.md"))
                .expect("symlink");
            assert!(scope.validate_write_path("escape.md", &[]).is_err());

            std::os::unix::fs::symlink(
                outside.join("does_not_exist_yet.md"),
                project.join("dangling.md"),
            )
            .expect("dangling symlink");
            assert!(scope.validate_write_path("dangling.md", &[]).is_err());
        }

        let loaded = load_ass(DEFAULT_ASS_SCRIPT);
        let mut session = DocumentSession::new(SubtitleDocument::new(loaded.document), false);
        let mut review = AiReview::new();
        let mut merger = SwarmMerger::new();
        let patch = SwarmPatch {
            worker_id: "bible-1".to_owned(),
            worker_label: "Glossary Bible".to_owned(),
            lease: SwarmScope::HonyaFiles(scope),
            document: DocumentId(1),
            base_revision: session.revision(),
            name: "Update glossary".to_owned(),
            ops: vec![SwarmPatchOp::WriteHonyaFile {
                relative_path: "GLOSSARY.md".to_owned(),
                content: b"| Term | Target |\n".to_vec(),
            }],
        };
        let res = merger
            .apply_patch(&mut session, &mut review, &patch, &[])
            .expect("honya glossary staged");
        assert_eq!(res.staged_file_ids.len(), 1);
        assert_eq!(review.pending_files().len(), 1);
        assert_eq!(review.pending_files()[0].caller, "Glossary Bible");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn merger_detects_missing_lines_direct_edits_pre_base_review_and_preserves_tags_on_combined_lease()
     {
        let mut session = sample_session();
        let mut review = AiReview::new();
        let mut merger = SwarmMerger::new();
        let doc_id = DocumentId(1);
        let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let line1 = lines[0];
        let line2 = lines[1];

        let before_pre = session.document().clone();
        let prev_pre = session.content_id();
        let cmd_pre = Command::new(
            b"Pre-base review edit".to_vec(),
            session.revision(),
            BTreeSet::new(),
            false,
            |doc: &mut SubtitleDocument| {
                let mut l = (**doc.line(line1).expect("l1")).clone();
                l.text = b"{\\an8}Pre-base".to_vec();
                doc.replace_line(SharedLine::new(l))
            },
        );
        session.run_keeping_marks(cmd_pre).expect("pre-base edit");
        review.record(
            doc_id,
            "external",
            "External",
            "Pre-base",
            &before_pre,
            prev_pre,
            &session,
        );
        let rev_after_pre = session.revision();
        merger.observe_revision(doc_id, &session, &review);

        let cmd_direct = Command::new(
            b"Direct user edit on line2".to_vec(),
            session.revision(),
            BTreeSet::new(),
            false,
            |doc: &mut SubtitleDocument| {
                let mut l = (**doc.line(line2).expect("l2")).clone();
                l.text = b"User edited line2".to_vec();
                doc.replace_line(SharedLine::new(l))
            },
        );
        session
            .run_keeping_marks(cmd_direct)
            .expect("direct user edit");

        let combined_lease_patch = SwarmPatch {
            worker_id: "tl-combo".to_owned(),
            worker_label: "TL Combo".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([line1.0, line2.0]),
                line_range: None,
                fields: LineFieldMask::TEXT.union(LineFieldMask::TAGS),
            }),
            document: doc_id,
            base_revision: rev_after_pre,
            name: "Rebase over pre-base review and disjoint direct edit".to_owned(),
            ops: vec![SwarmPatchOp::SetLineFields {
                line: line1,
                fields: LineFieldPatch {
                    text: Some(b"New dialogue".to_vec()),
                    ..LineFieldPatch::default()
                },
            }],
        };
        let out = merger
            .apply_patch(&mut session, &mut review, &combined_lease_patch, &[])
            .expect("no false conflict from pre-base review or disjoint direct edit");
        assert!(out.rebased);
        assert_eq!(
            session.document().line(line1).expect("line1").text,
            b"{\\an8}New dialogue",
            "TEXT|TAGS lease patching text-only must preserve existing leading tags"
        );

        let overlapping_direct = SwarmPatch {
            worker_id: "tl-direct-clash".to_owned(),
            worker_label: "TL Clash".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([line2.0]),
                line_range: None,
                fields: LineFieldMask::TEXT,
            }),
            document: doc_id,
            base_revision: rev_after_pre,
            name: "Collide with direct user edit".to_owned(),
            ops: vec![SwarmPatchOp::SetLineFields {
                line: line2,
                fields: LineFieldPatch {
                    text: Some(b"Stale overwrite".to_vec()),
                    ..LineFieldPatch::default()
                },
            }],
        };
        let direct_err = merger
            .apply_patch(&mut session, &mut review, &overlapping_direct, &[])
            .expect_err("direct non-review edit on line2 must conflict");
        assert_eq!(direct_err.code, "merge_conflict");
        assert_eq!(direct_err.conflicts[0].conflicting_worker, "direct_edit");

        let ghost_id = LineId(99_999);
        let missing_edit = SwarmPatch {
            worker_id: "tl-missing".to_owned(),
            worker_label: "TL Missing".to_owned(),
            lease: SwarmScope::LineField(LineFieldScope {
                document: 1,
                lines: BTreeSet::from([ghost_id.0]),
                line_range: None,
                fields: LineFieldMask::TEXT,
            }),
            document: doc_id,
            base_revision: session.revision(),
            name: "Edit missing line".to_owned(),
            ops: vec![SwarmPatchOp::SetLineFields {
                line: ghost_id,
                fields: LineFieldPatch {
                    text: Some(b"Ghost".to_vec()),
                    ..LineFieldPatch::default()
                },
            }],
        };
        let missing_err = merger
            .apply_patch(&mut session, &mut review, &missing_edit, &[])
            .expect_err("missing line must return LineExistence conflict");
        assert_eq!(
            missing_err.conflicts[0].target,
            ConflictTarget::LineExistence { line: ghost_id.0 }
        );

        let insert_after_missing = SwarmPatch {
            worker_id: "ts-ghost".to_owned(),
            worker_label: "TS Ghost".to_owned(),
            lease: SwarmScope::SignBlock(SignBlockScope {
                document: 1,
                blocks: BTreeSet::new(),
                allowed_styles: BTreeSet::from(["Sign".to_owned()]),
                time_range: None,
                may_insert: true,
                may_edit_own_lines: true,
            }),
            document: doc_id,
            base_revision: session.revision(),
            name: "Insert after deleted line".to_owned(),
            ops: vec![SwarmPatchOp::InsertLine {
                after: Some(ghost_id),
                line: Line {
                    style: b"Sign".as_slice().into(),
                    text: b"SIGN".to_vec(),
                    ..Line::default()
                },
            }],
        };
        let insert_err = merger
            .apply_patch(&mut session, &mut review, &insert_after_missing, &[])
            .expect_err("InsertLine after missing anchor must conflict");
        assert_eq!(
            insert_err.conflicts[0].target,
            ConflictTarget::LineExistence { line: ghost_id.0 }
        );

        let cross_doc_delete = SwarmPatch {
            worker_id: "ts-ghost".to_owned(),
            worker_label: "TS Ghost".to_owned(),
            lease: SwarmScope::SignBlock(SignBlockScope {
                document: 1,
                blocks: BTreeSet::new(),
                allowed_styles: BTreeSet::new(),
                time_range: None,
                may_insert: true,
                may_edit_own_lines: true,
            }),
            document: DocumentId(2),
            base_revision: 0,
            name: "Cross-doc delete".to_owned(),
            ops: vec![SwarmPatchOp::DeleteLine { line: line1 }],
        };
        let cross_err = merger
            .apply_patch(&mut session, &mut review, &cross_doc_delete, &[])
            .expect_err("DeleteLine on wrong document must fail scope check");
        assert_eq!(cross_err.code, "scope_violation");

        let sign_lease = SwarmScope::SignBlock(SignBlockScope {
            document: 1,
            blocks: BTreeSet::from(["sign-own".to_owned()]),
            allowed_styles: BTreeSet::from(["Sign".to_owned()]),
            time_range: Some((10_000, 20_000)),
            may_insert: true,
            may_edit_own_lines: true,
        });
        let mut owned_sign = Line {
            style: b"Sign".as_slice().into(),
            text: b"OWN".to_vec(),
            ..Line::default()
        };
        owned_sign.start.value = DocumentTime::from_milliseconds(11_000).expect("11s");
        owned_sign.end.value = DocumentTime::from_milliseconds(15_000).expect("15s");
        let rev = session.revision();
        let inserted = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "ts-own".to_owned(),
                    worker_label: "TS Own".to_owned(),
                    lease: sign_lease.clone(),
                    document: doc_id,
                    base_revision: rev,
                    name: "Insert owned sign".to_owned(),
                    ops: vec![SwarmPatchOp::InsertLine {
                        after: Some(line1),
                        line: owned_sign,
                    }],
                },
                &[],
            )
            .expect("insert owned sign");
        let owned_id = inserted.inserted_lines[0];

        let rev = session.revision();
        let bad_style = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "ts-own".to_owned(),
                    worker_label: "TS Own".to_owned(),
                    lease: sign_lease.clone(),
                    document: doc_id,
                    base_revision: rev,
                    name: "Escalate style".to_owned(),
                    ops: vec![SwarmPatchOp::SetLineFields {
                        line: owned_id,
                        fields: LineFieldPatch {
                            style: Some(b"Default".to_vec()),
                            ..LineFieldPatch::default()
                        },
                    }],
                },
                &[],
            )
            .expect_err("owned line cannot switch to disallowed style");
        assert_eq!(bad_style.code, "scope_violation");

        let rev = session.revision();
        let bad_time = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "ts-own".to_owned(),
                    worker_label: "TS Own".to_owned(),
                    lease: sign_lease.clone(),
                    document: doc_id,
                    base_revision: rev,
                    name: "Escalate time".to_owned(),
                    ops: vec![SwarmPatchOp::SetLineFields {
                        line: owned_id,
                        fields: LineFieldPatch {
                            end: Some(DocumentTime::from_milliseconds(25_000).expect("25s")),
                            ..LineFieldPatch::default()
                        },
                    }],
                },
                &[],
            )
            .expect_err("owned line cannot move outside time_range");
        assert_eq!(bad_time.code, "scope_violation");

        let invalid_draft = hikari_document::DraftChange {
            start: Some(DocumentTime::from_milliseconds(19_000).expect("19s")),
            end: Some(DocumentTime::from_milliseconds(12_000).expect("12s")),
            ..hikari_document::DraftChange::default()
        };
        assert!(session.edit_draft(owned_id, &invalid_draft));
        let rev = session.revision();
        let draft_err = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "ts-own".to_owned(),
                    worker_label: "TS Own".to_owned(),
                    lease: sign_lease,
                    document: doc_id,
                    base_revision: rev,
                    name: "Touch line with invalid draft".to_owned(),
                    ops: vec![SwarmPatchOp::SetLineFields {
                        line: owned_id,
                        fields: LineFieldPatch {
                            text: Some(b"Updated".to_vec()),
                            ..LineFieldPatch::default()
                        },
                    }],
                },
                &[],
            )
            .expect_err("populated Command::touches must enforce active-draft guard");
        assert_eq!(draft_err.code, "merge_conflict");
        assert!(draft_err.message.contains("InvalidDraft"));
    }
}

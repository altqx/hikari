use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Render, SharedString, Subscription, Window, div, prelude::*, px,
    size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::{
    Command, DocumentId, DocumentSession, LineId, Selection, SharedLine, SubtitleDocument,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_line_measures::{MeasureOptions, legacy_cps, measure_line};
use hikari_node_effects::{bypass_passes, bypassed_nodes, graph_name_of, parse_graph};
use hikari_seams::{
    EditorField, ProblemMarker, ProblemSeverity as SeamProblemSeverity, TextOffsetSpace,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::qt_controls::{button as qt_button, icon as qt_icon, tool_button};
use hikari_shell::{
    CommandAvailability, DocumentSessionEntity, EditorFocusEntity, I18nEntity, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, ProblemsEntity, ProblemsHandle,
    SettingsChanged, SettingsEntity, SettingsHandle, WorkspaceEntity, WorkspaceHandle,
    active_theme, colour_to_rgba,
};
use hikari_subtitle::{Line, SubtitleFormat};
use hikari_theme::{Colour, Roles, ThemeMetrics};
use hikari_tools::problems::{
    HeldProblem, MOST_PROBLEMS_PER_DOCUMENT, Problem, ProblemField, ProblemFix, ProblemSeverity,
    Problems, QC_SOURCE, problem_field_text,
};
use hikari_tools::qc_notes::{
    QcNote, document_qc_notes, normalised_qc_note, parse_qc_note_text, qc_note_line,
    qc_note_time_text, set_document_qc_notes,
};
use hikari_tools::reading_limits::{ReadingLimits, reading_limits};
use serde_json::json;

pub const PROBLEMS_PANEL_NAME: &str = "QcNotes";
pub const QC_NOTES_COMMAND_ID: &str = "GLOBAL_QC_NOTES";
pub const ADD_QC_NOTE_COMMAND_ID: &str = "GLOBAL_ADD_QC_NOTE";
pub const READING_SOURCE: &str = "reading";
pub const EFFECTS_SOURCE: &str = "effects";
pub const QC_UNSUPPORTED_REASON: &str =
    "Only ASS and SSA files can keep QC notes. Save this file as ASS to add notes.";

/// qt-final's `QcNotesController::editable`: the editing document is ASS and is not the
/// protected reference, so a note can be written into it.
pub fn add_qc_note_availability(cx: &App) -> CommandAvailability {
    let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
        return CommandAvailability::Disabled(Some("no-open-document"));
    };
    let ws = ws.0.read(cx);
    let Some(entity) = ws.active_document().and_then(|id| ws.session_entity(id)) else {
        return CommandAvailability::Disabled(Some("no-open-document"));
    };
    let session = entity.read(cx);
    if session.document().parts().format != SubtitleFormat::Ass {
        CommandAvailability::Disabled(Some("qc-notes-only-ass-and-ssa-files"))
    } else if session.session().is_protected() {
        CommandAvailability::Disabled(Some("protected-reference"))
    } else {
        CommandAvailability::Enabled
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingProblemsSettings {
    pub shown: bool,
    pub profile: ReadingLimits,
    pub all_chars_for_cps: bool,
    pub all_chars_for_wraps: bool,
}

impl Default for ReadingProblemsSettings {
    fn default() -> Self {
        Self {
            shown: true,
            profile: ReadingLimits::default(),
            all_chars_for_cps: false,
            all_chars_for_wraps: false,
        }
    }
}

impl ReadingProblemsSettings {
    pub fn from_settings(settings: &SettingsEntity) -> Self {
        Self {
            shown: settings.boolean(ids::PROBLEMS_READING, WindowId(0)),
            profile: ReadingLimits {
                cps_warning: settings
                    .integer(ids::GRID_CPS_WARNING, WindowId(0))
                    .clamp(1, 1000) as i32,
                cps_error: settings
                    .integer(ids::GRID_CPS_ERROR, WindowId(0))
                    .clamp(1, 1000) as i32,
                line_length: settings
                    .integer(ids::GRID_LINE_LENGTH, WindowId(0))
                    .clamp(1, 1000) as i32,
                max_lines: settings
                    .integer(ids::GRID_MAX_LINES, WindowId(0))
                    .clamp(1, 1000) as i32,
            },
            all_chars_for_cps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS, WindowId(0)),
            all_chars_for_wraps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS, WindowId(0)),
        }
    }
}

fn affects_reading_problems(event: &SettingsChanged) -> bool {
    event.full_reload
        || event.changed_ids.iter().any(|id| {
            matches!(
                *id,
                ids::PROBLEMS_READING
                    | ids::GRID_CPS_WARNING
                    | ids::GRID_CPS_ERROR
                    | ids::GRID_LINE_LENGTH
                    | ids::GRID_MAX_LINES
                    | ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS
                    | ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS
            )
        })
}

fn line_problem(line: &Line, severity: ProblemSeverity, code: &str, message: String) -> Problem {
    Problem {
        line: line.id,
        field: ProblemField::Text,
        from: None,
        to: None,
        severity,
        message,
        code: code.to_owned(),
        fixes: Vec::new(),
        against: line.text.clone(),
    }
}

/// Computes reading-limit diagnostics (CPS, line length, line count) for every non-comment line.
pub fn compute_reading_problems(
    document: &SubtitleDocument,
    limits: ReadingLimits,
    measure: MeasureOptions,
) -> Vec<Problem> {
    crate::with_bundled_i18n(|rt| compute_reading_problems_with(document, limits, measure, rt))
}

/// Computes reading-limit diagnostics localized with `i18n`.
pub fn compute_reading_problems_with(
    document: &SubtitleDocument,
    limits: ReadingLimits,
    mut measure: MeasureOptions,
    i18n: &I18n,
) -> Vec<Problem> {
    measure.line_length = limits.line_length.max(1) as usize;
    measure.max_lines = limits.max_lines.max(1) as usize;
    let mut out = Vec::new();
    for line in document.lines() {
        if line.comment {
            continue;
        }
        let text = String::from_utf8_lossy(&line.text);
        let measured = measure_line(&text, document.parts().format, measure);
        let start_ms = line.start.value.microseconds() / 1000;
        let end_ms = line.end.value.microseconds() / 1000;
        if document.parts().format != SubtitleFormat::TmPlayer && end_ms > start_ms {
            let cps = legacy_cps(measured.chars, start_ms, end_ms);
            let is_error = cps >= limits.cps_error;
            if is_error || cps >= limits.cps_warning {
                let limit = if is_error {
                    limits.cps_error
                } else {
                    limits.cps_warning
                };
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(i64::from(cps)));
                args.set("arg2", FluentValue::from(i64::from(limit)));
                out.push(line_problem(
                    line,
                    if is_error {
                        ProblemSeverity::Error
                    } else {
                        ProblemSeverity::Warning
                    },
                    "cps",
                    i18n.format("qc-notes-reads-at-cps-the-limit", &args),
                ));
            }
        }
        for (idx, &length) in measured.wrap_counts.iter().enumerate() {
            if length as i32 > limits.line_length {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from((idx + 1) as i64));
                args.set("arg2", FluentValue::from(length as i64));
                args.set("arg3", FluentValue::from(i64::from(limits.line_length)));
                out.push(line_problem(
                    line,
                    ProblemSeverity::Warning,
                    "line-length",
                    i18n.format("qc-notes-line-has-characters-the-limit", &args),
                ));
            }
        }
        if measured.wrap_counts.len() as i32 > limits.max_lines {
            let mut args = FluentArgs::new();
            args.set(
                "count",
                FluentValue::from(measured.wrap_counts.len() as i64),
            );
            args.set("arg1", FluentValue::from(i64::from(limits.max_lines)));
            out.push(line_problem(
                line,
                ProblemSeverity::Warning,
                "lines",
                i18n.format("qc-notes-line-s-the-limit-is", &args),
            ));
        }
    }
    if out.len() > MOST_PROBLEMS_PER_DOCUMENT {
        out.truncate(MOST_PROBLEMS_PER_DOCUMENT);
    }
    out
}

#[derive(Default)]
struct ReadingSeen {
    revision: Option<u64>,
    problems: Vec<Problem>,
}

/// Incremental reading-limit problems source synced into [`Problems`].
#[derive(Default)]
pub struct ReadingProblemsSource {
    settings: ReadingProblemsSettings,
    seen: BTreeMap<u64, ReadingSeen>,
}

impl ReadingProblemsSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_settings(&mut self, settings: ReadingProblemsSettings, problems: &mut Problems) {
        if self.settings == settings {
            return;
        }
        self.settings = settings;
        for entry in self.seen.values_mut() {
            entry.revision = None;
        }
        if !self.settings.shown {
            problems.clear(READING_SOURCE, None, None);
            self.seen.clear();
        }
    }

    pub fn invalidate_cache(&mut self) {
        for entry in self.seen.values_mut() {
            entry.revision = None;
        }
    }

    pub fn sync(&mut self, open: &[(DocumentId, &DocumentSession)], problems: &mut Problems) {
        crate::with_bundled_i18n(|rt| self.sync_with(open, problems, rt));
    }

    pub fn sync_with(
        &mut self,
        open: &[(DocumentId, &DocumentSession)],
        problems: &mut Problems,
        i18n: &I18n,
    ) {
        self.seen
            .retain(|id, _| open.iter().any(|(doc_id, _)| doc_id.0 == *id));
        if !self.settings.shown {
            return;
        }
        let source_name = i18n.get("qc-notes-reading");
        for &(doc_id, session) in open {
            let entry = self.seen.entry(doc_id.0).or_default();
            if entry.revision == Some(session.revision()) {
                continue;
            }
            entry.revision = Some(session.revision());
            let doc = session.document();
            let computed = compute_reading_problems_with(
                doc,
                reading_limits(doc, self.settings.profile),
                MeasureOptions {
                    all_chars_for_cps: self.settings.all_chars_for_cps,
                    all_chars_for_wraps: self.settings.all_chars_for_wraps,
                    ..MeasureOptions::default()
                },
                i18n,
            );
            if computed == entry.problems {
                continue;
            }
            entry.problems = computed.clone();
            problems.set(
                "hikari",
                READING_SOURCE,
                &source_name,
                doc_id.0,
                "default",
                computed,
            );
        }
    }
}

fn find_json_id_utf16_range(text: &str, path: &str) -> Option<(usize, usize)> {
    let mut search_from = 0usize;
    let mut found_byte_range = None;
    for segment in path.split('/') {
        let needle = format!("\"{segment}\"");
        let mut cursor = search_from;
        let mut matched = None;
        while let Some(pos) = text[cursor..].find("\"id\"") {
            let abs = cursor + pos + 4;
            let rest = &text[abs..];
            let trimmed_colon = rest.trim_start();
            let Some(after_colon) = trimmed_colon.strip_prefix(':') else {
                cursor = abs;
                continue;
            };
            let trimmed_val = after_colon.trim_start();
            if trimmed_val.starts_with(&needle) {
                let val_offset = text.len() - trimmed_val.len();
                let start = val_offset + 1;
                let end = start + segment.len();
                matched = Some((start, end));
                search_from = end + 1;
                break;
            }
            cursor = abs;
        }
        found_byte_range = Some(matched?);
    }
    let (byte_start, byte_end) = found_byte_range?;
    let utf16_start = text[..byte_start].encode_utf16().count();
    let utf16_end = text[..byte_end].encode_utf16().count();
    Some((utf16_start, utf16_end))
}

/// Computes `Info` diagnostics for every bypassed node in a `"graph ..."` comment line.
pub fn compute_graph_line_problems(line: &Line) -> Vec<Problem> {
    crate::with_bundled_i18n(|rt| compute_graph_line_problems_with(line, rt))
}

/// Computes bypassed-node diagnostics localized with `i18n`.
pub fn compute_graph_line_problems_with(line: &Line, i18n: &I18n) -> Vec<Problem> {
    if graph_name_of(line).is_none() {
        return Vec::new();
    }
    let Ok(text) = std::str::from_utf8(&line.text) else {
        return Vec::new();
    };
    let Ok(graph) = parse_graph(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for node in bypassed_nodes(&graph) {
        let mut inputs: Vec<String> = Vec::new();
        for pass in bypass_passes(&node) {
            if let Some(input) = pass.input
                && !inputs.contains(&input)
            {
                inputs.push(input);
            }
        }
        let message = if inputs.is_empty() {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(node.id.as_str()));
            i18n.format("node-effects-bypassed-passes-nothing-through", &args)
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(node.id.as_str()));
            args.set("arg2", FluentValue::from(inputs.join(", ")));
            i18n.format("node-effects-bypassed-passes-through", &args)
        };
        let range = find_json_id_utf16_range(text, &node.id);
        out.push(Problem {
            line: line.id,
            field: ProblemField::Text,
            from: range.map(|r| r.0),
            to: range.map(|r| r.1),
            severity: ProblemSeverity::Info,
            message,
            code: "bypassed".to_owned(),
            fixes: Vec::new(),
            against: line.text.clone(),
        });
    }
    out
}

#[derive(Default)]
struct EffectsLineCache {
    text: Vec<u8>,
    problems: Vec<Problem>,
}

#[derive(Default)]
struct EffectsSeen {
    revision: Option<u64>,
    lines: BTreeMap<u64, EffectsLineCache>,
    problems: Vec<Problem>,
}

/// Incremental node-effects bypassed-node diagnostic source synced into [`Problems`].
#[derive(Default)]
pub struct EffectsProblemsSource {
    seen: BTreeMap<u64, EffectsSeen>,
}

impl EffectsProblemsSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate_cache(&mut self) {
        for entry in self.seen.values_mut() {
            entry.revision = None;
            entry.lines.clear();
        }
    }

    pub fn sync(&mut self, open: &[(DocumentId, &DocumentSession)], problems: &mut Problems) {
        crate::with_bundled_i18n(|rt| self.sync_with(open, problems, rt));
    }

    pub fn sync_with(
        &mut self,
        open: &[(DocumentId, &DocumentSession)],
        problems: &mut Problems,
        i18n: &I18n,
    ) {
        self.seen
            .retain(|id, _| open.iter().any(|(doc_id, _)| doc_id.0 == *id));
        let source_name = i18n.get("node-effects-node-effects");
        for &(doc_id, session) in open {
            let entry = self.seen.entry(doc_id.0).or_default();
            if entry.revision == Some(session.revision()) {
                continue;
            }
            entry.revision = Some(session.revision());
            let mut next_lines = BTreeMap::new();
            let mut all = Vec::new();
            for line in session.document().lines() {
                if graph_name_of(line).is_none() {
                    continue;
                }
                let cached = match entry.lines.remove(&line.id.0) {
                    Some(prev) if prev.text == line.text => prev,
                    _ => EffectsLineCache {
                        text: line.text.clone(),
                        problems: compute_graph_line_problems_with(line, i18n),
                    },
                };
                all.extend(cached.problems.iter().cloned());
                next_lines.insert(line.id.0, cached);
            }
            entry.lines = next_lines;
            if all.len() > MOST_PROBLEMS_PER_DOCUMENT {
                all.truncate(MOST_PROBLEMS_PER_DOCUMENT);
            }
            if all == entry.problems {
                continue;
            }
            entry.problems = all.clone();
            problems.set(
                "hikari",
                EFFECTS_SOURCE,
                &source_name,
                doc_id.0,
                "default",
                all,
            );
        }
    }
}

fn utf16_range_to_byte_range(
    text: &[u8],
    from: usize,
    to: usize,
) -> Option<std::ops::Range<usize>> {
    let s = std::str::from_utf8(text).ok()?;
    let mut u16_pos = 0usize;
    let mut byte_start = None;
    let mut byte_end = None;
    for (byte_idx, ch) in s.char_indices() {
        if u16_pos == from && byte_start.is_none() {
            byte_start = Some(byte_idx);
        }
        if u16_pos == to && byte_end.is_none() {
            byte_end = Some(byte_idx);
        }
        u16_pos += ch.len_utf16();
    }
    if u16_pos == from && byte_start.is_none() {
        byte_start = Some(s.len());
    }
    if u16_pos == to && byte_end.is_none() {
        byte_end = Some(s.len());
    }
    let start = byte_start?;
    let end = byte_end?;
    (end > start).then_some(start..end)
}

/// Projects non-reading problems for `document_id` into `ProblemsEntity` (grid row marks).
pub fn project_problems_to_entity(
    problems: &Problems,
    document_id: DocumentId,
    doc: &SubtitleDocument,
    rev: u64,
    entity: &Entity<ProblemsEntity>,
    cx: &mut App,
) {
    let mut markers: Vec<ProblemMarker> = Vec::new();
    problems.for_each(document_id.0, |held, _| {
        if held.source == READING_SOURCE || held.source == QC_SOURCE {
            return;
        }
        let p = &held.problem;
        let Some(line) = doc.line(p.line) else {
            return;
        };
        let field_bytes = problem_field_text(line, p.field);
        if !p.against.is_empty() && field_bytes != p.against.as_slice() {
            return;
        }
        let byte_range = match (p.from, p.to) {
            (Some(from), Some(to)) if to > from => utf16_range_to_byte_range(field_bytes, from, to),
            _ => None,
        };
        markers.push(ProblemMarker {
            line: p.line,
            field: p.field.into(),
            byte_range,
            severity: p.severity.into(),
            code: Cow::Owned(p.code.clone()),
            message_ftl: Cow::Borrowed(""),
            fallback_text: p.message.clone(),
            fixes: Vec::new(),
        });
    });

    entity.update(cx, |store, cx| {
        store.replace_source("problems", markers, rev, cx);
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquiggleStrokeStyle {
    Solid = 1,
    Dotted = 2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SquiggleMark {
    pub problem_id: String,
    pub from_utf16: usize,
    pub to_utf16: usize,
    pub severity: ProblemSeverity,
    pub stroke_colour: Colour,
    pub stroke_style: SquiggleStrokeStyle,
    pub message: String,
    pub source_name: String,
}

impl SquiggleMark {
    pub fn hover_tooltip(&self) -> String {
        format!("{} · {}", self.message, self.source_name)
    }

    pub const fn severity_id(&self) -> &'static str {
        severity_id(self.severity)
    }
}

/// Projects raw UTF-16 offset into visible UTF-16 offset when ASS `{...}` override blocks are hidden.
pub fn project_utf16_for_hidden_tags(raw_text: &str, raw_utf16: usize) -> usize {
    let units: Vec<u16> = raw_text.encode_utf16().collect();
    let mut visible = 0usize;
    let mut in_block = false;
    for (idx, &u) in units.iter().enumerate() {
        if idx >= raw_utf16 {
            break;
        }
        if !in_block && u == b'{' as u16 {
            in_block = true;
        } else if in_block && u == b'}' as u16 {
            in_block = false;
        } else if !in_block {
            visible += 1;
        }
    }
    visible
}

/// Computes visible text with ASS `{...}` override blocks stripped (matching `showTags = false`).
pub fn strip_ass_tag_blocks(raw_text: &str) -> String {
    let mut out = String::with_capacity(raw_text.len());
    let mut in_block = false;
    for ch in raw_text.chars() {
        if !in_block && ch == '{' {
            in_block = true;
        } else if in_block && ch == '}' {
            in_block = false;
        } else if !in_block {
            out.push(ch);
        }
    }
    out
}

/// Computes line-editor squiggle marks for `line_id` and `current_text` (dropping stale problems
/// whose `against` text no longer matches).
pub fn line_editor_squiggles(
    problems: &Problems,
    document_id: DocumentId,
    line_id: LineId,
    field: ProblemField,
    current_text: &[u8],
    show_tags: bool,
    roles: &Roles,
) -> Vec<SquiggleMark> {
    let text_str = String::from_utf8_lossy(current_text);
    let mut out = Vec::new();
    problems.for_each(document_id.0, |held, source_name| {
        let p = &held.problem;
        if p.line != line_id || p.field != field {
            return;
        }
        if !p.against.is_empty() && p.against.as_slice() != current_text {
            return;
        }
        let (Some(raw_from), Some(raw_to)) = (p.from, p.to) else {
            return;
        };
        if raw_to <= raw_from {
            return;
        }
        let (from_utf16, to_utf16) = if show_tags {
            (raw_from, raw_to)
        } else {
            (
                project_utf16_for_hidden_tags(&text_str, raw_from),
                project_utf16_for_hidden_tags(&text_str, raw_to),
            )
        };
        if to_utf16 <= from_utf16 {
            return;
        }
        let (stroke_colour, stroke_style) = match p.severity {
            ProblemSeverity::Error => (roles.danger(), SquiggleStrokeStyle::Solid),
            ProblemSeverity::Warning => (roles.warning(), SquiggleStrokeStyle::Solid),
            ProblemSeverity::Info => (roles.accent(), SquiggleStrokeStyle::Solid),
            ProblemSeverity::Hint => (roles.muted(), SquiggleStrokeStyle::Dotted),
        };
        out.push(SquiggleMark {
            problem_id: held.id.clone(),
            from_utf16,
            to_utf16,
            severity: p.severity,
            stroke_colour,
            stroke_style,
            message: p.message.clone(),
            source_name: source_name.to_owned(),
        });
    });
    out
}

pub fn squiggle_at_utf16(marks: &[SquiggleMark], caret_utf16: usize) -> Option<&SquiggleMark> {
    marks
        .iter()
        .find(|m| caret_utf16 >= m.from_utf16 && caret_utf16 <= m.to_utf16)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaretQuickFix {
    pub problem_id: String,
    pub source_name: String,
    pub fix_index: usize,
    pub fix: ProblemFix,
}

/// Returns quick-fix actions for problems on `line_id` covering `caret_utf16`.
pub fn quick_fixes_at_caret(
    problems: &Problems,
    document_id: DocumentId,
    line_id: LineId,
    field: ProblemField,
    current_text: &[u8],
    caret_utf16: usize,
) -> Vec<CaretQuickFix> {
    let mut out = Vec::new();
    problems.for_each(document_id.0, |held, source_name| {
        let p = &held.problem;
        if p.line != line_id || p.field != field || p.fixes.is_empty() {
            return;
        }
        if !p.against.is_empty() && p.against.as_slice() != current_text {
            return;
        }
        let covers = match (p.from, p.to) {
            (Some(from), Some(to)) => caret_utf16 >= from && caret_utf16 <= to,
            _ => false,
        };
        if !covers {
            return;
        }
        for (idx, fix) in p.fixes.iter().enumerate() {
            out.push(CaretQuickFix {
                problem_id: held.id.clone(),
                source_name: source_name.to_owned(),
                fix_index: idx,
                fix: fix.clone(),
            });
        }
    });
    out
}

/// Applies one UTF-16 multi-edit [`ProblemFix`] in a single undo step named `"<source>: <fix.title>"`.
pub fn apply_problem_fix(
    session_entity: &Entity<DocumentSessionEntity>,
    problems: &mut Problems,
    document_id: DocumentId,
    problem_id: &str,
    fix_index: usize,
    cx: &mut App,
) -> bool {
    let Some(held) = problems.find(document_id.0, problem_id).cloned() else {
        return false;
    };
    let Some(fix) = held.problem.fixes.get(fix_index).cloned() else {
        return false;
    };
    let source_name = problems.name(&held.source).to_owned();
    let step_name = if source_name.is_empty() {
        fix.title.clone()
    } else {
        format!("{source_name}: {}", fix.title)
    };
    let line_id = held.problem.line;
    let field = held.problem.field;
    let against = held.problem.against.clone();

    let applied = session_entity.update(cx, |entity, cx| {
        entity.update_session(cx, |session| {
            let Some(line) = session.document().line(line_id) else {
                return false;
            };
            let current = problem_field_text(line, field);
            if !against.is_empty() && current != against.as_slice() {
                return false;
            }
            let Ok(text_str) = std::str::from_utf8(current) else {
                return false;
            };
            let mut units: Vec<u16> = text_str.encode_utf16().collect();
            let mut edits = fix.edits.clone();
            edits.sort_by(|a, b| b.from.cmp(&a.from).then_with(|| b.to.cmp(&a.to)));
            for edit in edits {
                if edit.from > edit.to || edit.to > units.len() {
                    return false;
                }
                let replacement: Vec<u16> = edit.insert.encode_utf16().collect();
                units.splice(edit.from..edit.to, replacement);
            }
            let new_text = String::from_utf16_lossy(&units).into_bytes();
            let mut updated = (**line).clone();
            match field {
                ProblemField::Text => updated.text = new_text,
                ProblemField::Translation => updated.translation = new_text,
            }
            let mut touches = BTreeSet::new();
            touches.insert(line_id);
            let rev = session.revision();
            session
                .run(Command::new(
                    step_name.into_bytes(),
                    rev,
                    touches,
                    false,
                    |doc| doc.replace_line(SharedLine::new(updated)),
                ))
                .is_ok()
        })
    });

    if applied {
        let doc = session_entity.read(cx).document().clone();
        problems.refresh(document_id.0, &doc);
    }
    applied
}

pub const fn severity_id(severity: ProblemSeverity) -> &'static str {
    match severity {
        ProblemSeverity::Error => "error",
        ProblemSeverity::Warning => "warning",
        ProblemSeverity::Info => "info",
        ProblemSeverity::Hint => "hint",
    }
}

pub fn severity_from_id(id: &str) -> Option<ProblemSeverity> {
    match id {
        "error" => Some(ProblemSeverity::Error),
        "warning" => Some(ProblemSeverity::Warning),
        "info" => Some(ProblemSeverity::Info),
        "hint" => Some(ProblemSeverity::Hint),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemEntryKind {
    Note,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemListEntry {
    pub key: String,
    pub id: String,
    pub kind: ProblemEntryKind,
    pub group: String,
    pub line_id: Option<LineId>,
    pub line_index: Option<usize>,
    pub severity: ProblemSeverity,
    pub source: String,
    pub source_name: String,
    pub message: String,
    pub text: String,
    pub section: String,
    pub time_text: String,
    pub fixes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCountChip {
    pub id: String,
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeverityCountChip {
    pub id: &'static str,
    pub count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QcAddEditorState {
    pub visible: bool,
    pub ms: i64,
    pub time_text: String,
    pub section: String,
    pub text: String,
    pub cancel_tooltip: String,
    pub save_tooltip: String,
    pub focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QcDeleteAllPrompt {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
}

fn format_ass_centiseconds(ms: i64) -> String {
    let cs = (ms.max(0) + 5) / 10;
    let h = cs / 360_000;
    let m = (cs / 6_000) % 60;
    let s = (cs / 100) % 60;
    let frac = cs % 100;
    format!("{h}:{m:02}:{s:02}.{frac:02}")
}

/// Unified L3 GPUI Problems & QC Notes panel backed by [`Problems`], [`ReadingProblemsSource`],
/// [`EffectsProblemsSource`], and [`ProblemsEntity`].
pub struct ProblemsPanelView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    problems_entity: Entity<ProblemsEntity>,
    editor_focus: Entity<EditorFocusEntity>,

    store: Problems,
    reading: ReadingProblemsSource,
    effects: EffectsProblemsSource,
    severity_filter: Option<ProblemSeverity>,
    source_filter: Option<String>,
    chosen_key: Option<String>,
    clipboard_text: String,
    add_editor: QcAddEditorState,
    delete_all_prompt: Option<QcDeleteAllPrompt>,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
}

impl EventEmitter<PanelEvent> for ProblemsPanelView {}

impl Focusable for ProblemsPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ProblemsPanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        problems_entity: Entity<ProblemsEntity>,
        editor_focus: Entity<EditorFocusEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut reading = ReadingProblemsSource::new();
        let mut store = Problems::new();
        let reading_settings = ReadingProblemsSettings::from_settings(settings.read(cx));
        reading.set_settings(reading_settings, &mut store);
        let _i18n_sub = cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
            this.reading.invalidate_cache();
            this.effects.invalidate_cache();
            this.sync_sources(cx);
        });
        let _settings_sub = cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
            if affects_reading_problems(event) {
                this.sync_sources(cx);
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            problems_entity,
            editor_focus,
            store,
            reading,
            effects: EffectsProblemsSource::new(),
            severity_filter: None,
            source_filter: None,
            chosen_key: None,
            clipboard_text: String::new(),
            add_editor: QcAddEditorState::default(),
            delete_all_prompt: None,
            _i18n_sub,
            _settings_sub,
        }
    }

    pub fn problems(&self) -> &Problems {
        &self.store
    }

    pub fn problems_mut(&mut self) -> &mut Problems {
        &mut self.store
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_problems(
        &mut self,
        owner: &str,
        source: &str,
        name: &str,
        document: DocumentId,
        set: &str,
        list: Vec<Problem>,
        cx: &mut Context<Self>,
    ) -> bool {
        let ok = self.store.set(owner, source, name, document.0, set, list);
        self.project_active(cx);
        cx.notify();
        ok
    }

    pub fn clear_problems(
        &mut self,
        source: &str,
        document: Option<DocumentId>,
        set: Option<&str>,
        cx: &mut Context<Self>,
    ) -> usize {
        let removed = self.store.clear(source, document.map(|d| d.0), set);
        self.project_active(cx);
        cx.notify();
        removed
    }

    pub fn sync_sources(&mut self, cx: &mut Context<Self>) {
        let reading_settings = ReadingProblemsSettings::from_settings(self.settings.read(cx));
        self.reading.set_settings(reading_settings, &mut self.store);

        let ws = self.workspace.read(cx);
        let open_ids: Vec<DocumentId> = ws.open_documents().to_vec();
        let sessions: Vec<(DocumentId, Entity<DocumentSessionEntity>)> = open_ids
            .into_iter()
            .filter_map(|id| ws.session_entity(id).map(|s| (id, s)))
            .collect();
        let refs: Vec<(DocumentId, &DocumentSession)> = sessions
            .iter()
            .map(|(id, ent)| (*id, ent.read(cx).session()))
            .collect();
        let i18n = self.i18n.read(cx).runtime();
        self.reading.sync_with(&refs, &mut self.store, i18n);
        self.effects.sync_with(&refs, &mut self.store, i18n);
        self.project_active(cx);
        cx.notify();
    }

    fn project_active(&self, cx: &mut App) {
        let ws = self.workspace.read(cx);
        let Some(doc_id) = ws.active_document() else {
            return;
        };
        let Some(session_entity) = ws.active_session_entity() else {
            return;
        };
        let (doc, rev) = {
            let sess = session_entity.read(cx).session();
            (sess.document().clone(), sess.revision())
        };
        project_problems_to_entity(&self.store, doc_id, &doc, rev, &self.problems_entity, cx);
    }

    pub fn active_document(&self, cx: &App) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
        let ws = self.workspace.read(cx);
        let id = ws.active_document()?;
        let ent = ws.session_entity(id)?;
        Some((id, ent))
    }

    pub fn problem_count(&self, cx: &App) -> usize {
        let Some((doc_id, _)) = self.active_document(cx) else {
            return 0;
        };
        let mut count = 0;
        self.store.for_each(doc_id.0, |held, _| {
            if held.source != QC_SOURCE {
                count += 1;
            }
        });
        count
    }

    pub fn severity_filter(&self) -> Option<ProblemSeverity> {
        self.severity_filter
    }

    pub fn set_severity_filter(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.severity_filter = id.and_then(severity_from_id);
        cx.notify();
    }

    pub fn source_filter(&self) -> Option<&str> {
        self.source_filter.as_deref()
    }

    pub fn set_source_filter(&mut self, source: Option<&str>, cx: &mut Context<Self>) {
        self.source_filter = source.filter(|s| !s.is_empty()).map(str::to_owned);
        cx.notify();
    }

    pub fn qc_sections_visible(&self) -> bool {
        self.source_filter.as_deref().is_none_or(|s| s == QC_SOURCE)
    }

    pub fn set_chosen_key(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.chosen_key = key;
        cx.notify();
    }

    pub fn chosen_key(&self) -> Option<&str> {
        self.chosen_key.as_deref()
    }

    fn unfiltered_entries(&self, cx: &App) -> Vec<ProblemListEntry> {
        let Some((doc_id, session_entity)) = self.active_document(cx) else {
            return Vec::new();
        };
        let doc = session_entity.read(cx).document();
        let lines: Vec<&Line> = doc.lines().map(|l| &**l).collect();
        let mut line_index_map = BTreeMap::new();
        for (idx, line) in lines.iter().enumerate() {
            line_index_map.insert(line.id, idx);
        }

        let i18n = self.i18n.read(cx);
        let group_for = |line_id: Option<LineId>| -> (Option<usize>, String) {
            if let Some(lid) = line_id
                && let Some(&idx) = line_index_map.get(&lid)
            {
                let text = String::from_utf8_lossy(&lines[idx].text);
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from((idx + 1) as i64));
                args.set("arg2", FluentValue::from(text.as_ref()));
                return (Some(idx), i18n.format("qc-notes-line-26667938", &args));
            }
            (None, i18n.get("qc-notes-no-line-cd85d67e").into_owned())
        };

        #[derive(Clone)]
        struct SortableEntry {
            line_order: usize,
            from_order: usize,
            kind_order: usize,
            seq: usize,
            entry: ProblemListEntry,
        }

        let mut items = Vec::new();
        let mut seq = 0usize;

        for (idx, note) in document_qc_notes(doc).into_iter().enumerate() {
            if note.done {
                continue;
            }
            let matched = qc_note_line(lines.iter().copied(), note.ms);
            let (line_index, group) = group_for(matched);
            let text = String::from_utf8_lossy(&note.text).into_owned();
            let section = String::from_utf8_lossy(&note.section).into_owned();
            let id = format!("qc:{idx}");
            items.push(SortableEntry {
                line_order: line_index.unwrap_or(usize::MAX),
                from_order: 0,
                kind_order: 1,
                seq,
                entry: ProblemListEntry {
                    key: id.clone(),
                    id,
                    kind: ProblemEntryKind::Note,
                    group,
                    line_id: matched,
                    line_index,
                    severity: ProblemSeverity::Info,
                    source: QC_SOURCE.to_owned(),
                    source_name: i18n.get("qc-notes-qc-notes").into_owned(),
                    message: text.clone(),
                    text,
                    section,
                    time_text: String::from_utf8_lossy(&qc_note_time_text(note.ms)).into_owned(),
                    fixes: Vec::new(),
                },
            });
            seq += 1;
        }

        self.store
            .for_each(doc_id.0, |held: &HeldProblem, source_name| {
                if held.source == QC_SOURCE {
                    return;
                }
                let p = &held.problem;
                let Some(&idx) = line_index_map.get(&p.line) else {
                    return;
                };
                if !p.against.is_empty()
                    && problem_field_text(lines[idx], p.field) != p.against.as_slice()
                {
                    return;
                }
                let (line_index, group) = group_for(Some(p.line));
                let from_order = p.from.map_or(0, |f| f + 1);
                items.push(SortableEntry {
                    line_order: line_index.unwrap_or(usize::MAX),
                    from_order,
                    kind_order: 0,
                    seq,
                    entry: ProblemListEntry {
                        key: held.id.clone(),
                        id: held.id.clone(),
                        kind: ProblemEntryKind::Problem,
                        group,
                        line_id: Some(p.line),
                        line_index,
                        severity: p.severity,
                        source: held.source.clone(),
                        source_name: source_name.to_owned(),
                        message: p.message.clone(),
                        text: String::new(),
                        section: String::new(),
                        time_text: String::new(),
                        fixes: p.fixes.iter().map(|f| f.title.clone()).collect(),
                    },
                });
                seq += 1;
            });

        items.sort_by(|a, b| {
            a.line_order
                .cmp(&b.line_order)
                .then_with(|| a.from_order.cmp(&b.from_order))
                .then_with(|| a.kind_order.cmp(&b.kind_order))
                .then_with(|| a.seq.cmp(&b.seq))
        });
        items.into_iter().map(|s| s.entry).collect()
    }

    pub fn entries(&self, cx: &App) -> Vec<ProblemListEntry> {
        self.unfiltered_entries(cx)
            .into_iter()
            .filter(|e| {
                self.severity_filter.is_none_or(|sev| e.severity == sev)
                    && self
                        .source_filter
                        .as_deref()
                        .is_none_or(|src| e.source == src)
            })
            .collect()
    }

    pub fn sources(&self, cx: &App) -> Vec<SourceCountChip> {
        let all = self.unfiltered_entries(cx);
        let mut qc_count = 0usize;
        let mut others: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for entry in &all {
            if entry.source == QC_SOURCE {
                qc_count += 1;
            } else {
                let slot = others
                    .entry(entry.source.clone())
                    .or_insert_with(|| (entry.source_name.clone(), 0));
                slot.1 += 1;
            }
        }
        let mut out = Vec::new();
        if qc_count > 0 {
            out.push(SourceCountChip {
                id: QC_SOURCE.to_owned(),
                name: self.i18n.read(cx).get("qc-notes-qc-notes").into_owned(),
                count: qc_count,
            });
        }
        for (id, (name, count)) in others {
            out.push(SourceCountChip { id, name, count });
        }
        out
    }

    pub fn severities(&self, cx: &App) -> Vec<SeverityCountChip> {
        let all = self.unfiltered_entries(cx);
        let mut counts = [0usize; 4];
        for entry in &all {
            let idx = match entry.severity {
                ProblemSeverity::Error => 0,
                ProblemSeverity::Warning => 1,
                ProblemSeverity::Info => 2,
                ProblemSeverity::Hint => 3,
            };
            counts[idx] += 1;
        }
        let ids = ["error", "warning", "info", "hint"];
        ids.into_iter()
            .zip(counts)
            .filter(|&(_, count)| count > 0)
            .map(|(id, count)| SeverityCountChip { id, count })
            .collect()
    }

    pub fn go_to(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let entries = self.unfiltered_entries(cx);
        let Some(entry) = entries.into_iter().find(|e| e.id == id) else {
            return false;
        };
        let Some(line_id) = entry.line_id else {
            return false;
        };
        let Some((_, session_entity)) = self.active_document(cx) else {
            return false;
        };
        session_entity.update(cx, |doc, cx| {
            let mut selected = BTreeSet::new();
            selected.insert(line_id);
            doc.set_selection(
                Selection {
                    active: Some(line_id),
                    selected,
                    anchor: Some(line_id),
                    extent: Some(line_id),
                },
                cx,
            );
        });
        self.editor_focus.update(cx, |focus, cx| {
            focus.request(
                Some(line_id),
                EditorField::Text,
                None,
                TextOffsetSpace::RawUtf16,
                false,
                true,
                cx,
            );
        });
        true
    }

    pub fn apply_quick_fix(
        &mut self,
        problem_id: &str,
        fix_index: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((doc_id, session_entity)) = self.active_document(cx) else {
            return false;
        };
        let ok = apply_problem_fix(
            &session_entity,
            &mut self.store,
            doc_id,
            problem_id,
            fix_index,
            cx,
        );
        if ok {
            self.project_active(cx);
            cx.notify();
        }
        ok
    }

    pub fn apply_alt_enter_on_chosen(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.chosen_key.clone() else {
            return false;
        };
        self.apply_quick_fix(&key, 0, cx)
    }

    pub fn can_keep_qc_notes(&self, cx: &App) -> bool {
        self.active_document(cx)
            .is_some_and(|(_, ent)| ent.read(cx).document().parts().format == SubtitleFormat::Ass)
    }

    pub fn qc_empty_reason(&self, cx: &App) -> Option<String> {
        if self.can_keep_qc_notes(cx) {
            None
        } else {
            Some(
                self.i18n
                    .read(cx)
                    .get("qc-notes-only-ass-and-ssa-files")
                    .into_owned(),
            )
        }
    }

    pub fn qc_notes_total(&self, cx: &App) -> usize {
        self.active_document(cx).map_or(0, |(_, ent)| {
            document_qc_notes(ent.read(cx).document()).len()
        })
    }

    pub fn qc_add_editor(&self) -> &QcAddEditorState {
        &self.add_editor
    }

    pub fn open_add_qc_note_editor(&mut self, ms: i64, cx: &mut Context<Self>) -> bool {
        if !self.can_keep_qc_notes(cx) {
            self.add_editor.visible = false;
            cx.notify();
            return false;
        }
        let (cancel_tooltip, save_tooltip) = {
            let i18n = self.i18n.read(cx);
            (
                i18n.get("qc-notes-cancel-esc").into_owned(),
                i18n.get("qc-notes-add-note-ctrl-enter").into_owned(),
            )
        };
        self.add_editor = QcAddEditorState {
            visible: true,
            ms,
            time_text: format_ass_centiseconds(ms),
            section: "General".to_owned(),
            text: String::new(),
            cancel_tooltip,
            save_tooltip,
            focused: true,
        };
        cx.notify();
        true
    }

    pub fn set_add_editor_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.add_editor.text = text.into();
        cx.notify();
    }

    pub fn commit_add_qc_note_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.add_editor.visible {
            return false;
        }
        let ms = self.add_editor.ms;
        let section = self.add_editor.section.clone();
        let text = self.add_editor.text.clone();
        let added = self.add_qc_note(ms, &section, &text, cx);
        if added {
            self.add_editor.visible = false;
            self.add_editor.focused = false;
            cx.notify();
        }
        added
    }

    pub fn add_qc_note(
        &mut self,
        ms: i64,
        section: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_keep_qc_notes(cx) {
            return false;
        }
        let Some((doc_id, session_entity)) = self.active_document(cx) else {
            return false;
        };
        let note = normalised_qc_note(QcNote {
            ms,
            section: section.as_bytes().to_vec(),
            done: false,
            text: text.as_bytes().to_vec(),
        });
        if note.text.is_empty() {
            return false;
        }
        let step_name = self.i18n.read(cx).get("qc-notes-add-note").into_owned();
        let ok = session_entity.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                let mut notes = document_qc_notes(session.document());
                notes.push(note);
                let rev = session.revision();
                session
                    .run(Command::new(
                        step_name.as_bytes(),
                        rev,
                        BTreeSet::new(),
                        false,
                        |doc| set_document_qc_notes(doc, notes),
                    ))
                    .is_ok()
            })
        });
        if ok {
            let doc = session_entity.read(cx).document().clone();
            self.store.refresh(doc_id.0, &doc);
            cx.notify();
        }
        ok
    }

    pub fn set_clipboard_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.clipboard_text = text.into();
        cx.notify();
    }

    pub fn clipboard_has_notes(&self) -> bool {
        !parse_qc_note_text(self.clipboard_text.as_bytes()).is_empty()
    }

    pub fn qc_panel_menu_items(&self, cx: &App) -> Vec<String> {
        let i18n = self.i18n.read(cx);
        let format_disabled = |label: &str| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(label));
            i18n.format("qc-notes-menu-item-disabled", &args)
        };
        let clip_base = i18n.get("qc-notes-import-notes-from-the-clipboard");
        let clip_label = if self.clipboard_has_notes() {
            clip_base.into_owned()
        } else {
            format_disabled(&clip_base)
        };
        let any_done = self.active_document(cx).is_some_and(|(_, ent)| {
            document_qc_notes(ent.read(cx).document())
                .iter()
                .any(|n| n.done)
        });
        let mark_base = i18n.get("qc-notes-mark-all-as-not-done");
        let mark_label = if any_done {
            mark_base.into_owned()
        } else {
            format_disabled(&mark_base)
        };
        vec![
            i18n.get("qc-notes-import-notes-file-8c5135f4").into_owned(),
            clip_label,
            i18n.get("qc-notes-export-notes").into_owned(),
            mark_label,
            "|".to_owned(),
            i18n.get("qc-notes-delete-all-notes-969363af").into_owned(),
            "|".to_owned(),
            i18n.get("workspace-move-panel-0ae16530").into_owned(),
        ]
    }

    pub fn request_delete_all_qc_notes(&mut self, cx: &mut Context<Self>) -> bool {
        let count = self.qc_notes_total(cx);
        if count == 0 {
            return false;
        }
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(count as i64));
        let i18n = self.i18n.read(cx);
        self.delete_all_prompt = Some(QcDeleteAllPrompt {
            title: i18n.get("qc-notes-delete-all-notes-72d7184f").into_owned(),
            message: i18n.format("qc-notes-delete-all-qc-note-s", &args),
            confirm_label: i18n.get("qc-notes-delete-all").into_owned(),
        });
        cx.notify();
        true
    }

    pub fn delete_all_prompt(&self) -> Option<&QcDeleteAllPrompt> {
        self.delete_all_prompt.as_ref()
    }

    pub fn answer_delete_all_prompt(&mut self, answer: &str, cx: &mut Context<Self>) -> bool {
        if self.delete_all_prompt.take().is_none() {
            return false;
        }
        if answer != "delete" {
            cx.notify();
            return false;
        }
        let Some((doc_id, session_entity)) = self.active_document(cx) else {
            return false;
        };
        let step_name = self
            .i18n
            .read(cx)
            .get("qc-notes-delete-all-notes-72d7184f")
            .into_owned();
        let ok = session_entity.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                let rev = session.revision();
                session
                    .run(Command::new(
                        step_name.as_bytes(),
                        rev,
                        BTreeSet::new(),
                        false,
                        |doc| set_document_qc_notes(doc, Vec::new()),
                    ))
                    .is_ok()
            })
        });
        if ok {
            let doc = session_entity.read(cx).document().clone();
            self.store.refresh(doc_id.0, &doc);
            cx.notify();
        }
        ok
    }
}

impl BasePanel for ProblemsPanelView {
    fn panel_name(&self) -> &'static str {
        PROBLEMS_PANEL_NAME
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new(PROBLEMS_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "severity": self.severity_filter.map(severity_id),
            "source": self.source_filter,
            "count": self.entries(cx).len(),
        }));
        state
    }
}

impl Panel for ProblemsPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("qc-notes-problems").into_owned())
    }
}

impl ProblemsPanelView {
    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn tr_count(&self, id: &str, count: usize, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("count", count);
        self.i18n.read(cx).runtime().format(id, &args)
    }

    fn severity_ink(severity: ProblemSeverity, roles: &Roles) -> Colour {
        match severity {
            ProblemSeverity::Error => roles.danger(),
            ProblemSeverity::Warning => roles.warning(),
            ProblemSeverity::Info => roles.accent(),
            ProblemSeverity::Hint => roles.muted(),
        }
    }

    fn step_chosen(&mut self, forward: bool, cx: &mut Context<Self>) {
        let entries = self.entries(cx);
        if entries.is_empty() {
            return;
        }
        let current = self
            .chosen_key
            .as_deref()
            .and_then(|key| entries.iter().position(|e| e.key == key));
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => entries.len() - 1,
            (Some(i), true) => (i + 1).min(entries.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        let entry = &entries[next];
        let (key, id) = (entry.key.clone(), entry.id.clone());
        self.set_chosen_key(Some(key), cx);
        self.go_to(&id, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" => self.step_chosen(true, cx),
            "up" => self.step_chosen(false, cx),
            "enter" if event.keystroke.modifiers.alt => {
                self.apply_alt_enter_on_chosen(cx);
            }
            "enter" => {
                let id = self.chosen_key.clone();
                if let Some(id) = id {
                    self.go_to(&id, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn filter_chip(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    on: bool,
    dot: Option<Colour>,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let roles = active_theme(cx).roles;
    let hover = colour_to_rgba(roles.hover());
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .pl(px(8.0))
        .pr(px(6.0))
        .rounded_full()
        .border_1()
        .bg(colour_to_rgba(if on {
            roles.select()
        } else {
            roles.raised()
        }))
        .border_color(colour_to_rgba(if on {
            roles.accent()
        } else {
            roles.control()
        }))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .children(dot.map(|ink| {
            div()
                .absolute()
                .left(px(3.0))
                .size(px(4.0))
                .rounded_full()
                .bg(colour_to_rgba(ink))
        }))
        .child(
            div()
                .max_w(px(200.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(label),
        )
        .child(qt_icon("chevron-down", 14.0, true, window, cx))
}

impl Render for ProblemsPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let muted = colour_to_rgba(roles.muted());
        let has_document = self.active_document(cx).is_some();
        let can_keep = self.can_keep_qc_notes(cx);
        let total_notes = self.qc_notes_total(cx);
        let problem_count = self.problem_count(cx);
        let entries = self.entries(cx);

        let mut root = div()
            .id("qcNotesTool")
            .key_context("ProblemsPanel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .p(px(8.0))
            .gap(px(8.0))
            .text_size(px(13.0))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir);

        if has_document {
            let mut count = format!(
                "{} · {}",
                self.tr("qc-notes-in-this-file", cx),
                self.tr_count("qc-notes-note-s", total_notes, cx)
            );
            if problem_count > 0 {
                count.push_str(" · ");
                count.push_str(&self.tr_count("qc-notes-problem-s", problem_count, cx));
            }
            let add = qt_button("qcNotesAdd", self.tr("qc-notes-add-note", cx), can_keep, cx)
                .gap(px(6.0))
                .child(qt_icon("add", 16.0, can_keep, window, cx))
                .flex_row_reverse()
                .when(can_keep, |b| {
                    b.on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.open_add_qc_note_editor(0, cx);
                    }))
                });
            root = root.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("qcNotesCount")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.0))
                            .text_color(muted)
                            .child(SharedString::from(count)),
                    )
                    .child(add),
            );
        }

        if problem_count > 0 {
            let severity = self.severity_filter;
            let mut severities = div()
                .id("problemsSeverities")
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .child(
                    filter_chip(
                        "problemsSeverityAll",
                        self.tr("qc-notes-all", cx),
                        severity.is_none(),
                        None,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.set_severity_filter(None, cx);
                        },
                    )),
                );
            for chip in self.severities(cx) {
                let name_id = match chip.id {
                    "error" => "qc-notes-errors",
                    "warning" => "qc-notes-warnings",
                    "info" => "qc-notes-info-df9ad8d6",
                    _ => "qc-notes-hints",
                };
                let sev = severity_from_id(chip.id).unwrap_or(ProblemSeverity::Info);
                let on = severity == Some(sev);
                let id = chip.id;
                let label = SharedString::from(format!("{}  {}", self.tr(name_id, cx), chip.count));
                severities = severities.child(
                    filter_chip(
                        SharedString::from(format!("problemsSeverity_{id}")),
                        label,
                        on,
                        Some(Self::severity_ink(sev, &roles)),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.set_severity_filter(if on { None } else { Some(id) }, cx);
                        },
                    )),
                );
            }
            let source = self.source_filter.clone();
            let mut sources = div()
                .id("problemsSources")
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .child(
                    filter_chip(
                        "problemsSourceAll",
                        self.tr("qc-notes-all-sources", cx),
                        source.is_none(),
                        None,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.set_source_filter(None, cx);
                        },
                    )),
                );
            for chip in self.sources(cx) {
                let on = source.as_deref() == Some(chip.id.as_str());
                let id = chip.id.clone();
                sources = sources.child(
                    filter_chip(
                        SharedString::from(format!("problemsSource_{}", chip.id)),
                        SharedString::from(format!("{}  {}", chip.name, chip.count)),
                        on,
                        None,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.set_source_filter(if on { None } else { Some(id.as_str()) }, cx);
                        },
                    )),
                );
            }
            root = root.child(severities).child(sources);
        }

        if entries.is_empty() {
            let mut empty = div()
                .id("qcNotesEmpty")
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0));
            if !has_document || can_keep {
                let title = if has_document {
                    "qc-notes-drop-a-notes-file-here"
                } else {
                    "qc-notes-open-a-subtitle-file-to"
                };
                empty = empty.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.tr(title, cx)),
                );
            } else {
                empty = empty.child(
                    div()
                        .id("qcNotesEmptyReason")
                        .w_full()
                        .text_center()
                        .child(self.tr("qc-notes-only-ass-and-ssa-files", cx)),
                );
            }
            if has_document && can_keep {
                let paste = self.clipboard_has_notes();
                empty = empty
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(qt_button(
                                "qcNotesEmptyImport",
                                self.tr("qc-notes-import-notes-file-8c5135f4", cx),
                                true,
                                cx,
                            ))
                            .child(qt_button(
                                "qcNotesEmptyPaste",
                                self.tr("qc-notes-import-from-the-clipboard", cx),
                                paste,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(muted)
                            .text_center()
                            .child(self.tr("qc-notes-notes-start-with-a-time", cx)),
                    );
            }
            root = root.child(empty);
        } else {
            let chosen = self.chosen_key.clone();
            let hover = colour_to_rgba(roles.hover());
            let mut list = div()
                .id("qcNotesList")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col();
            let mut last_group: Option<String> = None;
            let position = chosen
                .as_deref()
                .and_then(|key| entries.iter().position(|e| e.key == key));
            for (index, entry) in entries.into_iter().enumerate() {
                if last_group.as_deref() != Some(entry.group.as_str()) {
                    list = list.child(
                        div()
                            .pt(px(8.0))
                            .pb(px(4.0))
                            .pl(px(4.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted)
                            .child(SharedString::from(entry.group.clone())),
                    );
                    last_group = Some(entry.group.clone());
                }
                let is_chosen = chosen.as_deref() == Some(entry.key.as_str());
                let key = entry.key.clone();
                let id = entry.id.clone();
                let mut row = div()
                    .id(("problem-row", index))
                    .flex()
                    .flex_row_for(dir)
                    .items_start()
                    .gap(px(8.0))
                    .min_h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(4.0))
                    .py(px(4.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .when(is_chosen, |d| d.bg(colour_to_rgba(roles.select())))
                    .when(!is_chosen, |d| d.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.set_chosen_key(Some(key.clone()), cx);
                        this.go_to(&id, cx);
                    }));
                row = match entry.kind {
                    ProblemEntryKind::Problem => {
                        let detail = if entry.fixes.is_empty() {
                            entry.source_name.clone()
                        } else {
                            let mut args = FluentArgs::new();
                            args.set("arg1", entry.source_name.as_str());
                            args.set("count", entry.fixes.len());
                            self.i18n
                                .read(cx)
                                .runtime()
                                .format("qc-notes-fix-es", &args)
                        };
                        row.child(
                            div()
                                .mt(px(4.0))
                                .size(px(8.0))
                                .flex_none()
                                .rounded_full()
                                .bg(colour_to_rgba(Self::severity_ink(entry.severity, &roles))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(SharedString::from(entry.message)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.0))
                                .text_color(muted)
                                .child(SharedString::from(detail)),
                        )
                    }
                    ProblemEntryKind::Note => row
                        .child(
                            div()
                                .mt(px(2.0))
                                .size(px(14.0))
                                .flex_none()
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(colour_to_rgba(roles.control()))
                                .bg(colour_to_rgba(roles.field())),
                        )
                        .child(div().flex_none().child(SharedString::from(entry.time_text)))
                        .when(!entry.section.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.0))
                                    .text_color(muted)
                                    .child(SharedString::from(entry.section)),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(SharedString::from(entry.text)),
                        ),
                };
                list = list.child(row);
            }
            root = root.child(list);
            if total_notes > 0 {
                let total = self.entries(cx).len();
                let label = match position {
                    Some(at) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", at + 1);
                        args.set("arg2", total);
                        self.i18n.read(cx).runtime().format("qc-notes-of", &args)
                    }
                    None => self.tr_count("qc-notes-note-s", total_notes, cx),
                };
                root = root.child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            tool_button("qcNotesPrevious", "chevron-left", false, true, window, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.step_chosen(false, cx);
                                })),
                        )
                        .child(
                            tool_button("qcNotesNext", "chevron-right", false, true, window, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.step_chosen(true, cx);
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("qcNotesPosition")
                                .text_size(px(12.0))
                                .text_color(muted)
                                .child(SharedString::from(label)),
                        ),
                );
            }
        }
        root
    }
}

pub struct ProblemsPanelRegistration;

impl PanelRegistration for ProblemsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("problems".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(300.0), px(220.0)),
            toggle_command: Some(QC_NOTES_COMMAND_ID.into()),
            ..PanelDescriptor::new(PROBLEMS_PANEL_NAME, "qc-notes-problems")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let problems = cx.global::<ProblemsHandle>().0.clone();
        let editor_focus = cx
            .try_global::<hikari_shell::EditorFocusHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| EditorFocusEntity::new()));
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| {
            ProblemsPanelView::new(
                workspace,
                settings,
                i18n.clone(),
                problems,
                editor_focus,
                cx,
            )
        });
        DockPanelEntry::new(meta, entity)
    }
}

pub const fn seam_severity(severity: ProblemSeverity) -> SeamProblemSeverity {
    match severity {
        ProblemSeverity::Error => SeamProblemSeverity::Error,
        ProblemSeverity::Warning => SeamProblemSeverity::Warning,
        ProblemSeverity::Info => SeamProblemSeverity::Info,
        ProblemSeverity::Hint => SeamProblemSeverity::Hint,
    }
}

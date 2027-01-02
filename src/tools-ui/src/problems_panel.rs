use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read as _;
use std::rc::Rc;

use std::time::Instant;

use gpui::accesskit::Role;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId,
    Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Global, InteractiveElement as _,
    IntoElement, KeyDownEvent, ListAlignment, ListState, MouseButton, ParentElement as _, Pixels,
    Render, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, Window, canvas, div, list, px, size,
};
use hikari_ass::MAX_TEXT_IMPORT_SIZE;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::{
    Command, DocumentId, DocumentSession, LineId, Selection, SharedLine, SubtitleDocument,
};
use hikari_hss::NoteKind;
use hikari_hss_session::{FilePlace, FileProblem, FileProblems, HssBinding};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_line_measures::{MeasureOptions, legacy_cps, measure_line};
use hikari_node_effects::{bypass_passes, bypassed_nodes, graph_name_of, parse_graph};
use hikari_seams::{EditorField, ProblemMarker, TextOffsetSpace};
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, ScrollBar, Tab, TabBar, ToolButton, focus_outline,
    label_height, over, pressable, rgba, with_opacity,
};
use hikari_shell::status_bar::tabular_figures;
use hikari_shell::{
    CommandAvailability, CommandRegistry, ContextMenuSpec, DocumentSessionChanged,
    DocumentSessionEntity, EditedCaret, EditorFocusEntity, EmptyStateView, GeneratedLinesChanged,
    GeneratedLinesReady, GeneratedLinesStore, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, LogNoticeRequest, LogSeverity, MediaSessionHandle, MenuItem,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost, PanelDescriptor, PanelHost,
    PanelRegistration, ProblemsEntity, ProblemsHandle, SettingsChanged, SettingsEntity,
    SettingsHandle, WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, active_shell_window,
    active_theme, edited_caret, file_drop_area, panel_padding_px, panel_statuses, post_notice,
    post_undo_notice, program_direction, show_context_menu, show_line_in_grid, show_panel,
};
use hikari_subtitle::{Line, SubtitleFormat};
use hikari_theme::{Colour, TypeRole, UiFontStyled as _};
use hikari_tools::line_runs::RunCache;
use hikari_tools::problems::{
    HeldProblem, MOST_PROBLEMS_PER_DOCUMENT, Problem, ProblemField, ProblemFix, ProblemSeverity,
    Problems, QC_SOURCE, problem_field_text,
};
use hikari_tools::qc_notes::{
    QC_GENERAL_SECTION, QcNote, document_qc_notes, format_qc_note_text, import_qc_notes,
    normalised_qc_note, parse_qc_note_text, set_document_qc_notes,
};
use hikari_tools::reading_limits::{ReadingLimits, reading_limits};
use serde_json::{Value, json};

use crate::external_problems::{ExternalProblemsChanged, external_problems, external_sources};
use crate::file_problems::{
    FILE_SOURCE, open_in_text_editor, place_text, rows_view, sentence, severity_of,
};
use crate::qc_notes_panel::{
    ChipPress, QcEditing, QcEditorEvent, QcEditorText, QcModel, QcNoteEditor, QcRow, ReadKey,
    choose_notes_file, filter_chip, save_notes_file, toggle_listener,
};
use crate::refused_edit_key;

mod file_notes;
mod karaoke;
mod made_problems;

use file_notes::kind_id;
pub(crate) use file_notes::{FileNotes, turn_comment_into_note, turn_into_note_availability};
use karaoke::{KARAOKE_SOURCE, KaraokeProblemsSource};
use made_problems::include_repairs;

pub const PROBLEMS_PANEL_NAME: &str = "qc_notes";
const PROBLEMS_DOCK_NAME: &str = "QcNotes";
pub const NEXT_QC_NOTE_COMMAND_ID: &str = "GLOBAL_NEXT_QC_NOTE";
pub const PREVIOUS_QC_NOTE_COMMAND_ID: &str = "GLOBAL_PREVIOUS_QC_NOTE";
pub const ADD_QC_NOTE_COMMAND_ID: &str = "GLOBAL_ADD_QC_NOTE";
pub const QUICK_FIX_COMMAND_ID: &str = "GLOBAL_QUICK_FIX";
/// Shows the Karaoke source's problems alone.
pub const CHECK_KARAOKE_COMMAND_ID: &str = "GLOBAL_CHECK_KARAOKE";
/// Shows the Problems page of a `.hss`, or the whole panel for the other formats.
pub const SHOW_PROBLEMS_COMMAND_ID: &str = "app.hss.show_problems";
pub const TURN_INTO_NOTE_COMMAND_ID: &str = "qc_notes.turn_into_note";
pub const QC_IMPORT_COMMAND_ID: &str = "qc_notes.import";
pub const QC_IMPORT_CLIPBOARD_COMMAND_ID: &str = "qc_notes.import_clipboard";
pub const QC_EXPORT_COMMAND_ID: &str = "qc_notes.export";
pub const QC_MARK_ALL_NOT_DONE_COMMAND_ID: &str = "qc_notes.mark_all_not_done";
pub const QC_DELETE_ALL_COMMAND_ID: &str = "qc_notes.delete_all";
const FIX_MENU_ROW: &str = "problems.fix";
const ROW_MIN_HEIGHT: f32 = 26.0;
const ROW_HEIGHT: Pixels = px(ROW_MIN_HEIGHT);
const ROW_RADIUS: f32 = 6.0;
const CHIP_HEIGHT: f32 = 24.0;
const LIST_OVERDRAW: Pixels = px(200.0);

pub(super) struct PillChipSpec {
    pub(super) id: ElementId,
    pub(super) label: SharedString,
    pub(super) count: Option<SharedString>,
    pub(super) on: bool,
    pub(super) dot: Option<Colour>,
}

#[derive(IntoElement)]
pub(super) struct PillChip {
    spec: PillChipSpec,
    on_press: ChipPress,
}

impl PillChip {
    pub(super) fn new(
        spec: PillChipSpec,
        on_press: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            spec,
            on_press: Box::new(on_press),
        }
    }
}

impl RenderOnce for PillChip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let spec = self.spec;
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let base = if spec.on { c.select } else { c.raised };
        let hover = over(c.hover, Some(base));
        let pressed = over(c.pressed, Some(base));
        let active_border = spec.dot.unwrap_or(c.accent);
        let border = if spec.on {
            active_border
        } else if c.high_contrast {
            c.line
        } else {
            with_opacity(c.line, 0.9)
        };
        let hover_border = if spec.on {
            active_border
        } else if c.high_contrast {
            c.text
        } else {
            c.field_border_hover()
        };
        let a11y_label: SharedString = match &spec.count {
            Some(count) => format!("{} {count}", spec.label).into(),
            None => spec.label.clone(),
        };
        let count_bg = (!c.high_contrast)
            .then(|| rgba(with_opacity(c.text, if spec.on { 0.12 } else { 0.08 })));
        let count_ink = rgba(if spec.on { c.text } else { c.muted });
        let chip = div()
            .id(spec.id.clone())
            .role(Role::Button)
            .aria_label(a11y_label)
            .aria_toggled(spec.on.into())
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(5.0))
            .min_h(px(CHIP_HEIGHT))
            .py(px(2.0))
            .px(px(8.0))
            .rounded_full()
            .bg(rgba(base))
            .border_1()
            .border_color(rgba(border))
            .cursor_pointer()
            .hover(move |s| s.bg(rgba(hover)).border_color(rgba(hover_border)))
            .active(move |s| s.bg(rgba(pressed)))
            .when_some(spec.dot, |d, dot| {
                d.child(div().size(px(6.0)).flex_none().rounded_full().bg(rgba(dot)))
            })
            .child(
                div()
                    .max_w(px(180.0))
                    .truncate()
                    .type_role(TypeRole::SMALL, cx)
                    .when(spec.on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .text_color(rgba(c.text))
                    .child(spec.label),
            )
            .when_some(spec.count, |d, count| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(5.0))
                        .rounded_full()
                        .when_some(count_bg, |pill, bg| pill.bg(bg))
                        .type_role(TypeRole::SMALL, cx)
                        .font_features(tabular_figures())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(count_ink)
                        .child(count),
                )
            });
        let on_press = self.on_press;
        let (chip, ringed) = pressable(
            &spec.id,
            chip,
            move |window, cx| on_press(&(), window, cx),
            window,
            cx,
        );
        chip.when(ringed, |chip| {
            chip.child(focus_outline(CHIP_HEIGHT / 2.0, 1.0, &c))
        })
    }
}

fn fix_menu_row(title: String, source_name: String, fix: usize) -> MenuItem {
    MenuItem::literal(FIX_MENU_ROW, title)
        .icon("edit")
        .detail(source_name)
        .args(json!({ "fix": fix }))
        .enabled(true)
        .into()
}
pub const READING_SOURCE: &str = "reading";
pub const EFFECTS_SOURCE: &str = "effects";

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
    } else if HssBinding::of(session.document()).is_some_and(|hss| !hss.read_only().is_empty()) {
        CommandAvailability::Disabled(None)
    } else {
        CommandAvailability::Enabled
    }
}

fn active_qc_notes(cx: &App) -> Vec<QcNote> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
        return Vec::new();
    };
    let ws = ws.0.read(cx);
    let Some(entity) = ws.active_document().and_then(|id| ws.session_entity(id)) else {
        return Vec::new();
    };
    document_qc_notes(entity.read(cx).document())
}

pub(crate) fn qc_import_clipboard_availability(cx: &App) -> CommandAvailability {
    let editable = add_qc_note_availability(cx);
    if editable != CommandAvailability::Enabled {
        return editable;
    }
    if ProblemsPanelView::clipboard_has_notes(cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

pub(crate) fn qc_export_availability(cx: &App) -> CommandAvailability {
    if active_qc_notes(cx).is_empty() {
        CommandAvailability::Disabled(None)
    } else {
        CommandAvailability::Enabled
    }
}

pub(crate) fn qc_mark_all_not_done_availability(cx: &App) -> CommandAvailability {
    let editable = add_qc_note_availability(cx);
    if editable != CommandAvailability::Enabled {
        return editable;
    }
    if active_qc_notes(cx).iter().any(|note| note.done) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

pub(crate) fn qc_delete_all_availability(cx: &App) -> CommandAvailability {
    let editable = add_qc_note_availability(cx);
    if editable != CommandAvailability::Enabled {
        return editable;
    }
    if active_qc_notes(cx).is_empty() {
        CommandAvailability::Disabled(None)
    } else {
        CommandAvailability::Enabled
    }
}

pub fn qc_notes_menu_rows() -> Vec<MenuItem> {
    vec![
        MenuItem::command(QC_IMPORT_COMMAND_ID, "qc-notes-import-notes-file-8c5135f4"),
        MenuItem::command(
            QC_IMPORT_CLIPBOARD_COMMAND_ID,
            "qc-notes-import-notes-from-the-clipboard",
        ),
        MenuItem::command(QC_EXPORT_COMMAND_ID, "qc-notes-export-notes"),
        MenuItem::command(
            QC_MARK_ALL_NOT_DONE_COMMAND_ID,
            "qc-notes-mark-all-as-not-done",
        ),
        MenuItem::Separator,
        MenuItem::command(QC_DELETE_ALL_COMMAND_ID, "qc-notes-delete-all-notes"),
    ]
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
    pub fn from_settings(settings: &SettingsEntity, window: WindowId) -> Self {
        Self {
            shown: settings.boolean(ids::PROBLEMS_READING, window),
            profile: ReadingLimits {
                cps_warning: settings
                    .integer(ids::GRID_CPS_WARNING, window)
                    .clamp(1, 1000) as i32,
                cps_error: settings.integer(ids::GRID_CPS_ERROR, window).clamp(1, 1000) as i32,
                line_length: settings
                    .integer(ids::GRID_LINE_LENGTH, window)
                    .clamp(1, 1000) as i32,
                max_lines: settings.integer(ids::GRID_MAX_LINES, window).clamp(1, 1000) as i32,
            },
            all_chars_for_cps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS, window),
            all_chars_for_wraps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS, window),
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

fn reading_problems_of<'a>(
    lines: impl Iterator<Item = &'a Line>,
    format: SubtitleFormat,
    limits: ReadingLimits,
    mut measure: MeasureOptions,
    i18n: &I18n,
) -> Vec<Problem> {
    measure.line_length = limits.line_length.max(1) as usize;
    measure.max_lines = limits.max_lines.max(1) as usize;
    let mut out = Vec::new();
    for line in lines {
        if line.comment {
            continue;
        }
        let text = String::from_utf8_lossy(&line.text);
        let measured = measure_line(&text, format, measure);
        let start_ms = line.start.value.microseconds() / 1000;
        let end_ms = line.end.value.microseconds() / 1000;
        if format != SubtitleFormat::TmPlayer && end_ms > start_ms {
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
    out
}

#[derive(Default)]
struct ReadingSeen {
    read_from: Option<ReadKey>,
    measured_with: Option<(SubtitleFormat, ReadingLimits)>,
    runs: RunCache<Vec<Problem>>,
    problems: Vec<Problem>,
}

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
        self.invalidate_cache();
        if !self.settings.shown {
            problems.clear(READING_SOURCE, None, None);
            self.seen.clear();
        }
    }

    pub fn invalidate_cache(&mut self) {
        for entry in self.seen.values_mut() {
            entry.read_from = None;
            entry.runs.clear();
        }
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
            let key = Some(ReadKey::of(doc_id, session));
            if entry.read_from == key {
                continue;
            }
            entry.read_from = key;
            let doc = session.document();
            let format = doc.parts().format;
            let limits = reading_limits(doc, self.settings.profile);
            if entry.measured_with.replace((format, limits)) != Some((format, limits)) {
                entry.runs.clear();
            }
            let measure = MeasureOptions {
                all_chars_for_cps: self.settings.all_chars_for_cps,
                all_chars_for_wraps: self.settings.all_chars_for_wraps,
                ..MeasureOptions::default()
            };
            let computed: Vec<Problem> = entry
                .runs
                .refresh(doc, |lines| {
                    reading_problems_of(lines, format, limits, measure, i18n)
                })
                .flatten()
                .take(MOST_PROBLEMS_PER_DOCUMENT)
                .cloned()
                .collect();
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
    read_from: Option<ReadKey>,
    graphs: RunCache<Vec<LineId>>,
    lines: BTreeMap<u64, EffectsLineCache>,
    problems: Vec<Problem>,
}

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
            entry.read_from = None;
            entry.lines.clear();
        }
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
            let key = Some(ReadKey::of(doc_id, session));
            if entry.read_from == key {
                continue;
            }
            entry.read_from = key;
            let mut next_lines = BTreeMap::new();
            let mut all = Vec::new();
            let document = session.document();
            let graphs = entry.graphs.refresh(document, |lines| {
                lines
                    .filter(|line| graph_name_of(line).is_some())
                    .map(|line| line.id)
                    .collect()
            });
            for line in graphs.flatten().filter_map(|&id| document.line(id)) {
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

/// The Grid's markers for `document_id`'s problems that still match `doc`.
pub fn problem_markers(
    problems: &Problems,
    document_id: DocumentId,
    doc: &SubtitleDocument,
    painted_elsewhere: &BTreeSet<String>,
) -> Vec<ProblemMarker> {
    let mut markers: Vec<ProblemMarker> = Vec::new();
    problems.for_each(document_id.0, |held, source_name| {
        if held.source == READING_SOURCE
            || held.source == QC_SOURCE
            || painted_elsewhere.contains(&held.source)
        {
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
            source_name: Some(source_name.to_owned()),
            fixes: Vec::new(),
        });
    });
    markers
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaretQuickFix {
    pub problem_id: String,
    pub source_name: String,
    pub fix_index: usize,
    pub fix: ProblemFix,
}

fn is_shown_text(against: &[u8], caret: &EditedCaret) -> bool {
    std::str::from_utf8(against)
        .ok()
        .and_then(|text| text.strip_suffix(caret.raw_text.as_str()))
        .is_some_and(|lead| lead.encode_utf16().count() == caret.carried_lead_utf16)
}

/// Quick fixes for the edited text's problems at the caret, then for those about the whole text.
pub fn quick_fixes_at_caret(problems: &Problems, caret: &EditedCaret) -> Vec<CaretQuickFix> {
    let in_translation = caret.field == EditorField::Translation;
    let mut at_caret = Vec::new();
    let mut whole_text = Vec::new();
    problems.for_each(caret.document.0, |held, source_name| {
        let problem = &held.problem;
        if problem.line != caret.line
            || (problem.field == ProblemField::Translation) != in_translation
            || !is_shown_text(&problem.against, caret)
        {
            return;
        }
        let fixes = if let Some((from, to)) = problem.from.zip(problem.to) {
            let shown = caret.shown_span(from..to);
            if !(shown.start..=shown.end).contains(&caret.offset_utf16) {
                return;
            }
            &mut at_caret
        } else {
            &mut whole_text
        };
        fixes.extend(
            problem
                .fixes
                .iter()
                .enumerate()
                .map(|(fix_index, fix)| CaretQuickFix {
                    problem_id: held.id.clone(),
                    source_name: source_name.to_owned(),
                    fix_index,
                    fix: fix.clone(),
                }),
        );
    });
    at_caret.append(&mut whole_text);
    at_caret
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
                ProblemField::Translation => updated.set_translation(new_text),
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProblemEntryKind {
    Note,
    #[default]
    Problem,
    /// A problem in the text of a `.hss` file.
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Notes,
    Problems,
}

impl Page {
    const ALL: [Self; 2] = [Self::Notes, Self::Problems];

    fn other(self) -> Self {
        match self {
            Self::Notes => Self::Problems,
            Self::Problems => Self::Notes,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProblemListEntry {
    pub key: String,
    pub kind: ProblemEntryKind,
    pub line_id: Option<LineId>,
    pub severity: ProblemSeverity,
    pub source: String,
    pub source_name: String,
    pub message: String,
    pub text: String,
    pub section: String,
    pub fixes: Vec<String>,
    pub row: usize,
    pub note_index: Option<usize>,
    pub ms: i64,
    pub time_text: String,
    pub done: bool,
    /// The place in the file, for [`ProblemEntryKind::File`].
    pub place: String,
    pub file_problem: Option<usize>,
    /// The place among the notes that only a `.hss` keeps.
    pub file_note: Option<usize>,
    /// What the panel offers below the list while this one is chosen.
    pub repairs: Vec<Repair>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repair {
    label: &'static str,
    command: &'static str,
    args: Value,
}

impl ProblemListEntry {
    fn is_note(&self) -> bool {
        self.kind == ProblemEntryKind::Note
    }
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

#[derive(PartialEq)]
struct ListedFrom {
    page: Option<Page>,
    document: Option<ReadKey>,
    notes: Option<ReadKey>,
    made: u64,
    problems: u64,
    kind: Option<NoteKind>,
    section: String,
    hide_done: bool,
    source: Option<String>,
    severity: Option<ProblemSeverity>,
}

struct Listed {
    from: ListedFrom,
    entries: Vec<ProblemListEntry>,
    items: Vec<ListedItem>,
    sources: Vec<SourceCountChip>,
    severities: Vec<SeverityCountChip>,
    notes: usize,
    problems: usize,
}

#[derive(Clone, Copy)]
enum ListedItem {
    Heading(usize),
    Row(usize),
}

#[derive(PartialEq)]
enum ItemKey<'a> {
    Heading(usize),
    Row(&'a str),
    Editor(&'a str),
}

impl Listed {
    fn position(&self, key: Option<&str>) -> Option<usize> {
        let key = key?;
        self.entries.iter().position(|entry| entry.key == key)
    }

    fn item_of(&self, entry: usize) -> Option<usize> {
        self.items
            .iter()
            .position(|item| matches!(item, ListedItem::Row(row) if *row == entry))
    }

    fn keys(&self, editing: QcEditing) -> Vec<ItemKey<'_>> {
        let key = |item: &ListedItem| match *item {
            ListedItem::Heading(at) => ItemKey::Heading(self.entries[at].row),
            ListedItem::Row(at) if is_edited(&self.entries[at], editing) => {
                ItemKey::Editor(&self.entries[at].key)
            }
            ListedItem::Row(at) => ItemKey::Row(&self.entries[at].key),
        };
        self.items.iter().map(key).collect()
    }
}

fn is_edited(entry: &ProblemListEntry, editing: QcEditing) -> bool {
    match editing {
        QcEditing::None | QcEditing::New => false,
        QcEditing::Note(index) => entry.note_index == Some(index),
        QcEditing::FileNote(index) => entry.file_note == Some(index),
    }
}

/// The file without its BOM, or `None` when it is larger than [`MAX_TEXT_IMPORT_SIZE`].
fn read_notes_file(path: &std::path::Path) -> std::io::Result<Option<Vec<u8>>> {
    let mut text = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_TEXT_IMPORT_SIZE as u64 + 1)
        .read_to_end(&mut text)?;
    if text.len() > MAX_TEXT_IMPORT_SIZE {
        return Ok(None);
    }
    if text.starts_with(b"\xEF\xBB\xBF") {
        text.drain(..3);
    }
    Ok(Some(text))
}

fn row_of_problem(problem: &Problem, document: &SubtitleDocument) -> Option<usize> {
    let line = document.line(problem.line)?;
    let current = problem.against.is_empty()
        || problem_field_text(line, problem.field) == problem.against.as_slice();
    current.then(|| document.row(problem.line)).flatten()
}

pub struct ProblemsPanelView {
    focus_handle: FocusHandle,
    list_focus: FocusHandle,
    list_wants_focus: bool,
    panel_focused: Option<(AnyWindowHandle, Subscription)>,
    shown_in: Option<AnyWindowHandle>,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    problems_entity: Entity<ProblemsEntity>,
    editor_focus: Entity<EditorFocusEntity>,

    store: Problems,
    reading: ReadingProblemsSource,
    effects: EffectsProblemsSource,
    karaoke: KaraokeProblemsSource,
    page: Page,
    file: Option<(DocumentId, FileProblems)>,
    severity_filter: Option<ProblemSeverity>,
    source_filter: Option<String>,
    chosen_key: Option<String>,
    qc: QcModel,
    file_notes: FileNotes,
    note_kind: Option<NoteKind>,
    qc_editing: QcEditing,
    qc_exporting: bool,
    qc_export_done: bool,
    qc_export_section: bool,
    qc_message: Option<SharedString>,
    qc_message_task: Option<Task<()>>,
    qc_add_editor: Option<Entity<QcNoteEditor>>,
    qc_row_editor: Option<Entity<QcNoteEditor>>,
    qc_editor_subs: Vec<Subscription>,
    qc_messages: Entity<MessageHost>,
    synced_documents: (Option<DocumentId>, Vec<ReadKey>),
    shown_markers: Vec<ProblemMarker>,
    follow_queued: bool,
    made_changes: u64,
    session_subs: HashMap<DocumentId, Subscription>,
    listed: RefCell<Option<Rc<Listed>>>,
    list: ListState,
    list_shows: Option<(Rc<Listed>, QcEditing)>,
    list_width: Pixels,
    scroll_to_chosen: bool,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
    _external_sub: Subscription,
    _workspace_sub: Subscription,
    _made_sub: Subscription,
    _ready_sub: Subscription,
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
        let reading_settings = ReadingProblemsSettings::from_settings(
            settings.read(cx),
            workspace.read(cx).active_window(),
        );
        reading.set_settings(reading_settings, &mut store);
        let _i18n_sub = cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
            this.reading.invalidate_cache();
            this.effects.invalidate_cache();
            this.karaoke.invalidate_cache();
            this.listed.take();
            this.sync_sources(cx);
        });
        let _settings_sub = cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
            if affects_reading_problems(event) {
                this.sync_sources(cx);
            }
            this.publish_qc_marks(cx);
        });
        let external = external_problems(cx);
        let given = external.read(cx);
        given.copy_into(&given.keys(), &mut store);
        let _external_sub = cx.subscribe(
            &external,
            |this, external, changed: &ExternalProblemsChanged, cx| {
                external.read(cx).copy_into(&changed.0, &mut this.store);
                cx.notify();
            },
        );
        let _workspace_sub = cx.subscribe(&workspace, |this, _, _: &WorkspaceChanged, cx| {
            this.queue_follow(cx);
        });
        let made = GeneratedLinesStore::global(cx);
        let _made_sub = cx.subscribe(&made, |this, _, _: &GeneratedLinesChanged, cx| {
            this.made_changes += 1;
            cx.notify();
        });
        let _ready_sub = cx.subscribe(&made, |this, _, _: &GeneratedLinesReady, cx| {
            this.made_changes += 1;
            cx.notify();
        });
        let qc_messages = cx.new(|cx| MessageHost::new(i18n.clone(), cx));
        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            list_wants_focus: false,
            panel_focused: None,
            shown_in: None,
            workspace,
            settings,
            i18n,
            problems_entity,
            editor_focus,
            store,
            reading,
            effects: EffectsProblemsSource::new(),
            karaoke: KaraokeProblemsSource::default(),
            page: Page::Notes,
            file: None,
            severity_filter: None,
            source_filter: None,
            chosen_key: None,
            qc: QcModel::default(),
            file_notes: FileNotes::default(),
            note_kind: None,
            qc_editing: QcEditing::None,
            qc_exporting: false,
            qc_export_done: false,
            qc_export_section: false,
            qc_message: None,
            qc_message_task: None,
            qc_add_editor: None,
            qc_row_editor: None,
            qc_editor_subs: Vec::new(),
            qc_messages,
            synced_documents: (None, Vec::new()),
            shown_markers: Vec::new(),
            follow_queued: false,
            made_changes: 0,
            session_subs: HashMap::new(),
            listed: RefCell::new(None),
            list: ListState::new(0, ListAlignment::Top, LIST_OVERDRAW),
            list_shows: None,
            list_width: px(0.0),
            scroll_to_chosen: false,
            _i18n_sub,
            _settings_sub,
            _external_sub,
            _workspace_sub,
            _made_sub,
            _ready_sub,
        };
        panel.queue_follow(cx);
        panel
    }

    fn queue_follow(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.follow_queued, true) {
            return;
        }
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                this.follow_queued = false;
                this.follow_documents(cx);
            });
        });
    }

    fn follow_documents(&mut self, cx: &mut Context<Self>) {
        let sessions = self.open_sessions(cx);
        self.session_subs
            .retain(|id, _| sessions.iter().any(|(open, _)| open == id));
        for (id, session) in &sessions {
            self.session_subs.entry(*id).or_insert_with(|| {
                cx.subscribe(session, |this, _, event: &DocumentSessionChanged, cx| {
                    if event.diff.document {
                        this.queue_follow(cx);
                    }
                })
            });
        }
        self.sync_marked_sources(&sessions, cx);
        self.project_active(cx);
        self.read_file_problems(cx);
        self.refresh_qc(cx);
        self.publish_qc_marks(cx);
        cx.notify();
    }

    fn open_sessions(&self, cx: &App) -> Vec<(DocumentId, Entity<DocumentSessionEntity>)> {
        let ws = self.workspace.read(cx);
        ws.open_documents()
            .iter()
            .filter_map(|id| ws.session_entity(*id).map(|session| (*id, session)))
            .collect()
    }

    fn sync_marked_sources(
        &mut self,
        sessions: &[(DocumentId, Entity<DocumentSessionEntity>)],
        cx: &App,
    ) {
        let open: Vec<(DocumentId, &DocumentSession)> = sessions
            .iter()
            .map(|(id, session)| (*id, session.read(cx).session()))
            .collect();
        let i18n = self.i18n.read(cx).runtime();
        self.effects.sync_with(&open, &mut self.store, i18n);
        self.karaoke.sync_with(&open, &mut self.store, i18n);
    }

    fn publish_qc_marks(&self, cx: &mut App) {
        let hide_done = self.hide_done(cx);
        let i18n = self.i18n.read(cx);
        let mut marks = self.qc.marks(hide_done, |time, section, text| {
            let mut args = FluentArgs::new();
            args.set("arg1", time);
            args.set("arg2", section);
            args.set("arg3", text);
            i18n.format("qc-notes-text-826d23c5", &args)
        });
        for (line, note) in self.file_notes.marks() {
            let kind = i18n.get(kind_id(note.text.kind));
            let text = note.text.text_lines.join(" ");
            let said = format!("{kind}: {text}");
            marks.notes.entry(line).or_default().push(said);
        }
        self.problems_entity
            .update(cx, |entity, cx| entity.set_qc_marks(marks, cx));
    }

    pub fn problems(&self) -> &Problems {
        &self.store
    }

    pub fn sync_sources(&mut self, cx: &mut Context<Self>) {
        self.sync_sources_quietly(cx);
        cx.notify();
    }

    fn sync_when_documents_change(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let open: Vec<ReadKey> = ws
            .open_documents()
            .iter()
            .filter_map(|id| {
                ws.session_entity(*id)
                    .map(|s| ReadKey::of(*id, s.read(cx).session()))
            })
            .collect();
        let now = (ws.active_document(), open);
        if now != self.synced_documents {
            self.synced_documents = now;
            self.sync_sources_quietly(cx);
        }
    }

    fn sync_sources_quietly(&mut self, cx: &mut Context<Self>) {
        let reading_settings = ReadingProblemsSettings::from_settings(
            self.settings.read(cx),
            self.settings_window(cx),
        );
        self.reading.set_settings(reading_settings, &mut self.store);

        let sessions = self.open_sessions(cx);
        let refs: Vec<(DocumentId, &DocumentSession)> = sessions
            .iter()
            .map(|(id, ent)| (*id, ent.read(cx).session()))
            .collect();
        let i18n = self.i18n.read(cx).runtime();
        self.reading.sync_with(&refs, &mut self.store, i18n);
        self.sync_marked_sources(&sessions, cx);
        self.project_active(cx);
    }

    fn project_active(&mut self, cx: &mut App) {
        let painted_elsewhere = external_sources(cx);
        let markers = self
            .active_document(cx)
            .map(|(id, session)| {
                let document = session.read(cx).session().document();
                problem_markers(&self.store, id, document, &painted_elsewhere)
            })
            .unwrap_or_default();
        if markers == self.shown_markers {
            return;
        }
        self.shown_markers.clone_from(&markers);
        self.problems_entity.update(cx, |entity, cx| {
            entity.replace_source("problems", markers, cx);
        });
    }

    pub fn active_document(&self, cx: &App) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
        let ws = self.workspace.read(cx);
        let id = ws.active_document()?;
        let ent = ws.session_entity(id)?;
        Some((id, ent))
    }

    fn settings_window(&self, cx: &App) -> WindowId {
        self.workspace.read(cx).active_window()
    }

    pub fn set_severity_filter(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.severity_filter = id.and_then(severity_from_id);
        cx.notify();
    }

    pub fn set_source_filter(&mut self, source: Option<&str>, cx: &mut Context<Self>) {
        self.source_filter = source.filter(|s| !s.is_empty()).map(str::to_owned);
        cx.notify();
    }

    pub fn qc_sections_visible(&self) -> bool {
        self.source_filter.as_deref().is_none_or(|s| s == QC_SOURCE)
    }

    pub fn chosen_key(&self) -> Option<&str> {
        self.chosen_key.as_deref()
    }

    fn group_of(&self, entry: &ProblemListEntry, cx: &App) -> SharedString {
        let i18n = self.i18n.read(cx);
        if entry.kind == ProblemEntryKind::File {
            return entry.source_name.clone().into();
        }
        let session = self.active_document(cx);
        let line = entry.line_id.and_then(|id| {
            let document = session.as_ref()?.1.read(cx).document();
            document.line(id)
        });
        match line {
            Some(line) => {
                let text = String::from_utf8_lossy(&line.text);
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(entry.row as i64));
                args.set("arg2", FluentValue::from(text.as_ref()));
                i18n.format("qc-notes-line-26667938", &args)
            }
            None if entry.is_note() && self.page().is_some() => {
                i18n.get("qc-notes-whole-file").into_owned()
            }
            None => i18n.get("qc-notes-no-line-cd85d67e").into_owned(),
        }
        .into()
    }

    fn read_file_problems(&mut self, cx: &App) {
        let active = self.active_document(cx);
        let document = active
            .as_ref()
            .map(|(id, session)| (*id, session.read(cx).document()));
        self.file = match (self.file.take(), document) {
            (Some((of, file)), Some((id, document))) if of == id && file.is_of(document) => {
                Some((of, file))
            }
            (_, Some((id, document))) => FileProblems::of(document).map(|file| (id, file)),
            (_, None) => None,
        };
    }

    fn file(&self) -> Option<&FileProblems> {
        self.file.as_ref().map(|(_, file)| file)
    }

    fn file_problem(&self, index: usize) -> Option<&FileProblem> {
        self.file()?.list().get(index)
    }

    /// `None` when notes and problems share one list, as in every format but `.hss`.
    fn page(&self) -> Option<Page> {
        self.file.is_some().then_some(self.page)
    }

    /// The message id of the panel's title for the Document it shows.
    pub fn title_id(&self) -> &'static str {
        match self.page() {
            Some(_) => "qc-notes-notes-and-problems",
            None => "qc-notes-problems",
        }
    }

    fn turn_to(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            self.qc_exporting = false;
            self.qc_editing = QcEditing::None;
            self.chosen_key = None;
        }
        cx.notify();
    }

    /// Chooses the failure of `block`, which may be listed on another Line, or else the first problem of `line`.
    /// Without either the chosen one stays.
    pub(crate) fn show_problems(
        &mut self,
        line: Option<LineId>,
        block: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_all_of(Page::Problems, cx);
        let keys = block.map(made_problems::keys_of);
        let is_of_block =
            |entry: &ProblemListEntry| keys.as_ref().is_some_and(|it| entry.key.starts_with(it));
        let is_on_line =
            |entry: &ProblemListEntry| line.is_some() && entry.line_id == line && !entry.is_note();
        self.choose_first(
            &[
                &|entry| is_of_block(entry) && is_on_line(entry),
                &is_of_block,
                &is_on_line,
            ],
            cx,
        );
        self.reveal_chosen(window, cx);
    }

    /// Chooses the first note of `line`.
    pub(crate) fn show_notes(&mut self, line: LineId, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_qc(cx);
        self.show_all_of(Page::Notes, cx);
        self.note_kind = None;
        self.qc.section.clear();
        self.choose_first(
            &[&|entry| entry.is_note() && entry.line_id == Some(line)],
            cx,
        );
        self.reveal_chosen(window, cx);
    }

    fn show_all_of(&mut self, page: Page, cx: &mut Context<Self>) {
        self.read_file_problems(cx);
        self.turn_to(page, cx);
        self.severity_filter = None;
        self.source_filter = None;
    }

    fn choose_first(&mut self, choices: &[&dyn Fn(&ProblemListEntry) -> bool], cx: &App) {
        let listed = self.listed(cx);
        let entries = &listed.entries;
        let asked = choices
            .iter()
            .find_map(|is_asked| entries.iter().find(|entry| is_asked(entry)));
        if let Some(entry) = asked {
            self.chosen_key = Some(entry.key.clone());
        } else if self.chosen_key.is_none() {
            self.chosen_key = entries.first().map(|entry| entry.key.clone());
        }
    }

    fn reveal_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_to_chosen = true;
        self.focus_handle.focus(window, cx);
        self.list_wants_focus = true;
    }

    /// Shows the karaoke problems alone, or that there are none.
    pub(crate) fn show_karaoke_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_sources_quietly(cx);
        self.read_file_problems(cx);
        self.turn_to(Page::Problems, cx);
        self.severity_filter = None;
        self.source_filter = Some(KARAOKE_SOURCE.to_owned());
        self.chosen_key = self.listed(cx).entries.first().map(|it| it.key.clone());
        self.scroll_to_chosen = true;
        self.focus_handle.focus(window, cx);
        self.list_wants_focus = true;
    }

    fn has_no_karaoke_problems(&self, cx: &App) -> bool {
        self.source_filter.as_deref() == Some(KARAOKE_SOURCE)
            && self.active_document(cx).is_some()
            && self.listed(cx).entries.is_empty()
    }

    fn listed_from(&self, cx: &App) -> ListedFrom {
        ListedFrom {
            page: self.page(),
            document: self
                .active_document(cx)
                .map(|(id, session)| ReadKey::of(id, session.read(cx).session())),
            notes: self.qc.read_from(),
            made: self.made_changes,
            problems: self.store.generation(),
            kind: self.note_kind,
            section: self.qc.section.clone(),
            hide_done: self.hide_done(cx),
            source: self.source_filter.clone(),
            severity: self.severity_filter,
        }
    }

    fn listed(&self, cx: &App) -> Rc<Listed> {
        let from = self.listed_from(cx);
        let mut kept = self.listed.borrow_mut();
        match &*kept {
            Some(listed) if listed.from == from => listed.clone(),
            _ => kept.insert(Rc::new(self.list_entries(from, cx))).clone(),
        }
    }

    fn note_entry(row: QcRow, source_name: &str) -> ProblemListEntry {
        ProblemListEntry {
            key: format!("note:{}", row.index),
            kind: ProblemEntryKind::Note,
            line_id: row.line,
            row: row.row,
            severity: ProblemSeverity::Info,
            source: QC_SOURCE.to_owned(),
            source_name: source_name.to_owned(),
            message: row.text.clone(),
            text: row.text,
            section: row.section,
            note_index: Some(row.index),
            ms: row.ms,
            time_text: row.time_text,
            done: row.done,
            ..Default::default()
        }
    }

    fn file_entry(
        &self,
        index: usize,
        found: &FileProblem,
        file: &FileProblems,
        document: &SubtitleDocument,
        source_name: &str,
        i18n: &I18n,
    ) -> ProblemListEntry {
        let nearest = file.nearest_line(found, document);
        let row = |line| Some(document.row(line)? + 1);
        let around = nearest.filter(|_| found.about.is_none());
        let place = match &found.place {
            Some(place) => place_text(place, around, document, i18n),
            None => i18n.get("qc-notes-whole-file").into_owned(),
        };
        ProblemListEntry {
            key: format!("{FILE_SOURCE}:{index}"),
            kind: ProblemEntryKind::File,
            line_id: nearest.map(|nearest| nearest.line()),
            severity: severity_of(found.severity),
            source: FILE_SOURCE.to_owned(),
            source_name: source_name.to_owned(),
            message: sentence(found, found.about.and_then(row), i18n),
            place,
            file_problem: Some(index),
            repairs: include_repairs(found),
            ..Default::default()
        }
    }

    fn list_entries(&self, from: ListedFrom, cx: &App) -> Listed {
        let shows = |source: &str, severity: ProblemSeverity| {
            from.source.as_deref().is_none_or(|s| s == source)
                && from.severity.is_none_or(|s| s == severity)
        };
        let mut keyed: Vec<((usize, u8, i64), ProblemListEntry)> = Vec::new();
        let mut sources = Vec::new();
        let mut counts = [0usize; 4];
        let mut problems = 0usize;

        let rows = match from.page {
            Some(Page::Problems) => Vec::new(),
            Some(Page::Notes) if !self.shows_kind(NoteKind::Qc) => Vec::new(),
            _ => self.qc.rows(from.hide_done),
        };
        let file_notes = match from.page {
            Some(Page::Notes) => self.file_note_entries(from.hide_done, cx),
            _ => Vec::new(),
        };
        let notes = rows.len() + file_notes.len();
        keyed.extend(file_notes);
        if notes > 0 {
            let name = self.i18n.read(cx).get("qc-notes-qc-notes").into_owned();
            counts[2] = notes;
            if shows(QC_SOURCE, ProblemSeverity::Info) {
                keyed.extend(rows.into_iter().map(|row| {
                    let place = if row.row == 0 { usize::MAX } else { row.row };
                    ((place, 0, row.ms), Self::note_entry(row, &name))
                }));
            }
            sources.push(SourceCountChip {
                id: QC_SOURCE.to_owned(),
                name,
                count: notes,
            });
        }

        let active = self.active_document(cx);
        if let Some((id, session)) = active.filter(|_| from.page != Some(Page::Notes)) {
            let document = session.read(cx).document();
            if let Some(file) = self.file() {
                let i18n = self.i18n.read(cx).runtime();
                let name = i18n.get("qc-notes-the-file").into_owned();
                let of_text = file.list().iter().enumerate();
                let of_text = of_text.map(|(index, found)| {
                    self.file_entry(index, found, file, document, &name, i18n)
                });
                let of_blocks = made_problems::entries(id, document, &name, cx);
                let of_changes = made_problems::lost_change_entries(id, document, &name, cx);
                let of_groups = made_problems::split_entries(document, &name, i18n);
                let of_lines = of_blocks.into_iter().chain(of_changes);
                let mut found: Vec<_> = of_text.chain(of_lines).chain(of_groups).collect();
                found.sort_by_key(|entry| entry.severity != ProblemSeverity::Error);
                found.truncate(MOST_PROBLEMS_PER_DOCUMENT);
                problems = found.len();
                if !found.is_empty() {
                    sources.push(SourceCountChip {
                        id: FILE_SOURCE.to_owned(),
                        name,
                        count: problems,
                    });
                }
                for (index, entry) in found.into_iter().enumerate() {
                    counts[entry.severity as usize] += 1;
                    if shows(FILE_SOURCE, entry.severity) {
                        keyed.push(((0, 0, index as i64), entry));
                    }
                }
            }
            self.store.for_each(id.0, |held: &HeldProblem, name| {
                if held.source == QC_SOURCE {
                    return;
                }
                problems += 1;
                let problem = &held.problem;
                let Some(row) = row_of_problem(problem, document) else {
                    return;
                };
                counts[problem.severity as usize] += 1;
                match sources.iter_mut().find(|chip| chip.id == held.source) {
                    Some(chip) => chip.count += 1,
                    None => sources.push(SourceCountChip {
                        id: held.source.clone(),
                        name: name.to_owned(),
                        count: 1,
                    }),
                }
                if !shows(&held.source, problem.severity) {
                    return;
                }
                keyed.push((
                    (row + 1, 1, problem.from.unwrap_or(0) as i64),
                    ProblemListEntry {
                        key: held.id.clone(),
                        kind: ProblemEntryKind::Problem,
                        line_id: Some(problem.line),
                        row: row + 1,
                        severity: problem.severity,
                        source: held.source.clone(),
                        source_name: name.to_owned(),
                        message: problem.message.clone(),
                        fixes: problem.fixes.iter().map(|f| f.title.clone()).collect(),
                        ..Default::default()
                    },
                ));
            });
        }

        if from.source.as_deref() == Some(KARAOKE_SOURCE)
            && from.page != Some(Page::Notes)
            && !sources.iter().any(|chip| chip.id == KARAOKE_SOURCE)
        {
            sources.push(SourceCountChip {
                id: KARAOKE_SOURCE.to_owned(),
                name: self.i18n.read(cx).get("audio-karaoke").into_owned(),
                count: 0,
            });
        }

        keyed.sort_by_key(|(order, _)| *order);
        let entries: Vec<ProblemListEntry> = keyed.into_iter().map(|(_, entry)| entry).collect();
        let mut items = Vec::with_capacity(entries.len() * 2);
        for (at, entry) in entries.iter().enumerate() {
            if at == 0 || entries[at - 1].row != entry.row {
                items.push(ListedItem::Heading(at));
            }
            items.push(ListedItem::Row(at));
        }
        let severities = ["error", "warning", "info", "hint"]
            .into_iter()
            .zip(counts)
            .filter(|&(_, count)| count > 0)
            .map(|(id, count)| SeverityCountChip { id, count })
            .collect();
        Listed {
            from,
            entries,
            items,
            sources,
            severities,
            notes,
            problems,
        }
    }

    fn drop_stale_filters(&mut self, cx: &App) {
        let listed = self.listed(cx);
        if let Some(source) = &self.source_filter
            && !listed.sources.iter().any(|chip| chip.id == *source)
        {
            self.source_filter = None;
        }
        if let Some(severity) = self.severity_filter
            && !listed
                .severities
                .iter()
                .any(|chip| chip.id == severity_id(severity))
        {
            self.severity_filter = None;
        }
    }

    pub fn go_to(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some((document, session_entity)) = self.active_document(cx) else {
            return false;
        };
        let held = self.store.find(document.0, id).filter(|held| {
            held.source != QC_SOURCE
                && row_of_problem(&held.problem, session_entity.read(cx).document()).is_some()
        });
        let Some(line_id) = held.map(|held| held.problem.line) else {
            return false;
        };
        self.select_line(line_id, cx);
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

    fn row_bounds(&self, listed: &Listed, row: usize) -> Option<Bounds<Pixels>> {
        let item = listed.item_of(row)?;
        let view = self.list.viewport_bounds();
        let shown = |bounds: &Bounds<Pixels>| bounds.intersects(&view);
        self.list
            .bounds_for_item(item)
            .filter(shown)
            .or_else(|| {
                self.list.scroll_to_reveal_item(item);
                self.list.bounds_for_item(item)
            })
            .or(Some(Bounds::new(
                view.origin,
                size(view.size.width, ROW_HEIGHT),
            )))
    }

    fn open_fix_menu(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let Some(row) = listed.position(Some(key)) else {
            return;
        };
        let entry = &listed.entries[row];
        if entry.kind != ProblemEntryKind::Problem {
            return;
        }
        self.chosen_key = Some(entry.key.clone());
        cx.notify();
        let Some(bounds) = self.row_bounds(&listed, row) else {
            return;
        };
        let mut items: Vec<MenuItem> = entry
            .fixes
            .iter()
            .enumerate()
            .map(|(fix, title)| fix_menu_row(title.clone(), entry.source_name.clone(), fix))
            .collect();
        if items.is_empty() {
            items.push(
                MenuItem::literal(FIX_MENU_ROW, self.tr("qc-notes-no-quick-fixes", cx))
                    .icon("edit")
                    .enabled(false)
                    .into(),
            );
        }
        let panel = cx.entity().downgrade();
        let problem = entry.key.clone();
        let spec = ContextMenuSpec::new(bounds.bottom_left(), items)
            .below(bounds)
            .on_activate(move |_, args, _, cx| {
                let Some(fix) = args.get("fix").and_then(|fix| fix.as_u64()) else {
                    return false;
                };
                panel
                    .update(cx, |this, cx| {
                        if !this.apply_quick_fix(&problem, fix as usize, cx) {
                            let said = this.tr("qc-notes-the-fix-could-not-be", cx);
                            this.say(said, cx);
                        }
                    })
                    .is_ok()
            });
        show_context_menu(window, cx, spec);
    }

    fn say_no_quick_fix(&self, reason: &str, cx: &mut Context<Self>) {
        let notice = LogNoticeRequest::new(
            LogSeverity::Info,
            self.tr("qc-notes-quick-fix", cx).to_string(),
            self.tr(reason, cx).to_string(),
        );
        post_notice(cx, notice);
    }

    fn quick_fix_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let chosen = listed
            .position(self.chosen_key())
            .map(|row| &listed.entries[row]);
        match chosen.map_or(0, |entry| entry.fixes.len()) {
            0 => self.say_no_quick_fix("qc-notes-the-chosen-row-has-no", cx),
            1 => {
                self.apply_alt_enter_on_chosen(cx);
            }
            _ => {
                if let Some(entry) = chosen {
                    self.open_fix_menu(&entry.key, window, cx);
                }
            }
        }
    }

    fn refresh_qc(&mut self, cx: &App) {
        let target = self.active_document(cx);
        let session = target
            .as_ref()
            .map(|(id, ent)| (*id, ent.read(cx).session()));
        let target = session.map(|(id, s)| (ReadKey::of(id, s), s.document()));
        let edited = match self.qc_editing {
            QcEditing::Note(index) => self.qc.notes().get(index).cloned(),
            _ => None,
        };
        let edited_file_note = match self.qc_editing {
            QcEditing::FileNote(index) => self.file_notes.id_at(index),
            _ => None,
        };
        let same_document = self.qc.document() == target.map(|(key, _)| key.document());
        let adding = self.qc_add_editor.as_ref();
        let adds_to_hss = adding.is_some_and(|editor| editor.read(cx).has_choice());
        self.qc.read(target);
        self.file_notes.read(target);
        self.qc_editing = match self.qc_editing {
            QcEditing::New if same_document || !adds_to_hss => QcEditing::New,
            QcEditing::Note(index) if same_document => edited
                .and_then(|note| self.qc.place_of(&note, index))
                .map_or(QcEditing::None, QcEditing::Note),
            QcEditing::FileNote(_) if same_document => edited_file_note
                .and_then(|id| self.file_notes.place_of(&id))
                .map_or(QcEditing::None, QcEditing::FileNote),
            _ => QcEditing::None,
        };
    }

    pub fn qc_editable(&self, cx: &App) -> bool {
        add_qc_note_availability(cx) == CommandAvailability::Enabled
    }

    pub fn hide_done(&self, cx: &App) -> bool {
        self.settings
            .read(cx)
            .boolean(ids::QC_NOTES_HIDE_DONE, self.settings_window(cx))
    }

    fn set_hide_done(&mut self, hide: bool, cx: &mut Context<Self>) {
        self.settings.update(cx, |s, cx| {
            let _ = s.set(ids::QC_NOTES_HIDE_DONE, hide, cx);
        });
        cx.notify();
    }

    fn last_section(&self, cx: &App) -> String {
        let section = self
            .settings
            .read(cx)
            .text(ids::QC_NOTES_LAST_SECTION, self.settings_window(cx));
        if section.is_empty() {
            String::from_utf8_lossy(QC_GENERAL_SECTION).into_owned()
        } else {
            section
        }
    }

    fn line_start(&self, cx: &App) -> Option<i64> {
        let (_, entity) = self.active_document(cx)?;
        let session = entity.read(cx).session();
        let active = session.selection().active?;
        let line = session.document().line(active)?;
        Some(line.start.value.microseconds() / 1000)
    }

    fn video_ms(&self, cx: &App) -> Option<i64> {
        let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
        media.timeline().video_path()?;
        Some(match media.current_frame() {
            Some(frame) => media.timeline().ms_at_frame(frame)?,
            None => media.position_ms(Instant::now()),
        })
    }

    fn add_time(&self, cx: &App) -> i64 {
        self.video_ms(cx)
            .unwrap_or_else(|| self.line_start(cx).unwrap_or(0).max(0))
    }

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.qc_message = Some(text.into());
        self.qc_message_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(8000))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.qc_message = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn write_qc_notes(
        &mut self,
        notes: Vec<QcNote>,
        step: &str,
        current: Option<QcNote>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.qc_editable(cx) {
            return false;
        }
        let Some((doc_id, session_entity)) = self.active_document(cx) else {
            return false;
        };
        let mut notes: Vec<QcNote> = notes.into_iter().map(normalised_qc_note).collect();
        notes.sort_by_key(|n| n.ms);
        let current = current.map(normalised_qc_note);
        if notes == self.qc.notes() {
            if current.is_some() {
                self.qc.set_current(current);
                self.publish_qc_marks(cx);
            }
            cx.notify();
            return true;
        }
        let step = step.to_owned();
        let ok = session_entity.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                let rev = session.revision();
                session
                    .run(Command::new(
                        step.as_bytes(),
                        rev,
                        BTreeSet::new(),
                        false,
                        |doc| set_document_qc_notes(doc, notes),
                    ))
                    .is_ok()
            })
        });
        if ok {
            if current.is_some() {
                self.qc.set_current(current);
            }
            let doc = session_entity.read(cx).document().clone();
            self.store.refresh(doc_id.0, &doc);
            self.refresh_qc(cx);
            self.publish_qc_marks(cx);
            cx.notify();
        }
        ok
    }

    fn remember_section(&mut self, section: &[u8], cx: &mut Context<Self>) {
        let section = String::from_utf8_lossy(section).into_owned();
        self.settings.update(cx, |s, cx| {
            let _ = s.set(ids::QC_NOTES_LAST_SECTION, section, cx);
        });
    }

    pub fn add_qc_note(
        &mut self,
        ms: i64,
        section: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.add_qc_note_as(ms, section, text, false, cx)
    }

    fn add_qc_note_as(
        &mut self,
        ms: i64,
        section: &str,
        text: &str,
        done: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let note = normalised_qc_note(QcNote {
            ms: ms.max(0),
            section: section.as_bytes().to_vec(),
            done,
            text: text.as_bytes().to_vec(),
        });
        if note.text.is_empty() {
            return false;
        }
        let mut notes = self.qc.notes().to_vec();
        notes.push(note.clone());
        if !self.write_qc_notes(notes, "Add QC note", Some(note.clone()), cx) {
            return false;
        }
        self.remember_section(&note.section, cx);
        true
    }

    fn edit_qc_note(
        &mut self,
        index: usize,
        ms: i64,
        section: &str,
        text: &str,
        done: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if index >= self.qc.total() {
            return false;
        }
        let note = normalised_qc_note(QcNote {
            ms: ms.max(0),
            section: section.as_bytes().to_vec(),
            done,
            text: text.as_bytes().to_vec(),
        });
        if note.text.is_empty() {
            return false;
        }
        let mut notes = self.qc.notes().to_vec();
        notes[index] = note.clone();
        if !self.write_qc_notes(notes, "Edit QC note", Some(note.clone()), cx) {
            return false;
        }
        self.remember_section(&note.section, cx);
        true
    }

    fn set_qc_done(&mut self, index: usize, done: bool, cx: &mut Context<Self>) -> bool {
        let mut notes = self.qc.notes().to_vec();
        let Some(note) = notes.get_mut(index) else {
            return false;
        };
        note.done = done;
        let current = note.clone();
        self.write_qc_notes(notes, "Mark QC note done", Some(current), cx)
    }

    fn remove_qc_note(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let mut notes = self.qc.notes().to_vec();
        if index >= notes.len() {
            return false;
        }
        notes.remove(index);
        let edited = self.qc_editing == QcEditing::Note(index);
        let ok = self.write_qc_notes(notes, "Delete QC note", None, cx);
        self.list_wants_focus |= ok;
        if ok && edited {
            self.qc_editing = QcEditing::None;
        }
        ok
    }

    pub fn remove_all_qc_notes(&mut self, cx: &mut Context<Self>) -> bool {
        self.write_qc_notes(Vec::new(), "Delete QC notes", None, cx)
    }

    pub(crate) fn delete_all_qc_notes(&mut self, cx: &mut Context<Self>) {
        self.refresh_qc(cx);
        let Some((_, session)) = self.active_document(cx) else {
            return;
        };
        let count = self.qc.total();
        if !self.remove_all_qc_notes(cx) {
            if let Some(reason) = refused_edit_key(session.read(cx).session()) {
                self.say(self.tr(reason, cx), cx);
            }
            return;
        }
        if count > 0 {
            let title = self.tr("qc-notes-delete-all-notes", cx);
            let text = self.tr_count("qc-notes-deleted-qc-note-s", count, cx);
            post_undo_notice(&session, title, text, cx);
        }
    }

    pub fn mark_all_qc_notes_not_done(&mut self, cx: &mut Context<Self>) -> bool {
        self.refresh_qc(cx);
        let notes = self
            .qc
            .notes()
            .iter()
            .cloned()
            .map(|mut n| {
                n.done = false;
                n
            })
            .collect();
        self.write_qc_notes(notes, "Mark QC notes not done", None, cx)
    }

    fn select_line(&self, line: LineId, cx: &mut Context<Self>) {
        let Some((document, session_entity)) = self.active_document(cx) else {
            return;
        };
        session_entity.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(line),
                    selected: BTreeSet::from([line]),
                    anchor: Some(line),
                    extent: Some(line),
                },
                cx,
            );
        });
        show_line_in_grid(document, line, cx);
    }

    fn go_to_note(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some((line, seek)) = self.qc.target_of(index) else {
            return false;
        };
        self.publish_qc_marks(cx);
        if let Some(line) = line {
            self.select_line(line, cx);
        }
        if self.video_ms(cx).is_some()
            && let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone())
        {
            media.update(cx, |m, cx| {
                m.seek_ms(seek, Instant::now(), cx);
            });
        }
        cx.notify();
        true
    }

    pub fn go_to_entry(&mut self, entry: &ProblemListEntry, cx: &mut Context<Self>) {
        self.chosen_key = Some(entry.key.clone());
        if entry.file_note.is_some() {
            return self.go_to_file_note(entry, cx);
        }
        match (entry.note_index, entry.kind) {
            (Some(index), _) => {
                self.go_to_note(index, cx);
            }
            (None, ProblemEntryKind::File) => {
                if let Some(line) = entry.line_id {
                    self.select_line(line, cx);
                }
            }
            (None, _) => {
                self.go_to(&entry.key, cx);
            }
        }
        cx.notify();
    }

    pub fn step_qc_note(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        self.refresh_qc(cx);
        let hide_done = self.hide_done(cx);
        let from = self.add_time(cx);
        if let Some(index) = self.qc.step(forward, from, hide_done)
            && self.go_to_note(index, cx)
        {
            self.turn_to(Page::Notes, cx);
            self.chosen_key = Some(format!("note:{index}"));
            return true;
        }
        let text = self
            .i18n
            .read(cx)
            .get("qc-notes-no-more-notes")
            .into_owned();
        self.say(text, cx);
        false
    }

    fn editor_text(&self, cx: &App) -> QcEditorText {
        let i18n = self.i18n.read(cx);
        let t = |id: &str| SharedString::from(i18n.get(id).into_owned());
        QcEditorText {
            time: t("qc-notes-time"),
            video_time: t("qc-notes-video-time"),
            line_start: t("qc-notes-line-start"),
            section: t("qc-notes-section"),
            note: t("qc-notes-note"),
            done: t("qc-notes-done-a7936be8"),
            delete: t("qc-notes-delete"),
            hint: t("qc-notes-ctrl-enter-saves-esc-cancels"),
            cancel: t("qc-notes-cancel"),
            add_note: t("qc-notes-add-note"),
            save: t("qc-notes-save"),
            cancel_tip: t("qc-notes-cancel-esc"),
            add_tip: t("qc-notes-add-note-ctrl-enter"),
            save_tip: t("qc-notes-save-ctrl-enter"),
            kind: t("qc-notes-kind"),
            kind_note: t(kind_id(NoteKind::Note)),
            kind_qc: t(kind_id(NoteKind::Qc)),
            about: t("qc-notes-for"),
            about_time: t("qc-notes-for-a-time"),
            whole_file: t("qc-notes-the-file"),
        }
    }

    fn ensure_editor(
        &mut self,
        adding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<QcNoteEditor> {
        let slot = if adding {
            &self.qc_add_editor
        } else {
            &self.qc_row_editor
        };
        if let Some(editor) = slot {
            return editor.clone();
        }
        let tr = self.editor_text(cx);
        let placeholder = SharedString::from(
            self.i18n
                .read(cx)
                .get("qc-notes-what-needs-fixing")
                .into_owned(),
        );
        let editor = cx.new(|cx| QcNoteEditor::new(adding, tr, placeholder, window, cx));
        let sub = cx.subscribe(&editor, move |this, _, event: &QcEditorEvent, cx| {
            this.on_editor_event(adding, event, cx);
        });
        self.qc_editor_subs.push(sub);
        if adding {
            self.qc_add_editor = Some(editor.clone());
        } else {
            self.qc_row_editor = Some(editor.clone());
        }
        editor
    }

    fn on_editor_event(&mut self, adding: bool, event: &QcEditorEvent, cx: &mut Context<Self>) {
        match event {
            QcEditorEvent::Save {
                ms,
                section,
                text,
                done,
                choice,
            } => {
                if let Some(choice) = choice {
                    let editing = self.qc_editing;
                    if self.save_chosen_note(*ms, section, text, *done, choice, cx) {
                        self.stop_editing(cx);
                    } else {
                        self.qc_editing = editing;
                    }
                    return;
                }
                let saved = match (adding, self.qc_editing) {
                    (true, _) => self.add_qc_note(*ms, section, text, cx),
                    (false, QcEditing::Note(index)) => {
                        self.edit_qc_note(index, *ms, section, text, *done, cx)
                    }
                    _ => false,
                };
                if saved {
                    if let Some(index) = self.qc.current(self.hide_done(cx)) {
                        self.chosen_key = Some(format!("note:{index}"));
                    }
                    self.stop_editing(cx);
                }
            }
            QcEditorEvent::Cancel => self.stop_editing(cx),
            QcEditorEvent::Remove => {
                match self.qc_editing {
                    QcEditing::Note(index) => self.remove_qc_note(index, cx),
                    QcEditing::FileNote(index) => self.delete_file_note(index, cx),
                    QcEditing::None | QcEditing::New => false,
                };
            }
        }
    }

    fn sections_for_editor(&self) -> Vec<String> {
        self.qc.sections().into_iter().map(|s| s.name).collect()
    }

    pub fn start_adding(&mut self, ms: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_qc(cx);
        if !self.qc_editable(cx) {
            return;
        }
        self.turn_to(Page::Notes, cx);
        self.qc_exporting = false;
        self.qc_editing = QcEditing::New;
        let ms = ms
            .filter(|ms| *ms >= 0)
            .unwrap_or_else(|| self.add_time(cx));
        let section = self.last_section(cx);
        let sections = self.sections_for_editor();
        let line_ms = self.line_start(cx);
        let video_ms = self.video_ms(cx);
        let choice = self.new_choice(cx);
        let editor = self.ensure_editor(true, window, cx);
        editor.update(cx, |e, cx| {
            e.load(
                ms, &section, "", false, sections, line_ms, video_ms, choice, window, cx,
            )
        });
        cx.notify();
    }

    fn start_editing(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.qc_editable(cx) {
            return;
        }
        let Some(note) = self.qc.notes().get(index).cloned() else {
            return;
        };
        self.qc_exporting = false;
        self.chosen_key = Some(format!("note:{index}"));
        self.qc_editing = QcEditing::Note(index);
        let sections = self.sections_for_editor();
        let line_ms = self.line_start(cx);
        let video_ms = self.video_ms(cx);
        let editor = self.ensure_editor(false, window, cx);
        let section = String::from_utf8_lossy(&note.section).into_owned();
        let choice = self.timed_qc_choice(cx);
        let text = String::from_utf8_lossy(&note.text).replace("\\N", "\n");
        editor.update(cx, |e, cx| {
            e.load(
                note.ms, &section, &text, note.done, sections, line_ms, video_ms, choice, window,
                cx,
            )
        });
        cx.notify();
    }

    fn is_listed(&self, cx: &App) -> bool {
        if self.has_no_karaoke_problems(cx) {
            return false;
        }
        let has_notes = self.page() != Some(Page::Problems) && self.notes_total() > 0;
        has_notes || self.listed(cx).problems > 0
    }

    fn give_list_the_focus(&mut self, listed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let shown_in = window.window_handle();
        if !matches!(&self.panel_focused, Some((followed, _)) if *followed == shown_in) {
            let focused = cx.on_focus(&self.focus_handle, window, |this, window, cx| {
                if this.is_listed(cx) {
                    this.list_focus.focus(window, cx);
                }
            });
            self.panel_focused = Some((shown_in, focused));
        }
        let wanted = std::mem::take(&mut self.list_wants_focus);
        if listed && wanted {
            let list = self.list_focus.clone();
            window.defer(cx, move |window, cx| list.focus(window, cx));
        } else if !listed && self.list_focus.is_focused(window) {
            let panel = self.focus_handle.clone();
            window.defer(cx, move |window, cx| panel.focus(window, cx));
        }
    }

    fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.qc_editing = QcEditing::None;
        self.list_wants_focus = true;
        cx.notify();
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
            "count": self.listed(cx).entries.len(),
        }));
        state
    }
}

impl Panel for ProblemsPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tr(self.title_id(), cx)
    }
}

impl ProblemsPanelView {
    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn tr_with(&self, id: &str, cx: &App, set: impl FnOnce(&mut FluentArgs)) -> String {
        let mut args = FluentArgs::new();
        set(&mut args);
        self.i18n.read(cx).format(id, &args)
    }

    fn tr_count(&self, id: &str, count: usize, cx: &App) -> String {
        self.tr_with(id, cx, |a| a.set("count", FluentValue::from(count as i64)))
    }

    fn clipboard_has_notes(cx: &App) -> bool {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_some_and(|text| !parse_qc_note_text(text.as_bytes()).is_empty())
    }

    fn import_qc_text(&mut self, text: &[u8], name: &str, cx: &mut Context<Self>) {
        self.refresh_qc(cx);
        let incoming = parse_qc_note_text(text);
        if incoming.is_empty() {
            let said = if name.is_empty() {
                self.tr("qc-notes-the-clipboard-has-no-notes", cx)
                    .to_string()
            } else {
                let name = name.to_owned();
                self.tr_with("qc-notes-has-no-notes-a-note", cx, |a| {
                    a.set("arg1", FluentValue::from(name))
                })
            };
            self.say(said, cx);
            return;
        }
        let existing = self.qc.total();
        if existing == 0 {
            self.finish_qc_import(&incoming, false, cx);
            return;
        }
        let mut sections: Vec<&[u8]> = Vec::new();
        for note in &incoming {
            if !sections.contains(&note.section.as_slice()) {
                sections.push(&note.section);
            }
        }
        let sections = sections.len();
        let duplicates = import_qc_notes(self.qc.notes().to_vec(), &incoming, false).skipped;
        let count = incoming.len();
        let source = if name.is_empty() {
            self.tr("qc-notes-the-clipboard", cx).to_string()
        } else {
            name.to_owned()
        };
        let text = [
            self.tr_with("qc-notes-has-note-s", cx, |a| {
                a.set("arg1", FluentValue::from(source));
                a.set("count", FluentValue::from(count as i64));
            }),
            self.tr_count("qc-notes-in-section-s", sections, cx),
            self.tr_count("qc-notes-this-file-already-has-note", existing, cx),
        ]
        .join(" ");
        let spec = MessageBoxSpec {
            title: self.tr("qc-notes-import-qc-notes", cx).to_string(),
            text,
            detail: (duplicates > 0)
                .then(|| self.tr_count("qc-notes-adding-skips-note-s-that", duplicates, cx)),
            choices: vec![
                MessageChoice::new(
                    "add",
                    self.tr_count("qc-notes-add-note-s", count - duplicates, cx),
                    MessageChoiceRole::Accept,
                    true,
                ),
                MessageChoice::new(
                    "replace",
                    self.tr("qc-notes-replace-the-notes-in-this", cx)
                        .to_string(),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    self.tr("qc-notes-cancel", cx).to_string(),
                    MessageChoiceRole::Reject,
                    false,
                ),
            ],
            ..Default::default()
        };
        let panel = cx.entity().downgrade();
        self.qc_messages.update(cx, |host, cx| {
            host.ask(
                spec,
                Some(Box::new(move |outcome, _, cx| {
                    let replace = match outcome.choice_id.as_str() {
                        "add" => false,
                        "replace" => true,
                        _ => return,
                    };
                    let _ = panel.update(cx, |p, cx| p.finish_qc_import(&incoming, replace, cx));
                })),
                cx,
            )
        });
    }

    fn finish_qc_import(&mut self, incoming: &[QcNote], replace: bool, cx: &mut Context<Self>) {
        let result = import_qc_notes(self.qc.notes().to_vec(), incoming, replace);
        if !self.write_qc_notes(result.notes, "Import QC notes", None, cx) {
            return;
        }
        let mut said = self.tr_count("qc-notes-imported-note-s", result.added, cx);
        if result.skipped > 0 {
            said.push(' ');
            said.push_str(&self.tr_count("qc-notes-were-already-in-the-file", result.skipped, cx));
        }
        let lineless = self
            .qc
            .rows(self.hide_done(cx))
            .iter()
            .filter(|r| r.row == 0)
            .count();
        if lineless > 0 {
            said.push(' ');
            said.push_str(&self.tr_count("qc-notes-note-s-have-no-line", lineless, cx));
        }
        self.say(said, cx);
    }

    fn import_qc_file(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let error = match read_notes_file(path) {
            Ok(Some(text)) => return self.import_qc_text(&text, &name, cx),
            Ok(None) => self.tr_count(
                "documents-the-file-is-larger-than",
                MAX_TEXT_IMPORT_SIZE >> 20,
                cx,
            ),
            Err(error) => error.to_string(),
        };
        let said = self.tr_with("qc-notes-could-not-be-read", cx, |a| {
            a.set("arg1", FluentValue::from(name));
            a.set("arg2", FluentValue::from(error));
        });
        self.say(said, cx);
    }

    pub(crate) fn open_qc_import(&mut self, cx: &mut Context<Self>) {
        choose_notes_file(cx, |path, cx| {
            if let Some(panel) = qc_notes_panel(cx) {
                panel.update(cx, |p, cx| p.import_qc_file(&path, cx));
            }
        });
    }

    pub(crate) fn import_qc_clipboard(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        self.import_qc_text(text.as_bytes(), "", cx);
    }

    pub(crate) fn open_qc_export(&mut self, cx: &mut Context<Self>) {
        self.refresh_qc(cx);
        self.turn_to(Page::Notes, cx);
        self.qc_editing = QcEditing::None;
        self.qc_exporting = true;
        self.qc_export_done = false;
        self.qc_export_section = !self.qc.section.is_empty();
        cx.notify();
    }

    fn qc_export_only_section(&self) -> bool {
        !self.qc.section.is_empty() && self.qc_export_section
    }

    fn qc_export_count(&self) -> usize {
        let only_section = self.qc_export_only_section();
        self.qc
            .sections()
            .into_iter()
            .filter(|s| !only_section || s.name == self.qc.section)
            .map(|s| if self.qc_export_done { s.count } else { s.open })
            .sum()
    }

    fn start_qc_export(&mut self, cx: &mut Context<Self>) {
        let prompt = self.tr("qc-notes-export-qc-notes", cx).to_string();
        save_notes_file(prompt, cx, |path, cx| {
            if let Some(panel) = qc_notes_panel(cx) {
                panel.update(cx, |p, cx| p.export_qc_to(&path, cx));
            }
        });
    }

    fn export_qc_to(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.refresh_qc(cx);
        let include_done = self.qc_export_done;
        let only_section = self.qc_export_only_section();
        let chosen: Vec<QcNote> = self
            .qc
            .notes()
            .iter()
            .filter(|note| {
                (include_done || !note.done)
                    && (!only_section || String::from_utf8_lossy(&note.section) == self.qc.section)
            })
            .cloned()
            .collect();
        let count = chosen.len();
        let text = format_qc_note_text(&chosen);
        match std::fs::write(path, text) {
            Ok(()) => {
                self.qc_exporting = false;
                let said = self.tr_count("qc-notes-exported-note-s", count, cx);
                self.say(said, cx);
            }
            Err(_) => {
                let said = self.tr("qc-notes-the-notes-could-not-be", cx);
                self.say(said, cx);
            }
        }
    }

    fn set_note_done(
        &mut self,
        timed: Option<usize>,
        file: Option<usize>,
        done: bool,
        cx: &mut Context<Self>,
    ) {
        match (timed, file) {
            (Some(index), _) => self.set_qc_done(index, done, cx),
            (None, Some(index)) => self.set_file_note_done(index, done, cx),
            (None, None) => false,
        };
    }

    fn edit_note(
        &mut self,
        timed: Option<usize>,
        file: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (timed, file) {
            (Some(index), _) => self.start_editing(index, window, cx),
            (None, Some(index)) => self.start_editing_file_note(index, window, cx),
            (None, None) => {}
        }
    }

    fn choose_entry(&mut self, key: String, cx: &mut Context<Self>) {
        self.chosen_key = Some(key);
        self.scroll_to_chosen = true;
        cx.notify();
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let entries = &listed.entries;
        if entries.is_empty() {
            return;
        }
        let row = listed.position(self.chosen_key());
        let chosen = row.map(|r| entries[r].clone());
        let note = chosen.as_ref().filter(|entry| entry.is_note());
        let refs = note.map(|entry| (entry.note_index, entry.file_note, entry.done));
        let at = |r: isize| {
            entries[r.clamp(0, entries.len() as isize - 1) as usize]
                .key
                .clone()
        };
        let ks = &event.keystroke;
        match ks.key.as_str() {
            "down" | "up" => {
                let step = if ks.key == "down" { 1 } else { -1 };
                let key = at(row.map_or(0, |r| r as isize + step));
                self.choose_entry(key, cx);
            }
            "menu"
                if chosen
                    .as_ref()
                    .is_some_and(|e| e.kind == ProblemEntryKind::Problem) =>
            {
                if let Some(entry) = chosen {
                    self.open_fix_menu(&entry.key, window, cx);
                }
            }
            "enter" if chosen.is_some() && !ks.modifiers.alt => {
                if let Some(entry) = chosen {
                    self.go_to_entry(&entry, cx);
                }
            }
            "space" if note.is_some() => {
                if let Some((timed, file, done)) = refs {
                    self.set_note_done(timed, file, !done, cx);
                }
            }
            "f2" if note.is_some() => {
                if let Some((timed, file, _)) = refs {
                    self.edit_note(timed, file, window, cx);
                }
            }
            "delete" if note.is_some() => {
                match refs {
                    Some((Some(index), _, _)) => self.remove_qc_note(index, cx),
                    Some((None, Some(index), _)) => self.delete_file_note(index, cx),
                    _ => false,
                };
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn chip_row(&self, cx: &App) -> Div {
        let dir = self.i18n.read(cx).direction();
        div()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .font_features(tabular_figures())
    }

    fn severity_chips(&self, c: &ControlColours, cx: &mut Context<Self>) -> Div {
        let listed = self.listed(cx);
        let mut row = self.chip_row(cx).child(PillChip::new(
            PillChipSpec {
                id: "problemsSeverityAll".into(),
                label: self.tr("qc-notes-all", cx),
                count: Some(listed.problems.to_string().into()),
                on: self.severity_filter.is_none(),
                dot: None,
            },
            cx.listener(|this, _, _, cx| this.set_severity_filter(None, cx)),
        ));
        for chip in &listed.severities {
            let name = self.tr(
                match chip.id {
                    "error" => "qc-notes-errors",
                    "warning" => "qc-notes-warnings",
                    "info" => "qc-notes-info-df9ad8d6",
                    _ => "qc-notes-hints",
                },
                cx,
            );
            let on = self.severity_filter.map(severity_id) == Some(chip.id);
            let id = chip.id;
            row = row.child(PillChip::new(
                PillChipSpec {
                    id: ElementId::from((ElementId::from("problemsSeverity"), id)),
                    label: name,
                    count: Some(chip.count.to_string().into()),
                    on,
                    dot: Some(severity_ink(id, c)),
                },
                cx.listener(move |this, _, _, cx| {
                    this.set_severity_filter((!on).then_some(id), cx)
                }),
            ));
        }
        row
    }

    fn source_chips(&self, cx: &mut Context<Self>) -> Div {
        let listed = self.listed(cx);
        let mut row = self.chip_row(cx).child(PillChip::new(
            PillChipSpec {
                id: "problemsSourceAll".into(),
                label: self.tr("qc-notes-all-sources", cx),
                count: None,
                on: self.source_filter.is_none(),
                dot: None,
            },
            cx.listener(|this, _, _, cx| this.set_source_filter(None, cx)),
        ));
        for chip in &listed.sources {
            let on = self.source_filter.as_deref() == Some(chip.id.as_str());
            let id = chip.id.clone();
            row = row.child(PillChip::new(
                PillChipSpec {
                    id: ElementId::from((ElementId::from("problemsSource"), chip.id.clone())),
                    label: chip.name.clone().into(),
                    count: Some(chip.count.to_string().into()),
                    on,
                    dot: None,
                },
                cx.listener(move |this, _, _, cx| {
                    this.set_source_filter((!on).then_some(id.as_str()), cx)
                }),
            ));
        }
        row
    }

    fn section_chips(&self, hide_done: bool, c: &ControlColours, cx: &mut Context<Self>) -> Div {
        let all = format!("{}  {}", self.tr("qc-notes-all", cx), self.qc.total());
        let mut row = self.chip_row(cx).child(filter_chip(
            "qcNotesSectionAll",
            all.into(),
            self.qc.section.is_empty(),
            c,
            cx.listener(|this, _, _, cx| {
                this.qc.section.clear();
                this.publish_qc_marks(cx);
                cx.notify();
            }),
        ));
        for section in self.qc.sections() {
            let count = if hide_done && section.open != section.count {
                let (open, count) = (section.open as i64, section.count as i64);
                self.tr_with("qc-notes-of", cx, |a| {
                    a.set("arg1", FluentValue::from(open));
                    a.set("arg2", FluentValue::from(count));
                })
            } else {
                section.count.to_string()
            };
            let on = self.qc.section == section.name;
            let name = section.name.clone();
            row = row.child(filter_chip(
                ElementId::from((ElementId::from("qcNotesSection"), section.name.clone())),
                format!("{}  {count}", section.name).into(),
                on,
                c,
                cx.listener(move |this, _, _, cx| {
                    this.qc.section = if on { String::new() } else { name.clone() };
                    this.publish_qc_marks(cx);
                    cx.notify();
                }),
            ));
        }
        row
    }

    fn spoken_entry(&self, entry: &ProblemListEntry, cx: &App) -> String {
        let word = |id: &str| self.tr(id, cx).to_string();
        let line = if entry.row > 0 {
            self.tr_with("qc-notes-line-4b03238c", cx, |a| {
                a.set("arg1", FluentValue::from(entry.row.to_string()));
            })
        } else {
            word("qc-notes-no-line-3334412b")
        };
        match entry.kind {
            ProblemEntryKind::Note => {
                let done = word(if entry.done {
                    "qc-notes-done-e7ee4e3d"
                } else {
                    "qc-notes-not-done"
                });
                if entry.file_note.is_some() {
                    let kind = entry.place.clone();
                    return [kind, line, entry.text.clone(), done].join(", ");
                }
                let (time, section) = (entry.time_text.clone(), entry.section.clone());
                [time, section, line, entry.text.clone(), done].join(", ")
            }
            ProblemEntryKind::Problem => {
                let severity = word(severity_word(entry.severity));
                let (message, source) = (entry.message.clone(), entry.source_name.clone());
                [line, severity, message, source].join(", ")
            }
            ProblemEntryKind::File => {
                let severity = word(severity_word(entry.severity));
                [severity, entry.place.clone(), entry.message.clone()].join(", ")
            }
        }
    }

    fn entry_row(
        &mut self,
        at: usize,
        entry: &ProblemListEntry,
        chosen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if is_edited(entry, self.qc_editing) {
            let editor = self.ensure_editor(false, window, cx);
            return div().w_full().child(editor).into_any_element();
        }
        let theme = active_theme(cx);
        let c = ControlColours::from_theme(&theme);
        let hide_done = self.hide_done(cx);
        let current = entry.note_index.is_some() && entry.note_index == self.qc.current(hide_done);
        let editable = self.qc_editable(cx);
        let inset = ((ROW_MIN_HEIGHT - label_height(window, cx)) / 2.0)
            .floor()
            .max(0.0);
        let hover = over(c.hover, Some(c.panel));
        let chosen_border = if current || c.high_contrast {
            c.accent
        } else {
            with_opacity(c.accent, 0.35)
        };
        let dir = self.i18n.read(cx).direction();
        let clicked = entry.clone();
        let menu_key = entry.key.clone();
        let row = div()
            .id(("qcNotesRow", at))
            .role(Role::ListItem)
            .aria_label(self.spoken_entry(entry, cx))
            .aria_position_in_set(at)
            .aria_selected(chosen)
            .when(chosen, |d| d.aria_active_descendant())
            .w_full()
            .relative()
            .rounded(px(ROW_RADIUS))
            .border_1()
            .border_color(rgba(if current || chosen {
                chosen_border
            } else {
                with_opacity(c.line, 0.0)
            }))
            .cursor_pointer()
            .when(chosen, |d| d.bg(rgba(c.select)))
            .when(!chosen, |d| d.hover(move |s| s.bg(rgba(hover))))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.list_focus.focus(window, cx);
                if clicked.is_note() && event.click_count() >= 2 {
                    this.edit_note(clicked.note_index, clicked.file_note, window, cx);
                } else {
                    this.go_to_entry(&clicked, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.list_focus.focus(window, cx);
                    this.open_fix_menu(&menu_key, window, cx);
                }),
            );
        let label = |text: String, accent: bool, cx: &App| {
            div()
                .pt(px(inset + 1.0))
                .flex_none()
                .type_role(TypeRole::SMALL, cx)
                .font_features(tabular_figures())
                .when(accent, |d| d.font_weight(FontWeight::MEDIUM))
                .text_color(rgba(if accent { c.accent } else { c.muted }))
                .whitespace_nowrap()
                .child(text)
        };
        let content = div()
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(8.0))
            .px(px(6.0))
            .min_h(px(ROW_MIN_HEIGHT - 2.0));
        let content = match entry
            .is_note()
            .then_some((entry.note_index, entry.file_note))
        {
            Some((timed, file)) => {
                let done = entry.done;
                let details = if file.is_some() {
                    entry.place.clone()
                } else if self.page().is_some() {
                    let kind = self.tr(kind_id(NoteKind::Qc), cx);
                    format!("{kind} · {} · {}", entry.section, entry.time_text)
                } else {
                    String::new()
                };
                let in_hss = !details.is_empty();
                content
                    .when(done, |d| d.opacity(0.55))
                    .child(
                        CheckBox::new(("qcNoteDone", at), "")
                            .aria_label(self.tr("qc-notes-done-a7936be8", cx))
                            .no_padding()
                            .no_focus()
                            .checked(done)
                            .disabled(!editable)
                            .on_toggle(toggle_listener(cx, move |this, on, _, cx| {
                                this.set_note_done(timed, file, on, cx);
                            })),
                    )
                    .when(!in_hss, |row| {
                        row.child(
                            div()
                                .py(px(inset))
                                .font_features(tabular_figures())
                                .whitespace_nowrap()
                                .child(entry.time_text.clone()),
                        )
                        .when(self.qc.section.is_empty(), |d| {
                            d.child(label(entry.section.clone(), false, cx))
                        })
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(inset))
                            .when(done, |d| d.line_through())
                            .child(entry.text.clone()),
                    )
                    .when(in_hss, |row| row.child(label(details, false, cx)))
            }
            None => {
                let in_file = entry.kind == ProblemEntryKind::File;
                let has_fixes = !entry.fixes.is_empty();
                let source = if !has_fixes {
                    entry.source_name.clone()
                } else {
                    let (count, name) = (entry.fixes.len() as i64, entry.source_name.clone());
                    self.tr_with("qc-notes-fix-es", cx, |a| {
                        a.set("count", FluentValue::from(count));
                        a.set("arg1", FluentValue::from(name));
                    })
                };
                let ink = severity_ink(severity_id(entry.severity), &c);
                let row_surface = if chosen { c.select } else { c.panel };
                let halo = over(theme.tint_fill(ink, 0.16), Some(row_surface));
                let line_bg = if c.high_contrast {
                    c.panel
                } else {
                    over(with_opacity(c.text, 0.06), Some(row_surface))
                };
                let line_border = if c.high_contrast {
                    c.line
                } else {
                    with_opacity(c.line, 0.85)
                };
                content
                    .child(
                        div()
                            .mt(px(((ROW_MIN_HEIGHT - 2.0) - 16.0) / 2.0))
                            .size(px(16.0))
                            .flex_none()
                            .rounded_full()
                            .bg(rgba(halo))
                            .when(c.high_contrast, |d| d.border_1().border_color(rgba(ink)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(6.0)).rounded_full().bg(rgba(ink))),
                    )
                    .when(entry.row > 0, |row| {
                        row.child(
                            div()
                                .mt(px((inset - 1.0).max(1.0)))
                                .flex_none()
                                .min_w(px(26.0))
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(rgba(line_bg))
                                .border_1()
                                .border_color(rgba(line_border))
                                .type_role(TypeRole::SMALL, cx)
                                .font_features(tabular_figures())
                                .text_color(rgba(if chosen { c.text } else { c.muted }))
                                .text_center()
                                .whitespace_nowrap()
                                .child(entry.row.to_string()),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(inset))
                            .child(entry.message.clone())
                            .when(in_file, |text| {
                                text.child(
                                    div()
                                        .type_role(TypeRole::SMALL, cx)
                                        .font_features(tabular_figures())
                                        .text_color(rgba(c.muted))
                                        .child(entry.place.clone()),
                                )
                            }),
                    )
                    .when(!in_file, |row| row.child(label(source, has_fixes, cx)))
            }
        };
        row.child(content).into_any_element()
    }

    fn list_item(
        &mut self,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let listed = self.listed(cx);
        match listed.items.get(item) {
            Some(&ListedItem::Row(at)) => {
                let entry = &listed.entries[at];
                let chosen = self.chosen_key() == Some(entry.key.as_str());
                self.entry_row(at, entry, chosen, window, cx)
            }
            Some(&ListedItem::Heading(at)) => {
                let group = self.group_of(&listed.entries[at], cx);
                let muted = ControlColours::active(cx).muted;
                div()
                    .id(("qcNotesGroup", at))
                    .role(Role::Heading)
                    .aria_label(group.clone())
                    .w_full()
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .px(px(6.0))
                    .type_role(TypeRole::SMALL_STRONG, cx)
                    .font_features(tabular_figures())
                    .text_color(rgba(muted))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(group)
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn follow_list(&mut self, listed: &Rc<Listed>, cx: &App) {
        let editing = self.qc_editing;
        let same = matches!(&self.list_shows, Some((shown, edited))
            if Rc::ptr_eq(shown, listed) && *edited == editing);
        let width = self.list.viewport_bounds().size.width;
        if same && width == self.list_width {
            return;
        }
        if !same {
            let new = listed.keys(editing);
            let old = self
                .list_shows
                .as_ref()
                .map(|(shown, edited)| shown.keys(*edited))
                .unwrap_or_default();
            let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let most = old.len().min(new.len()) - same_start;
            let same_end = old
                .iter()
                .rev()
                .zip(new.iter().rev())
                .take(most)
                .take_while(|(a, b)| a == b)
                .count();
            let editor = self.qc_row_editor.as_ref().map(|e| e.focus_handle(cx));
            let focus = new[same_start..new.len() - same_end]
                .iter()
                .map(|key| editor.clone().filter(|_| matches!(key, ItemKey::Editor(_))));
            self.list
                .splice_focusable(same_start..old.len() - same_end, focus);
        }
        self.list_shows = Some((listed.clone(), editing));
        self.list_width = width;
        let _ = self.list.clone().with_uniform_item_height(ROW_HEIGHT);
    }

    // The list forgets its height estimates whenever its width changes.
    fn follow_list_width(&self, cx: &Context<Self>) -> impl IntoElement {
        let known = self.list_width;
        let panel = cx.weak_entity();
        canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                if bounds.size.width != known {
                    cx.defer(move |cx| {
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn empty_state(
        &self,
        has_document: bool,
        can_keep: bool,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let text = match (has_document, can_keep) {
            (false, _) => "qc-notes-open-a-subtitle-file-to",
            (true, false) => "qc-notes-only-ass-and-ssa-files",
            (true, true) => "qc-notes-drop-a-notes-file-here",
        };
        let empty = EmptyStateView::new(self.tr(text, cx)).with_icon("qc-notes");
        let empty = if has_document && can_keep {
            let import = Button::new(
                "qcNotesEmptyImport",
                self.tr("qc-notes-import-notes-file-8c5135f4", cx),
            )
            .elide()
            .disabled(!editable)
            .on_click(cx.listener(|this, _, _, cx| this.open_qc_import(cx)));
            let paste = Button::new(
                "qcNotesEmptyPaste",
                self.tr("qc-notes-import-from-the-clipboard", cx),
            )
            .elide()
            .disabled(!editable || !Self::clipboard_has_notes(cx))
            .on_click(cx.listener(|this, _, _, cx| this.import_qc_clipboard(cx)));
            empty
                .with_detail(self.tr("qc-notes-notes-start-with-a-time", cx))
                .with_button(import)
                .with_button(paste)
        } else {
            empty
        };
        div().flex_1().min_h_0().child(empty)
    }

    fn no_problems(&self, text: &str, cx: &App) -> Div {
        let empty = EmptyStateView::new(self.tr(text, cx)).with_icon("qc-notes");
        div().flex_1().min_h_0().child(empty)
    }

    fn page_tabs(&self, page: Page, cx: &mut Context<Self>) -> TabBar {
        let panel = cx.weak_entity();
        let tabs = Page::ALL.map(|page| {
            Tab::new(self.tr(
                match page {
                    Page::Notes => "qc-notes-notes",
                    Page::Problems => "qc-notes-problems",
                },
                cx,
            ))
        });
        TabBar::new("notesAndProblemsPages", tabs.to_vec(), page as usize)
            .aria_label(self.tr("qc-notes-notes-and-problems", cx))
            .on_select(move |index, _, cx| {
                let _ = panel.update(cx, |this, cx| this.turn_to(Page::ALL[index], cx));
            })
    }

    fn chosen_file_place(&self, chosen: Option<&ProblemListEntry>) -> Option<&FilePlace> {
        self.file_problem(chosen?.file_problem?)?.place.as_ref()
    }

    fn file_rows(
        &self,
        chosen: Option<&ProblemListEntry>,
        c: &ControlColours,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let file = self.file()?;
        let place = self.chosen_file_place(chosen)?;
        let dir = self.i18n.read(cx).direction();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(rows_view(file, place, c, cx))
                .child(
                    div().flex().flex_row_for(dir).child(
                        Button::new(
                            "problemsOpenInTextEditor",
                            self.tr("qc-notes-open-in-text-editor", cx),
                        )
                        .icon("edit")
                        .elide()
                        .on_click(cx.listener(|this, _, _, cx| this.open_file_as_text(cx))),
                    ),
                ),
        )
    }

    fn repair_buttons(
        &self,
        chosen: Option<&ProblemListEntry>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chosen = chosen.filter(|entry| !entry.repairs.is_empty())?;
        let line = chosen.line_id;
        let dir = self.i18n.read(cx).direction();
        let buttons = chosen.repairs.iter().enumerate().map(|(index, repair)| {
            let (command, args) = (repair.command, repair.args.clone());
            Button::new(("problemsRepair", index), self.tr(repair.label, cx))
                .elide()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(line) = line {
                        this.select_line(line, cx);
                    }
                    let args = args.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = CommandRegistry::dispatch_global(command, &args, Some(window), cx);
                    });
                }))
        });
        let buttons: Vec<_> = buttons.collect();
        Some(
            div()
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .gap(px(8.0))
                .children(buttons),
        )
    }

    fn open_file_as_text(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let file = workspace
            .active_document()
            .and_then(|id| workspace.source_file(id))
            .map(std::path::Path::to_path_buf);
        let Some(file) = file else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move { open_in_text_editor(&file) })
                .await;
            if opened.is_err() {
                let _ = this.update(cx, |this, cx| {
                    let said = this.tr("qc-notes-no-text-editor", cx);
                    this.say(said, cx);
                });
            }
        })
        .detach();
    }

    fn on_page_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let pressed = &event.keystroke;
        if pressed.key != "tab" || !pressed.modifiers.control {
            return;
        }
        if let Some(page) = self.page() {
            self.turn_to(page.other(), cx);
            self.list_wants_focus = true;
            cx.stop_propagation();
        }
    }

    fn export_bar(&self, c: &ControlColours, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = self.i18n.read(cx).direction();
        let has_section = !self.qc.section.is_empty();
        let only_section = self.qc_export_only_section();
        let section_label: SharedString = if has_section {
            let section = self.qc.section.clone();
            self.tr_with("qc-notes-only-the-chosen-section-3343c57b", cx, |a| {
                a.set("arg1", FluentValue::from(section));
            })
            .into()
        } else {
            self.tr("qc-notes-only-the-chosen-section-87d9c455", cx)
        };
        let count = self.qc_export_count();
        div()
            .id("qcNotesExportBar")
            .flex()
            .flex_col()
            .p(px(10.0))
            .gap(px(6.0))
            .bg(rgba(c.raised))
            .border_1()
            .border_color(rgba(c.line))
            .rounded(px(8.0))
            .child(
                div()
                    .type_role(TypeRole::BODY_STRONG, cx)
                    .child(self.tr("qc-notes-export-qc-notes", cx)),
            )
            .child(
                CheckBox::new(
                    "qcNotesExportDone",
                    self.tr("qc-notes-include-done-notes", cx),
                )
                .checked(self.qc_export_done)
                .on_toggle(toggle_listener(cx, |this, on, _, cx| {
                    this.qc_export_done = on;
                    cx.notify();
                })),
            )
            .child(
                CheckBox::new("qcNotesExportSection", section_label)
                    .checked(only_section)
                    .disabled(!has_section)
                    .on_toggle(toggle_listener(cx, |this, on, _, cx| {
                        this.qc_export_section = on;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Button::new("qcNotesExportCancel", self.tr("qc-notes-cancel", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.qc_exporting = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(
                            "qcNotesExportRun",
                            self.tr_count("qc-notes-export-note-s", count, cx),
                        )
                        .primary()
                        .elide()
                        .disabled(count == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.start_qc_export(cx))),
                    ),
            )
    }
}

const fn severity_word(severity: ProblemSeverity) -> &'static str {
    match severity {
        ProblemSeverity::Error => "qc-notes-error",
        ProblemSeverity::Warning => "qc-notes-warning",
        ProblemSeverity::Info => "qc-notes-info-7e9ae60d",
        ProblemSeverity::Hint => "qc-notes-hint",
    }
}

fn severity_ink(id: &str, c: &ControlColours) -> Colour {
    match id {
        "error" => c.danger,
        "warning" => c.warning,
        "info" => c.accent,
        _ => c.muted,
    }
}

impl Render for ProblemsPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shown_in = Some(window.window_handle());
        self.sync_when_documents_change(cx);
        self.read_file_problems(cx);
        self.refresh_qc(cx);
        self.drop_stale_filters(cx);
        let c = ControlColours::active(cx);
        let dir = self.i18n.read(cx).direction();
        let document = self.active_document(cx);
        let has_document = document.is_some();
        let can_keep = document
            .as_ref()
            .is_some_and(|(_, e)| e.read(cx).document().parts().format == SubtitleFormat::Ass);
        let editable = self.qc_editable(cx);
        let hide_done = self.hide_done(cx);
        let page = self.page();
        let shows_notes = page != Some(Page::Problems);
        let total = self.notes_total();
        if let QcEditing::Note(_) | QcEditing::FileNote(_) = self.qc_editing {
            self.ensure_editor(false, window, cx);
        }
        let shown = self.listed(cx);
        let problem_count = shown.problems;
        let listed = self.is_listed(cx);
        self.give_list_the_focus(listed, window, cx);
        let chosen_row = shown.position(self.chosen_key());

        let mut root = div()
            .id("qcNotesTool")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .p(panel_padding_px())
            .gap(px(8.0))
            .text_color(rgba(c.text))
            .text_align_for(dir)
            .capture_key_down(cx.listener(Self::on_page_key))
            .when_some(page, |root, page| root.child(self.page_tabs(page, cx)));

        if has_document {
            let mut count = self.tr("qc-notes-in-this-file", cx).to_string();
            if shows_notes {
                count.push_str(" · ");
                count.push_str(&self.tr_count("qc-notes-note-s", total, cx));
            }
            if problem_count > 0 || !shows_notes {
                count.push_str(" · ");
                count.push_str(&self.tr_count("qc-notes-problem-s", problem_count, cx));
            }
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
                            .type_role(TypeRole::SMALL, cx)
                            .font_features(tabular_figures())
                            .text_color(rgba(c.muted))
                            .child(count),
                    )
                    .when(shows_notes, |row| {
                        row.child(
                            Button::new("qcNotesAdd", self.tr("qc-notes-add-note", cx))
                                .icon("add")
                                .disabled(!editable || self.qc_editing == QcEditing::New)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_adding(None, window, cx)
                                })),
                        )
                    }),
            );
        }

        if self.qc_exporting {
            root = root.child(self.export_bar(&c, cx));
        }

        if self.qc_editing == QcEditing::New {
            let editor = self.ensure_editor(true, window, cx);
            root = root.child(editor);
        }

        if problem_count > 0 || self.has_no_karaoke_problems(cx) {
            root = root
                .child(self.severity_chips(&c, cx))
                .child(self.source_chips(cx));
        }
        let has_kinds = page == Some(Page::Notes);
        if has_kinds && total > 0 {
            root = root.child(self.kind_chips(cx));
        }
        let shows_sections = if has_kinds {
            self.note_kind == Some(NoteKind::Qc)
        } else {
            shows_notes && self.qc_sections_visible()
        };
        if shows_sections && total > 0 {
            root = root.child(self.section_chips(hide_done, &c, cx));
        }

        if listed {
            self.follow_list(&shown, cx);
            if std::mem::take(&mut self.scroll_to_chosen)
                && let Some(item) = chosen_row.and_then(|row| shown.item_of(row))
            {
                self.list.scroll_to_reveal_item(item);
            }
            let rows = list(
                self.list.clone(),
                cx.processor(|this, item: usize, window, cx| this.list_item(item, window, cx)),
            );
            root = root.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("qcNotesList")
                            .role(Role::List)
                            .aria_label(self.tr("qc-notes-problems", cx))
                            .aria_size_of_set(shown.entries.len())
                            .track_focus(&self.list_focus)
                            .size_full()
                            .on_key_down(cx.listener(Self::on_list_key))
                            .child(rows.size_full()),
                    )
                    .child(self.follow_list_width(cx))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .end_for(dir, px(0.0))
                            .child(ScrollBar::vertical("qcNotesListBar", &self.list)),
                    ),
            );
        } else if self.has_no_karaoke_problems(cx) {
            root = root.child(self.no_problems("karaoke-no-karaoke-problems-found", cx));
        } else if !shows_notes {
            root = root.child(self.no_problems("qc-notes-no-problems", cx));
        } else if self.qc_editing != QcEditing::New {
            root = root.child(self.empty_state(has_document, can_keep, editable, cx));
        }

        if !shows_notes {
            let chosen = chosen_row.map(|row| &shown.entries[row]);
            root = root
                .children(self.repair_buttons(chosen, cx))
                .children(self.file_rows(chosen, &c, cx));
        }

        if let Some(message) = self.qc_message.clone() {
            root = root.child(div().id("qcNotesMessage").w_full().child(message));
        }

        if shows_notes && total > 0 {
            let position = match chosen_row {
                Some(row) => {
                    let (row, len) = (row as i64 + 1, shown.entries.len() as i64);
                    self.tr_with("qc-notes-of", cx, |a| {
                        a.set("arg1", FluentValue::from(row));
                        a.set("arg2", FluentValue::from(len));
                    })
                }
                None => self.tr_count("qc-notes-note-s", shown.notes, cx),
            };
            root = root.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        ToolButton::new(
                            "qcNotesPrevious",
                            "chevron-left",
                            self.tr("qc-notes-previous", cx),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_qc_note(false, cx);
                        })),
                    )
                    .child(
                        ToolButton::new(
                            "qcNotesNext",
                            "chevron-right",
                            self.tr("qc-notes-next", cx),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_qc_note(true, cx);
                        })),
                    )
                    .child(
                        div().ms_for(dir, px(4.0)).flex_none().child(
                            CheckBox::new("qcNotesHideDone", self.tr("qc-notes-hide-done", cx))
                                .checked(hide_done)
                                .on_toggle(toggle_listener(cx, |this, on, _, cx| {
                                    this.set_hide_done(on, cx)
                                })),
                        ),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("qcNotesPosition")
                            .type_role(TypeRole::SMALL, cx)
                            .font_features(tabular_figures())
                            .text_color(rgba(c.muted))
                            .min_w_0()
                            .truncate()
                            .child(position),
                    ),
            );
        }
        let panel = cx.weak_entity();
        root.when(editable, |root| {
            root.child(file_drop_area(window, cx, move |files, _, cx| {
                if let Some(file) = files.first() {
                    let _ = panel.update(cx, |this, cx| this.import_qc_file(file, cx));
                }
            }))
        })
        .child(
            div()
                .absolute()
                .child(self.qc_messages.read(cx).box_view().clone()),
        )
    }
}

struct QcNotesPanelHandle(Entity<ProblemsPanelView>);

impl Global for QcNotesPanelHandle {}

pub fn qc_notes_panel(cx: &App) -> Option<Entity<ProblemsPanelView>> {
    cx.try_global::<QcNotesPanelHandle>()
        .map(|handle| handle.0.clone())
}

pub(crate) fn ensure_qc_notes_panel(cx: &mut App) -> Option<Entity<ProblemsPanelView>> {
    if let Some(panel) = qc_notes_panel(cx) {
        return Some(panel);
    }
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let settings = cx.try_global::<SettingsHandle>()?.0.clone();
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let problems = cx.try_global::<ProblemsHandle>()?.0.clone();
    let editor_focus = cx
        .try_global::<hikari_shell::EditorFocusHandle>()
        .map(|h| h.0.clone())
        .unwrap_or_else(|| cx.new(|_| EditorFocusEntity::new()));
    let panel =
        cx.new(|cx| ProblemsPanelView::new(workspace, settings, i18n, problems, editor_focus, cx));
    cx.set_global(QcNotesPanelHandle(panel.clone()));
    Some(panel)
}

pub(crate) fn step_qc_note(forward: bool, cx: &mut App) -> bool {
    let Some(panel) = qc_notes_panel(cx) else {
        return false;
    };
    let moved = panel.update(cx, |panel, cx| panel.step_qc_note(forward, cx));
    let open = panel_statuses(cx)
        .iter()
        .any(|status| status.panel == PROBLEMS_DOCK_NAME && status.open);
    if !moved && !open {
        let i18n = panel.read(cx).i18n.read(cx);
        let notice = LogNoticeRequest::new(
            LogSeverity::Info,
            i18n.get("qc-notes-qc-notes").into_owned(),
            i18n.get("qc-notes-no-more-notes").into_owned(),
        );
        post_notice(cx, notice);
    }
    moved
}

pub(crate) fn in_shown_qc_notes_panel(
    cx: &mut App,
    action: impl FnOnce(&mut ProblemsPanelView, &mut Window, &mut Context<ProblemsPanelView>) + 'static,
) {
    if !show_panel(PROBLEMS_PANEL_NAME, cx) {
        return;
    }
    cx.defer(move |cx| {
        let Some(panel) = qc_notes_panel(cx) else {
            return;
        };
        let shown_in = panel
            .read(cx)
            .shown_in
            .filter(|window| cx.windows().contains(window))
            .or_else(|| {
                cx.try_global::<PanelHost>()?
                    .window(active_shell_window(cx))
            });
        if let Some(shown_in) = shown_in {
            let _ = shown_in.update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| action(panel, window, cx));
            });
        }
    });
}

/// Runs Quick fix on the panel's chosen row; `false` when keyboard focus is outside the panel.
pub(crate) fn quick_fix_in_panel(window: &mut Window, cx: &mut App) -> bool {
    let Some(panel) = qc_notes_panel(cx) else {
        return false;
    };
    let focused = panel
        .read(cx)
        .focus_handle
        .clone()
        .contains_focused(window, cx);
    if focused {
        panel.update(cx, |panel, cx| panel.quick_fix_chosen(window, cx));
    }
    focused
}

pub(crate) fn quick_fix_at_caret(window: &mut Window, cx: &mut App) {
    let Some(panel) = ensure_qc_notes_panel(cx) else {
        return;
    };
    let caret = edited_caret(window, cx);
    let fixes = caret
        .as_ref()
        .map(|caret| quick_fixes_at_caret(&panel.read(cx).store, caret))
        .unwrap_or_default();
    match (fixes.len(), caret) {
        (2.., Some(caret)) => open_caret_fix_menu(panel, &caret, fixes, window, cx),
        (1.., _) => {
            panel.update(cx, |panel, cx| {
                panel.apply_quick_fix(&fixes[0].problem_id, fixes[0].fix_index, cx);
            });
        }
        (0, _) => panel.update(cx, |panel, cx| {
            panel.say_no_quick_fix("qc-notes-no-problem-at-the-caret", cx);
        }),
    }
}

pub(crate) fn caret_fix_menu_rows(caret: &EditedCaret, cx: &mut App) -> Vec<MenuItem> {
    let Some(panel) = ensure_qc_notes_panel(cx) else {
        return Vec::new();
    };
    let fixes = quick_fixes_at_caret(&panel.read(cx).store, caret);
    fixes
        .into_iter()
        .enumerate()
        .map(|(row, choice)| {
            let title = choice.fix.title.replace('&', "&&");
            let fix = MenuItem::literal(QUICK_FIX_COMMAND_ID, title)
                .icon("edit")
                .detail(choice.source_name)
                .args(json!({ "problem": choice.problem_id, "fix": choice.fix_index }))
                .enabled(true);
            if row == 0 {
                fix.into()
            } else {
                fix.without_icon_and_shortcut().into()
            }
        })
        .collect()
}

pub(crate) fn apply_chosen_fix(problem: &str, fix: usize, cx: &mut App) {
    let Some(panel) = ensure_qc_notes_panel(cx) else {
        return;
    };
    panel.update(cx, |panel, cx| {
        if !panel.apply_quick_fix(problem, fix, cx) {
            panel.say_no_quick_fix("qc-notes-the-fix-could-not-be", cx);
        }
    });
}

fn open_caret_fix_menu(
    panel: Entity<ProblemsPanelView>,
    caret: &EditedCaret,
    fixes: Vec<CaretQuickFix>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(bounds) = caret.bounds else {
        return;
    };
    let rows = fixes
        .iter()
        .enumerate()
        .map(|(row, choice)| {
            fix_menu_row(choice.fix.title.clone(), choice.source_name.clone(), row)
        })
        .collect();
    let menu = ContextMenuSpec::new(bounds.bottom_left(), rows)
        .below(bounds)
        .on_activate(move |_, args, _, cx| {
            let row = args.get("fix").and_then(|row| row.as_u64());
            let Some(choice) = row.and_then(|row| fixes.get(row as usize)) else {
                return false;
            };
            panel.update(cx, |panel, cx| {
                panel.apply_quick_fix(&choice.problem_id, choice.fix_index, cx)
            })
        });
    if caret.window == window.window_handle() {
        show_context_menu(window, cx, menu);
    } else {
        let _ = caret
            .window
            .update(cx, |_, window, cx| show_context_menu(window, cx, menu));
    }
}

pub struct ProblemsPanelRegistration;

impl PanelRegistration for ProblemsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("qc-notes".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(300.0), px(220.0)),
            ..PanelDescriptor::new(PROBLEMS_PANEL_NAME, "qc-notes-problems")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = ensure_qc_notes_panel(cx)
            .expect("the app installs its workspace, settings, locale and problems before panels");
        DockPanelEntry::new(meta, entity)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_document::StagedOpen;
    use hikari_hss_session::open_hss;
    use hikari_settings::Defaults;

    use super::*;
    use crate::external_problems::{ExternalSet, ExternalSetKey};
    use crate::qc_notes_panel::{NoteAbout, NoteChoice};

    #[gpui::test]
    fn problems_from_a_service_that_starts_after_the_panel_are_listed(cx: &mut TestAppContext) {
        let panel = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            let problems = cx.new(|_| ProblemsEntity::new());
            let focus = cx.new(|_| EditorFocusEntity::new());
            cx.new(|cx| ProblemsPanelView::new(workspace, settings, i18n, problems, focus, cx))
        });
        let key = ExternalSetKey {
            source: "plugin:p/terms".to_owned(),
            document: 1,
            set: "text".to_owned(),
        };
        let found = ExternalSet {
            problems: vec![Problem::default()],
            ..ExternalSet::default()
        };
        cx.update(|cx| external_problems(cx).update(cx, |all, cx| all.set(key, found, cx)));
        assert_eq!(
            panel.read_with(cx, |panel, _| panel.problems().of(1).len()),
            1
        );
    }

    fn hss_panel(
        file: &str,
        cx: &mut TestAppContext,
    ) -> (Entity<ProblemsPanelView>, Entity<WorkspaceEntity>) {
        let staged = StagedOpen {
            path: "ep.hss".into(),
            loaded: open_hss(file.as_bytes(), None),
            file_bytes: file.as_bytes().to_vec(),
            replaces: None,
        };
        panel_of(staged, cx)
    }

    fn panel_of(
        staged: StagedOpen,
        cx: &mut TestAppContext,
    ) -> (Entity<ProblemsPanelView>, Entity<WorkspaceEntity>) {
        cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            let problems = cx.new(|_| ProblemsEntity::new());
            let focus = cx.new(|_| EditorFocusEntity::new());
            workspace.update(cx, |ws, cx| ws.activate_staged(staged, cx).unwrap());
            let shared = workspace.clone();
            let panel =
                cx.new(|cx| ProblemsPanelView::new(shared, settings, i18n, problems, focus, cx));
            (panel, workspace)
        })
    }

    #[gpui::test]
    fn an_open_note_editor_and_a_chosen_section_stay_with_their_own_notes(cx: &mut TestAppContext) {
        let staged = |path: &str, section: &str, notes: &[&str]| {
            let mut file = String::from("[Script Info]\nScriptType: v4.00+\n");
            for (at, text) in (1..).zip(notes) {
                file.push_str(&format!(
                    "Hikari QC {at}: 0:00:0{at}.00,{section},open,{text}\n"
                ));
            }
            StagedOpen {
                path: path.into(),
                loaded: hikari_ass::load_ass(file.as_bytes()),
                file_bytes: file.into_bytes(),
                replaces: None,
            }
        };
        let texts = |panel: &ProblemsPanelView| -> Vec<String> {
            let notes = panel.qc.notes().iter();
            notes
                .map(|note| String::from_utf8_lossy(&note.text).into_owned())
                .collect()
        };
        let save = |text: &str| QcEditorEvent::Save {
            ms: 3000,
            section: "Timing".to_owned(),
            text: text.to_owned(),
            done: false,
            choice: None,
        };

        let first = staged("a.ass", "Timing", &["a1", "a2", "a3", "a4"]);
        let (panel, workspace) = panel_of(first, cx);
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        cx.run_until_parked();
        panel.update(cx, |panel, cx| {
            panel.qc_editing = QcEditing::Note(2);
            assert!(panel.remove_qc_note(0, cx));
            panel.on_editor_event(false, &save("a3 edited"), cx);
            assert_eq!(texts(panel), ["a2", "a3 edited", "a4"]);

            panel.qc_editing = QcEditing::Note(1);
            panel.qc.section = "Timing".to_owned();
        });

        let second = staged("b.ass", "Typo", &["b1", "b2", "b3"]);
        workspace.update(cx, |workspace, cx| {
            let id = workspace.activate_staged(second, cx).unwrap();
            workspace.set_active(id, cx);
        });
        cx.run_until_parked();
        panel.update(cx, |panel, cx| {
            assert_eq!(panel.qc.rows(false).len(), 3);
            panel.on_editor_event(false, &save("a3 again"), cx);
            assert_eq!(texts(panel), ["b1", "b2", "b3"]);
        });
    }

    #[gpui::test]
    fn a_done_note_given_a_time_and_a_hidden_section_stays_done(cx: &mut TestAppContext) {
        const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[note n7c4k2pd] 1.5
kind: qc
section: Timing
> Late

[note m2k4q7za]
line: k3m5x2qa
kind: qc
section: Timing
done
> Teh
";
        let (panel, workspace) = hss_panel(FILE, cx);
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        cx.run_until_parked();
        panel.update(cx, |panel, cx| {
            panel.qc.section = "Timing".to_owned();
            panel.qc_editing = QcEditing::FileNote(0);
            let choice = NoteChoice {
                kind: NoteKind::Qc,
                about: NoteAbout::Time,
                line: None,
                row: 0,
            };
            assert!(panel.save_chosen_note(3000, "Typo", "Teh", true, &choice, cx));
            let done: Vec<bool> = panel.qc.notes().iter().map(|note| note.done).collect();
            assert_eq!(done, [false, true]);
        });
    }

    #[gpui::test]
    fn a_qc_note_of_a_hss_file_moves_to_a_line_and_back_in_one_undo_step(cx: &mut TestAppContext) {
        const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[note n7c4k2pd] 1.5
kind: qc
section: Timing
> Late
";
        let (panel, workspace) = hss_panel(FILE, cx);
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        cx.run_until_parked();
        let session = workspace.read_with(cx, |ws, _| ws.active_session_entity().unwrap());
        let written = |cx: &App| {
            let document = session.read(cx).session().document();
            let bytes = HssBinding::of(document)
                .unwrap()
                .encode(document)
                .unwrap()
                .bytes;
            String::from_utf8(bytes).unwrap()
        };
        panel.update(cx, |panel, cx| {
            let line = session
                .read(cx)
                .session()
                .document()
                .lines()
                .next()
                .unwrap()
                .id;
            panel.qc_editing = QcEditing::Note(0);
            let choice = NoteChoice {
                kind: NoteKind::Note,
                about: NoteAbout::Line,
                line: Some(line),
                row: 1,
            };
            assert!(panel.save_chosen_note(1500, "Timing", "Late\nMove it", false, &choice, cx));
            let listed = panel.listed(cx).entries.clone();
            assert_eq!(listed.len(), 1);
            assert_eq!(
                (listed[0].row, listed[0].text.as_str()),
                (1, "Late\nMove it")
            );
            let file = written(cx);
            assert!(
                file.contains("line: k3m5x2qa\n> Late\n> Move it\n"),
                "{file}"
            );
            assert!(!file.contains("kind: qc"), "{file}");
        });
        cx.update(|cx| {
            session.update(cx, |session, cx| {
                assert!(session.update_session(cx, |session| session.undo()));
            });
            assert_eq!(written(cx), FILE);
        });
    }

    #[gpui::test]
    fn checking_karaoke_lists_only_lines_with_karaoke_tags(cx: &mut TestAppContext) {
        let file = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1\\keep}Plain {\\an8}line\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ka{\\k0}ra\n";
        let staged = StagedOpen {
            path: "ep.ass".into(),
            loaded: hikari_ass::load_ass(file.as_bytes()),
            file_bytes: file.as_bytes().to_vec(),
            replaces: None,
        };
        let (panel, workspace) = panel_of(staged, cx);
        let window = cx.add_window(|_, _| Empty);
        let check = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.show_karaoke_problems(window, cx);
                        let listed = panel.listed(cx);
                        let rows: Vec<usize> = listed.entries.iter().map(|it| it.row).collect();
                        (rows, panel.has_no_karaoke_problems(cx))
                    })
                })
                .unwrap()
        };
        assert_eq!(check(cx), (vec![2, 2], false));

        cx.update(|cx| {
            let session = workspace.read(cx).active_session_entity().unwrap();
            session.update(cx, |session, cx| {
                let line = session.document().lines().nth(1).unwrap().id;
                session.edit_draft_text(line, "{\\k50}ka{\\k50}ra".into(), cx);
                session.commit_draft(cx);
            });
        });
        assert_eq!(check(cx), (Vec::new(), true));
        panel.update(cx, |panel, cx| panel.drop_stale_filters(cx));
        assert!(panel.read_with(cx, |panel, cx| panel.has_no_karaoke_problems(cx)));
    }

    #[gpui::test]
    fn an_error_in_a_hss_file_is_listed_on_its_own_page_and_leads_to_its_line(
        cx: &mut TestAppContext,
    ) {
        const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

@x2b6t7mq 1:99.2 3:00
style: Default
> There

[note n7c4k2pd] 1.5
kind: qc
section: Timing
> Late
";
        let (panel, workspace) = hss_panel(FILE, cx);
        cx.run_until_parked();
        panel.update(cx, |panel, cx| {
            let on_notes = panel.listed(cx);
            assert_eq!((on_notes.notes, on_notes.entries.len()), (1, 1));

            panel.turn_to(Page::Problems, cx);
            let error = panel.listed(cx).entries[0].clone();
            assert_eq!(error.message, "“1:99.2” is not a valid time.");
            assert_eq!(error.place, "Row 11, column 11 · in line 2");
            panel.go_to_entry(&error, cx);
        });
        workspace.read_with(cx, |workspace, cx| {
            let session = workspace.active_session_entity().unwrap();
            let session = session.read(cx).session();
            let active = session.selection().active.unwrap();
            assert_eq!(session.document().row(active), Some(1));
        });

        let repaired = open_hss(FILE.replace("1:99.2", "1:59.2").as_bytes(), None);
        let session = workspace.read_with(cx, |ws, _| ws.active_session_entity().unwrap());
        session.update(cx, |session, cx| {
            let document = SubtitleDocument::new(repaired.document);
            session.replace_session(DocumentSession::new(document, false), cx);
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, cx| {
            assert!(panel.listed(cx).entries.is_empty());
        });
    }

    #[gpui::test]
    fn a_mark_in_the_grid_leads_to_the_problem_or_note_of_its_line(cx: &mut TestAppContext) {
        const FILE: &str = "[Script Info]
ScriptType: v4.00+
Hikari QC 1: 0:00:01.00,Timing,open,Early
Hikari QC 2: 0:00:03.00,Timing,open,Late

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Two
";
        let staged = StagedOpen {
            path: "ep.ass".into(),
            loaded: hikari_ass::load_ass(FILE.as_bytes()),
            file_bytes: FILE.as_bytes().to_vec(),
            replaces: None,
        };
        cx.update(gpui_component::init);
        let (panel, workspace) = panel_of(staged, cx);
        cx.run_until_parked();
        let (document, lines) = workspace.read_with(cx, |workspace, cx| {
            let session = workspace.active_session_entity().unwrap();
            let lines: Vec<LineId> = session.read(cx).document().lines().map(|l| l.id).collect();
            (workspace.active_document().unwrap(), lines)
        });
        let window = cx.add_window(|_, _| Empty);
        window
            .update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| {
                    let found = lines
                        .iter()
                        .map(|&line| Problem {
                            line,
                            message: "Too short".to_owned(),
                            ..Problem::default()
                        })
                        .collect();
                    panel
                        .store
                        .set("test", "test", "Test", document.0, "", found);
                    let chosen = |panel: &ProblemsPanelView, cx: &App| {
                        let listed = panel.listed(cx);
                        let row = listed.position(panel.chosen_key()).unwrap();
                        let entry = &listed.entries[row];
                        (entry.kind, entry.line_id)
                    };
                    panel.qc.section = "Other".to_owned();
                    panel.show_notes(lines[1], window, cx);
                    assert_eq!(chosen(panel, cx), (ProblemEntryKind::Note, Some(lines[1])));
                    panel.show_problems(Some(lines[1]), None, window, cx);
                    assert_eq!(
                        chosen(panel, cx),
                        (ProblemEntryKind::Problem, Some(lines[1]))
                    );
                });
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_change_whose_line_is_gone_is_listed_on_its_source_until_it_is_removed(
        cx: &mut TestAppContext,
    ) {
        const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[change c3p6m2qa]
source: k3m5x2qa
by: e2b3c4d5
at: loop 2
was-actor: a
actor: by hand
";
        let (panel, workspace) = hss_panel(FILE, cx);
        cx.run_until_parked();
        let session = workspace.read_with(cx, |ws, _| ws.active_session_entity().unwrap());
        let source = session.read_with(cx, |session, _| {
            session.document().lines().next().unwrap().id
        });
        panel.update(cx, |panel, cx| panel.turn_to(Page::Problems, cx));
        let told = |panel: &ProblemsPanelView, cx: &App| {
            let listed = panel.listed(cx);
            let mut entries = listed.entries.iter();
            entries
                .find(|entry| entry.key == "hss-file:change:c3p6m2qa")
                .cloned()
        };
        let lost = panel.read_with(cx, |panel, cx| told(panel, cx)).unwrap();
        assert_eq!(lost.line_id, Some(source));
        assert!(lost.place.ends_with(" · actor: by hand"), "{}", lost.place);
        assert_eq!(lost.repairs[0].args, json!({ "change": "c3p6m2qa" }));

        session.update(cx, |session, cx| {
            let revision = session.session().revision();
            let id = hikari_hss::HssId::parse("c3p6m2qa").unwrap();
            let remove = |document: &mut SubtitleDocument| {
                hikari_hss_session::remove_changes(document, &[id]).unwrap() == 1
            };
            let command = Command::new("Remove", revision, BTreeSet::new(), true, remove);
            session.run(command, cx).unwrap();
        });
        cx.run_until_parked();
        assert!(panel.read_with(cx, |panel, cx| told(panel, cx).is_none()));
    }

    #[test]
    fn reading_problems_after_an_edit_are_those_of_a_fresh_pass() {
        let long = "Far too much text to read in so little time, really, for anyone at all";
        let mut script = String::from(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        for row in 0..600 {
            let text = if row % 50 == 0 { long } else { "Hi" };
            script.push_str(&format!(
                "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
            ));
        }
        let mut session = DocumentSession::new(
            SubtitleDocument::new(hikari_ass::load_ass(script.as_bytes()).document),
            false,
        );
        let id = DocumentId(1);
        let mut source = ReadingProblemsSource::new();
        let mut store = Problems::new();
        let mut check = |session: &DocumentSession, settings: &ReadingProblemsSettings| {
            source.set_settings(settings.clone(), &mut store);
            let document = session.document();
            let mut fresh = hikari_i18n::with_bundled(|i18n| {
                source.sync_with(&[(id, session)], &mut store, i18n);
                reading_problems_of(
                    document.lines().map(|line| &**line),
                    document.parts().format,
                    reading_limits(document, settings.profile),
                    MeasureOptions::default(),
                    i18n,
                )
            });
            fresh.truncate(MOST_PROBLEMS_PER_DOCUMENT);
            let held: Vec<Problem> = store
                .of(id.0)
                .into_iter()
                .map(|held| held.problem)
                .collect();
            assert_eq!(held, fresh);
            held.len()
        };
        let mut settings = ReadingProblemsSettings::default();
        let at_first = check(&session, &settings);

        let mut line = (**session.document().lines().nth(301).unwrap()).clone();
        line.text = long.into();
        let command = Command::new(
            b"Edit".to_vec(),
            session.revision(),
            [line.id].into(),
            false,
            |document: &mut SubtitleDocument| document.replace_line(SharedLine::new(line)),
        );
        session.run(command).unwrap();
        let after_edit = check(&session, &settings);
        assert!(after_edit > at_first);

        settings.profile.line_length = 1;
        assert!(check(&session, &settings) > after_edit);
    }

    #[gpui::test]
    fn caret_fixes_use_the_shown_text_and_list_whole_line_problems_last(cx: &mut TestAppContext) {
        const LINE: LineId = LineId(7);
        let stored = "{\\an8}{\\i1}teh cat";
        let problem = |span: Option<(usize, usize)>, title: &str, against: &str| Problem {
            line: LINE,
            field: ProblemField::Translation,
            from: span.map(|span| span.0),
            to: span.map(|span| span.1),
            against: against.as_bytes().to_vec(),
            fixes: vec![ProblemFix {
                title: title.to_owned(),
                ..ProblemFix::default()
            }],
            ..Problem::default()
        };
        let mut problems = Problems::new();
        let found = vec![
            problem(None, "whole line", stored),
            problem(Some((11, 14)), "teh", stored),
            problem(Some((15, 18)), "cat", stored),
            problem(Some((11, 14)), "edited since", "{\\an8}{\\i1}the cat"),
        ];
        assert!(problems.set("test", "test", "Test", 1, "", found));
        let mut caret = EditedCaret {
            document: DocumentId(1),
            line: LINE,
            field: EditorField::Translation,
            raw_text: "{\\i1}teh cat".to_owned(),
            carried_lead_utf16: 6,
            syllables: None,
            tags_hidden: true,
            offset_utf16: 3,
            window: cx.add_window(|_, _| Empty).into(),
            bounds: None,
        };
        let titles = |caret: &EditedCaret| -> Vec<String> {
            let fixes = quick_fixes_at_caret(&problems, caret);
            fixes.into_iter().map(|choice| choice.fix.title).collect()
        };

        assert_eq!(titles(&caret), ["teh", "whole line"]);
        caret.offset_utf16 = 5;
        assert_eq!(titles(&caret), ["cat", "whole line"]);
        caret.field = EditorField::Text;
        assert!(titles(&caret).is_empty());
    }
}

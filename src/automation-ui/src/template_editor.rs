use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, MouseDownEvent,
    Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_ass::ass_line_text;
use hikari_automation::karaoke_templates::{
    MODE_KARAOK, MODE_KEY, MODE_STOCK, Mode, decided_mode as document_decided_mode, karaok_effect,
    mode_of_line,
};
use hikari_automation::{
    KaraokeTemplaterPort, PreviewRun, TemplateKind, TemplatePreviewWindow, is_karaoke_line,
    line_of_macro, macro_line_of, macro_snapshot_of, template_kind_of, template_owners,
    template_owners_snapshot, template_preview_document, template_preview_line_of,
    template_preview_lines, template_preview_snapshot, template_preview_styles,
    template_preview_window,
};
use hikari_dock::DockPanelMeta;
use hikari_document::{Command, DocumentSession, Selection, SubtitleDocument};
use hikari_editor_core::syntax::{SyntaxRun, TextState, colour_runs as editor_colour_runs};
use hikari_i18n::{FluentArgs, I18n, Pseudo};
use hikari_lua_protocol::{MacroDialogueLine, MacroSnapshot, MacroStyleLine};
use hikari_node_effects::{flatten_graph, graph_name_of, node_field, parse_graph};
use hikari_shell::{I18nEntity, LocaleChanged, active_theme, colour_to_rgba};
use hikari_subtitle::{IntField, Line, LineFields, LineId, Record, SectionKind, SharedLine};
use hikari_theme::ThemeMetrics;

use crate::template_presets::{
    EffectParts, LnUse, PluginKaraokePreset, PresetListItem, TEMPLATE_VARIABLES,
    TemplateCompletion, VALUE_SEPARATOR, char_range, compute_completions, effect_in_mode,
    effect_parts, effect_with_class, effect_with_modifier, has_modifier, list_presets,
    load_preset_at, lua_message, stock_effect_of, strip_ass_tags_plain,
};

pub const PANEL_TEMPLATE_EDITOR: &str = "hikari.templateEditor";
pub const TEMPLATE_EDITOR_FOLD_WIDTH: f32 = 520.0;

thread_local! {
    static TEMPLATE_I18N: RefCell<Option<I18n>> = const { RefCell::new(None) };
}

fn with_i18n<R>(language: &str, pseudo: Pseudo, f: impl FnOnce(&I18n) -> R) -> R {
    TEMPLATE_I18N.with(|cell| {
        let mut guard = cell.borrow_mut();
        let i18n = guard.get_or_insert_with(I18n::bundled);
        if i18n.language() != language {
            let _ = i18n.set_language(language);
        }
        if i18n.pseudo() != pseudo {
            i18n.set_pseudo(pseudo);
        }
        f(i18n)
    })
}

pub fn template_editor_panel_meta(i18n: &I18n) -> DockPanelMeta {
    DockPanelMeta::new(
        PANEL_TEMPLATE_EDITOR,
        i18n.get("template-editor-template-editor"),
    )
}

/// Identifies an open document tab and its load generation so reload revokes stale trust and edits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentKey {
    pub document_id: u64,
    pub load_generation: u64,
}

impl DocumentKey {
    pub const fn new(document_id: u64, load_generation: u64) -> Self {
        Self {
            document_id,
            load_generation,
        }
    }
}

pub type SharedDocumentSession = Rc<RefCell<DocumentSession>>;
pub type SharedTemplater = Rc<RefCell<dyn KaraokeTemplaterPort>>;

#[derive(Debug, Clone, PartialEq)]
pub struct TemplateListRow {
    pub id: LineId,
    pub number: usize,
    pub kind: TemplateKind,
    pub effect: String,
    pub style: String,
    pub actor: String,
    pub text: String,
    pub generated: i32,
    pub seconds: f64,
    pub changed: bool,
    pub problem: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewLineRow {
    pub layer: i64,
    pub start: String,
    pub end: String,
    pub style: String,
    pub text: String,
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateIssue {
    pub line: LineId,
    pub message: String,
    pub start: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TemplateApplySummary {
    pub lines: i32,
    pub karaoke_lines: i32,
    pub seconds: f64,
    pub problems: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateApplyOutcome {
    pub kind: String,
    pub text: String,
    pub line: Option<LineId>,
    pub run_id: i32,
    pub issue: Option<TemplateIssue>,
    pub code_line: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct TemplateStats {
    generated: i32,
    seconds: f64,
}

#[derive(Debug, Clone)]
struct PendingEdit {
    line: LineId,
    text: Option<Vec<u8>>,
    effect: Option<Vec<u8>>,
    style: Option<Vec<u8>>,
    layer: Option<i64>,
    document: DocumentKey,
    base: Option<Line>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TrustState {
    templates: String,
    fields: BTreeSet<String>,
    head: String,
    graph_lua: BTreeSet<String>,
}

enum PreviewInboxKind {
    Owners {
        key: DocumentKey,
        revision: u64,
    },
    Match {
        whole: MacroSnapshot,
        source: LineId,
        generated: String,
    },
    Main {
        snapshot: MacroSnapshot,
    },
    Without,
    Values {
        source: LineId,
    },
}

struct PreviewInboxItem {
    generation: u64,
    kind: PreviewInboxKind,
    run: PreviewRun,
}

fn ass_line_key(line: &Line) -> Vec<u8> {
    let mut out = Vec::new();
    let view = line.view();
    ass_line_text(line, &view, b"", &mut out);
    out.push(0x1f);
    out.extend_from_slice(&line.translation);
    out
}

fn format_ass_time_ms(ms: i64) -> String {
    let cs = (ms.max(0) + 5) / 10;
    let h = cs / 360_000;
    let m = (cs / 6_000) % 60;
    let s = (cs / 100) % 60;
    let c = cs % 100;
    format!("{h}:{m:02}:{s:02}.{c:02}")
}

fn line_ms(line: &Line) -> (i64, i64) {
    (
        line.start.value.microseconds() / 1000,
        line.end.value.microseconds() / 1000,
    )
}

fn is_generated_fx_line(line: &Line) -> bool {
    !line.comment && line.effect == b"fx"
}

fn parse_report(report: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    let val: serde_json::Value = serde_json::from_str(report).ok()?;
    let obj = val.as_object()?;
    (obj.get("report").and_then(|v| v.as_str()) == Some("karaoke-templater")).then(|| obj.clone())
}

fn edited_line(mut line: Line, pending: &PendingEdit) -> Line {
    let mut changed = false;
    if let Some(ref text) = pending.text {
        if line.translation.is_empty() {
            line.text = text.clone();
        } else {
            line.translation = text.clone();
        }
        changed = true;
    }
    if let Some(ref effect) = pending.effect {
        line.effect = effect.clone();
        changed = true;
    }
    if let Some(ref style) = pending.style {
        line.style = style.clone();
        changed = true;
    }
    if let Some(layer) = pending.layer {
        line.layer = IntField {
            lexeme: layer.to_string().into_bytes(),
            value: layer,
        };
        changed = true;
    }
    if changed {
        line.edited = true;
    }
    line
}

fn template_key_of(line: &Line) -> String {
    format!(
        "{}\x1f{}\x1f{}\x1f{}\x1f{}",
        String::from_utf8_lossy(&line.effect),
        String::from_utf8_lossy(&line.style),
        line.layer.value,
        String::from_utf8_lossy(&line.text),
        String::from_utf8_lossy(&line.translation),
    )
}

fn form_of(line: &Line) -> String {
    let m = macro_line_of(line);
    format!("{}:{}{}\n{}", m.style.len(), m.style, m.effect, m.text)
}

fn field_of(line: &Line, whole: bool) -> String {
    let m = macro_line_of(line);
    let mut field = format!("{}:{}{}", m.style.len(), m.style, m.actor);
    if field.contains('!') {
        field.push('\n');
        field.push_str(&m.raw);
        field.push('\x1f');
        field.push_str(&m.text);
        field.push('\x1f');
        field.push_str(&m.translation);
    } else if whole {
        field.push('\n');
        field.push_str(&m.effect);
        field.push('\x1f');
        field.push_str(&m.text);
        field.push('\x1f');
        field.push_str(&m.translation);
    }
    field
}

fn generated_key(doc: &SubtitleDocument) -> String {
    let mut out = String::new();
    for line in doc.lines() {
        if is_generated_fx_line(line) && line.generated_from.0 == 0 {
            let mut raw = Vec::new();
            let view = line.view();
            ass_line_text(line, &view, b"", &mut raw);
            out.push_str(&line.id.0.to_string());
            out.push(':');
            out.push_str(&String::from_utf8_lossy(&raw));
            out.push('\x1f');
            out.push_str(&String::from_utf8_lossy(&line.translation));
            out.push('\n');
        }
    }
    out
}

fn head_of(doc: &SubtitleDocument) -> String {
    let mut out = String::new();
    let push_bytes = |out: &mut String, bytes: &[u8]| {
        out.push_str(&bytes.len().to_string());
        out.push(':');
        out.push_str(&String::from_utf8_lossy(bytes));
    };
    for section in &doc.parts().sections {
        for record in section.records.iter() {
            if section.kind == SectionKind::ScriptInfo {
                if let Record::Property(prop) = record {
                    out.push('I');
                    push_bytes(&mut out, &prop.key);
                    push_bytes(&mut out, &prop.value);
                }
            } else if section.kind == SectionKind::Styles
                && let Record::Style(style) = record
            {
                out.push('S');
                push_bytes(&mut out, &style.name);
                for field in &style.fields {
                    push_bytes(&mut out, field);
                }
            }
        }
    }
    out
}

fn add_graph_lua(line: &Line, out: &mut BTreeSet<String>) {
    let Ok(text) = std::str::from_utf8(&line.text) else {
        return;
    };
    let Ok(graph) = parse_graph(text) else {
        return;
    };
    let Ok(flat) = flatten_graph(&graph) else {
        return;
    };
    for node in &flat.nodes {
        if node.node_type == "lua.code" {
            let entry = format!(
                "{}\x1f{}\x1f{}",
                node_field(node, "code"),
                node_field(node, "inputs"),
                node_field(node, "outputs")
            );
            out.insert(entry);
        }
    }
}

fn for_each_run_line(session: &DocumentSession, with_draft: bool, mut f: impl FnMut(&Line)) {
    let draft = if with_draft {
        session.draft_record()
    } else {
        None
    };
    for line in session.document().lines() {
        if let Some(ref d) = draft
            && d.id == line.id
        {
            f(d);
        } else {
            f(line);
        }
    }
}

fn trust_state_of(session: &DocumentSession, with_draft: bool) -> TrustState {
    let mut out = TrustState::default();
    let mut whole = false;
    for_each_run_line(session, with_draft, |line| {
        if let Some(kind) = template_kind_of(line) {
            let form = form_of(line);
            out.templates
                .push_str(&format!("{}:{}:{form}", line.id.0, form.len()));
            whole = whole || kind == TemplateKind::Code || macro_line_of(line).text.contains('!');
        }
        if !whole && is_karaoke_line(line) {
            let m = macro_line_of(line);
            whole = m.style.contains('!') || m.actor.contains('!');
        }
        if graph_name_of(line).is_some() {
            add_graph_lua(line, &mut out.graph_lua);
        }
    });
    if !out.templates.is_empty() {
        for_each_run_line(session, with_draft, |line| {
            if is_karaoke_line(line) {
                out.fields.insert(field_of(line, whole));
            }
        });
    }
    if whole {
        out.head = head_of(session.document());
    }
    out
}

fn trust_covers(chosen: &TrustState, now: &TrustState) -> bool {
    chosen.templates == now.templates
        && chosen.head == now.head
        && now.fields.is_subset(&chosen.fields)
        && now.graph_lua.is_subset(&chosen.graph_lua)
}

/// Controller for the Karaoke Template Editor panel: trust state, debounced edits, live preview,
/// unmarked generated-line owner matching, completions, effect picker, mode switching, and presets.
pub struct TemplateEditorController {
    sessions: BTreeMap<DocumentKey, SharedDocumentSession>,
    active_key: Option<DocumentKey>,
    host_state: Option<Box<dyn Fn() -> String>>,
    host_seen: String,
    trusted: BTreeMap<DocumentKey, Vec<TrustState>>,
    templater: Option<SharedTemplater>,
    plugin_presets: Vec<PluginKaraokePreset>,
    editable: bool,
    shown: bool,
    was_available: bool,
    preview_on_video: bool,
    seen_document: Option<DocumentKey>,
    seen_revision: u64,
    seen_draft: String,
    apply_revision: u64,
    current: Option<LineId>,
    pending: Option<PendingEdit>,
    preview_delay_ms: u32,
    commit_delay_ms: u32,
    preview_timer_active: bool,
    commit_timer_active: bool,
    source: Option<LineId>,
    last_source: Option<LineId>,
    owners: BTreeMap<LineId, LineId>,
    owners_revision: Option<u64>,
    owners_asked: Option<u64>,
    preview: Option<Vec<Line>>,
    preview_styles: Vec<MacroStyleLine>,
    own: Vec<bool>,
    preview_kept: bool,
    preview_seconds: f64,
    issues: Vec<TemplateIssue>,
    run_error: String,
    stats: BTreeMap<LineId, TemplateStats>,
    replaced: BTreeMap<LineId, BTreeSet<LineId>>,
    matched: BTreeMap<LineId, String>,
    generation: u64,
    running: bool,
    previewing: bool,
    want_values: bool,
    preview_snapshot: Option<MacroSnapshot>,
    preview_seen: Option<SubtitleDocument>,
    preview_snapshot_key: String,
    baselines: BTreeMap<DocumentKey, BTreeMap<LineId, String>>,
    source_unknown: bool,
    applied_elsewhere: BTreeMap<DocumentKey, String>,
    last_apply: Option<TemplateApplySummary>,
    applying_on: Option<DocumentKey>,
    outcome: Option<TemplateApplyOutcome>,
    values: BTreeMap<String, String>,
    inbox: Rc<RefCell<Vec<PreviewInboxItem>>>,
    document_edited_count: u64,
    other_document_edited: Vec<DocumentKey>,
    video_changed_count: u64,
    document_trusted_count: u64,
    i18n_language: String,
    i18n_pseudo: Pseudo,
}

impl Default for TemplateEditorController {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateEditorController {
    pub fn new() -> Self {
        Self {
            sessions: BTreeMap::new(),
            active_key: None,
            host_state: None,
            host_seen: String::new(),
            trusted: BTreeMap::new(),
            templater: None,
            plugin_presets: Vec::new(),
            editable: false,
            shown: false,
            was_available: false,
            preview_on_video: true,
            seen_document: None,
            seen_revision: 0,
            seen_draft: String::new(),
            apply_revision: 0,
            current: None,
            pending: None,
            preview_delay_ms: 150,
            commit_delay_ms: 800,
            preview_timer_active: false,
            commit_timer_active: false,
            source: None,
            last_source: None,
            owners: BTreeMap::new(),
            owners_revision: None,
            owners_asked: None,
            preview: None,
            preview_styles: Vec::new(),
            own: Vec::new(),
            preview_kept: false,
            preview_seconds: 0.0,
            issues: Vec::new(),
            run_error: String::new(),
            stats: BTreeMap::new(),
            replaced: BTreeMap::new(),
            matched: BTreeMap::new(),
            generation: 0,
            running: false,
            previewing: false,
            want_values: false,
            preview_snapshot: None,
            preview_seen: None,
            preview_snapshot_key: String::new(),
            baselines: BTreeMap::new(),
            source_unknown: false,
            applied_elsewhere: BTreeMap::new(),
            last_apply: None,
            applying_on: None,
            outcome: None,
            values: BTreeMap::new(),
            inbox: Rc::new(RefCell::new(Vec::new())),
            document_edited_count: 0,
            other_document_edited: Vec::new(),
            video_changed_count: 0,
            document_trusted_count: 0,
            i18n_language: String::new(),
            i18n_pseudo: Pseudo::None,
        }
    }

    pub fn set_i18n_runtime(&mut self, i18n: &I18n) {
        self.i18n_language.clear();
        self.i18n_language.push_str(i18n.language());
        self.i18n_pseudo = i18n.pseudo();
    }

    pub fn attach_session(&mut self, key: DocumentKey, session: SharedDocumentSession) {
        self.sessions.insert(key, session);
        if self.active_key.is_none() {
            self.active_key = Some(key);
        }
    }

    pub fn detach_session(&mut self, key: DocumentKey) {
        self.sessions.remove(&key);
        if self.active_key == Some(key) {
            self.active_key = None;
        }
    }

    pub fn set_active_document(&mut self, key: Option<DocumentKey>) {
        self.active_key = key;
        self.refresh();
    }

    pub fn active_document_key(&self) -> Option<DocumentKey> {
        self.active_key
    }

    pub fn set_host_state(&mut self, state: Box<dyn Fn() -> String>) {
        self.host_state = Some(state);
        self.host_seen = self.host_state.as_ref().map_or_else(String::new, |f| f());
    }

    pub fn set_templater(&mut self, templater: Option<SharedTemplater>) {
        self.templater = templater;
        self.refresh();
    }

    pub fn set_plugin_presets(&mut self, presets: Vec<PluginKaraokePreset>) {
        self.plugin_presets = presets;
    }

    pub fn set_editable(&mut self, editable: bool) {
        self.editable = editable;
    }

    pub fn set_delays(&mut self, preview_ms: u32, commit_ms: u32) {
        self.preview_delay_ms = preview_ms;
        self.commit_delay_ms = commit_ms;
    }

    pub fn preview_delay_ms(&self) -> u32 {
        self.preview_delay_ms
    }

    pub fn commit_delay_ms(&self) -> u32 {
        self.commit_delay_ms
    }

    pub fn preview_timer_active(&self) -> bool {
        self.preview_timer_active
    }

    pub fn commit_timer_active(&self) -> bool {
        self.commit_timer_active
    }

    pub fn document_edited_count(&self) -> u64 {
        self.document_edited_count
    }

    pub fn other_document_edited(&self) -> &[DocumentKey] {
        &self.other_document_edited
    }

    pub fn video_changed_count(&self) -> u64 {
        self.video_changed_count
    }

    pub fn document_trusted_count(&self) -> u64 {
        self.document_trusted_count
    }

    fn active_session(&self) -> Option<SharedDocumentSession> {
        let key = self.active_key?;
        self.sessions.get(&key).cloned()
    }

    fn session_of(&self, key: DocumentKey) -> Option<SharedDocumentSession> {
        self.sessions.get(&key).cloned()
    }

    fn document_key(&self) -> DocumentKey {
        self.active_key.unwrap_or_default()
    }

    fn run_document(&self) -> Option<SubtitleDocument> {
        let session = self.active_session()?;
        let s = session.borrow();
        let mut doc = s.document().clone();
        if let Some(draft) = s.draft_record() {
            doc.replace_line(SharedLine::new(draft));
        }
        Some(doc)
    }

    fn pending_document(&self) -> Option<SubtitleDocument> {
        let mut doc = self.run_document()?;
        if let Some(ref p) = self.pending
            && p.document == self.document_key()
            && (p.effect.is_some() || p.style.is_some() || p.layer.is_some())
            && let Some(existing) = doc.line(p.line).map(|l| (**l).clone())
        {
            let mut fields = p.clone();
            fields.text = None;
            doc.replace_line(SharedLine::new(edited_line(existing, &fields)));
        }
        Some(doc)
    }

    fn current_record(&self) -> Option<Line> {
        let id = self.current?;
        let session = self.active_session()?;
        let s = session.borrow();
        let mut out: Line = (**s.document().line(id)?).clone();
        if let Some(draft) = s.draft_record()
            && draft.id == id
        {
            out = draft;
        }
        if let Some(ref pending) = self.pending
            && pending.line == id
            && pending.document == self.document_key()
        {
            return Some(edited_line(out, pending));
        }
        Some(out)
    }

    fn pending_session(&self) -> Option<SharedDocumentSession> {
        let pending = self.pending.as_ref()?;
        if pending.document == self.document_key() {
            self.active_session()
        } else {
            self.session_of(pending.document)
        }
    }

    fn pending_overwritten(&self) -> bool {
        let Some(ref pending) = self.pending else {
            return false;
        };
        let Some(ref base) = pending.base else {
            return false;
        };
        let Some(session) = self.pending_session() else {
            return false;
        };
        let s = session.borrow();
        if let Some(now) = s.document().line(pending.line) {
            return (pending.text.is_some()
                && (now.text != base.text || now.translation != base.translation))
                || (pending.effect.is_some() && now.effect != base.effect)
                || (pending.style.is_some() && now.style != base.style)
                || (pending.layer.is_some() && now.layer.value != base.layer.value);
        }
        false
    }

    fn take_baseline(&mut self) {
        let key = self.document_key();
        let session = self.active_session();
        let baseline = self.baselines.entry(key).or_default();
        baseline.clear();
        if let Some(session) = session {
            let s = session.borrow();
            for line in s.document().lines() {
                if template_kind_of(line).is_some() {
                    baseline.insert(line.id, template_key_of(line));
                }
            }
        }
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn set_shown(&mut self, shown: bool) {
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        if shown {
            self.preview_snapshot_key.clear();
            self.refresh();
            self.schedule_preview();
        } else {
            self.commit();
            self.preview_timer_active = false;
            self.stop_runs();
        }
        self.video_changed_count += 1;
    }

    pub fn available(&self) -> bool {
        self.active_session().is_some()
            && self
                .templater
                .as_ref()
                .is_some_and(|t| t.borrow().available())
    }

    pub fn editable(&self) -> bool {
        self.editable
    }

    pub fn template_count(&self) -> usize {
        let Some(session) = self.active_session() else {
            return 0;
        };
        let s = session.borrow();
        s.document()
            .lines()
            .filter(|l| template_kind_of(l) == Some(TemplateKind::Template))
            .count()
    }

    pub fn code_count(&self) -> usize {
        let Some(session) = self.active_session() else {
            return 0;
        };
        let s = session.borrow();
        s.document()
            .lines()
            .filter(|l| template_kind_of(l) == Some(TemplateKind::Code))
            .count()
    }

    pub fn karaoke_count(&self) -> usize {
        let Some(session) = self.active_session() else {
            return 0;
        };
        let s = session.borrow();
        s.document().lines().filter(|l| is_karaoke_line(l)).count()
    }

    pub fn templates(&self) -> Vec<TemplateListRow> {
        let Some(session) = self.active_session() else {
            return Vec::new();
        };
        let s = session.borrow();
        let baseline = self.baselines.get(&self.document_key());
        let mut out = Vec::new();
        for (idx, line) in s.document().lines().enumerate() {
            let Some(kind) = template_kind_of(line) else {
                continue;
            };
            let record: Line = if self.current == Some(line.id) {
                self.current_record().unwrap_or_else(|| (**line).clone())
            } else {
                (**line).clone()
            };
            let stats = self.stats.get(&line.id);
            let changed = baseline
                .and_then(|b| b.get(&line.id))
                .is_none_or(|base_key| *base_key != template_key_of(&record));
            let problem = self.issues.iter().any(|i| i.line == line.id)
                || self
                    .outcome
                    .as_ref()
                    .and_then(|o| o.issue.as_ref())
                    .is_some_and(|i| i.line == line.id);
            let text_bytes = if record.translation.is_empty() {
                &record.text
            } else {
                &record.translation
            };
            out.push(TemplateListRow {
                id: line.id,
                number: idx + 1,
                kind,
                effect: String::from_utf8_lossy(&record.effect).into_owned(),
                style: String::from_utf8_lossy(&record.style).into_owned(),
                actor: String::from_utf8_lossy(&record.actor).into_owned(),
                text: String::from_utf8_lossy(text_bytes).into_owned(),
                generated: stats.map_or(-1, |st| st.generated),
                seconds: stats.map_or(-1.0, |st| st.seconds),
                changed,
                problem,
            });
        }
        out
    }

    pub fn current(&self) -> Option<LineId> {
        self.current
    }

    pub fn set_current(&mut self, id: Option<LineId>) {
        if id == self.current {
            return;
        }
        self.commit();
        self.current = id;
        self.preview_snapshot_key.clear();
        self.schedule_preview();
    }

    pub fn current_number(&self) -> usize {
        let Some(cur) = self.current else {
            return 0;
        };
        let Some(session) = self.active_session() else {
            return 0;
        };
        let s = session.borrow();
        s.document()
            .lines()
            .position(|l| l.id == cur)
            .map_or(0, |i| i + 1)
    }

    pub fn current_is_code(&self) -> bool {
        self.current_record()
            .is_some_and(|r| template_kind_of(&r) == Some(TemplateKind::Code))
    }

    pub fn effect(&self) -> String {
        self.current_record()
            .map(|r| String::from_utf8_lossy(&r.effect).into_owned())
            .unwrap_or_default()
    }

    pub fn style(&self) -> String {
        self.current_record()
            .map(|r| String::from_utf8_lossy(&r.style).into_owned())
            .unwrap_or_default()
    }

    pub fn layer(&self) -> i64 {
        self.current_record().map_or(0, |r| r.layer.value)
    }

    pub fn text(&self) -> String {
        self.current_record()
            .map(|r| {
                let bytes = if r.translation.is_empty() {
                    &r.text
                } else {
                    &r.translation
                };
                String::from_utf8_lossy(bytes).into_owned()
            })
            .unwrap_or_default()
    }

    pub fn styles(&self) -> Vec<String> {
        let Some(session) = self.active_session() else {
            return Vec::new();
        };
        let s = session.borrow();
        let mut out = Vec::new();
        for section in &s.document().parts().sections {
            for record in section.records.iter() {
                if let Record::Style(st) = record {
                    out.push(String::from_utf8_lossy(&st.name).into_owned());
                }
            }
        }
        out
    }

    pub fn presets(&self) -> Vec<PresetListItem> {
        with_i18n(&self.i18n_language, self.i18n_pseudo, |i18n| {
            list_presets(i18n, &self.plugin_presets)
        })
    }

    pub fn problem(&self) -> String {
        for issue in &self.issues {
            if self.current == Some(issue.line) {
                return issue.message.clone();
            }
        }
        self.run_error.clone()
    }

    pub fn problem_range(&self) -> Option<(usize, usize)> {
        let cur = self.current?;
        for issue in &self.issues {
            if issue.line != cur || issue.start < 1 {
                continue;
            }
            return char_range(&self.text(), issue.start, issue.length);
        }
        None
    }

    pub fn has_problems(&self) -> bool {
        !self.issues.is_empty() || !self.run_error.is_empty()
    }

    pub fn source(&self) -> Option<LineId> {
        self.source
    }

    pub fn source_unknown(&self) -> bool {
        self.source_unknown
    }

    fn source_record(&self) -> Option<Line> {
        let source_id = self.source?;
        let session = self.active_session()?;
        let s = session.borrow();
        let mut out: Line = if let Some(draft) = s.draft_record()
            && draft.id == source_id
        {
            draft
        } else {
            (**s.document().line(source_id)?).clone()
        };
        if let Some(ref pending) = self.pending
            && pending.line == out.id
            && pending.document == self.document_key()
        {
            out = edited_line(out, pending);
        }
        Some(out)
    }

    pub fn source_number(&self) -> usize {
        let Some(source_id) = self.source else {
            return 0;
        };
        let Some(session) = self.active_session() else {
            return 0;
        };
        let s = session.borrow();
        s.document()
            .lines()
            .position(|l| l.id == source_id)
            .map_or(0, |i| i + 1)
    }

    pub fn source_style(&self) -> String {
        self.source_record()
            .map(|r| String::from_utf8_lossy(&r.style).into_owned())
            .unwrap_or_default()
    }

    pub fn source_text(&self) -> String {
        self.source_record()
            .map(|r| {
                let bytes = if r.translation.is_empty() {
                    &r.text
                } else {
                    &r.translation
                };
                strip_ass_tags_plain(bytes)
            })
            .unwrap_or_default()
    }

    pub fn source_start_ms(&self) -> i64 {
        self.source_record().map_or(0, |r| line_ms(&r).0)
    }

    pub fn source_end_ms(&self) -> i64 {
        self.source_record().map_or(0, |r| line_ms(&r).1)
    }

    pub fn preview_lines(&self) -> Vec<PreviewLineRow> {
        let Some(ref preview) = self.preview else {
            return Vec::new();
        };
        preview
            .iter()
            .enumerate()
            .map(|(k, l)| {
                let (start_ms, end_ms) = line_ms(l);
                let text_bytes = if l.translation.is_empty() {
                    &l.text
                } else {
                    &l.translation
                };
                PreviewLineRow {
                    layer: l.layer.value,
                    start: format_ass_time_ms(start_ms),
                    end: format_ass_time_ms(end_ms),
                    style: String::from_utf8_lossy(&l.style).into_owned(),
                    text: String::from_utf8_lossy(text_bytes).into_owned(),
                    own: self.own.get(k).copied().unwrap_or(false),
                }
            })
            .collect()
    }

    pub fn preview_ms(&self) -> f64 {
        self.preview_seconds * 1000.0
    }

    pub fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    pub fn preview_kept(&self) -> bool {
        self.preview_kept
    }

    pub fn preview_on_video(&self) -> bool {
        self.preview_on_video
    }

    pub fn set_preview_on_video(&mut self, on: bool) {
        if on == self.preview_on_video {
            return;
        }
        self.preview_on_video = on;
        self.video_changed_count += 1;
    }

    pub fn video_preview(&self) -> bool {
        let Some(source_id) = self.source else {
            return false;
        };
        let Some(session) = self.active_session() else {
            return false;
        };
        self.shown
            && self.preview_on_video
            && self.preview.is_some()
            && session.borrow().document().line(source_id).is_some()
    }

    pub fn video_window(&self, time_ms: i64, playing: bool) -> TemplatePreviewWindow {
        if !self.video_preview() {
            return TemplatePreviewWindow::default();
        }
        let Some(source_id) = self.source else {
            return TemplatePreviewWindow::default();
        };
        let Some(session) = self.active_session() else {
            return TemplatePreviewWindow::default();
        };
        let s = session.borrow();
        let Some(source_line) = s.document().line(source_id) else {
            return TemplatePreviewWindow::default();
        };
        let (mut from, mut to) = line_ms(source_line);
        let mut ends = Vec::new();
        if let Some(ref preview) = self.preview {
            for l in preview {
                let (st, en) = line_ms(l);
                from = from.min(st);
                to = to.max(en);
                ends.push(en);
            }
        }
        if playing && (time_ms < from || time_ms >= to) {
            for l in s.document().lines() {
                ends.push(line_ms(l).1);
            }
            ends.sort_unstable();
        }
        template_preview_window(time_ms, playing, from, to, &ends)
    }

    pub fn video_document(
        &self,
        doc: &SubtitleDocument,
        time_ms: i64,
        playing: bool,
    ) -> Option<SubtitleDocument> {
        if !self.video_preview() {
            return None;
        }
        let source_id = self.source?;
        let preview = self.preview.as_ref()?;
        let session = self.active_session()?;
        let owners_known = self.owners_revision == Some(session.borrow().revision());
        let empty_replaced = BTreeSet::new();
        let replaced = self.replaced.get(&source_id).unwrap_or(&empty_replaced);
        let empty_owners = BTreeMap::new();
        let owners = if owners_known {
            &self.owners
        } else {
            &empty_owners
        };
        Some(template_preview_document(
            doc,
            source_id,
            preview,
            replaced,
            self.video_window(time_ms, playing),
            owners,
            &self.preview_styles,
        ))
    }

    pub fn preview_pending(&self) -> bool {
        self.shown
            && self.trusted()
            && (self.preview_timer_active || self.previewing || self.owners_asked.is_some())
    }

    pub fn can_apply(&self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        self.available()
            && self.editable
            && !session.borrow().is_read_only()
            && self.template_count() > 0
            && !self.has_problems()
            && !self.preview_pending()
    }

    pub fn can_apply_selected(&self) -> bool {
        if !self.can_apply() {
            return false;
        }
        let Some(session) = self.active_session() else {
            return false;
        };
        let Some(doc) = self.run_document() else {
            return false;
        };
        let selected = session.borrow().selection().selected.clone();
        let karaoke: BTreeSet<LineId> = doc
            .lines()
            .filter(|l| is_karaoke_line(l))
            .map(|l| l.id)
            .collect();
        doc.lines().any(|l| {
            selected.contains(&l.id)
                && (karaoke.contains(&l.id)
                    || (is_generated_fx_line(l) && karaoke.contains(&l.generated_from)))
        })
    }

    fn trusted_in(&self, session: &DocumentSession, key: DocumentKey, with_draft: bool) -> bool {
        let Some(states) = self.trusted.get(&key) else {
            return false;
        };
        let now = trust_state_of(session, with_draft);
        states.iter().any(|chosen| trust_covers(chosen, &now))
    }

    fn trust_session(&mut self, session: &DocumentSession, key: DocumentKey) {
        let states = self.trusted.entry(key).or_default();
        let now = trust_state_of(session, true);
        if !states.iter().any(|chosen| trust_covers(chosen, &now)) {
            states.push(now);
        }
    }

    fn trust_current(&mut self) {
        let key = self.document_key();
        if let Some(session) = self.active_session() {
            let s = session.borrow();
            self.trust_session(&s, key);
        }
    }

    pub fn trusted(&self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        self.trusted_in(&session.borrow(), self.document_key(), true)
    }

    pub fn trust_document(&mut self) {
        if self.active_session().is_none() || self.trusted() {
            return;
        }
        self.trust_current();
        self.preview_snapshot_key.clear();
        self.update_source();
        self.schedule_preview();
        self.document_trusted_count += 1;
    }

    /// Runs a node-effects edit on the active document while preserving prior trust if trusted.
    pub fn edit_keeping_trust(&mut self, edit: impl FnOnce() -> bool) -> bool {
        let chosen = self.trusted();
        if !edit() {
            return false;
        }
        if chosen {
            self.trust_current();
        }
        true
    }

    pub fn changed_number(&self) -> usize {
        self.templates()
            .into_iter()
            .find(|row| row.changed)
            .map_or(0, |row| row.number)
    }

    pub fn changed_count(&self) -> usize {
        self.templates()
            .into_iter()
            .filter(|row| row.changed)
            .count()
    }

    pub fn last_apply(&self) -> Option<&TemplateApplySummary> {
        self.last_apply.as_ref()
    }

    pub fn applying(&self) -> bool {
        self.applying_on == Some(self.document_key())
    }

    pub fn outcome(&self) -> Option<&TemplateApplyOutcome> {
        self.outcome.as_ref()
    }

    pub fn outcome_range(&self) -> Option<(usize, usize)> {
        let outcome = self.outcome.as_ref()?;
        let issue = outcome.issue.as_ref()?;
        if self.current != Some(issue.line) {
            return None;
        }
        let text = self.text();
        if issue.start >= 1 {
            return char_range(&text, issue.start, issue.length);
        }
        if outcome.code_line < 1 {
            return None;
        }
        let chars: Vec<char> = text.chars().collect();
        let mut from = 0usize;
        for _ in 1..outcome.code_line {
            let rel = chars[from..].iter().position(|&c| c == '\n')?;
            from += rel + 1;
        }
        let to = chars[from..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(chars.len(), |rel| from + rel);
        Some((from, to))
    }

    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }

    fn decided_mode(&self) -> Option<Mode> {
        let session = self.active_session()?;
        let s = session.borrow();
        document_decided_mode(s.document())
    }

    pub fn mode_undecided(&self) -> bool {
        self.active_session().is_some() && self.decided_mode().is_none()
    }

    pub fn karaok_mode(&self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        let default_mode = if session.borrow().is_new_document() {
            Mode::KaraOK
        } else {
            Mode::Stock
        };
        self.decided_mode().unwrap_or(default_mode) == Mode::KaraOK
    }

    pub fn karaok_presets_usable(&self) -> bool {
        self.karaok_mode() || self.mode_undecided()
    }

    pub fn mode_in_file(&self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        let s = session.borrow();
        s.document()
            .script_info(MODE_KEY.as_bytes())
            .and_then(|v| std::str::from_utf8(v).ok())
            .and_then(mode_of_line)
            .is_some()
    }

    fn current_mode(&self) -> Mode {
        if self.karaok_mode() {
            Mode::KaraOK
        } else {
            Mode::Stock
        }
    }

    pub fn set_karaok_mode(&mut self, kara_ok: bool) -> bool {
        self.commit();
        let Some(session) = self.active_session() else {
            return false;
        };
        if !self.editable || (self.mode_in_file() && self.karaok_mode() == kara_ok) {
            return false;
        }
        let chosen = self.trusted();
        let value = if kara_ok { MODE_KARAOK } else { MODE_STOCK }
            .as_bytes()
            .to_vec();
        let rev = session.borrow().revision();
        let cmd = Command::new(
            b"Set template mode".to_vec(),
            rev,
            BTreeSet::new(),
            false,
            move |doc: &mut SubtitleDocument| doc.set_script_info(MODE_KEY.as_bytes(), value),
        );
        if session.borrow_mut().run(cmd).is_err() {
            return false;
        }
        if chosen {
            self.trust_current();
        }
        self.seen_revision = session.borrow().revision();
        self.document_edited_count += 1;
        self.schedule_preview();
        true
    }

    fn edit(&mut self, change: PendingEdit) {
        let Some(cur_id) = self.current else {
            return;
        };
        let Some(session) = self.active_session() else {
            return;
        };
        if !self.editable || session.borrow().document().line(cur_id).is_none() {
            return;
        }
        if let Some(ref p) = self.pending
            && (p.line != cur_id || p.document != self.document_key())
        {
            self.commit();
            if self.pending.is_some() {
                return;
            }
        }
        let effect_changed = change.effect.is_some();
        if self.pending.is_none() {
            let base = session
                .borrow()
                .document()
                .line(cur_id)
                .map(|l| (**l).clone());
            self.pending = Some(PendingEdit {
                line: cur_id,
                text: None,
                effect: None,
                style: None,
                layer: None,
                document: self.document_key(),
                base,
            });
        }
        if let Some(ref mut pending) = self.pending {
            if change.text.is_some() {
                pending.text = change.text;
            }
            if change.effect.is_some() {
                pending.effect = change.effect;
            }
            if change.style.is_some() {
                pending.style = change.style;
            }
            if change.layer.is_some() {
                pending.layer = change.layer;
            }
        }
        self.last_apply = None;
        self.outcome = None;
        self.commit_timer_active = true;
        if effect_changed {
            self.update_source();
        }
        self.schedule_preview();
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text != self.text() {
            self.edit(PendingEdit {
                line: LineId(0),
                text: Some(text.into_bytes()),
                effect: None,
                style: None,
                layer: None,
                document: self.document_key(),
                base: None,
            });
        }
    }

    pub fn set_effect(&mut self, effect: impl Into<String>) {
        let effect = effect.into();
        if effect != self.effect() {
            self.edit(PendingEdit {
                line: LineId(0),
                text: None,
                effect: Some(effect.into_bytes()),
                style: None,
                layer: None,
                document: self.document_key(),
                base: None,
            });
        }
    }

    pub fn set_style(&mut self, style: impl Into<String>) {
        let style = style.into();
        if style == self.style() {
            return;
        }
        self.edit(PendingEdit {
            line: LineId(0),
            text: None,
            effect: None,
            style: Some(style.into_bytes()),
            layer: None,
            document: self.document_key(),
            base: None,
        });
        self.commit();
    }

    pub fn set_layer(&mut self, layer: i64) {
        if layer == self.layer() {
            return;
        }
        self.edit(PendingEdit {
            line: LineId(0),
            text: None,
            effect: None,
            style: None,
            layer: Some(layer),
            document: self.document_key(),
            base: None,
        });
        self.commit();
    }

    pub fn commit(&mut self) {
        let Some(change) = self.pending.clone() else {
            return;
        };
        let Some(session) = self.pending_session() else {
            self.pending = None;
            self.commit_timer_active = false;
            return;
        };
        if self.pending_overwritten() {
            self.pending = None;
            self.commit_timer_active = false;
            return;
        }
        if session.borrow().document().line(change.line).is_none() {
            self.pending = None;
            self.commit_timer_active = false;
            return;
        }
        if session.borrow().draft_line() == Some(change.line) {
            let committed = session.borrow_mut().commit_draft();
            if !committed && session.borrow().draft_line() == Some(change.line) {
                self.commit_timer_active = true;
                return;
            }
        }
        let Some(was) = session
            .borrow()
            .document()
            .line(change.line)
            .map(|l| (**l).clone())
        else {
            self.pending = None;
            self.commit_timer_active = false;
            return;
        };
        let next = edited_line(was.clone(), &change);
        if template_key_of(&next) == template_key_of(&was) {
            self.pending = None;
            self.commit_timer_active = false;
            return;
        }
        let chosen = template_kind_of(&was).is_some()
            && self.trusted_in(&session.borrow(), change.document, true);
        let rev = session.borrow().revision();
        let mut touches = BTreeSet::new();
        touches.insert(change.line);
        let next_for_cmd = next;
        let cmd = Command::new(
            b"Edit template".to_vec(),
            rev,
            touches,
            false,
            move |doc: &mut SubtitleDocument| doc.replace_line(SharedLine::new(next_for_cmd)),
        );
        if session.borrow_mut().run(cmd).is_err() {
            self.commit_timer_active = true;
            return;
        }
        self.pending = None;
        self.commit_timer_active = false;
        if chosen {
            let s = session.borrow();
            self.trust_session(&s, change.document);
        }
        if change.document == self.document_key() {
            self.seen_revision = session.borrow().revision();
            self.document_edited_count += 1;
        } else {
            self.other_document_edited.push(change.document);
            self.document_edited_count += 1;
        }
    }

    pub fn flush_commit_timer(&mut self) {
        if self.commit_timer_active {
            self.commit_timer_active = false;
            self.commit();
        }
    }

    pub fn flush_preview_timer(&mut self) {
        if self.preview_timer_active {
            self.preview_timer_active = false;
            self.run_preview();
        }
    }

    pub fn poll_completions(&mut self) {
        self.drain_preview_inbox();
    }

    pub fn apply(&mut self, selected_only: bool) -> bool {
        self.commit();
        if self.preview_timer_active {
            self.preview_timer_active = false;
            self.run_preview();
        }
        let allowed = if selected_only {
            self.can_apply_selected()
        } else {
            self.can_apply()
        };
        if !allowed || self.pending.is_some() {
            return false;
        }
        let Some(templater) = self.templater.clone() else {
            return false;
        };
        let res = templater.borrow_mut().apply(selected_only);
        drop(templater);
        res
    }

    pub fn applied(&mut self, report: &str, ran_on: Option<DocumentKey>) {
        if let Some(key) = ran_on
            && key != self.document_key()
        {
            self.applied_elsewhere.insert(key, report.to_owned());
            return;
        }
        let Some(obj) = parse_report(report) else {
            return;
        };
        let Some(session) = self.active_session() else {
            return;
        };
        let (lines_snapshot, rev) = {
            let s = session.borrow();
            let v: Vec<Line> = s.document().lines().map(|l| (**l).clone()).collect();
            (v, s.revision())
        };
        self.stats.clear();
        if let Some(arr) = obj.get("templates").and_then(|v| v.as_array()) {
            for item in arr {
                let number = item.get("line").and_then(|v| v.as_i64()).unwrap_or(0);
                if number >= 1 && (number as usize) <= lines_snapshot.len() {
                    let line_id = lines_snapshot[(number as usize) - 1].id;
                    self.stats.insert(
                        line_id,
                        TemplateStats {
                            generated: item.get("generated").and_then(|v| v.as_i64()).unwrap_or(0)
                                as i32,
                            seconds: item.get("seconds").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        },
                    );
                }
            }
        }
        self.last_apply = Some(TemplateApplySummary {
            lines: obj.get("generated").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            karaoke_lines: obj
                .get("karaoke_lines")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32,
            seconds: obj.get("seconds").and_then(|v| v.as_f64()).unwrap_or(0.0),
            problems: obj.get("problems").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
        });
        self.outcome = None;
        if let Some(issues) = obj.get("issues").and_then(|v| v.as_array())
            && let Some(first) = issues.first()
        {
            let number = first.get("line").and_then(|v| v.as_i64()).unwrap_or(0);
            if number >= 1 && (number as usize) <= lines_snapshot.len() {
                let line = &lines_snapshot[(number as usize) - 1];
                let raw_msg = first.get("message").and_then(|v| v.as_str()).unwrap_or("");
                let (code_line, said) = lua_message(raw_msg);
                let is_code = template_kind_of(line) == Some(TemplateKind::Code);
                let effect_str = String::from_utf8_lossy(&line.effect).into_owned();
                let more = issues.len().saturating_sub(1);
                let text = with_i18n(&self.i18n_language, self.i18n_pseudo, |i18n| {
                    let where_str = if is_code && code_line > 0 {
                        let mut args = FluentArgs::new();
                        args.set("arg1", effect_str.as_str());
                        args.set("arg2", code_line as i64);
                        args.set("arg3", said.as_str());
                        i18n.format("template-editor-line-45925605", &args)
                    } else {
                        let mut args = FluentArgs::new();
                        args.set("arg1", effect_str.as_str());
                        args.set("arg2", said.as_str());
                        i18n.format("template-editor-text-ead9191f", &args)
                    };
                    if more > 0 {
                        let mut args = FluentArgs::new();
                        args.set("arg1", where_str);
                        args.set("count", more as i64);
                        i18n.format("template-editor-templates-applied-with-problems-and", &args)
                    } else {
                        let mut args = FluentArgs::new();
                        args.set("arg1", where_str);
                        i18n.format("template-editor-templates-applied-with-problems", &args)
                    }
                });
                let start = first
                    .get("start")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .max(0) as usize;
                let length = first
                    .get("length")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .max(0) as usize;
                self.outcome = Some(TemplateApplyOutcome {
                    kind: "problems".to_owned(),
                    text,
                    line: Some(line.id),
                    run_id: 0,
                    issue: Some(TemplateIssue {
                        line: line.id,
                        message: said,
                        start,
                        length,
                    }),
                    code_line: if is_code { code_line } else { 0 },
                });
                if template_kind_of(line).is_some() {
                    self.set_current(Some(line.id));
                }
            }
        }
        if obj.get("mode").and_then(|v| v.as_str()) != Some("selected") {
            self.take_baseline();
        }
        self.trust_current();
        self.apply_revision = rev;
        self.replaced.clear();
        self.matched.clear();
        self.preview_snapshot_key.clear();
    }

    pub fn run_started(&mut self, ran_on: DocumentKey) {
        self.applying_on = Some(ran_on);
        if ran_on == self.document_key() {
            self.outcome = None;
        }
    }

    pub fn run_ended(&mut self, ended: &str, text: &str, run_id: i32, ran_on: DocumentKey) {
        self.applying_on = None;
        if ran_on != self.document_key() {
            return;
        }
        if matches!(ended, "refused" | "failed" | "lost" | "stopped") {
            let said = lua_message(text).1;
            let formatted = with_i18n(&self.i18n_language, self.i18n_pseudo, |i18n| {
                let reason = if said.is_empty() {
                    i18n.get("template-editor-the-templater-stopped-before-it-352a06ff")
                        .into_owned()
                } else {
                    said
                };
                let mut args = FluentArgs::new();
                args.set("arg1", reason);
                i18n.format("template-editor-templates-not-applied", &args)
            });
            self.outcome = Some(TemplateApplyOutcome {
                kind: "stopped".to_owned(),
                text: formatted,
                line: None,
                run_id,
                issue: None,
                code_line: 0,
            });
            if let Some(session) = self.active_session() {
                self.apply_revision = session.borrow().revision();
            }
        } else if let Some(ref mut outcome) = self.outcome {
            outcome.run_id = run_id;
        }
    }

    pub fn insert_template(&mut self, effect: &str) -> bool {
        let d = MacroDialogueLine {
            effect: self.effect_in_mode(effect),
            ..Default::default()
        };
        let write_mode = self.karaok_mode() && self.mode_undecided();
        self.insert_lines(b"New template", vec![d], write_mode)
    }

    pub fn insert_preset(&mut self, index: usize) -> bool {
        let Some(preset) = load_preset_at(index, &self.plugin_presets) else {
            return false;
        };
        if preset.kara_ok && !self.karaok_presets_usable() {
            return false;
        }
        let translate = self.karaok_mode() && !preset.kara_ok;
        let lines: Vec<MacroDialogueLine> = preset
            .lines
            .iter()
            .map(|l| MacroDialogueLine {
                layer: l.layer as i32,
                effect: if translate {
                    karaok_effect(&l.effect)
                } else {
                    l.effect.clone()
                },
                text: l.text.clone(),
                ..Default::default()
            })
            .collect();
        let write_mode = (self.karaok_mode() || preset.kara_ok) && self.mode_undecided();
        self.insert_lines(b"New template from preset", lines, write_mode)
    }

    fn insert_lines(
        &mut self,
        command_name: &[u8],
        made: Vec<MacroDialogueLine>,
        write_karaok_mode: bool,
    ) -> bool {
        self.commit();
        let Some(session) = self.active_session() else {
            return false;
        };
        if !self.editable || made.is_empty() {
            return false;
        }
        let first_karaoke_id = {
            let s = session.borrow();
            s.document()
                .lines()
                .find(|l| is_karaoke_line(l))
                .map(|l| l.id)
        };
        if let Some(first_id) = first_karaoke_id
            && session.borrow().draft_line() == Some(first_id)
        {
            let committed = session.borrow_mut().commit_draft();
            if !committed && session.borrow().draft_line().is_some() {
                return false;
            }
        }
        let (before, style) = {
            let s = session.borrow();
            let first = s.document().lines().find(|l| is_karaoke_line(l));
            if let Some(line) = first {
                (
                    Some(line.id),
                    String::from_utf8_lossy(&line.style).into_owned(),
                )
            } else {
                let first_style = self.styles().into_iter().next().unwrap_or_default();
                (None, first_style)
            }
        };
        let fresh: Vec<Line> = made
            .into_iter()
            .map(|mut d| {
                d.comment = true;
                d.style = style.clone();
                line_of_macro(&d)
            })
            .collect();
        let chosen = self.trusted();
        let rev = session.borrow().revision();
        let mut touches = BTreeSet::new();
        if let Some(b) = before {
            touches.insert(b);
        }
        let added = Rc::new(RefCell::new(None::<LineId>));
        let added_slot = Rc::clone(&added);
        let cmd = Command::new(
            command_name.to_vec(),
            rev,
            touches,
            false,
            move |doc: &mut SubtitleDocument| {
                if write_karaok_mode
                    && !doc.set_script_info(MODE_KEY.as_bytes(), MODE_KARAOK.as_bytes().to_vec())
                {
                    return false;
                }
                for line in &fresh {
                    let shared = SharedLine::new(line.clone());
                    let inserted = match before {
                        Some(b) => doc.insert_line_before(b, &shared),
                        None => doc.append_line(&shared),
                    };
                    let Some(id) = inserted else {
                        return false;
                    };
                    let mut slot = added_slot.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(id);
                    }
                }
                true
            },
        );
        if session.borrow_mut().run(cmd).is_err() {
            return false;
        }
        let Some(first_added) = *added.borrow() else {
            return false;
        };
        if chosen {
            self.trust_current();
        }
        self.seen_revision = session.borrow().revision();
        self.current = Some(first_added);
        self.document_edited_count += 1;
        self.schedule_preview();
        true
    }

    pub fn host_changed(&mut self) {
        let now = self.host_state.as_ref().map_or_else(String::new, |f| f());
        if now == self.host_seen {
            return;
        }
        self.host_seen = now;
        self.preview_snapshot_key.clear();
        self.schedule_preview();
    }

    pub fn refresh(&mut self) {
        let active_key = self.active_key;
        if active_key != self.seen_document {
            self.commit();
            self.seen_document = active_key;
            self.pending = None;
            self.commit_timer_active = false;
            self.current = None;
            self.source = None;
            self.last_source = None;
            self.preview = None;
            self.own.clear();
            self.issues.clear();
            self.run_error.clear();
            self.stats.clear();
            self.replaced.clear();
            self.matched.clear();
            self.owners.clear();
            self.owners_revision = None;
            self.values.clear();
            self.last_apply = None;
            self.outcome = None;
            self.preview_snapshot_key.clear();
            self.stop_runs();
        }
        let Some(session) = self.active_session() else {
            self.video_changed_count += 1;
            return;
        };
        if self.pending.is_some() && self.pending_overwritten() {
            self.pending = None;
            self.commit_timer_active = false;
        }
        let key = self.document_key();
        if !self.baselines.contains_key(&key) {
            self.take_baseline();
        }
        if let Some(report) = self.applied_elsewhere.remove(&key) {
            self.applied(&report, None);
        }
        let (active_line, first_template, active_is_template, current_valid, rev, drafted) = {
            let s = session.borrow();
            let doc = s.document();
            let active = s.selection().active;
            let active_is_tpl = active
                .and_then(|id| doc.line(id))
                .is_some_and(|l| template_kind_of(l).is_some());
            let cur_valid = self
                .current
                .and_then(|id| doc.line(id))
                .is_some_and(|l| template_kind_of(l).is_some());
            let first_tpl = doc
                .lines()
                .find(|l| template_kind_of(l).is_some())
                .map(|l| l.id);
            let drafted = match s.draft_record() {
                Some(d) => format!(
                    "{}\n{}\x1f{}",
                    d.id.0,
                    macro_line_of(&d).raw,
                    String::from_utf8_lossy(&d.translation)
                ),
                None => String::new(),
            };
            (
                active,
                first_tpl,
                active_is_tpl,
                cur_valid,
                s.revision(),
                drafted,
            )
        };
        if active_is_template && active_line != self.current {
            self.set_current(active_line);
        }
        if self.current.is_some() && !current_valid {
            self.pending = None;
            self.current = None;
        }
        if self.current.is_none() {
            self.current = first_template;
        }
        {
            let s = session.borrow();
            self.replaced
                .retain(|id, _| s.document().line(*id).is_some());
        }
        self.update_source();
        let ready = self.available();
        let became_ready = ready && !self.was_available;
        let unloaded = !ready && self.was_available;
        self.was_available = ready;
        if became_ready {
            self.preview_snapshot_key.clear();
        }
        if (!self.trusted() || unloaded)
            && (self.preview.is_some()
                || self.previewing
                || !self.issues.is_empty()
                || !self.run_error.is_empty())
        {
            self.clear_preview();
        }
        if rev != self.seen_revision || became_ready || drafted != self.seen_draft {
            self.seen_draft = drafted;
            self.seen_revision = rev;
            if rev != self.apply_revision {
                self.last_apply = None;
                self.outcome = None;
            }
            self.schedule_preview();
        }
        self.host_changed();
    }

    fn update_source(&mut self) {
        let Some(session) = self.active_session() else {
            return;
        };
        let (doc, active, rev) = {
            let s = session.borrow();
            let needs_drafted = s.draft_record().is_some()
                || self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.document == self.document_key());
            let doc = if needs_drafted {
                self.pending_document()
                    .unwrap_or_else(|| s.document().clone())
            } else {
                s.document().clone()
            };
            (doc, s.selection().active, s.revision())
        };
        let mut source = hikari_automation::template_preview_source(&doc, active, self.last_source);
        let active_line = active.and_then(|id| doc.line(id));
        let mut unknown = false;
        if let Some(line) = active_line
            && is_generated_fx_line(line)
            && line.generated_from.0 == 0
        {
            if self.owners_revision == Some(rev) {
                match self.owners.get(&line.id) {
                    Some(&owner) => {
                        source = Some(owner);
                    }
                    None => {
                        unknown = true;
                        source = None;
                    }
                }
            } else if self.owners_asked == Some(rev) || self.ask_owners() {
                return;
            }
        }
        self.source_unknown = unknown;
        if source == self.source {
            return;
        }
        self.source = source;
        if source.is_some() {
            self.last_source = source;
        }
        self.stop_runs();
        self.preview = None;
        self.own.clear();
        self.issues.clear();
        self.run_error.clear();
        self.preview_kept = false;
        self.preview_seconds = 0.0;
        self.values.clear();
        self.preview_snapshot_key.clear();
        self.video_changed_count += 1;
        self.schedule_preview();
    }

    fn clear_preview(&mut self) {
        self.stop_runs();
        self.preview = None;
        self.own.clear();
        self.issues.clear();
        self.run_error.clear();
        self.preview_kept = false;
        self.preview_snapshot_key.clear();
        self.video_changed_count += 1;
    }

    fn stop_runs(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.running = false;
        self.previewing = false;
        self.owners_asked = None;
        if let Some(ref templater) = self.templater {
            templater.borrow_mut().cancel_preview();
        }
    }

    fn ask_owners(&mut self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        let key = self.document_key();
        if !self.shown
            || !self.available()
            || !self.trusted()
            || !self.trusted_in(&session.borrow(), key, false)
        {
            return false;
        }
        let (snapshot, revision) = {
            let s = session.borrow();
            (template_owners_snapshot(s.document()), s.revision())
        };
        let Some(snapshot) = snapshot else {
            self.owners.clear();
            self.owners_revision = Some(revision);
            return false;
        };
        self.stop_runs();
        self.owners_asked = Some(revision);
        let generation = self.generation;
        let inbox = Rc::clone(&self.inbox);
        let Some(templater) = self.templater.clone() else {
            return false;
        };
        templater.borrow_mut().preview(
            &snapshot,
            Box::new(move |run| {
                inbox.borrow_mut().push(PreviewInboxItem {
                    generation,
                    kind: PreviewInboxKind::Owners { key, revision },
                    run,
                });
            }),
        );
        self.drain_preview_inbox();
        true
    }

    fn pending_texts(&self) -> BTreeMap<LineId, Vec<u8>> {
        let mut out = BTreeMap::new();
        if let Some(ref p) = self.pending
            && let Some(ref text) = p.text
            && p.document == self.document_key()
        {
            out.insert(p.line, text.clone());
        }
        out
    }

    fn schedule_preview(&mut self) {
        if !self.shown || self.templater.is_none() || !self.trusted() {
            return;
        }
        self.preview_timer_active = true;
    }

    fn run_preview(&mut self) {
        if self.owners_asked.is_some() {
            return;
        }
        if !self.shown || !self.available() || self.source.is_none() || !self.trusted() {
            self.running = false;
            self.previewing = false;
            if self.want_values {
                let generation = self.generation;
                self.run_values(generation);
            }
            return;
        }
        let Some(seen) = self.pending_document() else {
            return;
        };
        if !seen
            .lines()
            .any(|l| template_kind_of(l) == Some(TemplateKind::Template))
        {
            if self.preview.is_some()
                || self.running
                || self.previewing
                || !self.issues.is_empty()
                || !self.run_error.is_empty()
            {
                self.clear_preview();
            }
            self.running = false;
            self.previewing = false;
            if self.want_values {
                let generation = self.generation;
                self.run_values(generation);
            }
            return;
        }
        let source_id = self.source.expect("source checked above");
        let Some(snapshot) = template_preview_snapshot(&seen, source_id, &self.pending_texts())
        else {
            return;
        };
        let mut key = format!("{}\n", self.current.map_or(0, |id| id.0));
        self.host_seen = self.host_state.as_ref().map_or_else(String::new, |f| f());
        key.push_str(&self.host_seen);
        key.push('\n');
        for info in &snapshot.info {
            key.push_str(&info.key);
            key.push(':');
            key.push_str(&info.value);
            key.push('\n');
        }
        for d in &snapshot.dialogues {
            key.push_str(&d.raw);
            key.push('\n');
            key.push_str(&d.text);
            key.push('\n');
            key.push_str(&d.translation);
            key.push('\n');
        }
        for st in &snapshot.styles {
            for f in &st.fields {
                key.push_str(f);
                key.push(',');
            }
        }
        key.push('\n');
        if let Some(session) = self.active_session() {
            key.push_str(&generated_key(session.borrow().document()));
        }
        if key == self.preview_snapshot_key && !self.running {
            return;
        }
        self.preview_snapshot_key = key;
        self.preview_snapshot = Some(snapshot);
        self.preview_seen = Some(seen);
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.running = true;
        self.previewing = true;
        self.run_chain(generation);
    }

    fn run_chain(&mut self, generation: u64) {
        let Some(doc) = self.preview_seen.clone() else {
            return;
        };
        let Some(source) = self.source else {
            return;
        };
        let marked = doc.lines().any(|l| l.generated_from == source);
        let unmarked: BTreeSet<LineId> = doc
            .lines()
            .filter(|l| is_generated_fx_line(l) && l.generated_from.0 == 0)
            .map(|l| l.id)
            .collect();
        let Some(session) = self.active_session() else {
            return;
        };
        let (generated, file_chosen, rev) = {
            let s = session.borrow();
            let generated_text = if unmarked.is_empty() {
                String::new()
            } else {
                generated_key(s.document())
            };
            (
                generated_text,
                self.trusted_in(&s, self.document_key(), false),
                s.revision(),
            )
        };
        if !marked
            && !unmarked.is_empty()
            && file_chosen
            && self.matched.get(&source) != Some(&generated)
        {
            let mut sel = Selection {
                active: Some(source),
                ..Default::default()
            };
            sel.selected.insert(source);
            let whole = macro_snapshot_of(session.borrow().document(), &sel);
            let whole_clone = whole.clone();
            let inbox = Rc::clone(&self.inbox);
            if let Some(templater) = self.templater.clone() {
                templater.borrow_mut().preview(
                    &whole,
                    Box::new(move |run| {
                        inbox.borrow_mut().push(PreviewInboxItem {
                            generation,
                            kind: PreviewInboxKind::Match {
                                whole: whole_clone,
                                source,
                                generated,
                            },
                            run,
                        });
                    }),
                );
                self.drain_preview_inbox();
            }
            return;
        }
        if !marked
            && !unmarked.is_empty()
            && self.replaced.get(&source).is_none_or(BTreeSet::is_empty)
            && self.owners_revision != Some(rev)
            && self.ask_owners()
        {
            return;
        }
        let Some(snapshot) = self.preview_snapshot.clone() else {
            return;
        };
        let snapshot_clone = snapshot.clone();
        let inbox = Rc::clone(&self.inbox);
        if let Some(templater) = self.templater.clone() {
            templater.borrow_mut().preview(
                &snapshot,
                Box::new(move |run| {
                    inbox.borrow_mut().push(PreviewInboxItem {
                        generation,
                        kind: PreviewInboxKind::Main {
                            snapshot: snapshot_clone,
                        },
                        run,
                    });
                }),
            );
            self.drain_preview_inbox();
        }
    }

    fn handle_previewed(&mut self, generation: u64, preview: PreviewRun, snapshot: MacroSnapshot) {
        let Some(source) = self.source else {
            return;
        };
        self.issues.clear();
        self.run_error.clear();
        let mut worked = false;
        if let Some(result) = preview.result {
            if let Some(report) = parse_report(&result.report) {
                self.stats.clear();
                if let Some(arr) = report.get("templates").and_then(|v| v.as_array()) {
                    for item in arr {
                        let line_num =
                            item.get("line").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                        if let Some(id) = template_preview_line_of(&snapshot, line_num) {
                            self.stats.insert(
                                id,
                                TemplateStats {
                                    generated: item
                                        .get("generated")
                                        .and_then(|v| v.as_i64())
                                        .unwrap_or(0)
                                        as i32,
                                    seconds: item
                                        .get("seconds")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(0.0),
                                },
                            );
                        }
                    }
                }
                if let Some(arr) = report.get("issues").and_then(|v| v.as_array()) {
                    for item in arr {
                        let line_num =
                            item.get("line").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                        if let Some(id) = template_preview_line_of(&snapshot, line_num) {
                            self.issues.push(TemplateIssue {
                                line: id,
                                message: item
                                    .get("message")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_owned(),
                                start: item
                                    .get("start")
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(0)
                                    .max(0) as usize,
                                length: item
                                    .get("length")
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(0)
                                    .max(0) as usize,
                            });
                        }
                    }
                }
                worked = report.get("problems").and_then(|v| v.as_i64()).unwrap_or(0) == 0;
                if worked {
                    let lines = template_preview_lines(&result, source);
                    self.own = vec![false; lines.len()];
                    self.preview = Some(lines);
                    self.preview_styles = template_preview_styles(&snapshot, &result);
                    self.preview_seconds = report
                        .get("seconds")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                }
            }
        } else {
            let trimmed = preview.error.trim();
            self.run_error = if trimmed.is_empty() {
                with_i18n(&self.i18n_language, self.i18n_pseudo, |i18n| {
                    i18n.get("template-editor-the-templater-stopped-before-it-c41eae36")
                        .into_owned()
                })
            } else {
                trimmed.to_owned()
            };
        }
        self.preview_kept = !worked && self.preview.is_some();
        self.previewing = false;
        self.video_changed_count += 1;
        if !worked
            || self.current_is_code()
            || self.current.is_none()
            || self.preview.as_ref().is_none_or(Vec::is_empty)
        {
            self.finish_chain(generation);
            return;
        }
        let cur_id = self.current.expect("current checked above");
        let mut without = snapshot;
        let Some(pos) = without.dialogues.iter().position(|d| d.id == cur_id.0) else {
            self.finish_chain(generation);
            return;
        };
        if self.source == Some(cur_id) {
            without.dialogues[pos].effect = "karaoke".to_owned();
        } else {
            without.dialogues[pos] = hikari_automation::template_placeholder();
        }
        let inbox = Rc::clone(&self.inbox);
        if let Some(templater) = self.templater.clone() {
            templater.borrow_mut().preview(
                &without,
                Box::new(move |run| {
                    inbox.borrow_mut().push(PreviewInboxItem {
                        generation,
                        kind: PreviewInboxKind::Without,
                        run,
                    });
                }),
            );
        }
    }

    fn handle_mark_own(&mut self, generation: u64, without: PreviewRun) {
        if let Some(result) = without.result
            && let Some(ref preview) = self.preview
            && let Some(source) = self.source
        {
            let mut others: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
            for line in template_preview_lines(&result, source) {
                *others.entry(ass_line_key(&line)).or_insert(0) += 1;
            }
            self.own = vec![false; preview.len()];
            for (k, line) in preview.iter().enumerate() {
                let key = ass_line_key(line);
                if let Some(count) = others.get_mut(&key)
                    && *count > 0
                {
                    *count -= 1;
                } else {
                    self.own[k] = true;
                }
            }
        }
        self.finish_chain(generation);
    }

    fn finish_chain(&mut self, generation: u64) {
        self.running = false;
        self.previewing = false;
        if self.want_values {
            self.run_values(generation);
        }
    }

    pub fn request_values(&mut self) {
        self.want_values = true;
        if !self.running && !self.preview_timer_active {
            let generation = self.generation;
            self.run_values(generation);
        }
    }

    fn run_values(&mut self, generation: u64) {
        if self.active_session().is_none()
            || self.source.is_none()
            || !self.available()
            || !self.trusted()
            || self.owners_asked.is_some()
        {
            return;
        }
        let source_id = self.source.expect("source checked above");
        let Some(doc) = self.pending_document() else {
            return;
        };
        let Some(mut snapshot) = template_preview_snapshot(&doc, source_id, &self.pending_texts())
        else {
            return;
        };
        let Some(source_line) = doc.line(source_id) else {
            return;
        };
        let mut probe_text = String::new();
        for (i, var) in TEMPLATE_VARIABLES.iter().enumerate() {
            if i > 0 {
                probe_text.push(VALUE_SEPARATOR);
            }
            probe_text.push('$');
            probe_text.push_str(var.name);
        }
        let probe = MacroDialogueLine {
            comment: true,
            effect: "template syl noblank notext".to_owned(),
            style: String::from_utf8_lossy(&source_line.style).into_owned(),
            text: probe_text,
            ..Default::default()
        };
        for d in &mut snapshot.dialogues {
            if d.id != source_id.0 {
                *d = hikari_automation::template_placeholder();
            } else if template_kind_of(source_line).is_some() {
                d.effect = "karaoke".to_owned();
            }
        }
        snapshot.dialogues.push(probe);
        self.running = true;
        let inbox = Rc::clone(&self.inbox);
        if let Some(templater) = self.templater.clone() {
            templater.borrow_mut().preview(
                &snapshot,
                Box::new(move |run| {
                    inbox.borrow_mut().push(PreviewInboxItem {
                        generation,
                        kind: PreviewInboxKind::Values { source: source_id },
                        run,
                    });
                }),
            );
            self.drain_preview_inbox();
        }
    }

    fn drain_preview_inbox(&mut self) {
        loop {
            let next = {
                let mut q = self.inbox.borrow_mut();
                if q.is_empty() {
                    None
                } else {
                    Some(q.remove(0))
                }
            };
            let Some(item) = next else {
                break;
            };
            if item.generation != self.generation {
                continue;
            }
            match item.kind {
                PreviewInboxKind::Owners { key, revision } => {
                    self.owners_asked = None;
                    if let Some(session) = self.active_session()
                        && self.document_key() == key
                        && session.borrow().revision() == revision
                    {
                        self.owners = item
                            .run
                            .result
                            .as_ref()
                            .map(|res| template_owners(session.borrow().document(), res))
                            .unwrap_or_default();
                        self.owners_revision = Some(revision);
                    }
                    self.preview_snapshot_key.clear();
                    self.refresh();
                    self.schedule_preview();
                }
                PreviewInboxKind::Match {
                    whole,
                    source,
                    generated,
                } => {
                    if item.run.result.is_none() {
                        self.preview_snapshot_key.clear();
                        if let Some(snap) = self.preview_snapshot.clone() {
                            self.handle_previewed(item.generation, item.run, snap);
                        }
                        continue;
                    }
                    self.matched.insert(source, generated);
                    let kept: BTreeSet<u64> = item
                        .run
                        .result
                        .as_ref()
                        .map(|r| r.dialogues.iter().map(|d| d.id).collect())
                        .unwrap_or_default();
                    let gone: BTreeSet<LineId> = whole
                        .dialogues
                        .iter()
                        .filter(|d| !kept.contains(&d.id))
                        .map(|d| LineId(d.id))
                        .collect();
                    self.replaced.insert(source, gone);
                    self.run_chain(item.generation);
                }
                PreviewInboxKind::Main { snapshot } => {
                    self.handle_previewed(item.generation, item.run, snapshot);
                }
                PreviewInboxKind::Without => {
                    self.handle_mark_own(item.generation, item.run);
                }
                PreviewInboxKind::Values { source } => {
                    self.running = false;
                    self.want_values = false;
                    if let Some(result) = item.run.result
                        && self.source == Some(source)
                    {
                        let lines = template_preview_lines(&result, source);
                        if let Some(first) = lines.first() {
                            let written = if first.translation.is_empty() {
                                &first.text
                            } else {
                                &first.translation
                            };
                            let text = String::from_utf8_lossy(written);
                            let parts: Vec<&str> = text.split(VALUE_SEPARATOR).collect();
                            self.values.clear();
                            for (var, val) in TEMPLATE_VARIABLES.iter().zip(parts.iter()) {
                                self.values.insert(var.name.to_owned(), (*val).to_owned());
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn ln_use(&self) -> LnUse {
        let mut use_state = LnUse::default();
        if let Some(session) = self.active_session() {
            let s = session.borrow();
            for line in s.document().lines() {
                if template_kind_of(line) != Some(TemplateKind::Code) {
                    continue;
                }
                let text = String::from_utf8_lossy(&line.text);
                use_state.loaded |= text.contains("ln.kara");
                use_state.initialised |= text.contains("ln.init(");
            }
        }
        use_state
    }

    pub fn completions(&self, text: &str, cursor_chars: usize) -> Vec<TemplateCompletion> {
        let is_code = self.current_is_code();
        let ln_use = self.ln_use();
        with_i18n(&self.i18n_language, self.i18n_pseudo, |i18n| {
            compute_completions(i18n, text, cursor_chars, is_code, ln_use, &self.values)
        })
    }

    pub fn colour_runs(&self, text: &str) -> Vec<SyntaxRun> {
        let state = if self.current_is_code() {
            TextState::Code
        } else {
            TextState::Template
        };
        editor_colour_runs(text, state)
    }

    pub fn effect_in_mode(&self, stock_effect_text: &str) -> String {
        effect_in_mode(stock_effect_text, self.current_mode())
    }

    pub fn stock_effect_of(&self, effect: &str) -> String {
        stock_effect_of(effect, self.current_mode())
    }

    pub fn effect_parts(&self, effect: &str) -> EffectParts {
        effect_parts(effect, self.current_mode())
    }

    pub fn effect_with_class(&self, effect: &str, class_name: &str) -> String {
        effect_with_class(effect, class_name, self.current_mode())
    }

    pub fn effect_with_modifier(&self, effect: &str, word: &str, on: bool) -> String {
        effect_with_modifier(effect, word, on, self.current_mode())
    }

    pub fn has_modifier(&self, effect: &str, word: &str) -> bool {
        has_modifier(effect, word)
    }

    pub fn video_badge_text(&self) -> Option<String> {
        if !self.video_preview() {
            return None;
        }
        let number = self.source_number();
        let kept = self.preview_kept();
        Some(with_i18n(&self.i18n_language, self.i18n_pseudo, |i18n| {
            let status = if kept {
                i18n.get("template-editor-last-run-that-worked")
                    .into_owned()
            } else {
                i18n.get("template-editor-not-applied").into_owned()
            };
            let mut args = FluentArgs::new();
            args.set("arg1", number as i64);
            args.set("arg2", status);
            i18n.format("template-editor-b-preview-b-line", &args)
        }))
    }

    pub fn preview_folds_at_width(&self, width: f32) -> bool {
        width <= TEMPLATE_EDITOR_FOLD_WIDTH
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateEditorPanelEvent {
    ApplyRequested { selected_only: bool },
    StopRequested,
    TrustRequested,
    NavigateToLine(LineId),
}

/// GPUI Dock panel view hosting [`TemplateEditorController`] beside the Line Editor.
pub struct TemplateEditorPanelView {
    controller: TemplateEditorController,
    i18n: Option<Entity<I18nEntity>>,
    focus_handle: FocusHandle,
    panel_width: f32,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<TemplateEditorPanelEvent> for TemplateEditorPanelView {}

impl Focusable for TemplateEditorPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TemplateEditorPanelView {
    pub fn new(
        mut controller: TemplateEditorController,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let i18n_sub = if let Some(ref entity) = i18n {
            controller.set_i18n_runtime(entity.read(cx).runtime());
            Some(cx.subscribe(entity, |this, entity, _: &LocaleChanged, cx| {
                this.controller.set_i18n_runtime(entity.read(cx).runtime());
                cx.notify();
            }))
        } else {
            None
        };
        Self {
            controller,
            i18n,
            focus_handle: cx.focus_handle(),
            panel_width: 720.0,
            _i18n_sub: i18n_sub,
        }
    }

    pub fn controller(&self) -> &TemplateEditorController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut TemplateEditorController {
        &mut self.controller
    }

    pub fn set_panel_width(&mut self, width: f32) {
        self.panel_width = width;
    }

    pub fn preview_folded(&self) -> bool {
        self.controller.preview_folds_at_width(self.panel_width)
    }

    fn tr_shared(&self, id: &str, cx: &App) -> SharedString {
        if let Some(ref entity) = self.i18n {
            SharedString::from(entity.read(cx).get(id).into_owned())
        } else {
            with_i18n(
                &self.controller.i18n_language,
                self.controller.i18n_pseudo,
                |i18n| SharedString::from(i18n.get(id).into_owned()),
            )
        }
    }
}

impl Render for TemplateEditorPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.background());
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let danger = colour_to_rgba(roles.danger());

        let title = self.tr_shared("template-editor-template-editor", cx);
        let apply_label = self.tr_shared("template-editor-apply-templates", cx);
        let stop_label = self.tr_shared("template-editor-stop", cx);
        let preview_label = self.tr_shared("template-editor-preview", cx);
        let empty_label = self.tr_shared("template-editor-no-templates-in-this-file", cx);
        let problem_label = self.tr_shared("template-editor-problem", cx);

        let rows = self.controller.templates();
        let preview_rows = self.controller.preview_lines();
        let current_id = self.controller.current();
        let can_apply = self.controller.can_apply();
        let applying = self.controller.applying();
        let problem = self.controller.problem();
        let folded = self.preview_folded();

        let mut list = div()
            .id("template-editor-list")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0));
        if rows.is_empty() {
            list = list.child(div().text_color(muted).child(empty_label));
        } else {
            for (idx, row) in rows.into_iter().enumerate() {
                let is_selected = current_id == Some(row.id);
                let row_id = row.id;
                let row_bg = if is_selected { raised } else { bg };
                list = list.child(
                    div()
                        .id(("template-row", idx))
                        .px(px(ThemeMetrics::SPACING[1]))
                        .py(px(4.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(row_bg)
                        .border_1()
                        .border_color(if row.problem { danger } else { border })
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.set_current(Some(row_id));
                                cx.notify();
                            }),
                        )
                        .child(SharedString::from(format!(
                            "{}: {}",
                            row.number, row.effect
                        ))),
                );
            }
        }

        let action_btn = if applying {
            div()
                .id("template-editor-stop-btn")
                .a11y_button(stop_label.clone())
                .px(px(ThemeMetrics::SPACING[2]))
                .py(px(4.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(danger)
                .text_color(on_accent)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_this, _: &MouseDownEvent, _window, cx| {
                        cx.emit(TemplateEditorPanelEvent::StopRequested);
                    }),
                )
                .child(stop_label)
        } else {
            div()
                .id("template-editor-apply-btn")
                .a11y_button(apply_label.clone())
                .px(px(ThemeMetrics::SPACING[2]))
                .py(px(4.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(if can_apply { accent } else { raised })
                .text_color(if can_apply { on_accent } else { muted })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_this, _: &MouseDownEvent, _window, cx| {
                        if can_apply {
                            cx.emit(TemplateEditorPanelEvent::ApplyRequested {
                                selected_only: false,
                            });
                        }
                    }),
                )
                .child(apply_label)
        };

        let mut root = div()
            .id("hikari-template-editor-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(bg)
            .text_color(text)
            .p(px(ThemeMetrics::SPACING[2]))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("template-editor-title")
                            .a11y_static_text(title.clone())
                            .child(title),
                    )
                    .child(action_btn),
            );

        if !problem.is_empty() {
            root = root.child(
                div()
                    .id("template-editor-problem-banner")
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(4.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(danger)
                    .text_color(danger)
                    .child(SharedString::from(format!("{problem_label}: {problem}"))),
            );
        }

        let mut preview_box = div()
            .id("template-editor-preview")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(ThemeMetrics::SPACING[1]))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(raised)
            .border_1()
            .border_color(border)
            .child(div().text_color(muted).child(preview_label));
        for (idx, p) in preview_rows.into_iter().enumerate() {
            preview_box = preview_box.child(
                div()
                    .id(("template-preview-row", idx))
                    .text_color(if p.own { accent } else { text })
                    .child(SharedString::from(format!(
                        "L{} {}–{} {}",
                        p.layer, p.start, p.end, p.text
                    ))),
            );
        }

        let body = if folded {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[1]))
                .child(list.flex_1())
                .child(preview_box.flex_1())
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .gap(px(ThemeMetrics::SPACING[1]))
                .child(list.flex_1())
                .child(preview_box.flex_1())
        };

        root.child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_document::DocumentSession;

    const SAMPLE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1
Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template line,{\\pos(100,200)}
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Ha{\\k50}lo
";

    fn sample_session() -> SharedDocumentSession {
        let loaded = load_ass(SAMPLE_ASS.as_bytes());
        let doc = SubtitleDocument::new(loaded.document);
        Rc::new(RefCell::new(DocumentSession::new(doc, false)))
    }

    #[test]
    fn untrusted_templates_require_trust_and_external_rewrites_revoke_trust() {
        let session = sample_session();
        let mut ctrl = TemplateEditorController::new();
        ctrl.attach_session(DocumentKey::new(1, 0), Rc::clone(&session));
        ctrl.set_editable(true);
        ctrl.set_shown(true);

        assert!(!ctrl.trusted());
        assert_eq!(ctrl.templates().len(), 2);

        ctrl.trust_document();
        assert!(ctrl.trusted());

        let tpl_id = ctrl.templates()[1].id;
        let rev = session.borrow().revision();
        let cmd = Command::new(
            b"external".to_vec(),
            rev,
            BTreeSet::new(),
            false,
            move |doc| {
                let Some(mut line) = doc.line(tpl_id).map(|l| (**l).clone()) else {
                    return false;
                };
                line.text = b"{\\pos(999,999)}".to_vec();
                line.edited = true;
                doc.replace_line(SharedLine::new(line))
            },
        );
        session
            .borrow_mut()
            .run(cmd)
            .expect("external edit succeeds");
        ctrl.refresh();
        assert!(!ctrl.trusted());
    }

    #[test]
    fn pending_template_edit_commits_as_one_undo_step_and_roundtrips_undo_redo() {
        let session = sample_session();
        let mut ctrl = TemplateEditorController::new();
        ctrl.attach_session(DocumentKey::new(1, 0), Rc::clone(&session));
        ctrl.set_editable(true);
        ctrl.set_shown(true);
        ctrl.trust_document();

        let tpl_id = ctrl.templates()[1].id;
        ctrl.set_current(Some(tpl_id));
        let before_rev = session.borrow().revision();

        ctrl.set_text("{\\pos(320,180)}");
        assert!(ctrl.commit_timer_active());
        assert_eq!(session.borrow().revision(), before_rev);

        ctrl.flush_commit_timer();
        assert!(!ctrl.commit_timer_active());
        assert_eq!(
            session.borrow().document().line(tpl_id).unwrap().text,
            b"{\\pos(320,180)}"
        );

        assert!(session.borrow_mut().undo());
        ctrl.refresh();
        assert_eq!(
            session.borrow().document().line(tpl_id).unwrap().text,
            b"{\\pos(100,200)}"
        );
        assert!(session.borrow_mut().redo());
        ctrl.refresh();
        assert_eq!(
            session.borrow().document().line(tpl_id).unwrap().text,
            b"{\\pos(320,180)}"
        );
    }
}

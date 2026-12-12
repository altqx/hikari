use crate::lsp_connection::{
    LspCallbacks, LspConnection, LspFailure, LspLimits, LspProcessSpec, METHOD_NOT_FOUND,
};
use hikari_document::SubtitleDocument;
use hikari_seams::{
    EditorField, ProblemFix as SeamProblemFix, ProblemMarker, ProblemMarkersStore,
    ProblemSeverity as SeamProblemSeverity,
};
use hikari_subtitle::{Line, LineId};
use serde_json::{Map, Value as JsonValue, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const MOST_PROBLEMS_PER_DOCUMENT: usize = 500;
const MOST_COMPLETIONS: usize = 100;
const MOST_FIXES_PER_PROBLEM: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TagHandling {
    #[default]
    Blank,
    Keep,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ServerScope {
    #[default]
    Document,
    Line,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LanguageField {
    #[default]
    Text,
    Translation,
}

impl LanguageField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Translation => "translation",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "text" => Some(Self::Text),
            "translation" => Some(Self::Translation),
            _ => None,
        }
    }

    pub fn to_editor_field(self) -> EditorField {
        match self {
            Self::Text => EditorField::Text,
            Self::Translation => EditorField::Translation,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticSeverity {
    #[default]
    Error,
    Warning,
    Info,
    Hint,
}

impl DiagnosticSeverity {
    pub fn to_seam(self) -> SeamProblemSeverity {
        match self {
            Self::Error => SeamProblemSeverity::Error,
            Self::Warning => SeamProblemSeverity::Warning,
            Self::Info | Self::Hint => SeamProblemSeverity::Info,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProblemEdit {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageProblemFix {
    pub title: String,
    pub edits: Vec<ProblemEdit>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageProblem {
    pub line: LineId,
    pub field: LanguageField,
    pub from: Option<usize>,
    pub to: Option<usize>,
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub message: String,
    pub against: Vec<u8>,
    pub fixes: Vec<LanguageProblemFix>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldLanguageProblem {
    pub group: String,
    pub source: String,
    pub problem: LanguageProblem,
}

pub trait LanguageProblemsSink: Send + Sync {
    fn set(
        &self,
        group: &str,
        source: &str,
        name: &str,
        document: u64,
        field: &str,
        problems: Vec<LanguageProblem>,
    );
    fn clear(&self, source: &str, document: Option<u64>, field: Option<&str>);
}

#[derive(Default)]
struct StoreData {
    names: BTreeMap<String, String>,
    entries: BTreeMap<(String, u64, String), (String, Vec<LanguageProblem>)>,
}

#[derive(Default)]
pub struct LanguageProblemsStore {
    inner: Mutex<StoreData>,
}

impl LanguageProblemsStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn name(&self, source: &str) -> String {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .names
            .get(source)
            .cloned()
            .unwrap_or_default()
    }

    pub fn of(&self, document: u64) -> Vec<HeldLanguageProblem> {
        let data = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        for ((source, doc, _), (group, list)) in &data.entries {
            if *doc != document {
                continue;
            }
            for problem in list {
                out.push(HeldLanguageProblem {
                    group: group.clone(),
                    source: source.clone(),
                    problem: problem.clone(),
                });
            }
        }
        out
    }

    pub fn sync_into_seam_store(
        &self,
        document: u64,
        revision: u64,
        target: &mut ProblemMarkersStore,
    ) {
        let data = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut by_source: BTreeMap<String, Vec<ProblemMarker>> = BTreeMap::new();
        for ((source, doc, _), (_, list)) in &data.entries {
            if *doc != document {
                continue;
            }
            let entry = by_source.entry(source.clone()).or_default();
            for p in list {
                let text = String::from_utf8_lossy(&p.against);
                let byte_range = match (p.from, p.to) {
                    (Some(from), Some(to)) => Some(utf16_range_to_byte_range(&text, from, to)),
                    _ => None,
                };
                let fixes = p
                    .fixes
                    .iter()
                    .filter(|f| f.edits.len() == 1)
                    .map(|f| SeamProblemFix {
                        label: f.title.clone(),
                        replacement: f.edits[0].text.clone(),
                    })
                    .collect();
                entry.push(ProblemMarker {
                    line: p.line,
                    field: p.field.to_editor_field(),
                    byte_range,
                    severity: p.severity.to_seam(),
                    code: Cow::Owned(p.code.clone()),
                    message_ftl: Cow::Borrowed(""),
                    fallback_text: p.message.clone(),
                    fixes,
                });
            }
        }
        for source in data.names.keys() {
            if !by_source.contains_key(source) {
                target.clear_source(source, revision);
            }
        }
        for (source, markers) in by_source {
            target.replace_source(source, markers, revision);
        }
    }
}

impl LanguageProblemsSink for LanguageProblemsStore {
    fn set(
        &self,
        group: &str,
        source: &str,
        name: &str,
        document: u64,
        field: &str,
        problems: Vec<LanguageProblem>,
    ) {
        let mut data = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        data.names.insert(source.to_owned(), name.to_owned());
        let key = (source.to_owned(), document, field.to_owned());
        if problems.is_empty() {
            data.entries.remove(&key);
        } else {
            data.entries.insert(key, (group.to_owned(), problems));
        }
    }

    fn clear(&self, source: &str, document: Option<u64>, field: Option<&str>) {
        let mut data = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        data.entries.retain(|(src, doc, fld), _| {
            if src != source {
                return true;
            }
            if let Some(d) = document
                && *doc != d
            {
                return true;
            }
            if let Some(f) = field
                && fld != f
            {
                return true;
            }
            false
        });
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
    pub snippet: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HoverText {
    pub contents: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageRequest {
    pub document: u64,
    pub line: u64,
    pub field: String,
    pub text: String,
    pub offset: usize,
    pub trigger: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerText {
    pub text: String,
    pub lines: Vec<LineId>,
    pub lengths: Vec<usize>,
    pub comments: Vec<bool>,
    pub fields: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageServerConfig {
    pub id: String,
    pub title: String,
    pub scope: ServerScope,
    pub tags: TagHandling,
    pub fields: Vec<String>,
    pub language_id: String,
    pub initialization_options: JsonValue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisteredLanguageServer {
    pub owner: String,
    pub owner_title: String,
    pub config: LanguageServerConfig,
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LanguageServerState {
    #[default]
    Idle,
    Starting,
    Running,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedLanguageServer {
    pub server: String,
    pub title: String,
    pub reason: String,
}

#[derive(Clone)]
pub struct OpenDocument {
    pub id: u64,
    pub revision: u64,
    pub document: SubtitleDocument,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageServerLimits {
    pub sync_ms: u64,
    pub restarts: usize,
    pub restart_window_ms: u64,
    pub initialize_ms: u64,
    pub answer_ms: u64,
    pub code_action_ms: u64,
    pub most_code_action_lines: usize,
    pub connection: LspLimits,
}

impl Default for LanguageServerLimits {
    fn default() -> Self {
        Self {
            sync_ms: 250,
            restarts: 3,
            restart_window_ms: 5 * 60 * 1000,
            initialize_ms: 30_000,
            answer_ms: 1_000,
            code_action_ms: 5_000,
            most_code_action_lines: 1_000,
            connection: LspLimits::default(),
        }
    }
}

pub type StartServerFn =
    Arc<dyn Fn(&str, &str) -> Result<LspProcessSpec, String> + Send + Sync + 'static>;
pub type ServersListFn = Arc<dyn Fn() -> Vec<RegisteredLanguageServer> + Send + Sync + 'static>;
pub type SettingsFn = Arc<dyn Fn(&str) -> JsonValue + Send + Sync + 'static>;
pub type LogFn = Arc<dyn Fn(&str, &str) + Send + Sync + 'static>;
pub type OpenDocsFn = Arc<dyn Fn() -> Vec<OpenDocument> + Send + Sync + 'static>;
pub type EditingFn = Arc<dyn Fn() -> Option<(u64, LineId)> + Send + Sync + 'static>;
pub type StatesChangedFn = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
pub struct LanguageServersWiring {
    pub servers: Option<ServersListFn>,
    pub start: Option<StartServerFn>,
    pub settings: Option<SettingsFn>,
    pub log: Option<LogFn>,
    pub open: Option<OpenDocsFn>,
    pub editing: Option<EditingFn>,
    pub problems: Option<Arc<dyn LanguageProblemsSink>>,
    pub on_states_changed: Option<StatesChangedFn>,
}

pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

pub fn utf16_range_to_byte_range(text: &str, from: usize, to: usize) -> Range<usize> {
    let mut u16_pos = 0usize;
    let mut start_byte = text.len();
    let mut end_byte = text.len();
    let mut found_start = false;
    let mut found_end = false;
    for (byte_idx, ch) in text.char_indices() {
        if !found_start && u16_pos >= from {
            start_byte = byte_idx;
            found_start = true;
        }
        if !found_end && u16_pos >= to {
            end_byte = byte_idx;
            found_end = true;
            break;
        }
        u16_pos += ch.len_utf16();
    }
    if !found_start {
        start_byte = text.len();
    }
    if !found_end {
        end_byte = text.len();
    }
    start_byte..end_byte.max(start_byte)
}

/// Returns the UTF-16 code-unit ranges of override blocks (`{...}`) and ASS escapes (`\N`, `\n`, `\h`).
pub fn blanked_ranges(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut offsets: Vec<usize> = Vec::with_capacity(chars.len() + 1);
    let mut u16_pos = 0usize;
    for &c in &chars {
        offsets.push(u16_pos);
        u16_pos += c.len_utf16();
    }
    offsets.push(u16_pos);

    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            let mut end = None;
            for (j, &c) in chars.iter().enumerate().skip(i + 1) {
                if c == '}' {
                    end = Some(j);
                    break;
                }
            }
            let Some(end) = end else {
                break;
            };
            out.push((offsets[i], offsets[end + 1]));
            i = end + 1;
        } else if chars[i] == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], 'N' | 'n' | 'h')
        {
            out.push((offsets[i], offsets[i + 2]));
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// Replaces every ASS override block and `\N`/`\n`/`\h` escape with spaces preserving UTF-16 offsets.
pub fn blank_tags(text: &str) -> String {
    let ranges = blanked_ranges(text);
    if ranges.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut u16_pos = 0usize;
    let mut r_idx = 0usize;
    for ch in text.chars() {
        let len = ch.len_utf16();
        while r_idx < ranges.len() && ranges[r_idx].1 <= u16_pos {
            r_idx += 1;
        }
        if r_idx < ranges.len() && u16_pos >= ranges[r_idx].0 && u16_pos < ranges[r_idx].1 {
            for _ in 0..len {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
        u16_pos += len;
    }
    out
}

fn field_bytes(line: &Line, field: LanguageField) -> Vec<u8> {
    match field {
        LanguageField::Text => line.text.clone(),
        LanguageField::Translation => line.translation.clone(),
    }
}

fn line_text(line: &Line, field: LanguageField, tags: TagHandling) -> String {
    if line.comment {
        return String::new();
    }
    let bytes = field_bytes(line, field);
    let raw = String::from_utf8_lossy(&bytes);
    let single_line = raw.replace(['\r', '\n'], " ");
    match tags {
        TagHandling::Blank => blank_tags(&single_line),
        TagHandling::Keep => single_line,
    }
}

fn add_line(
    out: &mut ServerText,
    lines: &mut Vec<String>,
    line: &Line,
    field: LanguageField,
    tags: TagHandling,
) {
    let text = line_text(line, field, tags);
    out.lines.push(line.id);
    out.lengths.push(utf16_len(&text));
    out.comments.push(line.comment);
    out.fields.push(field_bytes(line, field));
    lines.push(text);
}

pub fn server_text(
    document: &SubtitleDocument,
    field: LanguageField,
    tags: TagHandling,
) -> ServerText {
    let mut out = ServerText::default();
    let mut lines = Vec::new();
    for line in document.lines() {
        add_line(&mut out, &mut lines, line, field, tags);
    }
    out.text = lines.join("\n");
    out
}

pub fn line_server_text(line: &Line, field: LanguageField, tags: TagHandling) -> ServerText {
    let mut out = ServerText::default();
    let mut lines = Vec::new();
    add_line(&mut out, &mut lines, line, field, tags);
    out.text = lines.into_iter().next().unwrap_or_default();
    out
}

#[derive(Debug, Clone, Copy)]
struct Span {
    line: i64,
    from: i64,
    to: i64,
}

fn span_of(range: &JsonValue) -> Span {
    let start = range.get("start");
    let end = range.get("end");
    let line = start
        .and_then(|s| s.get("line"))
        .and_then(JsonValue::as_i64)
        .unwrap_or(-1);
    let end_line = end
        .and_then(|e| e.get("line"))
        .and_then(JsonValue::as_i64)
        .unwrap_or(-1);
    if line < 0 || end_line != line {
        return Span {
            line: -1,
            from: 0,
            to: 0,
        };
    }
    Span {
        line,
        from: start
            .and_then(|s| s.get("character"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(-1),
        to: end
            .and_then(|e| e.get("character"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(-1),
    }
}

fn severity_of(value: Option<&JsonValue>) -> DiagnosticSeverity {
    match value.and_then(JsonValue::as_i64).unwrap_or(1) {
        2 => DiagnosticSeverity::Warning,
        3 => DiagnosticSeverity::Info,
        4 => DiagnosticSeverity::Hint,
        _ => DiagnosticSeverity::Error,
    }
}

fn code_of(value: Option<&JsonValue>) -> String {
    match value {
        Some(JsonValue::String(s)) => s.clone(),
        Some(JsonValue::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn clamped(value: Option<&JsonValue>, low: i64, high: i64) -> i64 {
    let v = value.and_then(JsonValue::as_i64).unwrap_or(low);
    v.clamp(low, high.max(low))
}

struct Diagnosed {
    problem: LanguageProblem,
    line: usize,
    diagnostic: JsonValue,
}

fn diagnosed(diagnostics: &[JsonValue], text: &ServerText, field: LanguageField) -> Vec<Diagnosed> {
    let mut out = Vec::new();
    for value in diagnostics {
        if out.len() == MOST_PROBLEMS_PER_DOCUMENT {
            break;
        }
        let Some(obj) = value.as_object() else {
            continue;
        };
        let range = obj.get("range").and_then(JsonValue::as_object);
        let start = range
            .and_then(|r| r.get("start"))
            .and_then(JsonValue::as_object);
        let end = range
            .and_then(|r| r.get("end"))
            .and_then(JsonValue::as_object);
        let line = start
            .and_then(|s| s.get("line"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(-1);
        let message = obj.get("message").and_then(JsonValue::as_str).unwrap_or("");
        if line < 0
            || (line as usize) >= text.lines.len()
            || text.comments[line as usize]
            || message.is_empty()
        {
            continue;
        }
        let line_idx = line as usize;
        let length = text.lengths[line_idx] as i64;
        let from = clamped(start.and_then(|s| s.get("character")), 0, length);
        let end_line = end
            .and_then(|e| e.get("line"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(line);
        let to = if end_line == line {
            clamped(end.and_then(|e| e.get("character")), from, length)
        } else if end_line > line {
            length
        } else {
            from
        };
        out.push(Diagnosed {
            problem: LanguageProblem {
                line: text.lines[line_idx],
                field,
                from: Some(from as usize),
                to: Some(to as usize),
                severity: severity_of(obj.get("severity")),
                code: code_of(obj.get("code")),
                message: message.to_owned(),
                against: text.fields[line_idx].clone(),
                fixes: Vec::new(),
            },
            line: line_idx,
            diagnostic: value.clone(),
        });
    }
    out
}

fn same_diagnostic(a: &JsonValue, b: &JsonValue) -> bool {
    a.get("range") == b.get("range") && a.get("message") == b.get("message")
}

pub fn diagnostic_problems(
    diagnostics: &[JsonValue],
    text: &ServerText,
    field: LanguageField,
) -> Vec<LanguageProblem> {
    diagnosed(diagnostics, text, field)
        .into_iter()
        .map(|d| d.problem)
        .collect()
}

pub fn quick_fix(
    action: &JsonValue,
    uri: &str,
    text: &ServerText,
    line: usize,
    tags: TagHandling,
) -> Option<LanguageProblemFix> {
    let obj = action.as_object()?;
    let title = obj.get("title").and_then(JsonValue::as_str).unwrap_or("");
    let kind = obj.get("kind").and_then(JsonValue::as_str).unwrap_or("");
    if title.is_empty()
        || obj.contains_key("command")
        || obj.contains_key("disabled")
        || (!kind.is_empty() && kind != "quickfix" && !kind.starts_with("quickfix."))
    {
        return None;
    }
    if line >= text.lines.len() || text.comments[line] {
        return None;
    }
    let edit = obj.get("edit").and_then(JsonValue::as_object)?;
    let mut edits: Vec<&JsonValue> = Vec::new();
    if let Some(doc_changes) = edit.get("documentChanges").and_then(JsonValue::as_array) {
        for change in doc_changes {
            if change.get("kind").and_then(JsonValue::as_str).is_some() {
                return None;
            }
            let doc_uri = change
                .get("textDocument")
                .and_then(|td| td.get("uri"))
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            if doc_uri != uri {
                return None;
            }
            if let Some(arr) = change.get("edits").and_then(JsonValue::as_array) {
                edits.extend(arr.iter());
            }
        }
    }
    if let Some(changes) = edit.get("changes").and_then(JsonValue::as_object) {
        for (k, v) in changes {
            if k != uri {
                return None;
            }
            if let Some(arr) = v.as_array() {
                edits.extend(arr.iter());
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    let length = text.lengths[line] as i64;
    let blanked = if tags == TagHandling::Blank {
        let field_str = String::from_utf8_lossy(&text.fields[line]);
        blanked_ranges(&field_str)
    } else {
        Vec::new()
    };
    let mut fix = LanguageProblemFix {
        title: title.to_owned(),
        edits: Vec::with_capacity(edits.len()),
    };
    for e in edits {
        let span = span_of(e.get("range").unwrap_or(&JsonValue::Null));
        let insert = e.get("newText").and_then(JsonValue::as_str).unwrap_or("");
        if span.line != line as i64
            || span.from < 0
            || span.from > span.to
            || span.to > length
            || insert.contains('\n')
            || insert.contains('\r')
        {
            return None;
        }
        let from = span.from as usize;
        let to = span.to as usize;
        let touches = blanked.iter().any(|&(b_from, b_to)| {
            if from == to {
                b_from < from && from < b_to
            } else {
                from < b_to && b_from < to
            }
        });
        if touches {
            return None;
        }
        fix.edits.push(ProblemEdit {
            from,
            to,
            text: insert.to_owned(),
        });
    }
    fix.edits.sort_by_key(|e| e.from);
    for pair in fix.edits.windows(2) {
        if pair[1].from < pair[0].to {
            return None;
        }
    }
    Some(fix)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_at(text: &str, offset: usize) -> (usize, usize) {
    let chars: Vec<(usize, char)> = {
        let mut out = Vec::new();
        let mut pos = 0;
        for c in text.chars() {
            out.push((pos, c));
            pos += c.len_utf16();
        }
        out
    };
    let total = utf16_len(text);
    let clamped_off = offset.min(total);
    let idx = chars.partition_point(|&(pos, _)| pos < clamped_off);
    let mut from_idx = idx;
    while from_idx > 0 && is_word_char(chars[from_idx - 1].1) {
        from_idx -= 1;
    }
    let mut to_idx = idx;
    while to_idx < chars.len() && is_word_char(chars[to_idx].1) {
        to_idx += 1;
    }
    let from = chars.get(from_idx).map_or(total, |&(p, _)| p);
    let to = chars.get(to_idx).map_or(total, |&(p, _)| p);
    (from, to)
}

fn contents_text(contents: &JsonValue) -> String {
    match contents {
        JsonValue::String(s) => s.clone(),
        JsonValue::Object(obj) => obj
            .get("value")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned(),
        JsonValue::Array(arr) => {
            let parts: Vec<String> = arr
                .iter()
                .map(contents_text)
                .filter(|s| !s.is_empty())
                .collect();
            parts.join("\n\n")
        }
        _ => String::new(),
    }
}

pub fn server_completions(
    answer: &JsonValue,
    line: usize,
    text: &str,
    offset: usize,
    source: &str,
) -> Vec<CompletionItem> {
    let items = if let Some(arr) = answer.as_array() {
        arr.as_slice()
    } else if let Some(arr) = answer.get("items").and_then(JsonValue::as_array) {
        arr.as_slice()
    } else {
        &[]
    };
    let defaults = answer.get("itemDefaults").and_then(JsonValue::as_object);
    let length = utf16_len(text) as i64;
    let mut ranked: Vec<(String, CompletionItem)> = Vec::new();
    for value in items {
        let Some(item) = value.as_object() else {
            continue;
        };
        let label = item.get("label").and_then(JsonValue::as_str).unwrap_or("");
        if label.is_empty() {
            continue;
        }
        let (insert, range) = if let Some(edit) =
            item.get("textEdit").and_then(JsonValue::as_object)
            && !edit.is_empty()
        {
            let ins = edit
                .get("newText")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_owned();
            let rng = edit.get("range").or_else(|| edit.get("replace"));
            (ins, rng)
        } else {
            let ins = item
                .get("textEditText")
                .or_else(|| item.get("insertText"))
                .and_then(JsonValue::as_str)
                .unwrap_or(label)
                .to_owned();
            let rng = defaults.and_then(|d| d.get("editRange")).map(|r| {
                if r.get("replace").is_some_and(JsonValue::is_object) {
                    r.get("replace").unwrap()
                } else {
                    r
                }
            });
            (ins, rng)
        };

        let (from, to) = if let Some(rng) = range.filter(|r| r.is_object()) {
            let span = span_of(rng);
            if span.line != line as i64 || span.from < 0 || span.from > span.to || span.to > length
            {
                continue;
            }
            (span.from as usize, span.to as usize)
        } else {
            let w_from = word_at(text, offset).0;
            let to = offset.clamp(w_from, length as usize);
            (w_from, to)
        };
        let default_fmt = defaults
            .and_then(|d| d.get("insertTextFormat"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(1);
        let snippet = item
            .get("insertTextFormat")
            .and_then(JsonValue::as_i64)
            .unwrap_or(default_fmt)
            == 2;
        let detail = item
            .get("detail")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();
        let sort = item
            .get("sortText")
            .and_then(JsonValue::as_str)
            .unwrap_or(label)
            .to_owned();
        ranked.push((
            sort,
            CompletionItem {
                label: label.to_owned(),
                insert,
                detail,
                source: source.to_owned(),
                from,
                to,
                snippet,
            },
        ));
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0));
    ranked
        .into_iter()
        .take(MOST_COMPLETIONS)
        .map(|(_, item)| item)
        .collect()
}

pub fn server_hover(
    answer: &JsonValue,
    line: usize,
    text: &str,
    offset: usize,
    source: &str,
) -> Option<HoverText> {
    let contents = answer
        .get("contents")
        .map(contents_text)
        .unwrap_or_default();
    let trimmed = contents.trim();
    if trimmed.is_empty() {
        return None;
    }
    let length = utf16_len(text) as i64;
    if let Some(rng) = answer.get("range") {
        let span = span_of(rng);
        if span.line == line as i64 && span.from >= 0 && span.from <= span.to && span.to <= length {
            return Some(HoverText {
                contents: trimmed.to_owned(),
                source: source.to_owned(),
                from: span.from as usize,
                to: span.to as usize,
            });
        }
    }
    let (from, to) = word_at(text, offset);
    Some(HoverText {
        contents: trimmed.to_owned(),
        source: source.to_owned(),
        from,
        to,
    })
}

fn uri_of(document: u64, line: u64, field: LanguageField) -> String {
    if line != 0 {
        format!(
            "hikari://document/{document}/line/{line}/{}",
            field.as_str()
        )
    } else {
        format!("hikari://document/{document}/{}", field.as_str())
    }
}

fn offers(capabilities: &Map<String, JsonValue>, provider: &str) -> bool {
    match capabilities.get(provider) {
        Some(JsonValue::Object(_)) => true,
        Some(JsonValue::Bool(b)) => *b,
        _ => false,
    }
}

type ServerKey = (String, String);
type TextKey = (u64, u64, LanguageField);

struct TrackedText {
    document: u64,
    line: u64,
    field: LanguageField,
    revision: Option<u64>,
    pending: ServerText,
    sent: ServerText,
    sent_version: i64,
    published: u64,
    opened: bool,
    dirty: bool,
}

impl TrackedText {
    fn new(document: u64, line: u64, field: LanguageField) -> Self {
        Self {
            document,
            line,
            field,
            revision: None,
            pending: ServerText::default(),
            sent: ServerText::default(),
            sent_version: -1,
            published: 0,
            opened: false,
            dirty: true,
        }
    }
}

struct ServerEntry {
    registered: RegisteredLanguageServer,
    connection: Option<Arc<LspConnection>>,
    connection_gen: u64,
    flush_gen: u64,
    init_gen: u64,
    state: LanguageServerState,
    reason: String,
    crashes: VecDeque<Instant>,
    texts: BTreeMap<TextKey, TrackedText>,
    capabilities: Map<String, JsonValue>,
}

impl ServerEntry {
    fn new(registered: RegisteredLanguageServer) -> Self {
        Self {
            registered,
            connection: None,
            connection_gen: 0,
            flush_gen: 0,
            init_gen: 0,
            state: LanguageServerState::Idle,
            reason: String::new(),
            crashes: VecDeque::new(),
            texts: BTreeMap::new(),
            capabilities: Map::new(),
        }
    }

    fn source(&self) -> String {
        format!(
            "plugin:{}/{}",
            self.registered.owner, self.registered.config.id
        )
    }

    fn serves(&self, field: &str, provider: &str) -> bool {
        self.state == LanguageServerState::Running
            && self.connection.is_some()
            && self.registered.config.fields.iter().any(|f| f == field)
            && offers(&self.capabilities, provider)
    }
}

struct RunnerState {
    wiring: LanguageServersWiring,
    limits: LanguageServerLimits,
    servers: BTreeMap<ServerKey, ServerEntry>,
    retiring: Vec<Arc<LspConnection>>,
}

struct RunnerShared {
    state: Mutex<RunnerState>,
}

impl RunnerShared {
    fn lock(&self) -> std::sync::MutexGuard<'_, RunnerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit_states_changed(&self) {
        let cb = self.lock().wiring.on_states_changed.clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    fn log_line(&self, owner: &str, line: &str) {
        if line.is_empty() {
            return;
        }
        let cb = self.lock().wiring.log.clone();
        if let Some(cb) = cb {
            cb(owner, line);
        }
    }

    fn retire_connection(self: &Arc<Self>, conn: Arc<LspConnection>) {
        conn.detach_callbacks();
        let weak = Arc::downgrade(self);
        let ptr = Arc::as_ptr(&conn) as usize;
        conn.set_on_ended(Arc::new(move |_, _| {
            if let Some(shared) = weak.upgrade() {
                shared
                    .lock()
                    .retiring
                    .retain(|c| Arc::as_ptr(c) as usize != ptr);
            }
        }));
        conn.shutdown();
        self.lock().retiring.push(conn);
    }

    fn schedule_flush(self: &Arc<Self>, key: ServerKey, flush_gen: u64, delay_ms: u64) {
        let weak = Arc::downgrade(self);
        let _ = thread::Builder::new()
            .name("hk-lsp-flush".to_owned())
            .spawn(move || {
                thread::sleep(Duration::from_millis(delay_ms));
                if let Some(shared) = weak.upgrade() {
                    let should = shared
                        .lock()
                        .servers
                        .get(&key)
                        .is_some_and(|s| s.flush_gen == flush_gen);
                    if should {
                        shared.flush_server(&key);
                    }
                }
            });
    }

    fn flush_server(&self, key: &ServerKey) {
        let messages: Vec<(Arc<LspConnection>, &'static str, JsonValue)> = {
            let mut st = self.lock();
            let Some(server) = st.servers.get_mut(key) else {
                return;
            };
            if server.state != LanguageServerState::Running {
                return;
            }
            let Some(conn) = server.connection.clone() else {
                return;
            };
            let lang_id = if server.registered.config.language_id.is_empty() {
                "plaintext".to_owned()
            } else {
                server.registered.config.language_id.clone()
            };
            let mut out = Vec::new();
            for text in server.texts.values_mut() {
                if !text.dirty {
                    continue;
                }
                let uri = uri_of(text.document, text.line, text.field);
                let version = text.revision.unwrap_or(0) as i64;
                if !text.opened {
                    out.push((
                        conn.clone(),
                        "textDocument/didOpen",
                        json!({
                            "textDocument": {
                                "uri": uri,
                                "languageId": lang_id,
                                "version": version,
                                "text": text.pending.text,
                            }
                        }),
                    ));
                } else {
                    out.push((
                        conn.clone(),
                        "textDocument/didChange",
                        json!({
                            "textDocument": {
                                "uri": uri,
                                "version": version,
                            },
                            "contentChanges": [{
                                "text": text.pending.text,
                            }]
                        }),
                    ));
                }
                text.opened = true;
                text.dirty = false;
                text.sent = text.pending.clone();
                text.sent_version = version;
            }
            out
        };
        for (conn, method, params) in messages {
            conn.notify(method, params);
        }
    }

    fn start_server(self: &Arc<Self>, key: ServerKey) {
        let (start_fn, conn_limits, init_ms, init_opts, conn_gen, init_gen, owner) = {
            let mut st = self.lock();
            let start_fn = st.wiring.start.clone();
            let conn_limits = st.limits.connection;
            let init_ms = st.limits.initialize_ms;
            let Some(server) = st.servers.get_mut(&key) else {
                return;
            };
            if server.connection.is_some() || server.state == LanguageServerState::Stopped {
                return;
            }
            server.connection_gen = server.connection_gen.wrapping_add(1);
            server.init_gen = server.init_gen.wrapping_add(1);
            (
                start_fn,
                conn_limits,
                init_ms,
                server.registered.config.initialization_options.clone(),
                server.connection_gen,
                server.init_gen,
                server.registered.owner.clone(),
            )
        };

        let spec = match start_fn {
            Some(f) => f(&key.0, &key.1),
            None => Err("language servers aren’t available here".to_owned()),
        };
        let spec = match spec {
            Ok(s) => s,
            Err(reason) => {
                let changed = {
                    let mut st = self.lock();
                    if let Some(s) = st.servers.get_mut(&key) {
                        let diff = s.state != LanguageServerState::Stopped || s.reason != reason;
                        s.state = LanguageServerState::Stopped;
                        s.reason = reason;
                        diff
                    } else {
                        false
                    }
                };
                if changed {
                    self.emit_states_changed();
                }
                return;
            }
        };

        let weak_h = Arc::downgrade(self);
        let key_h = key.clone();
        let handler = Arc::new(move |method: &str, params: &JsonValue| {
            let Some(shared) = weak_h.upgrade() else {
                return Ok(JsonValue::Null);
            };
            shared.serve_request(&key_h, method, params)
        });

        let weak_n = Arc::downgrade(self);
        let key_n = key.clone();
        let on_notification = Arc::new(move |method: &str, params: &JsonValue| {
            let Some(shared) = weak_n.upgrade() else {
                return;
            };
            if method == "textDocument/publishDiagnostics" {
                shared.handle_diagnostics(&key_n, conn_gen, params);
            } else if method == "window/logMessage" || method == "window/showMessage" {
                let msg = params
                    .get("message")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                shared.log_line(&key_n.0, msg);
            }
        });

        let weak_e = Arc::downgrade(self);
        let owner_e = owner.clone();
        let on_error_line = Arc::new(move |line: &str| {
            if let Some(shared) = weak_e.upgrade() {
                shared.log_line(&owner_e, line);
            }
        });

        let weak_end = Arc::downgrade(self);
        let key_end = key.clone();
        let on_ended = Arc::new(move |crashed: bool, why: &str| {
            let why = why.to_owned();
            let weak = weak_end.clone();
            let key = key_end.clone();
            let _ = thread::Builder::new()
                .name("hk-lsp-ended".to_owned())
                .spawn(move || {
                    if let Some(shared) = weak.upgrade() {
                        shared.handle_ended(key, conn_gen, crashed, why);
                    }
                });
        });

        let conn = match LspConnection::spawn(
            &spec,
            conn_limits,
            LspCallbacks {
                handler: Some(handler),
                on_notification: Some(on_notification),
                on_error_line: Some(on_error_line),
                on_ended: Some(on_ended),
            },
        ) {
            Ok(c) => Arc::new(c),
            Err(reason) => {
                let changed = {
                    let mut st = self.lock();
                    if let Some(s) = st.servers.get_mut(&key) {
                        let diff = s.state != LanguageServerState::Stopped || s.reason != reason;
                        s.state = LanguageServerState::Stopped;
                        s.reason = reason;
                        diff
                    } else {
                        false
                    }
                };
                if changed {
                    self.emit_states_changed();
                }
                return;
            }
        };

        let installed = {
            let mut st = self.lock();
            if let Some(server) = st.servers.get_mut(&key)
                && server.connection_gen == conn_gen
            {
                server.connection = Some(conn.clone());
                server.state = LanguageServerState::Starting;
                server.reason.clear();
                true
            } else {
                false
            }
        };
        if !installed {
            conn.kill();
            return;
        }
        self.emit_states_changed();

        let mut params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "HikariSub" },
            "rootUri": null,
            "workspaceFolders": null,
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "workspace": { "configuration": true },
                "textDocument": {
                    "synchronization": { "dynamicRegistration": false },
                    "publishDiagnostics": { "versionSupport": true },
                    "completion": { "completionItem": { "snippetSupport": true } },
                    "hover": { "contentFormat": ["plaintext", "markdown"] },
                    "codeAction": {
                        "codeActionLiteralSupport": {
                            "codeActionKind": { "valueSet": ["quickfix"] }
                        }
                    }
                },
                "window": { "showMessage": {} }
            }
        });
        if !init_opts.is_null()
            && let Some(obj) = params.as_object_mut()
        {
            obj.insert("initializationOptions".to_owned(), init_opts);
        }

        let weak_dl = Arc::downgrade(self);
        let key_dl = key.clone();
        let _ = thread::Builder::new()
            .name("hk-lsp-init-deadline".to_owned())
            .spawn(move || {
                thread::sleep(Duration::from_millis(init_ms));
                if let Some(shared) = weak_dl.upgrade() {
                    let kill_conn = {
                        let st = shared.lock();
                        st.servers.get(&key_dl).and_then(|s| {
                            if s.init_gen == init_gen && s.state == LanguageServerState::Starting {
                                s.connection.clone()
                            } else {
                                None
                            }
                        })
                    };
                    if let Some(c) = kill_conn {
                        c.kill();
                        shared.handle_ended(
                            key_dl,
                            conn_gen,
                            true,
                            "it didn’t answer initialize in time".to_owned(),
                        );
                    }
                }
            });

        let weak_init = Arc::downgrade(self);
        let key_init = key;
        conn.request(
            "initialize",
            params,
            Box::new(move |result| {
                let Some(shared) = weak_init.upgrade() else {
                    return;
                };
                match result {
                    Err(failure) => {
                        let weak = Arc::downgrade(&shared);
                        let _ = thread::Builder::new()
                            .name("hk-lsp-init-fail".to_owned())
                            .spawn(move || {
                                if let Some(s) = weak.upgrade() {
                                    s.handle_ended(key_init, conn_gen, true, failure.message);
                                }
                            });
                    }
                    Ok(val) => {
                        let conn_to_notify = {
                            let mut st = shared.lock();
                            if let Some(server) = st.servers.get_mut(&key_init)
                                && server.connection_gen == conn_gen
                            {
                                server.init_gen = server.init_gen.wrapping_add(1);
                                server.capabilities = val
                                    .get("capabilities")
                                    .and_then(JsonValue::as_object)
                                    .cloned()
                                    .unwrap_or_default();
                                server.state = LanguageServerState::Running;
                                server.reason.clear();
                                server.connection.clone()
                            } else {
                                None
                            }
                        };
                        if let Some(c) = conn_to_notify {
                            c.notify("initialized", json!({}));
                            shared.emit_states_changed();
                            shared.flush_server(&key_init);
                        }
                    }
                }
            }),
        );
    }

    fn serve_request(
        &self,
        key: &ServerKey,
        method: &str,
        params: &JsonValue,
    ) -> Result<JsonValue, LspFailure> {
        if method == "workspace/configuration" {
            let settings_fn = {
                let st = self.lock();
                if !st.servers.contains_key(key) {
                    return Ok(JsonValue::Null);
                }
                st.wiring.settings.clone()
            };
            let settings = settings_fn.map(|f| f(&key.0)).unwrap_or_else(|| json!({}));
            let mut out = Vec::new();
            if let Some(items) = params.get("items").and_then(JsonValue::as_array) {
                for item in items {
                    let section = item
                        .get("section")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("");
                    if section.is_empty() {
                        out.push(settings.clone());
                    } else {
                        out.push(settings.get(section).cloned().unwrap_or(JsonValue::Null));
                    }
                }
            }
            return Ok(JsonValue::Array(out));
        }
        if matches!(
            method,
            "window/workDoneProgress/create"
                | "client/registerCapability"
                | "client/unregisterCapability"
                | "window/showMessageRequest"
                | "workspace/workspaceFolders"
        ) {
            return Ok(JsonValue::Null);
        }
        Err(LspFailure {
            code: METHOD_NOT_FOUND,
            message: "Unknown method".to_owned(),
        })
    }

    fn handle_diagnostics(self: &Arc<Self>, key: &ServerKey, conn_gen: u64, params: &JsonValue) {
        let uri = params.get("uri").and_then(JsonValue::as_str).unwrap_or("");
        let version = params.get("version").and_then(JsonValue::as_i64);
        let diagnostics_arr = params
            .get("diagnostics")
            .and_then(JsonValue::as_array)
            .cloned()
            .unwrap_or_default();

        let action_info = {
            let mut st = self.lock();
            let problems_sink = st.wiring.problems.clone();
            let code_action_ms = st.limits.code_action_ms;
            let most_lines = st.limits.most_code_action_lines;
            let Some(server) = st.servers.get_mut(key) else {
                return;
            };
            if server.connection_gen != conn_gen {
                return;
            }
            let group = format!("plugin:{}", server.registered.owner);
            let source = server.source();
            let title = server.registered.config.title.clone();
            let tags = server.registered.config.tags;
            let offers_actions = offers(&server.capabilities, "codeActionProvider");
            let conn = server.connection.clone();

            let mut matched = None;
            for (&tkey, text) in &mut server.texts {
                if !text.opened || uri_of(text.document, text.line, text.field) != uri {
                    continue;
                }
                if let Some(v) = version
                    && v != text.sent_version
                {
                    return;
                }
                text.published += 1;
                matched = Some((
                    tkey,
                    text.document,
                    text.field,
                    text.published,
                    text.sent.clone(),
                ));
                break;
            }
            let Some((tkey, doc_id, field, published, sent)) = matched else {
                return;
            };
            let problems = diagnostic_problems(&diagnostics_arr, &sent, field);
            (
                problems_sink,
                group,
                source,
                title,
                doc_id,
                field,
                problems,
                if offers_actions { conn } else { None },
                tkey,
                published,
                sent,
                tags,
                code_action_ms,
                most_lines,
            )
        };

        let (
            problems_sink,
            group,
            source,
            title,
            doc_id,
            field,
            problems,
            conn_opt,
            tkey,
            published,
            sent,
            tags,
            code_action_ms,
            most_lines,
        ) = action_info;

        if let Some(ref sink) = problems_sink {
            sink.set(&group, &source, &title, doc_id, field.as_str(), problems);
        }

        let Some(conn) = conn_opt else {
            return;
        };

        let entries = diagnosed(&diagnostics_arr, &sent, field);
        if entries.is_empty() {
            return;
        }
        let mut lines: BTreeMap<usize, Vec<JsonValue>> = BTreeMap::new();
        for entry in &entries {
            if lines.len() < most_lines || lines.contains_key(&entry.line) {
                lines
                    .entry(entry.line)
                    .or_default()
                    .push(entry.diagnostic.clone());
            }
        }

        struct Gather {
            entries: Vec<Diagnosed>,
            fixes: Vec<Vec<(bool, LanguageProblemFix)>>,
            asked: Vec<i64>,
            outstanding: usize,
            issued: bool,
            finished: bool,
        }
        let entry_count = entries.len();
        let gather = Arc::new(Mutex::new(Gather {
            entries,
            fixes: vec![Vec::new(); entry_count],
            asked: Vec::new(),
            outstanding: 0,
            issued: false,
            finished: false,
        }));

        let finish_fn = {
            let weak = Arc::downgrade(self);
            let gather = gather.clone();
            let key = key.clone();
            Arc::new(move || {
                let result_problems = {
                    let mut g = gather.lock().unwrap_or_else(PoisonError::into_inner);
                    if g.finished {
                        return;
                    }
                    g.finished = true;
                    let mut any = false;
                    for i in 0..g.entries.len() {
                        let fixes = std::mem::take(&mut g.fixes[i]);
                        let mut sorted = fixes;
                        sorted.sort_by_key(|&(pref, _)| !pref);
                        for (_, fix) in sorted {
                            if g.entries[i].problem.fixes.len() < MOST_FIXES_PER_PROBLEM {
                                g.entries[i].problem.fixes.push(fix);
                            }
                        }
                        any = any || !g.entries[i].problem.fixes.is_empty();
                    }
                    if any {
                        Some(
                            std::mem::take(&mut g.entries)
                                .into_iter()
                                .map(|d| d.problem)
                                .collect::<Vec<_>>(),
                        )
                    } else {
                        None
                    }
                };
                let Some(problems) = result_problems else {
                    return;
                };
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let sink_info = {
                    let st = shared.lock();
                    let Some(server) = st.servers.get(&key) else {
                        return;
                    };
                    if server.connection_gen != conn_gen {
                        return;
                    }
                    let Some(text) = server.texts.get(&tkey) else {
                        return;
                    };
                    if text.published != published {
                        return;
                    }
                    st.wiring.problems.clone().map(|sink| {
                        (
                            sink,
                            format!("plugin:{}", server.registered.owner),
                            server.source(),
                            server.registered.config.title.clone(),
                            text.document,
                            text.field,
                        )
                    })
                };
                if let Some((sink, group, source, title, doc_id, field)) = sink_info {
                    sink.set(&group, &source, &title, doc_id, field.as_str(), problems);
                }
            })
        };

        let uri_owned = uri.to_owned();
        for (line_idx, on_line) in lines {
            let line_len = sent.lengths[line_idx];
            let req_params = json!({
                "textDocument": { "uri": uri_owned },
                "range": {
                    "start": { "line": line_idx, "character": 0 },
                    "end": { "line": line_idx, "character": line_len },
                },
                "context": {
                    "diagnostics": on_line,
                    "only": ["quickfix"],
                    "triggerKind": 2,
                }
            });
            gather
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .outstanding += 1;
            let gather_c = gather.clone();
            let finish_c = finish_fn.clone();
            let uri_c = uri_owned.clone();
            let sent_c = sent.clone();
            let on_line_c = on_line;
            let req_id = conn.request(
                "textDocument/codeAction",
                req_params,
                Box::new(move |result| {
                    let should_finish = {
                        let mut g = gather_c.lock().unwrap_or_else(PoisonError::into_inner);
                        if g.finished {
                            return;
                        }
                        g.outstanding = g.outstanding.saturating_sub(1);
                        if let Ok(JsonValue::Array(actions)) = result {
                            for action in actions {
                                let Some(fix) = quick_fix(&action, &uri_c, &sent_c, line_idx, tags)
                                else {
                                    continue;
                                };
                                let named = action
                                    .get("diagnostics")
                                    .and_then(JsonValue::as_array)
                                    .cloned()
                                    .unwrap_or_default();
                                let preferred = action
                                    .get("isPreferred")
                                    .and_then(JsonValue::as_bool)
                                    .unwrap_or(false);
                                for i in 0..g.entries.len() {
                                    if g.entries[i].line != line_idx {
                                        continue;
                                    }
                                    let meant = if named.is_empty() {
                                        on_line_c.len() == 1
                                    } else {
                                        named
                                            .iter()
                                            .any(|d| same_diagnostic(d, &g.entries[i].diagnostic))
                                    };
                                    if meant {
                                        g.fixes[i].push((preferred, fix.clone()));
                                    }
                                }
                            }
                        }
                        g.issued && g.outstanding == 0
                    };
                    if should_finish {
                        finish_c();
                    }
                }),
            );
            gather
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .asked
                .push(req_id);
        }

        let finish_now = {
            let mut g = gather.lock().unwrap_or_else(PoisonError::into_inner);
            g.issued = true;
            g.outstanding == 0
        };
        if finish_now {
            finish_fn();
            return;
        }

        let gather_t = gather;
        let finish_t = finish_fn;
        let conn_t = Arc::downgrade(&conn);
        let _ = thread::Builder::new()
            .name("hk-lsp-codeaction-timeout".to_owned())
            .spawn(move || {
                thread::sleep(Duration::from_millis(code_action_ms));
                let asked = {
                    let g = gather_t.lock().unwrap_or_else(PoisonError::into_inner);
                    if g.finished {
                        return;
                    }
                    g.asked.clone()
                };
                if let Some(c) = conn_t.upgrade() {
                    for id in asked {
                        c.cancel(id);
                    }
                }
                finish_t();
            });
    }

    fn handle_ended(self: &Arc<Self>, key: ServerKey, conn_gen: u64, crashed: bool, why: String) {
        let action = {
            let mut st = self.lock();
            let restarts = st.limits.restarts;
            let window = Duration::from_millis(st.limits.restart_window_ms);
            let sink = st.wiring.problems.clone();
            let Some(server) = st.servers.get_mut(&key) else {
                return;
            };
            if server.connection_gen != conn_gen || server.connection.is_none() {
                return;
            }
            let conn = server.connection.take();
            server.init_gen = server.init_gen.wrapping_add(1);
            server.capabilities.clear();
            let source = server.source();
            for text in server.texts.values_mut() {
                text.opened = false;
                text.dirty = true;
            }
            let has_texts = !server.texts.is_empty();
            if !crashed {
                (
                    conn,
                    sink,
                    source,
                    None,
                    LanguageServerState::Idle,
                    String::new(),
                    false,
                )
            } else {
                let now = Instant::now();
                server.crashes.push_back(now);
                while let Some(&front) = server.crashes.front() {
                    if now.duration_since(front) > window {
                        server.crashes.pop_front();
                    } else {
                        break;
                    }
                }
                let log_msg = format!("{} stopped: {why}", server.registered.config.title);
                if server.crashes.len() > restarts {
                    (
                        conn,
                        sink,
                        source,
                        Some(log_msg),
                        LanguageServerState::Stopped,
                        why,
                        false,
                    )
                } else {
                    (
                        conn,
                        sink,
                        source,
                        Some(log_msg),
                        LanguageServerState::Idle,
                        String::new(),
                        has_texts,
                    )
                }
            }
        };

        let (conn, sink, source, log_msg, next_state, next_reason, restart) = action;
        if let Some(c) = conn {
            c.detach_callbacks();
            c.kill();
        }
        if let Some(sink) = sink {
            sink.clear(&source, None, None);
        }
        if let Some(msg) = log_msg {
            self.log_line(&key.0, &msg);
        }
        let changed = {
            let mut st = self.lock();
            if let Some(server) = st.servers.get_mut(&key)
                && server.connection_gen == conn_gen
            {
                let diff = server.state != next_state || server.reason != next_reason;
                server.state = next_state;
                server.reason = next_reason;
                diff
            } else {
                false
            }
        };
        if changed {
            self.emit_states_changed();
        }
        if restart {
            self.start_server(key);
        }
    }
}

pub struct LanguageServers {
    shared: Arc<RunnerShared>,
}

type ReadAnswerFn<A> = Arc<dyn Fn(&JsonValue, &str, usize) -> A + Send + Sync + 'static>;

impl LanguageServers {
    pub fn new(wiring: LanguageServersWiring) -> Self {
        Self::with_limits(wiring, LanguageServerLimits::default())
    }

    pub fn with_limits(wiring: LanguageServersWiring, limits: LanguageServerLimits) -> Self {
        Self {
            shared: Arc::new(RunnerShared {
                state: Mutex::new(RunnerState {
                    wiring,
                    limits,
                    servers: BTreeMap::new(),
                    retiring: Vec::new(),
                }),
            }),
        }
    }

    pub fn servers_changed(&self) {
        let wanted = {
            let cb = self.shared.lock().wiring.servers.clone();
            cb.map(|f| f()).unwrap_or_default()
        };

        let (to_retire, to_clear, sink) = {
            let mut st = self.shared.lock();
            let sink = st.wiring.problems.clone();
            let mut remove_keys = Vec::new();
            for (key, server) in &st.servers {
                let found = wanted
                    .iter()
                    .find(|w| w.owner == key.0 && w.config.id == key.1);
                if found.is_some_and(|w| w.revision == server.registered.revision) {
                    continue;
                }
                remove_keys.push(key.clone());
            }
            let mut retire = Vec::new();
            let mut clear_sources = Vec::new();
            for key in remove_keys {
                if let Some(mut server) = st.servers.remove(&key) {
                    clear_sources.push(server.source());
                    if let Some(conn) = server.connection.take() {
                        retire.push(conn);
                    }
                }
            }
            for entry in wanted {
                let key = (entry.owner.clone(), entry.config.id.clone());
                st.servers
                    .entry(key)
                    .or_insert_with(|| ServerEntry::new(entry));
            }
            (retire, clear_sources, sink)
        };

        if let Some(sink) = sink {
            for src in to_clear {
                sink.clear(&src, None, None);
            }
        }
        for conn in to_retire {
            self.shared.retire_connection(conn);
        }
        self.shared.emit_states_changed();
        self.sync();
    }

    pub fn sync(&self) {
        let (open, editing) = {
            let st = self.shared.lock();
            (st.wiring.open.clone(), st.wiring.editing.clone())
        };
        let open_docs = open.map(|f| f()).unwrap_or_default();
        let editing_target = editing.and_then(|f| f());

        let (to_close_notify, to_clear, to_start, to_flush, sink) = {
            let mut st = self.shared.lock();
            let sync_ms = st.limits.sync_ms;
            let sink = st.wiring.problems.clone();
            let mut close_notify: Vec<(Arc<LspConnection>, String)> = Vec::new();
            let mut clear_items: Vec<(String, u64, String)> = Vec::new();
            let mut start_keys: Vec<ServerKey> = Vec::new();
            let mut flush_items: Vec<(ServerKey, u64, u64)> = Vec::new();

            for (key, server) in &mut st.servers {
                let mut changed = false;
                let source = server.source();
                if server.registered.config.scope == ServerScope::Line {
                    let target_line = editing_target.and_then(|(doc_id, line_id)| {
                        let doc = open_docs.iter().find(|d| d.id == doc_id)?;
                        let line = doc.document.lines().find(|l| l.id == line_id)?;
                        Some((doc_id, doc.revision, line))
                    });
                    let mut remove_keys = Vec::new();
                    for (&tkey, text) in &server.texts {
                        let keep =
                            target_line.is_some_and(|(d, _, l)| tkey.0 == d && tkey.1 == l.id.0);
                        if !keep {
                            remove_keys.push(tkey);
                            if text.opened
                                && server.state == LanguageServerState::Running
                                && let Some(ref conn) = server.connection
                            {
                                close_notify.push((
                                    conn.clone(),
                                    uri_of(text.document, text.line, text.field),
                                ));
                            }
                            clear_items.push((
                                source.clone(),
                                text.document,
                                text.field.as_str().to_owned(),
                            ));
                        }
                    }
                    for rk in remove_keys {
                        server.texts.remove(&rk);
                        changed = true;
                    }
                    if let Some((doc_id, rev, line)) = target_line {
                        let fields = server.registered.config.fields.clone();
                        let tags = server.registered.config.tags;
                        for name in fields {
                            let Some(field) = LanguageField::from_name(&name) else {
                                continue;
                            };
                            let text = server
                                .texts
                                .entry((doc_id, line.id.0, field))
                                .or_insert_with(|| TrackedText::new(doc_id, line.id.0, field));
                            if text.revision == Some(rev) {
                                continue;
                            }
                            text.revision = Some(rev);
                            let pending = line_server_text(line, field, tags);
                            if text.opened && pending.text == text.sent.text {
                                text.sent = pending;
                                continue;
                            }
                            text.pending = pending;
                            text.dirty = true;
                            changed = true;
                        }
                    }
                } else {
                    let mut remove_keys = Vec::new();
                    for (&tkey, text) in &server.texts {
                        let still_open = open_docs.iter().any(|d| d.id == tkey.0);
                        if !still_open {
                            remove_keys.push(tkey);
                            if text.opened
                                && server.state == LanguageServerState::Running
                                && let Some(ref conn) = server.connection
                            {
                                close_notify.push((
                                    conn.clone(),
                                    uri_of(text.document, text.line, text.field),
                                ));
                            }
                            clear_items.push((
                                source.clone(),
                                text.document,
                                text.field.as_str().to_owned(),
                            ));
                        }
                    }
                    for rk in remove_keys {
                        server.texts.remove(&rk);
                        changed = true;
                    }
                    let fields = server.registered.config.fields.clone();
                    let tags = server.registered.config.tags;
                    for doc in &open_docs {
                        for name in &fields {
                            let Some(field) = LanguageField::from_name(name) else {
                                continue;
                            };
                            let text = server
                                .texts
                                .entry((doc.id, 0, field))
                                .or_insert_with(|| TrackedText::new(doc.id, 0, field));
                            if text.revision == Some(doc.revision) {
                                continue;
                            }
                            text.revision = Some(doc.revision);
                            text.pending = server_text(&doc.document, field, tags);
                            text.dirty = true;
                            changed = true;
                        }
                    }
                }

                if !changed {
                    continue;
                }
                if server.connection.is_none()
                    && server.state != LanguageServerState::Stopped
                    && !server.texts.is_empty()
                {
                    start_keys.push(key.clone());
                }
                server.flush_gen = server.flush_gen.wrapping_add(1);
                flush_items.push((key.clone(), server.flush_gen, sync_ms));
            }
            (close_notify, clear_items, start_keys, flush_items, sink)
        };

        for (conn, uri) in to_close_notify {
            conn.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": uri } }),
            );
        }
        if let Some(sink) = sink {
            for (src, doc_id, fld) in to_clear {
                sink.clear(&src, Some(doc_id), Some(&fld));
            }
        }
        for key in to_start {
            self.shared.start_server(key);
        }
        for (key, gen_id, delay_ms) in to_flush {
            self.shared.schedule_flush(key, gen_id, delay_ms);
        }
    }

    pub fn state(&self, owner: &str, server: &str) -> LanguageServerState {
        self.shared
            .lock()
            .servers
            .get(&(owner.to_owned(), server.to_owned()))
            .map_or(LanguageServerState::Idle, |s| s.state)
    }

    pub fn stopped_reason(&self, owner: &str, server: &str) -> String {
        self.shared
            .lock()
            .servers
            .get(&(owner.to_owned(), server.to_owned()))
            .map(|s| s.reason.clone())
            .unwrap_or_default()
    }

    pub fn start_again(&self, owner: &str, server: &str) {
        let key = (owner.to_owned(), server.to_owned());
        let (should_start, changed) = {
            let mut st = self.shared.lock();
            let Some(srv) = st.servers.get_mut(&key) else {
                return;
            };
            if srv.state != LanguageServerState::Stopped {
                return;
            }
            srv.crashes.clear();
            srv.state = LanguageServerState::Idle;
            srv.reason.clear();
            (!srv.texts.is_empty(), true)
        };
        if changed {
            self.shared.emit_states_changed();
        }
        if should_start {
            self.shared.start_server(key);
        }
    }

    pub fn stopped(&self, owner: &str) -> Vec<StoppedLanguageServer> {
        let st = self.shared.lock();
        let mut out = Vec::new();
        for (key, server) in &st.servers {
            if key.0 == owner && server.state == LanguageServerState::Stopped {
                out.push(StoppedLanguageServer {
                    server: key.1.clone(),
                    title: server.registered.config.title.clone(),
                    reason: server.reason.clone(),
                });
            }
        }
        out
    }

    pub fn triggers(&self, field: &str) -> Vec<String> {
        let st = self.shared.lock();
        let mut out = Vec::new();
        for server in st.servers.values() {
            if !server.serves(field, "completionProvider") {
                continue;
            }
            if let Some(arr) = server
                .capabilities
                .get("completionProvider")
                .and_then(|c| c.get("triggerCharacters"))
                .and_then(JsonValue::as_array)
            {
                for v in arr {
                    if let Some(t) = v.as_str()
                        && !t.is_empty()
                        && !out.iter().any(|e| e == t)
                    {
                        out.push(t.to_owned());
                    }
                }
            }
        }
        out
    }

    pub fn hovers(&self, field: &str) -> bool {
        self.shared
            .lock()
            .servers
            .values()
            .any(|s| s.serves(field, "hoverProvider"))
    }

    fn ask<A: Send + 'static>(
        &self,
        method: &'static str,
        provider: &'static str,
        request: &LanguageRequest,
        read: ReadAnswerFn<A>,
        done: Box<dyn FnOnce(Vec<A>) + Send + 'static>,
    ) {
        let order = {
            let cb = self.shared.lock().wiring.servers.clone();
            cb.map(|f| f()).unwrap_or_default()
        };
        let is_completion = provider == "completionProvider";
        let Some(req_field) = LanguageField::from_name(&request.field) else {
            done(Vec::new());
            return;
        };

        let mut targets: Vec<(Arc<LspConnection>, String, String, usize)> = Vec::new();
        let answer_ms = self.shared.lock().limits.answer_ms;

        for entry in order {
            let key = (entry.owner, entry.config.id);
            let need_flush = {
                let st = self.shared.lock();
                let Some(server) = st.servers.get(&key) else {
                    continue;
                };
                if !server.serves(&request.field, provider) {
                    continue;
                }
                if is_completion && !request.trigger.is_empty() {
                    let has_trigger = server
                        .capabilities
                        .get(provider)
                        .and_then(|p| p.get("triggerCharacters"))
                        .and_then(JsonValue::as_array)
                        .is_some_and(|arr| {
                            arr.iter()
                                .any(|v| v.as_str() == Some(request.trigger.as_str()))
                        });
                    if !has_trigger {
                        continue;
                    }
                }
                let line_key = if server.registered.config.scope == ServerScope::Line {
                    request.line
                } else {
                    0
                };
                server
                    .texts
                    .get(&(request.document, line_key, req_field))
                    .is_some_and(|t| t.dirty)
            };
            if need_flush {
                self.shared.flush_server(&key);
            }
            let st = self.shared.lock();
            let Some(server) = st.servers.get(&key) else {
                continue;
            };
            let Some(conn) = server.connection.clone() else {
                continue;
            };
            let line_key = if server.registered.config.scope == ServerScope::Line {
                request.line
            } else {
                0
            };
            let Some(text) = server.texts.get(&(request.document, line_key, req_field)) else {
                continue;
            };
            if !text.opened {
                continue;
            }
            let Some(idx) = text.sent.lines.iter().position(|id| id.0 == request.line) else {
                continue;
            };
            if text.sent.comments[idx] {
                continue;
            }
            targets.push((
                conn,
                server.registered.config.title.clone(),
                uri_of(text.document, text.line, text.field),
                idx,
            ));
        }

        if targets.is_empty() {
            done(Vec::new());
            return;
        }

        struct Gather<A> {
            answers: Vec<Option<A>>,
            waiting: usize,
            finished: bool,
            done: Option<Box<dyn FnOnce(Vec<A>) + Send + 'static>>,
        }
        let total = targets.len();
        let gather = Arc::new(Mutex::new(Gather {
            answers: (0..total).map(|_| None).collect(),
            waiting: total,
            finished: false,
            done: Some(done),
        }));

        let finish_fn = {
            let gather = gather.clone();
            Arc::new(move || {
                let payload = {
                    let mut g = gather.lock().unwrap_or_else(PoisonError::into_inner);
                    if g.finished {
                        return;
                    }
                    g.finished = true;
                    let out: Vec<A> = g.answers.iter_mut().filter_map(Option::take).collect();
                    g.done.take().map(|cb| (cb, out))
                };
                if let Some((cb, out)) = payload {
                    cb(out);
                }
            })
        };

        for (slot, (conn, title, uri, line_idx)) in targets.into_iter().enumerate() {
            let mut params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": line_idx, "character": request.offset },
            });
            if is_completion {
                let mut ctx = Map::new();
                ctx.insert(
                    "triggerKind".to_owned(),
                    JsonValue::from(if request.trigger.is_empty() { 1 } else { 2 }),
                );
                if !request.trigger.is_empty() {
                    ctx.insert(
                        "triggerCharacter".to_owned(),
                        JsonValue::String(request.trigger.clone()),
                    );
                }
                params
                    .as_object_mut()
                    .unwrap()
                    .insert("context".to_owned(), JsonValue::Object(ctx));
            }
            let answered = Arc::new(AtomicBool::new(false));
            let settle = {
                let gather = gather.clone();
                let finish_fn = finish_fn.clone();
                let answered = answered.clone();
                Arc::new(move || {
                    if !answered.swap(true, Ordering::AcqRel) {
                        let done_now = {
                            let mut g = gather.lock().unwrap_or_else(PoisonError::into_inner);
                            g.waiting = g.waiting.saturating_sub(1);
                            g.waiting == 0
                        };
                        if done_now {
                            finish_fn();
                        }
                    }
                })
            };

            let gather_c = gather.clone();
            let settle_c = settle.clone();
            let answered_c = answered.clone();
            let read_c = read.clone();
            let req_id = conn.request(
                method,
                params,
                Box::new(move |result| {
                    if answered_c.load(Ordering::Acquire) {
                        return;
                    }
                    if let Ok(val) = result {
                        let parsed = read_c(&val, &title, line_idx);
                        let mut g = gather_c.lock().unwrap_or_else(PoisonError::into_inner);
                        if !g.finished {
                            g.answers[slot] = Some(parsed);
                        }
                    }
                    settle_c();
                }),
            );

            let weak_conn = Arc::downgrade(&conn);
            let _ = thread::Builder::new()
                .name("hk-lsp-answer-timeout".to_owned())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(answer_ms));
                    if answered.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(c) = weak_conn.upgrade() {
                        c.cancel(req_id);
                    }
                    settle();
                });
        }
    }

    pub fn complete(
        &self,
        request: &LanguageRequest,
        done: Box<dyn FnOnce(Vec<CompletionItem>) + Send + 'static>,
    ) {
        let text = request.text.clone();
        let offset = request.offset;
        self.ask::<Vec<CompletionItem>>(
            "textDocument/completion",
            "completionProvider",
            request,
            Arc::new(move |answer, title, line| {
                server_completions(answer, line, &text, offset, title)
            }),
            Box::new(move |answers| {
                let mut items = Vec::new();
                for answer in answers {
                    for item in answer {
                        if items.len() < MOST_COMPLETIONS {
                            items.push(item);
                        }
                    }
                }
                done(items);
            }),
        );
    }

    pub fn hover(
        &self,
        request: &LanguageRequest,
        done: Box<dyn FnOnce(Option<HoverText>) + Send + 'static>,
    ) {
        let text = request.text.clone();
        let offset = request.offset;
        self.ask::<Option<HoverText>>(
            "textDocument/hover",
            "hoverProvider",
            request,
            Arc::new(move |answer, title, line| server_hover(answer, line, &text, offset, title)),
            Box::new(move |answers| {
                done(answers.into_iter().flatten().next());
            }),
        );
    }
}

impl Drop for LanguageServers {
    fn drop(&mut self) {
        let conns: Vec<Arc<LspConnection>> = {
            let mut st = self.shared.lock();
            let mut list = Vec::new();
            for server in st.servers.values_mut() {
                if let Some(c) = server.connection.take() {
                    list.push(c);
                }
            }
            list.append(&mut st.retiring);
            list
        };
        for c in conns {
            c.detach_callbacks();
            c.kill();
        }
    }
}

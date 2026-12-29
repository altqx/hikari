use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use hikari_document::{LineId, SharedLine, SubtitleDocument};
use hikari_line_measures::{MeasureOptions, legacy_cps, measure_line};
use hikari_settings::SettingValue;
use hikari_settings::ids as setting_ids;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::features::{AiFeatures, AiSettingsStore};
use crate::inline::{
    Action, Ask, Neighbours, Outcome, Skip, action_from_id, mask, prepare, prepare_synonyms,
    read_answer, read_synonyms, skip_of, stripped,
};
use crate::inline_run::{
    InlineEnd, InlineJob, InlineResult, InlineRun, InlineWiring, TranslationJob,
    TranslationProjectFile, TranslationRun, TranslationWiring, inline_request,
};
use crate::providers::{
    AiError, Config, ErrorKind, ModelRef, Role, StreamEvent, StreamId, cost_of, error_kind_id,
    price_of,
};
use crate::requests::{EventSink, TranslateSink};

const PARALLEL_LIMIT: usize = 4;
const RECENT_KEPT: usize = 5;
const BEFORE_KEPT: usize = 5;
const PIPELINE_PASSES: f64 = 3.0;
const CONFIRM_LINES_THRESHOLD: usize = 50;
const CONFIRM_DOLLARS_THRESHOLD: f64 = 0.50;
const ESTIMATE_CHARS_PER_TOKEN: f64 = 4.0;
const ESTIMATE_PROMPT_OVERHEAD_TOKENS: f64 = 180.0;
const ESTIMATE_OUTPUT_TOKENS_PER_LINE: f64 = 40.0;

pub const INLINE_CALLER_ID: &str = "inline";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomInlineAction {
    pub name: String,
    #[serde(default)]
    pub instruction: String,
    #[serde(default = "default_role_str")]
    pub role: String,
    #[serde(default)]
    pub ask: bool,
}

fn default_role_str() -> String {
    "chat".to_owned()
}

impl CustomInlineAction {
    pub fn parsed_role(&self) -> Role {
        inline_role_from_id(&self.role).unwrap_or(Role::Chat)
    }

    pub fn display_label(&self) -> String {
        let name = self.name.trim();
        if self.ask && !name.ends_with('…') && !name.ends_with("...") {
            format!("{name}…")
        } else {
            name.to_owned()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineAsk {
    pub action: String,
    pub instruction: String,
    pub language: String,
    pub custom: Option<usize>,
    pub label: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InlineReady {
    pub chat: bool,
    pub translator: bool,
    pub reviewer: bool,
    pub any: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InlinePlan {
    pub send: usize,
    pub skipped: usize,
    pub role: String,
    pub model: String,
    pub ready: bool,
    pub estimate: f64,
    pub confirm: bool,
    pub daily_left: f64,
    pub daily_cap: f64,
    pub provider: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InlineProgress {
    pub running: bool,
    pub action: String,
    pub label: String,
    pub done: usize,
    pub total: usize,
    pub cost: f64,
    pub cost_known: bool,
    pub mode: String,
    pub end: String,
    pub role: String,
    pub model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineResultRow {
    pub key: u64,
    pub row: usize,
    pub before: String,
    pub after: String,
    pub needs_review: bool,
    pub issues: Vec<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineFailure {
    pub row: usize,
    pub why: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineNotice {
    pub end: String,
    pub failed: Vec<InlineFailure>,
    pub same: Vec<usize>,
    pub edited: Vec<usize>,
    pub review: Vec<usize>,
    pub unconfirmed: bool,
    pub models_wait_for_trust: bool,
    pub skipped: usize,
}

impl InlineNotice {
    pub fn is_empty(&self) -> bool {
        self.end.is_empty()
    }

    pub fn warns(&self) -> bool {
        !self.failed.is_empty() || !self.review.is_empty() || self.end == "noModel"
    }

    pub fn notice_text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match self.end.as_str() {
            "noModel" => {
                parts.push("No model for this action. Add one in Settings › AI.".to_owned())
            }
            "dailyCap" => parts.push("Stopped at today’s cost cap.".to_owned()),
            "stopped" => parts.push("Stopped.".to_owned()),
            _ => {}
        }
        let tags: Vec<usize> = self
            .failed
            .iter()
            .filter(|f| f.why == "tag")
            .map(|f| f.row)
            .collect();
        let empty: Vec<usize> = self
            .failed
            .iter()
            .filter(|f| f.why == "empty")
            .map(|f| f.row)
            .collect();
        let errors: Vec<&InlineFailure> =
            self.failed.iter().filter(|f| f.why == "failed").collect();
        if !tags.is_empty() {
            parts.push(format!(
                "Not changed, because the answer dropped a tag: line {}.",
                join_rows(&tags)
            ));
        }
        if !empty.is_empty() {
            parts.push(format!(
                "Not changed, because the answer was empty: line {}.",
                join_rows(&empty)
            ));
        }
        if !errors.is_empty() {
            let err_rows: Vec<usize> = errors.iter().map(|f| f.row).collect();
            let detail = without_stop(&errors[0].detail);
            parts.push(format!("Line {} failed: {detail}.", join_rows(&err_rows)));
        }
        let not_written: Vec<usize> = self
            .failed
            .iter()
            .filter(|f| f.why == "notWritten")
            .map(|f| f.row)
            .collect();
        if !not_written.is_empty() {
            parts.push(format!(
                "The answer couldn’t be written: line {}.",
                join_rows(&not_written)
            ));
        }
        if !self.same.is_empty() {
            parts.push(format!(
                "Came back the same: line {}.",
                join_rows(&self.same)
            ));
        }
        if !self.edited.is_empty() {
            parts.push(format!(
                "You edited line {} first, so it was left as it is.",
                join_rows(&self.edited)
            ));
        }
        if !self.review.is_empty() {
            if self.unconfirmed {
                parts.push(format!(
                    "The reviewer didn’t approve line {}, so it’s marked Unconfirmed.",
                    join_rows(&self.review)
                ));
            } else {
                parts.push(format!(
                    "The reviewer didn’t approve line {}. Check it before you use it.",
                    join_rows(&self.review)
                ));
            }
        }
        if self.models_wait_for_trust {
            parts.push(
                "This project’s translator and reviewer models are used once you trust its folder; your own ran instead."
                    .to_owned(),
            );
        }
        if self.skipped > 0 {
            let noun = if self.skipped == 1 { "line" } else { "lines" };
            parts.push(format!("{} {noun} weren’t sent.", self.skipped));
        }
        parts.join(" ")
    }
}

pub fn without_stop(detail: &str) -> &str {
    detail.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | '?' | '。'))
}

fn join_rows(rows: &[usize]) -> String {
    rows.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SynonymsState {
    pub state: String,
    pub word: String,
    pub words: Vec<String>,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectTranslationModels {
    pub translator: String,
    pub reviewer: String,
    pub waiting_for_trust: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineLineEdit {
    pub line_id: LineId,
    pub text: Option<String>,
    pub translation: Option<String>,
    pub unconfirmed: Option<bool>,
}

pub trait InlineRequestsPort: Send + Sync {
    fn complete(
        &self,
        role: Role,
        request: serde_json::Value,
        sink: EventSink,
        project: &str,
    ) -> StreamId;
    fn request_translation(
        &self,
        params: serde_json::Value,
        sink: TranslateSink,
        project: &str,
    ) -> StreamId;
    fn cancel(&self, id: StreamId);
}

pub trait InlineDocumentHost: Send + Sync {
    fn editing_target(&self) -> Option<u64>;
    fn document(&self, doc_id: u64) -> Option<SubtitleDocument>;
    fn selection(&self, doc_id: u64) -> (Option<LineId>, Vec<LineId>);
    fn revision(&self, doc_id: u64) -> i64;
    fn translation_mode(&self, doc_id: u64) -> bool;
    fn project_folder(&self, _doc_id: u64) -> String {
        String::new()
    }
    fn target_language(&self, _doc_id: u64) -> String {
        String::new()
    }
    fn source_language(&self, _doc_id: u64) -> String {
        String::new()
    }
    fn project_models(&self, _doc_id: u64) -> ProjectTranslationModels {
        ProjectTranslationModels::default()
    }
    fn apply_edits(
        &self,
        doc_id: u64,
        revision: i64,
        history_name: &str,
        review_turn: &str,
        edits: &[InlineLineEdit],
    ) -> bool;
    fn write_project_file(&self, _doc_id: u64, _name: &str, _data: &str) {}
    fn select_line(&self, _doc_id: u64, _line_id: LineId) {}
    fn spend(&self, _dollars: f64) {}
    fn spent_today(&self) -> f64 {
        0.0
    }
    fn daily_cap(&self) -> f64 {
        0.0
    }
    fn requests_override(&self) -> Option<Arc<dyn InlineRequestsPort>> {
        None
    }
}

pub fn inline_role_id(role: Role) -> &'static str {
    match role {
        Role::Translator => "translator",
        Role::Reviewer => "reviewer",
        Role::Chat | Role::Vision | Role::Judge => "chat",
    }
}

/// The user's actions in the rows of the `ai.inline.actions` setting; unreadable rows are left out.
pub fn stored_inline_actions(rows: &[String]) -> Vec<CustomInlineAction> {
    rows.iter()
        .filter_map(|row| serde_json::from_str::<CustomInlineAction>(row).ok())
        .filter(|action| !action.name.trim().is_empty())
        .map(|mut action| {
            if inline_role_from_id(&action.role).is_none() {
                "chat".clone_into(&mut action.role);
            }
            action
        })
        .collect()
}

/// The rows of the `ai.inline.actions` setting for `actions`; actions without a name are left out.
pub fn inline_action_rows(actions: &[CustomInlineAction]) -> Vec<String> {
    actions
        .iter()
        .filter(|action| !action.name.trim().is_empty())
        .map(|action| {
            json!({
                "name": action.name.trim(),
                "instruction": action.instruction.trim(),
                "role": inline_role_id(action.parsed_role()),
                "ask": action.ask,
            })
            .to_string()
        })
        .collect()
}

fn utf8(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn inline_role_from_id(id: &str) -> Option<Role> {
    match id {
        "chat" => Some(Role::Chat),
        "translator" => Some(Role::Translator),
        "reviewer" => Some(Role::Reviewer),
        _ => None,
    }
}

pub fn word_to_replace(text: &str, start_char: usize, end_char: usize) -> Option<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let len = chars.len();
    if start_char > end_char || end_char > len {
        return None;
    }
    let escaped = |i: usize| i > 0 && chars[i - 1].1 == '\\';
    let is_letter = |i: usize| {
        let c = chars[i].1;
        (c.is_alphanumeric() || is_combining_mark(c)) && !escaped(i)
    };
    let in_word = |i: usize| {
        if is_letter(i) {
            return true;
        }
        let c = chars[i].1;
        (c == '\'' || c == '\u{2019}' || c == '-')
            && i > 0
            && i + 1 < len
            && is_letter(i - 1)
            && is_letter(i + 1)
    };
    let mut s = start_char;
    let mut e = end_char;
    if s == e {
        while s > 0 && in_word(s - 1) {
            s -= 1;
        }
        while e < len && in_word(e) {
            e += 1;
        }
    } else if (s > 0 && in_word(s - 1)) || (e < len && in_word(e)) {
        return None;
    }
    if s == e {
        return None;
    }
    for i in s..e {
        if !in_word(i) {
            return None;
        }
    }
    let start_byte = chars[s].0;
    let end_byte = if e < len { chars[e].0 } else { text.len() };
    if let Some(open) = text[..start_byte].rfind('{') {
        match text[open..].find('}') {
            None => return None,
            Some(rel_close) if open + rel_close >= start_byte => return None,
            Some(_) => {}
        }
    }
    Some((start_byte, end_byte))
}

fn is_combining_mark(c: char) -> bool {
    let cp = c as u32;
    (0x0300..=0x036F).contains(&cp)
        || (0x0E31..=0x0E3A).contains(&cp)
        || (0x0E47..=0x0E4E).contains(&cp)
        || (0x1AB0..=0x1AFF).contains(&cp)
        || (0x1DC0..=0x1DFF).contains(&cp)
        || (0x20D0..=0x20FF).contains(&cp)
        || (0xFE20..=0xFE2F).contains(&cp)
}

fn neighbours_of(lines: &[&SharedLine], row: usize, count: usize) -> Neighbours {
    let mut out = Neighbours::default();
    if count == 0 || row >= lines.len() {
        return out;
    }
    let mut i = row;
    while i > 0 && out.before.len() < count {
        i -= 1;
        if !lines[i].comment {
            let text = stripped(&utf8(&lines[i].text));
            if !text.is_empty() {
                out.before.insert(0, text);
            }
        }
    }
    for line in lines.iter().skip(row + 1) {
        if out.after.len() >= count {
            break;
        }
        if !line.comment {
            let text = stripped(&utf8(&line.text));
            if !text.is_empty() {
                out.after.push(text);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineState {
    Waiting,
    Changed,
    Same,
    DroppedTag,
    Empty,
    Failed,
    NotWritten,
    Edited,
    Written,
    Dropped,
}

#[derive(Clone)]
struct RunLine {
    key: u64,
    id: LineId,
    before: String,
    after: String,
    state: LineState,
    error: String,
    previous: String,
    needs_review: bool,
    issues: Vec<String>,
}

impl RunLine {
    fn has_result(&self) -> bool {
        matches!(self.state, LineState::Changed | LineState::Edited) && !self.after.is_empty()
    }
}

struct WaitingResults {
    lines: Vec<RunLine>,
    translation_mode: bool,
    project_files: Vec<TranslationProjectFile>,
}

struct ScriptedState {
    running: bool,
    stopping: bool,
    dropped: HashSet<u64>,
    streams: Vec<StreamId>,
    cost: f64,
    cost_known: bool,
}

struct ScriptedEngine {
    port: Arc<dyn InlineRequestsPort>,
    role: Role,
    inline_jobs: Vec<InlineJob>,
    translation_jobs: Vec<TranslationJob>,
    translating: bool,
    target_language: String,
    source_language: String,
    translator: Option<ModelRef>,
    reviewer: Option<ModelRef>,
    project: String,
    line_done: Option<crate::inline_run::LineDoneFn>,
    lines_done: Option<crate::inline_run::LinesDoneFn>,
    progressed: Option<crate::inline_run::ProgressFn>,
    project_changed: Option<crate::inline_run::ProjectChangedFn>,
    finished: Option<crate::inline_run::FinishedFn>,
    state: Mutex<ScriptedState>,
}

impl ScriptedEngine {
    fn start(self: &Arc<Self>) {
        {
            let mut st = self.state.lock().expect("scripted");
            st.running = true;
        }
        if self.translating {
            if self.translator.is_none() {
                self.finish(InlineEnd::NoModel);
                return;
            }
            if self.translation_jobs.is_empty() {
                self.finish(InlineEnd::Done);
                return;
            }
            let lines_json: Vec<serde_json::Value> = self
                .translation_jobs
                .iter()
                .map(|j| {
                    let mut obj = json!({
                        "key": j.key,
                        "text": mask(&j.prepared.sent).text,
                        "start": j.start_ms,
                        "end": j.end_ms,
                    });
                    if !j.actor.is_empty() {
                        obj["speaker"] = json!(j.actor);
                    }
                    obj
                })
                .collect();
            let mut params = json!({
                "language": self.target_language,
                "lines": lines_json,
            });
            if !self.source_language.is_empty() {
                params["sourceLanguage"] = json!(self.source_language);
            }
            if let Some(t) = &self.translator {
                let r = self.reviewer.as_ref().unwrap_or(t);
                params["models"] = json!({
                    "translator": {"providerId": t.provider_id, "model": t.model_id},
                    "reviewer": {"providerId": r.provider_id, "model": r.model_id},
                });
            }
            let this_prog = Arc::clone(self);
            let this_done = Arc::clone(self);
            let sink = TranslateSink {
                progress: Some(Arc::new(move |val| {
                    if let (Some(done), Some(total)) = (
                        val.get("done").and_then(serde_json::Value::as_u64),
                        val.get("total").and_then(serde_json::Value::as_u64),
                    ) && let Some(cb) = &this_prog.progressed
                    {
                        cb(done as usize, total as usize);
                    }
                })),
                done: Box::new(move |res| {
                    let dropped = this_done.state.lock().expect("scripted").dropped.clone();
                    match res {
                        Err(err) => {
                            let batch: Vec<InlineResult> = this_done
                                .translation_jobs
                                .iter()
                                .filter(|j| !dropped.contains(&j.key))
                                .map(|j| InlineResult {
                                    key: j.key,
                                    answer: crate::inline::Answer {
                                        outcome: crate::inline::Outcome::Empty,
                                        text: String::new(),
                                    },
                                    error: Some(err.clone()),
                                    needs_review: false,
                                    issues: Vec::new(),
                                })
                                .collect();
                            if let Some(cb) = &this_done.lines_done
                                && !batch.is_empty()
                            {
                                cb(&batch);
                            }
                            this_done.finish(InlineEnd::Done);
                        }
                        Ok(val) => {
                            let mut by_key: HashMap<u64, &serde_json::Value> = HashMap::new();
                            if let Some(arr) =
                                val.get("lines").and_then(serde_json::Value::as_array)
                            {
                                for l in arr {
                                    if let Some(k) =
                                        l.get("key").and_then(serde_json::Value::as_u64)
                                    {
                                        by_key.insert(k, l);
                                    }
                                }
                            }
                            let mut batch = Vec::with_capacity(this_done.translation_jobs.len());
                            for j in &this_done.translation_jobs {
                                if dropped.contains(&j.key) {
                                    continue;
                                }
                                if let Some(found) = by_key.get(&j.key) {
                                    let text = found
                                        .get("text")
                                        .and_then(serde_json::Value::as_str)
                                        .unwrap_or("");
                                    let review = found
                                        .get("review")
                                        .and_then(serde_json::Value::as_str)
                                        .unwrap_or("approved");
                                    let issues = found
                                        .get("issues")
                                        .and_then(serde_json::Value::as_array)
                                        .map(|a| {
                                            a.iter()
                                                .filter_map(serde_json::Value::as_str)
                                                .map(str::to_owned)
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    batch.push(InlineResult {
                                        key: j.key,
                                        answer: read_answer(&j.prepared, text),
                                        error: None,
                                        needs_review: review != "approved",
                                        issues,
                                    });
                                } else {
                                    batch.push(InlineResult {
                                        key: j.key,
                                        answer: crate::inline::Answer {
                                            outcome: crate::inline::Outcome::Empty,
                                            text: String::new(),
                                        },
                                        error: Some(AiError::with_detail(
                                            ErrorKind::Network,
                                            "the pipeline returned no translation",
                                        )),
                                        needs_review: false,
                                        issues: Vec::new(),
                                    });
                                }
                            }
                            if let Some(cb) = &this_done.lines_done
                                && !batch.is_empty()
                            {
                                cb(&batch);
                            }
                            if let Some(files) =
                                val.get("files").and_then(serde_json::Value::as_array)
                            {
                                let parsed: Vec<TranslationProjectFile> = files
                                    .iter()
                                    .filter_map(|f| {
                                        let name =
                                            f.get("name").and_then(serde_json::Value::as_str)?;
                                        let data = f
                                            .get("data")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("");
                                        Some(TranslationProjectFile {
                                            name: name.to_owned(),
                                            data: data.to_owned(),
                                        })
                                    })
                                    .collect();
                                if !parsed.is_empty()
                                    && let Some(cb) = &this_done.project_changed
                                {
                                    cb(parsed);
                                }
                            }
                            this_done.finish(InlineEnd::Done);
                        }
                    }
                }),
            };
            let id = self.port.request_translation(params, sink, &self.project);
            self.state.lock().expect("scripted").streams.push(id);
            return;
        }

        if self.inline_jobs.is_empty() {
            self.finish(InlineEnd::Done);
            return;
        }
        let remaining = Arc::new(Mutex::new(self.inline_jobs.len()));
        for job in &self.inline_jobs {
            let job_clone = job.clone();
            let this_cb = Arc::clone(self);
            let rem = Arc::clone(&remaining);
            let sink: EventSink = Arc::new(move |ev| {
                let res = match ev {
                    StreamEvent::Finished(f) => InlineResult {
                        key: job_clone.key,
                        answer: read_answer(&job_clone.prepared, &f.text),
                        error: None,
                        needs_review: false,
                        issues: Vec::new(),
                    },
                    StreamEvent::Failed(err) => InlineResult {
                        key: job_clone.key,
                        answer: crate::inline::Answer {
                            outcome: crate::inline::Outcome::Empty,
                            text: String::new(),
                        },
                        error: Some(err),
                        needs_review: false,
                        issues: Vec::new(),
                    },
                    _ => return,
                };
                if let Some(cb) = &this_cb.line_done {
                    cb(&res);
                }
                let done_all = {
                    let mut r = rem.lock().expect("rem");
                    *r = r.saturating_sub(1);
                    *r == 0
                };
                if done_all {
                    this_cb.finish(InlineEnd::Done);
                }
            });
            let id = self.port.complete(
                self.role,
                inline_request(&job.prepared),
                sink,
                &self.project,
            );
            self.state.lock().expect("scripted").streams.push(id);
        }
    }

    fn finish(&self, why: InlineEnd) {
        let should = {
            let mut st = self.state.lock().expect("scripted");
            if !st.running {
                return;
            }
            st.running = false;
            true
        };
        if should && let Some(cb) = &self.finished {
            cb(why);
        }
    }

    fn stop(&self) {
        let streams = {
            let mut st = self.state.lock().expect("scripted");
            if !st.running || st.stopping {
                return;
            }
            st.stopping = true;
            std::mem::take(&mut st.streams)
        };
        for id in streams {
            self.port.cancel(id);
        }
        self.finish(InlineEnd::Stopped);
    }

    fn drop_line(&self, key: u64) {
        self.state.lock().expect("scripted").dropped.insert(key);
    }

    fn running(&self) -> bool {
        self.state.lock().expect("scripted").running
    }

    fn cost(&self) -> f64 {
        self.state.lock().expect("scripted").cost
    }

    fn cost_known(&self) -> bool {
        self.state.lock().expect("scripted").cost_known
    }
}

enum ActiveEngine {
    Inline(Arc<InlineRun<crate::features::DynConfigStore, crate::features::SharedKeyStore>>),
    Translation(
        Arc<TranslationRun<crate::features::DynConfigStore, crate::features::SharedKeyStore>>,
    ),
    Scripted(Arc<ScriptedEngine>),
}

impl ActiveEngine {
    fn clone_handle(&self) -> Self {
        match self {
            Self::Inline(r) => Self::Inline(Arc::clone(r)),
            Self::Translation(r) => Self::Translation(Arc::clone(r)),
            Self::Scripted(r) => Self::Scripted(Arc::clone(r)),
        }
    }

    fn start(&self) {
        match self {
            Self::Inline(r) => r.start(),
            Self::Translation(r) => r.start(),
            Self::Scripted(r) => r.start(),
        }
    }

    fn stop(&self) {
        match self {
            Self::Inline(r) => r.stop(),
            Self::Translation(r) => r.stop(),
            Self::Scripted(r) => r.stop(),
        }
    }

    fn drop_line(&self, key: u64) {
        match self {
            Self::Inline(r) => r.drop_line(key),
            Self::Translation(r) => r.drop_line(key),
            Self::Scripted(r) => r.drop_line(key),
        }
    }

    fn running(&self) -> bool {
        match self {
            Self::Inline(r) => r.running(),
            Self::Translation(r) => r.running(),
            Self::Scripted(r) => r.running(),
        }
    }

    fn cost(&self) -> f64 {
        match self {
            Self::Inline(r) => r.cost(),
            Self::Translation(r) => r.cost(),
            Self::Scripted(r) => r.cost(),
        }
    }

    fn cost_known(&self) -> bool {
        match self {
            Self::Inline(r) => r.cost_known(),
            Self::Translation(r) => r.cost_known(),
            Self::Scripted(r) => r.cost_known(),
        }
    }
}

struct ActiveRun {
    document: u64,
    ask: InlineAsk,
    parsed: Ask,
    span: Option<(usize, usize)>,
    role: Role,
    label: String,
    mode: String,
    lines: Vec<RunLine>,
    index_by_key: HashMap<u64, usize>,
    last_revision: i64,
    skipped: usize,
    engine: Option<ActiveEngine>,
    translation_mode: bool,
    project_files: Vec<TranslationProjectFile>,
    pipeline_done: usize,
    models_wait_for_trust: bool,
    end: String,
    cost: f64,
    cost_known: bool,
    dismissed: bool,
}

struct ActiveSynonyms {
    id: u64,
    doc_id: u64,
    line_id: LineId,
    bytes: (usize, usize),
    line_text_when_asked: String,
    word: String,
    state: String,
    words: Vec<String>,
    error: String,
    stream: u64,
}

struct Picked {
    document: u64,
    send: Vec<LineId>,
    skipped: usize,
}

type VoidCb = Arc<dyn Fn() + Send + Sync>;
type FinishedCb = Arc<dyn Fn(&str) + Send + Sync>;
type CpsCb = Arc<dyn Fn(i32) + Send + Sync>;

#[derive(Default)]
struct Callbacks {
    on_changed: Vec<VoidCb>,
    on_run_changed: Vec<VoidCb>,
    on_finished: Vec<FinishedCb>,
    on_synonyms_changed: Vec<VoidCb>,
    on_max_cps_changed: Vec<CpsCb>,
}

struct ControllerState {
    run: Option<ActiveRun>,
    synonyms: Option<ActiveSynonyms>,
    next_synonym_id: u64,
    last_ask: Option<InlineAsk>,
    max_cps: i32,
    callbacks: Callbacks,
}

pub struct InlineAiController {
    ai: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    host: Arc<dyn InlineDocumentHost>,
    state: Arc<Mutex<ControllerState>>,
}

impl Clone for InlineAiController {
    fn clone(&self) -> Self {
        Self {
            ai: self.ai.clone(),
            settings: Arc::clone(&self.settings),
            host: Arc::clone(&self.host),
            state: Arc::clone(&self.state),
        }
    }
}

impl InlineAiController {
    pub fn new(
        ai: AiFeatures,
        settings: Arc<Mutex<AiSettingsStore>>,
        host: Arc<dyn InlineDocumentHost>,
    ) -> Self {
        let initial_cps = read_max_cps(&settings);
        let ctrl = Self {
            ai,
            settings,
            host,
            state: Arc::new(Mutex::new(ControllerState {
                run: None,
                synonyms: None,
                next_synonym_id: 1,
                last_ask: None,
                max_cps: initial_cps,
                callbacks: Callbacks::default(),
            })),
        };
        let weak_state = Arc::downgrade(&ctrl.state);
        ctrl.ai.on_switched(Arc::new(move |is_on| {
            let Some(st) = weak_state.upgrade() else {
                return;
            };
            let (ended_run, changed_cbs, run_cbs) = {
                let mut g = st.lock().expect("inline state");
                let mut ended_run = None;
                if !is_on {
                    ended_run = g.run.take();
                    g.synonyms = None;
                }
                (
                    ended_run,
                    g.callbacks.on_changed.clone(),
                    g.callbacks.on_run_changed.clone(),
                )
            };
            if let Some(engine) = ended_run.and_then(|run| run.engine) {
                engine.stop();
            }
            for cb in changed_cbs {
                cb();
            }
            for cb in run_cbs {
                cb();
            }
        }));
        ctrl
    }

    pub fn on_changed(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.state
            .lock()
            .expect("inline state")
            .callbacks
            .on_changed
            .push(cb);
    }

    pub fn on_run_changed(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.state
            .lock()
            .expect("inline state")
            .callbacks
            .on_run_changed
            .push(cb);
    }

    pub fn on_finished(&self, cb: Arc<dyn Fn(&str) + Send + Sync>) {
        self.state
            .lock()
            .expect("inline state")
            .callbacks
            .on_finished
            .push(cb);
    }

    pub fn on_synonyms_changed(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.state
            .lock()
            .expect("inline state")
            .callbacks
            .on_synonyms_changed
            .push(cb);
    }

    pub fn on_max_cps_changed(&self, cb: Arc<dyn Fn(i32) + Send + Sync>) {
        self.state
            .lock()
            .expect("inline state")
            .callbacks
            .on_max_cps_changed
            .push(cb);
    }

    pub fn notify_providers_changed(&self) {
        self.emit_changed();
    }

    pub fn notify_setting_changed(&self, id: &str) {
        if id.starts_with("ai.") {
            self.emit_changed();
        } else if id.starts_with("grid.") {
            self.update_max_cps();
        }
    }

    pub fn project_changed(&self) {
        self.emit_changed();
    }

    pub fn on(&self) -> bool {
        self.ai.on()
    }

    pub fn ready(&self) -> InlineReady {
        if !self.on() {
            return InlineReady::default();
        }
        let Some(providers) = self.ai.providers() else {
            return InlineReady::default();
        };
        let guard = providers.lock().expect("providers");
        let cfg = guard.config();
        let chat = cfg.model_for(Role::Chat).is_some();
        let translator = cfg.model_for(Role::Translator).is_some();
        let reviewer = cfg.model_for(Role::Reviewer).is_some();
        InlineReady {
            chat,
            translator,
            reviewer,
            any: chat || translator || reviewer,
        }
    }

    pub fn actions(&self) -> Vec<CustomInlineAction> {
        let settings = self.settings.lock().expect("settings");
        stored_inline_actions(&settings.list(setting_ids::AI_INLINE_ACTIONS))
    }

    pub fn set_actions(&self, actions: &[CustomInlineAction]) {
        let rows = inline_action_rows(actions);
        let _ = self
            .settings
            .lock()
            .expect("settings")
            .set(setting_ids::AI_INLINE_ACTIONS, SettingValue::List(rows));
        self.emit_changed();
    }

    pub fn translate_to(&self) -> String {
        if let Some(doc_id) = self.host.editing_target() {
            let proj = self.host.target_language(doc_id);
            let trimmed = proj.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        let lang = self
            .settings
            .lock()
            .expect("settings")
            .text(setting_ids::AI_INLINE_TRANSLATE_TO);
        let trimmed = lang.trim();
        if trimmed.is_empty() {
            "English".to_owned()
        } else {
            trimmed.to_owned()
        }
    }

    pub fn recent_instructions(&self) -> Vec<String> {
        let mut list = self
            .settings
            .lock()
            .expect("settings")
            .list(setting_ids::AI_INLINE_RECENT_INSTRUCTIONS);
        list.truncate(RECENT_KEPT);
        list
    }

    pub fn last(&self) -> Option<InlineAsk> {
        self.state.lock().expect("inline state").last_ask.clone()
    }

    pub fn max_cps(&self) -> i32 {
        self.state.lock().expect("inline state").max_cps
    }

    pub fn mode(&self) -> String {
        let m = self
            .settings
            .lock()
            .expect("settings")
            .text(setting_ids::AI_AGENT_MODE);
        if m == "manual" || m == "full" {
            m
        } else {
            "auto".to_owned()
        }
    }

    pub fn plan(&self, ask_in: &InlineAsk, editor: bool) -> InlinePlan {
        let mut probe = ask_in.clone();
        if probe.action == "rewrite" && probe.instruction.trim().is_empty() {
            probe.instruction = "-".to_owned();
        }
        if probe.action == "custom" && probe.instruction.trim().is_empty() {
            probe.instruction = "-".to_owned();
        }
        let Some((ask, _label, role)) = self.ask_of(&probe) else {
            return InlinePlan::default();
        };
        let picked = self.pick(&ask, editor);
        let send = picked.as_ref().map_or(0, |p| p.send.len());
        let skipped = picked.as_ref().map_or(0, |p| p.skipped);
        let (model_ref, price) = self.model_and_price(role);
        let provider = model_ref
            .as_ref()
            .map(|m| self.provider_name(&m.provider_id))
            .unwrap_or_default();
        let ready = model_ref.is_some();
        let model = model_ref
            .as_ref()
            .map_or_else(String::new, |m| m.model_id.clone());

        let estimate = if let (Some(p), Some(picked_ref)) = (price, picked.as_ref()) {
            let doc = self.host.document(picked_ref.document);
            let mut input_tokens = 0.0;
            if let Some(d) = doc {
                for id in &picked_ref.send {
                    if let Some(line) = d.line(*id) {
                        input_tokens += (line.text.len() as f64) / ESTIMATE_CHARS_PER_TOKEN
                            + ESTIMATE_PROMPT_OVERHEAD_TOKENS;
                    }
                }
            }
            let output_tokens = (send as f64) * ESTIMATE_OUTPUT_TOKENS_PER_LINE;
            let base = (input_tokens * p.input + output_tokens * p.output) / 1_000_000.0;
            if ask.action == Action::Translate {
                base * PIPELINE_PASSES
            } else {
                base
            }
        } else {
            -1.0
        };

        let daily_cap = self.host.daily_cap();
        let daily_left = if daily_cap > 0.0 {
            (daily_cap - self.host.spent_today()).max(0.0)
        } else {
            -1.0
        };
        let confirm = send >= CONFIRM_LINES_THRESHOLD || estimate >= CONFIRM_DOLLARS_THRESHOLD;

        InlinePlan {
            send,
            skipped,
            role: inline_role_id(role).to_owned(),
            model,
            ready,
            estimate,
            confirm,
            daily_left,
            daily_cap,
            provider,
        }
    }

    fn provider_name(&self, provider_id: &str) -> String {
        let Some(providers) = self.ai.providers() else {
            return provider_id.to_owned();
        };
        let guard = providers.lock().expect("providers");
        guard
            .config()
            .provider(provider_id)
            .map_or_else(|| provider_id.to_owned(), |p| p.name.clone())
    }

    pub fn start(
        &self,
        ask_in: &InlineAsk,
        editor: bool,
        span_start: Option<usize>,
        span_end: Option<usize>,
        field_text: Option<&str>,
    ) -> bool {
        if !self.on() {
            return false;
        }
        {
            let st = self.state.lock().expect("inline state");
            if let Some(run) = &st.run
                && run.engine.as_ref().is_some_and(ActiveEngine::running)
            {
                return false;
            }
        }
        let Some((ask, label, role)) = self.ask_of(ask_in) else {
            return false;
        };
        let Some(picked) = self.pick(&ask, editor) else {
            return false;
        };
        if picked.send.is_empty() {
            return false;
        }
        let span = self.resolve_span(&picked, span_start, span_end, field_text);
        self.launch(ask_in, ask, label, role, picked, span, None)
    }

    pub fn repeat_last(&self, editor: bool) -> bool {
        let Some(last) = self.last() else {
            return false;
        };
        self.start(&last, editor, None, None, None)
    }

    pub fn stop(&self) {
        let engine = {
            let st = self.state.lock().expect("inline state");
            st.run
                .as_ref()
                .and_then(|r| r.engine.as_ref().map(ActiveEngine::clone_handle))
        };
        if let Some(e) = engine {
            e.stop();
        }
    }

    pub fn apply(&self, keys: &[u64]) -> bool {
        {
            let st = self.state.lock().expect("inline state");
            let Some(run) = &st.run else {
                return false;
            };
            if run.engine.as_ref().is_some_and(ActiveEngine::running) {
                return false;
            }
        }
        let ok = self.write_keys(keys);
        self.close_results();
        self.emit_run_changed();
        ok
    }

    pub fn discard(&self) {
        if self.close_results() {
            self.emit_run_changed();
        }
    }

    fn close_results(&self) -> bool {
        let mut st = self.state.lock().expect("inline state");
        let Some(run) = &mut st.run else {
            return false;
        };
        if run.engine.as_ref().is_some_and(ActiveEngine::running) {
            return false;
        }
        for line in &mut run.lines {
            match line.state {
                LineState::Changed => line.state = LineState::Dropped,
                LineState::Edited => line.after.clear(),
                _ => {}
            }
        }
        true
    }

    /// Whether `doc_id`'s Lines still matter to the last run or to the synonyms being asked for.
    pub fn follows(&self, doc_id: u64) -> bool {
        let st = self.state.lock().expect("inline state");
        st.run.as_ref().is_some_and(|run| run.document == doc_id)
            || st.synonyms.as_ref().is_some_and(|s| s.doc_id == doc_id)
    }

    /// The outcome of a write that [`InlineDocumentHost::apply_edits`] queued: `edited` Lines no
    /// longer were as the AI's answer expects and stayed as the user has them, `failed` Lines
    /// couldn't be written.
    pub fn wrote(&self, doc_id: u64, edited: &[LineId], failed: &[LineId]) {
        if edited.is_empty() && failed.is_empty() {
            return;
        }
        let edited: HashSet<LineId> = edited.iter().copied().collect();
        let failed: HashSet<LineId> = failed.iter().copied().collect();
        {
            let mut st = self.state.lock().expect("inline state");
            let Some(run) = st.run.as_mut().filter(|run| run.document == doc_id) else {
                return;
            };
            for line in &mut run.lines {
                if line.state != LineState::Written {
                    continue;
                }
                if edited.contains(&line.id) {
                    line.state = LineState::Edited;
                    line.after.clear();
                } else if failed.contains(&line.id) {
                    line.state = LineState::NotWritten;
                }
            }
        }
        self.emit_run_changed();
    }

    pub fn retry(&self) -> bool {
        let retry_info = {
            let st = self.state.lock().expect("inline state");
            let Some(run) = &st.run else {
                return false;
            };
            if run.engine.as_ref().is_some_and(ActiveEngine::running) {
                return false;
            }
            let failed_ids: Vec<LineId> = run
                .lines
                .iter()
                .filter(|l| {
                    matches!(
                        l.state,
                        LineState::Failed
                            | LineState::NotWritten
                            | LineState::DroppedTag
                            | LineState::Empty
                    )
                })
                .map(|l| l.id)
                .collect();
            if failed_ids.is_empty() {
                return false;
            }
            let results: Vec<RunLine> = run
                .lines
                .iter()
                .filter(|l| run.mode == "manual" && l.has_result())
                .cloned()
                .collect();
            let waiting = (!results.is_empty()).then(|| WaitingResults {
                lines: results,
                translation_mode: run.translation_mode,
                project_files: run.project_files.clone(),
            });
            (
                run.document,
                run.ask.clone(),
                run.parsed.clone(),
                run.label.clone(),
                run.role,
                run.span,
                failed_ids,
                waiting,
            )
        };
        let (doc_id, ask_in, parsed, label, role, span, failed_ids, waiting) = retry_info;
        let Some(picked) = self.pick_lines(&parsed, doc_id, failed_ids) else {
            return false;
        };
        if picked.send.is_empty() {
            return false;
        }
        self.launch(&ask_in, parsed, label, role, picked, span, waiting)
    }

    pub fn dismiss(&self) {
        {
            let mut st = self.state.lock().expect("inline state");
            let Some(run) = &mut st.run else {
                return;
            };
            if run.engine.as_ref().is_some_and(ActiveEngine::running) {
                return;
            }
            run.dismissed = true;
        }
        self.emit_run_changed();
    }

    pub fn show(&self, key: u64) {
        let target = {
            let st = self.state.lock().expect("inline state");
            st.run.as_ref().and_then(|run| {
                run.index_by_key
                    .get(&key)
                    .map(|&idx| (run.document, run.lines[idx].id))
            })
        };
        if let Some((doc_id, line_id)) = target {
            self.host.select_line(doc_id, line_id);
        }
    }

    pub fn refreshed(&self) {
        self.update_max_cps();
        let edited = {
            let mut st = self.state.lock().expect("inline state");
            let Some(run) = &mut st.run else {
                return;
            };
            if self.host.revision(run.document) == run.last_revision {
                return;
            }
            sync_revision_in_run(run, self.host.as_ref())
        };
        edited.drop_from_engine();
        self.emit_run_changed();
    }

    pub fn progress(&self) -> InlineProgress {
        let st = self.state.lock().expect("inline state");
        let Some(run) = &st.run else {
            return InlineProgress::default();
        };
        let running = run.engine.as_ref().is_some_and(ActiveEngine::running);
        let mut done = 0usize;
        let mut total = 0usize;
        for line in &run.lines {
            if line.state == LineState::Dropped && running {
                continue;
            }
            if line.state == LineState::Edited && line.after.is_empty() {
                continue;
            }
            total += 1;
            if line.state != LineState::Waiting {
                done += 1;
            }
        }
        done = done.max(run.pipeline_done.min(total));
        let (cost, cost_known) = match &run.engine {
            Some(e) => (e.cost(), e.cost_known()),
            None => (run.cost, run.cost_known),
        };
        let model = self
            .model_and_price(run.role)
            .0
            .map_or_else(String::new, |m| m.model_id);
        InlineProgress {
            running,
            action: run.ask.action.clone(),
            label: run.label.clone(),
            done,
            total,
            cost,
            cost_known,
            mode: run.mode.clone(),
            end: run.end.clone(),
            role: inline_role_id(run.role).to_owned(),
            model,
        }
    }

    pub fn results(&self) -> Vec<InlineResultRow> {
        let st = self.state.lock().expect("inline state");
        let Some(run) = &st.run else {
            return Vec::new();
        };
        if run.mode != "manual" || run.engine.as_ref().is_some_and(ActiveEngine::running) {
            return Vec::new();
        }
        let doc = self.host.document(run.document);
        let line_count = doc.as_ref().map_or(0, |d| d.lines().count());
        let mut out = Vec::new();
        for line in &run.lines {
            if !line.has_result() {
                continue;
            }
            let row = doc
                .as_ref()
                .and_then(|d| d.row(line.id).map(|r| r + 1))
                .unwrap_or(line_count + 1);
            let now = doc.as_ref().and_then(|d| d.line(line.id));
            let stale = line.state == LineState::Edited
                || now.is_none_or(|n| n.text.as_slice() != line.before.as_bytes());
            out.push(InlineResultRow {
                key: line.key,
                row,
                before: stripped(&line.previous),
                after: stripped(&line.after),
                needs_review: line.needs_review,
                issues: line.issues.clone(),
                stale,
            });
        }
        out
    }

    pub fn notice(&self) -> InlineNotice {
        let st = self.state.lock().expect("inline state");
        let Some(run) = &st.run else {
            return InlineNotice::default();
        };
        if run.dismissed || run.engine.as_ref().is_some_and(ActiveEngine::running) {
            return InlineNotice::default();
        }
        let doc = self.host.document(run.document);
        let line_count = doc.as_ref().map_or(0, |d| d.lines().count());
        let mut notice = InlineNotice {
            end: run.end.clone(),
            unconfirmed: run.translation_mode,
            models_wait_for_trust: run.models_wait_for_trust,
            skipped: run.skipped,
            ..InlineNotice::default()
        };
        for line in &run.lines {
            let row = doc
                .as_ref()
                .and_then(|d| d.row(line.id).map(|r| r + 1))
                .unwrap_or(line_count + 1);
            if line.needs_review
                && (line.state == LineState::Written || line.state == LineState::Changed)
            {
                notice.review.push(row);
            }
            match line.state {
                LineState::Failed => notice.failed.push(InlineFailure {
                    row,
                    why: "failed".to_owned(),
                    detail: line.error.clone(),
                }),
                LineState::NotWritten => notice.failed.push(InlineFailure {
                    row,
                    why: "notWritten".to_owned(),
                    detail: String::new(),
                }),
                LineState::DroppedTag => notice.failed.push(InlineFailure {
                    row,
                    why: "tag".to_owned(),
                    detail: line.error.clone(),
                }),
                LineState::Empty => notice.failed.push(InlineFailure {
                    row,
                    why: "empty".to_owned(),
                    detail: line.error.clone(),
                }),
                LineState::Same => notice.same.push(row),
                LineState::Edited => notice.edited.push(row),
                LineState::Waiting
                | LineState::Changed
                | LineState::Written
                | LineState::Dropped => {}
            }
        }
        let clean = notice.failed.is_empty()
            && notice.same.is_empty()
            && notice.edited.is_empty()
            && notice.review.is_empty()
            && !notice.models_wait_for_trust
            && notice.skipped == 0;
        if clean && notice.end == "done" {
            return InlineNotice::default();
        }
        notice
    }

    pub fn synonym_word(
        &self,
        selection_start: usize,
        selection_end: usize,
        field_text: &str,
    ) -> Option<String> {
        let (_, _, bytes, stored) =
            self.synonym_target(selection_start, selection_end, field_text)?;
        Some(stored[bytes.0..bytes.1].to_owned())
    }

    pub fn suggest_synonyms(
        &self,
        selection_start: usize,
        selection_end: usize,
        field_text: &str,
    ) -> bool {
        self.cancel_synonyms();
        if !self.on() {
            return false;
        }
        let Some((doc_id, line_id, bytes, stored)) =
            self.synonym_target(selection_start, selection_end, field_text)
        else {
            return false;
        };
        let requests_override = self.host.requests_override();
        let requests = if requests_override.is_none() {
            self.ai.requests()
        } else {
            None
        };
        if requests_override.is_none() && requests.is_none() {
            return false;
        }
        if !self.ready().chat {
            return false;
        }
        let word = stored[bytes.0..bytes.1].to_owned();
        let cap = self.host.daily_cap();
        if cap > 0.0 && self.host.spent_today() >= cap {
            let mut st = self.state.lock().expect("inline state");
            let id = st.next_synonym_id;
            st.next_synonym_id += 1;
            st.synonyms = Some(ActiveSynonyms {
                id,
                doc_id,
                line_id,
                bytes,
                line_text_when_asked: stored,
                word,
                state: "dailyCap".to_owned(),
                words: Vec::new(),
                error: String::new(),
                stream: 0,
            });
            drop(st);
            self.emit_synonyms_changed();
            return true;
        }
        let Some(doc) = self.host.document(doc_id) else {
            return false;
        };
        let Some(line) = doc.line(line_id) else {
            return false;
        };
        let context = self.context_lines();
        let all_lines: Vec<&SharedLine> = doc.lines().collect();
        let row = doc.row(line_id).unwrap_or(all_lines.len());
        let prepared = prepare_synonyms(line, &neighbours_of(&all_lines, row, context), bytes);
        let project = self.host.project_folder(doc_id);
        let syn_id = {
            let mut st = self.state.lock().expect("inline state");
            let id = st.next_synonym_id;
            st.next_synonym_id += 1;
            st.synonyms = Some(ActiveSynonyms {
                id,
                doc_id,
                line_id,
                bytes,
                line_text_when_asked: stored,
                word,
                state: "finding".to_owned(),
                words: Vec::new(),
                error: String::new(),
                stream: 0,
            });
            id
        };

        let weak_state: Weak<Mutex<ControllerState>> = Arc::downgrade(&self.state);
        let ai_clone = self.ai.clone();
        let host_clone = Arc::clone(&self.host);
        let sink: EventSink = Arc::new(move |event| {
            let (finished_text_usage, failed_err) = match event {
                StreamEvent::Finished(f) => (Some((f.text, f.usage)), None),
                StreamEvent::Failed(err) => (None, Some(err)),
                _ => return,
            };
            let Some(st_arc) = weak_state.upgrade() else {
                return;
            };
            let cbs = {
                let mut st = st_arc.lock().expect("inline state");
                let Some(syn) = st.synonyms.as_mut() else {
                    return;
                };
                if syn.id != syn_id {
                    return;
                }
                if let Some((text, usage)) = finished_text_usage {
                    if let Some(providers) = ai_clone.providers() {
                        let guard = providers.lock().expect("providers");
                        let cfg = guard.config();
                        if let Some(model) = cfg.model_for(Role::Chat)
                            && let Some(cost) = cost_of(&usage, price_of(Some(cfg), model).as_ref())
                        {
                            host_clone.spend(cost);
                        }
                    }
                    syn.words = read_synonyms(&text, &syn.word);
                    syn.state = if syn.words.is_empty() {
                        "none".to_owned()
                    } else {
                        "found".to_owned()
                    };
                } else if let Some(err) = failed_err {
                    syn.state = "failed".to_owned();
                    syn.error = if err.detail.is_empty() {
                        error_kind_id(err.kind).to_owned()
                    } else {
                        err.detail
                    };
                }
                syn.stream = 0;
                st.callbacks.on_synonyms_changed.clone()
            };
            for cb in cbs {
                cb();
            }
        });
        let stream = if let Some(over) = requests_override {
            over.complete(Role::Chat, inline_request(&prepared), sink, &project)
        } else {
            requests.expect("requests checked").complete(
                Role::Chat,
                inline_request(&prepared),
                sink,
                &project,
            )
        };
        {
            let mut st = self.state.lock().expect("inline state");
            if let Some(syn) = st.synonyms.as_mut()
                && syn.id == syn_id
                && syn.state == "finding"
            {
                syn.stream = stream;
            }
        }
        self.emit_synonyms_changed();
        true
    }

    pub fn synonyms(&self) -> Option<SynonymsState> {
        let st = self.state.lock().expect("inline state");
        st.synonyms.as_ref().map(|s| SynonymsState {
            state: s.state.clone(),
            word: s.word.clone(),
            words: s.words.clone(),
            error: s.error.clone(),
        })
    }

    pub fn use_synonym(&self, word: &str) -> bool {
        let asked = {
            let mut st = self.state.lock().expect("inline state");
            let Some(syn) = st.synonyms.as_ref() else {
                return false;
            };
            if !syn.words.iter().any(|w| w == word) {
                return false;
            }
            st.synonyms.take()
        };
        let Some(asked) = asked else {
            return false;
        };
        self.emit_synonyms_changed();
        let Some(doc) = self.host.document(asked.doc_id) else {
            return false;
        };
        let Some(line) = doc.line(asked.line_id) else {
            return false;
        };
        if line.text.as_slice() != asked.line_text_when_asked.as_bytes() {
            return false;
        }
        let replaced = format!(
            "{}{word}{}",
            &asked.line_text_when_asked[..asked.bytes.0],
            &asked.line_text_when_asked[asked.bytes.1..]
        );
        let rev = self.host.revision(asked.doc_id);
        let review_turn = format!("Synonym · {} → {word}", asked.word);
        self.host.apply_edits(
            asked.doc_id,
            rev,
            "Synonym",
            &review_turn,
            &[InlineLineEdit {
                line_id: asked.line_id,
                text: Some(replaced),
                translation: None,
                unconfirmed: None,
            }],
        )
    }

    pub fn cancel_synonyms(&self) {
        let stream = {
            let mut st = self.state.lock().expect("inline state");
            let Some(asked) = st.synonyms.take() else {
                return;
            };
            asked.stream
        };
        if stream != 0 {
            if let Some(over) = self.host.requests_override() {
                over.cancel(stream);
            } else if let Some(requests) = self.ai.requests() {
                requests.cancel(stream);
            }
        }
        self.emit_synonyms_changed();
    }

    fn synonym_target(
        &self,
        selection_start: usize,
        selection_end: usize,
        field_text: &str,
    ) -> Option<(u64, LineId, (usize, usize), String)> {
        let doc_id = self.host.editing_target()?;
        let (active, _) = self.host.selection(doc_id);
        let line_id = active?;
        let doc = self.host.document(doc_id)?;
        let line = doc.line(line_id)?;
        let stored = utf8(&line.text);
        if stored != field_text {
            return None;
        }
        let bytes = word_to_replace(field_text, selection_start, selection_end)?;
        Some((doc_id, line_id, bytes, stored))
    }

    fn context_lines(&self) -> usize {
        match self
            .settings
            .lock()
            .expect("settings")
            .value(setting_ids::AI_INLINE_CONTEXT_LINES)
        {
            SettingValue::Int(n) => usize::try_from(n).unwrap_or(0),
            _ => 0,
        }
    }

    fn update_max_cps(&self) {
        let cps = read_max_cps(&self.settings);
        let cbs = {
            let mut st = self.state.lock().expect("inline state");
            if st.max_cps == cps {
                return;
            }
            st.max_cps = cps;
            st.callbacks.on_max_cps_changed.clone()
        };
        for cb in cbs {
            cb(cps);
        }
    }

    fn ask_of(&self, ask_in: &InlineAsk) -> Option<(Ask, String, Role)> {
        let action = action_from_id(&ask_in.action)?;
        let mut ask = Ask {
            action,
            max_cps: self.max_cps(),
            ..Ask::default()
        };
        let (role, label) = match action {
            Action::Rewrite => {
                ask.instruction = ask_in.instruction.trim().to_owned();
                if ask.instruction.is_empty() {
                    return None;
                }
                (Role::Chat, "Rewrite".to_owned())
            }
            Action::Shorten => (Role::Chat, "Shorten".to_owned()),
            Action::Spelling => (Role::Reviewer, "Fix spelling".to_owned()),
            Action::Translate => {
                let lang = ask_in.language.trim();
                ask.language = if lang.is_empty() {
                    self.translate_to()
                } else {
                    lang.to_owned()
                };
                (Role::Translator, "Translate".to_owned())
            }
            Action::Custom => {
                let all = self.actions();
                let idx = ask_in.custom?;
                let custom = all.get(idx)?;
                let typed = ask_in.instruction.trim();
                ask.instruction = if typed.is_empty() {
                    custom.instruction.trim().to_owned()
                } else {
                    typed.to_owned()
                };
                if ask.instruction.is_empty() {
                    return None;
                }
                (custom.parsed_role(), custom.name.clone())
            }
        };
        Some((ask, label, role))
    }

    fn pick(&self, ask: &Ask, editor: bool) -> Option<Picked> {
        let doc_id = self.host.editing_target()?;
        let (active, selected) = self.host.selection(doc_id);
        let lines = if editor || selected.is_empty() {
            active.into_iter().collect()
        } else {
            selected
        };
        self.pick_lines(ask, doc_id, lines)
    }

    fn pick_lines(&self, ask: &Ask, doc_id: u64, mut lines: Vec<LineId>) -> Option<Picked> {
        let doc = self.host.document(doc_id)?;
        lines.sort_by_key(|id| doc.row(*id).unwrap_or(usize::MAX));
        let all_chars_for_cps = self
            .settings
            .lock()
            .expect("settings")
            .boolean(setting_ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS);
        let measure_opts = MeasureOptions {
            all_chars_for_cps,
            ..MeasureOptions::default()
        };
        let mut out = Picked {
            document: doc_id,
            send: Vec::new(),
            skipped: 0,
        };
        for id in lines {
            let Some(line) = doc.line(id) else {
                continue;
            };
            if skip_of(line) != Skip::None {
                out.skipped += 1;
                continue;
            }
            if ask.action == Action::Shorten {
                let text = utf8(&line.text);
                let m = measure_line(&text, doc.parts().format, measure_opts);
                let cps = legacy_cps(
                    m.chars,
                    line.start.value.microseconds() / 1000,
                    line.end.value.microseconds() / 1000,
                );
                if cps <= ask.max_cps {
                    continue;
                }
            }
            out.send.push(id);
        }
        Some(out)
    }

    fn resolve_span(
        &self,
        picked: &Picked,
        span_start: Option<usize>,
        span_end: Option<usize>,
        field_text: Option<&str>,
    ) -> Option<(usize, usize)> {
        let (s, e, ft) = (span_start?, span_end?, field_text?);
        if picked.send.len() != 1
            || s >= e
            || e > ft.len()
            || !ft.is_char_boundary(s)
            || !ft.is_char_boundary(e)
        {
            return None;
        }
        let doc = self.host.document(picked.document)?;
        let line = doc.line(picked.send[0])?;
        if line.text.as_slice() != ft.as_bytes() {
            return None;
        }
        Some((s, e))
    }

    fn model_and_price(&self, role: Role) -> (Option<ModelRef>, Option<crate::providers::Price>) {
        let Some(providers) = self.ai.providers() else {
            return (None, None);
        };
        let guard = providers.lock().expect("providers");
        let cfg = guard.config();
        let Some(model) = cfg.model_for(role).cloned() else {
            return (None, None);
        };
        let price = price_of(Some(cfg), &model);
        (Some(model), price)
    }

    #[allow(clippy::too_many_arguments)]
    fn launch(
        &self,
        ask_in: &InlineAsk,
        ask: Ask,
        label: String,
        role: Role,
        picked: Picked,
        mut span: Option<(usize, usize)>,
        waiting: Option<WaitingResults>,
    ) -> bool {
        let Some(doc) = self.host.document(picked.document) else {
            return false;
        };
        let translating = ask.action == Action::Translate;
        let translation_mode = match &waiting {
            Some(waiting) => waiting.translation_mode,
            None => translating && self.host.translation_mode(picked.document),
        };
        if translation_mode {
            span = None;
        }
        let context = self.context_lines();
        let all_lines: Vec<&SharedLine> = if context > 0 {
            doc.lines().collect()
        } else {
            Vec::new()
        };
        let revision = self.host.revision(picked.document);
        let mode = if waiting.is_some() {
            "manual".to_owned()
        } else {
            self.mode()
        };
        let (mut run_lines, project_files) =
            waiting.map_or_else(Default::default, |w| (w.lines, w.project_files));

        let mut inline_jobs = Vec::new();
        let mut translation_jobs = Vec::new();
        let mut key = run_lines.iter().map(|line| line.key).max().unwrap_or(0) + 1;
        for id in &picked.send {
            let Some(line) = doc.line(*id) else {
                continue;
            };
            let line_text = utf8(&line.text);
            let line_translation = utf8(line.translation());
            run_lines.push(RunLine {
                key,
                id: *id,
                before: line_text.clone(),
                after: String::new(),
                state: LineState::Waiting,
                error: String::new(),
                previous: if translation_mode {
                    line_translation
                } else {
                    line_text
                },
                needs_review: false,
                issues: Vec::new(),
            });
            let row = doc.row(*id).unwrap_or(all_lines.len());
            let prepared = prepare(&ask, line, &neighbours_of(&all_lines, row, context), span);
            if translating {
                translation_jobs.push(TranslationJob {
                    key,
                    prepared,
                    start_ms: line.start.value.microseconds() / 1000,
                    end_ms: line.end.value.microseconds() / 1000,
                    actor: utf8(&line.actor),
                    style: utf8(&line.style),
                });
            } else {
                inline_jobs.push(InlineJob { key, prepared });
            }
            key += 1;
        }
        run_lines.sort_by_key(|line| doc.row(line.id).unwrap_or(usize::MAX));
        let index_by_key = run_lines
            .iter()
            .enumerate()
            .map(|(index, line)| (line.key, index))
            .collect();

        if ask.action == Action::Rewrite {
            let typed = ask.instruction.clone();
            let mut settings = self.settings.lock().expect("settings");
            let mut recent = settings.list(setting_ids::AI_INLINE_RECENT_INSTRUCTIONS);
            recent.retain(|r| r != &typed);
            recent.insert(0, typed);
            recent.truncate(RECENT_KEPT);
            let _ = settings.set(
                setting_ids::AI_INLINE_RECENT_INSTRUCTIONS,
                SettingValue::List(recent),
            );
        }

        let mut last_ask = ask_in.clone();
        if ask.action == Action::Translate {
            last_ask.language = ask.language.clone();
        }
        last_ask.label = label.clone();

        let project_models = if translating {
            self.host.project_models(picked.document)
        } else {
            ProjectTranslationModels::default()
        };

        let wiring = self.build_inline_wiring(picked.document);
        let engine = if let Some(port) = self.host.requests_override() {
            let (translator, reviewer) = if translating {
                self.resolve_translation_models(&project_models)
            } else {
                (None, None)
            };
            let source_language = self.host.source_language(picked.document).trim().to_owned();
            let weak_state_prog = Arc::downgrade(&self.state);
            let weak_state_files = Arc::downgrade(&self.state);
            ActiveEngine::Scripted(Arc::new(ScriptedEngine {
                port,
                role,
                inline_jobs,
                translation_jobs,
                translating,
                target_language: ask.language.clone(),
                source_language,
                translator,
                reviewer,
                project: wiring.project.clone(),
                line_done: wiring.line_done,
                lines_done: wiring.lines_done,
                progressed: Some(Arc::new(move |done, _total| {
                    let Some(st_arc) = weak_state_prog.upgrade() else {
                        return;
                    };
                    let cbs = {
                        let mut st = st_arc.lock().expect("inline state");
                        let Some(run) = st.run.as_mut() else {
                            return;
                        };
                        run.pipeline_done = done;
                        st.callbacks.on_run_changed.clone()
                    };
                    for cb in cbs {
                        cb();
                    }
                })),
                project_changed: Some(Arc::new(move |files| {
                    let Some(st_arc) = weak_state_files.upgrade() else {
                        return;
                    };
                    let mut st = st_arc.lock().expect("inline state");
                    if let Some(run) = st.run.as_mut() {
                        replace_by_name(&mut run.project_files, files);
                    }
                })),
                finished: wiring.finished,
                state: Mutex::new(ScriptedState {
                    running: false,
                    stopping: false,
                    dropped: HashSet::new(),
                    streams: Vec::new(),
                    cost: 0.0,
                    cost_known: true,
                }),
            }))
        } else if translating {
            let (translator, reviewer) = self.resolve_translation_models(&project_models);
            let source_language = self.host.source_language(picked.document).trim().to_owned();
            let weak_state_prog = Arc::downgrade(&self.state);
            let weak_state_files = Arc::downgrade(&self.state);
            let tw = TranslationWiring {
                lines: wiring,
                document: Some(picked.document),
                before: if translation_mode {
                    translations_before(&doc, picked.send.first().copied())
                } else {
                    Vec::new()
                },
                translator,
                reviewer,
                target_language: ask.language.clone(),
                source_language,
                progressed: Some(Arc::new(move |done, _total| {
                    let Some(st_arc) = weak_state_prog.upgrade() else {
                        return;
                    };
                    let cbs = {
                        let mut st = st_arc.lock().expect("inline state");
                        let Some(run) = st.run.as_mut() else {
                            return;
                        };
                        run.pipeline_done = done;
                        st.callbacks.on_run_changed.clone()
                    };
                    for cb in cbs {
                        cb();
                    }
                })),
                project_changed: Some(Arc::new(move |files| {
                    let Some(st_arc) = weak_state_files.upgrade() else {
                        return;
                    };
                    let mut st = st_arc.lock().expect("inline state");
                    if let Some(run) = st.run.as_mut() {
                        replace_by_name(&mut run.project_files, files);
                    }
                })),
            };
            ActiveEngine::Translation(Arc::new(TranslationRun::new(translation_jobs, tw)))
        } else {
            ActiveEngine::Inline(Arc::new(InlineRun::new(role, inline_jobs, wiring)))
        };

        let run = ActiveRun {
            document: picked.document,
            ask: last_ask.clone(),
            parsed: ask,
            span,
            role,
            label,
            mode,
            lines: run_lines,
            index_by_key,
            last_revision: revision,
            skipped: picked.skipped,
            engine: Some(engine.clone_handle()),
            translation_mode,
            project_files,
            pipeline_done: 0,
            models_wait_for_trust: project_models.waiting_for_trust,
            end: String::new(),
            cost: 0.0,
            cost_known: true,
            dismissed: false,
        };

        {
            let mut st = self.state.lock().expect("inline state");
            st.last_ask = Some(last_ask);
            st.run = Some(run);
        }

        engine.start();
        self.emit_changed();
        self.emit_run_changed();
        true
    }

    fn resolve_translation_models(
        &self,
        project: &ProjectTranslationModels,
    ) -> (Option<ModelRef>, Option<ModelRef>) {
        let Some(providers) = self.ai.providers() else {
            return (None, None);
        };
        let guard = providers.lock().expect("providers");
        let cfg = guard.config();
        let chosen = |named: &str, role: Role| -> Option<ModelRef> {
            let trimmed = named.trim();
            if let Some(slash) = trimmed.find('/')
                && slash > 0
                && slash + 1 < trimmed.len()
            {
                let pid = &trimmed[..slash];
                let mid = &trimmed[slash + 1..];
                if cfg.provider(pid).is_some() {
                    return Some(ModelRef::new(pid, mid));
                }
            }
            cfg.model_for(role).cloned()
        };
        let translator = chosen(&project.translator, Role::Translator);
        let reviewer = chosen(&project.reviewer, Role::Reviewer);
        match translator {
            Some(t) => {
                let r = reviewer.unwrap_or_else(|| t.clone());
                (Some(t), Some(r))
            }
            None => (None, None),
        }
    }

    fn build_inline_wiring(
        &self,
        doc_id: u64,
    ) -> InlineWiring<crate::features::DynConfigStore, crate::features::SharedKeyStore> {
        let ai_cfg = self.ai.clone();
        let host_spend = Arc::clone(&self.host);
        let host_cap = Arc::clone(&self.host);
        let weak_one = Arc::downgrade(&self.state);
        let host_one = Arc::clone(&self.host);
        let weak_batch = Arc::downgrade(&self.state);
        let host_batch = Arc::clone(&self.host);
        let weak_done = Arc::downgrade(&self.state);
        let host_done = Arc::clone(&self.host);

        InlineWiring {
            requests: self.ai.requests(),
            config: Some(Arc::new(move || {
                ai_cfg
                    .providers()
                    .map(|p| p.lock().expect("providers").config().clone())
            })),
            spend: Some(Arc::new(move |dollars| host_spend.spend(dollars))),
            over_daily_cap: Some(Arc::new(move || {
                let cap = host_cap.daily_cap();
                cap > 0.0 && host_cap.spent_today() >= cap
            })),
            line_done: Some(Arc::new(move |result| {
                let Some(st_arc) = weak_one.upgrade() else {
                    return;
                };
                let (edited, cbs) = {
                    let mut st = st_arc.lock().expect("inline state");
                    let Some(run) = st.run.as_mut() else {
                        return;
                    };
                    let edited = sync_revision_in_run(run, host_one.as_ref());
                    let doc = host_one.document(run.document);
                    apply_result_in_run(run, result, doc.as_ref());
                    (edited, st.callbacks.on_run_changed.clone())
                };
                edited.drop_from_engine();
                for cb in cbs {
                    cb();
                }
            })),
            lines_done: Some(Arc::new(move |results| {
                let Some(st_arc) = weak_batch.upgrade() else {
                    return;
                };
                let (edited, cbs) = {
                    let mut st = st_arc.lock().expect("inline state");
                    let Some(run) = st.run.as_mut() else {
                        return;
                    };
                    let edited = sync_revision_in_run(run, host_batch.as_ref());
                    let doc = host_batch.document(run.document);
                    for result in results {
                        apply_result_in_run(run, result, doc.as_ref());
                    }
                    (edited, st.callbacks.on_run_changed.clone())
                };
                edited.drop_from_engine();
                for cb in cbs {
                    cb();
                }
            })),
            finished: Some(Arc::new(move |end| {
                let Some(st_arc) = weak_done.upgrade() else {
                    return;
                };
                let end_str = match end {
                    InlineEnd::Done => "done",
                    InlineEnd::Stopped => "stopped",
                    InlineEnd::DailyCap => "dailyCap",
                    InlineEnd::NoModel => "noModel",
                };
                let auto_keys = {
                    let mut st = st_arc.lock().expect("inline state");
                    let Some(run) = st.run.as_mut() else {
                        return;
                    };
                    run.end = end_str.to_owned();
                    for line in &mut run.lines {
                        if line.state == LineState::Waiting {
                            line.state = LineState::Dropped;
                        }
                    }
                    if let Some(eng) = &run.engine {
                        run.cost = eng.cost();
                        run.cost_known = eng.cost_known();
                    }
                    if run.mode != "manual" {
                        Some(
                            run.lines
                                .iter()
                                .filter(|l| l.state == LineState::Changed)
                                .map(|l| l.key)
                                .collect::<Vec<_>>(),
                        )
                    } else {
                        None
                    }
                };
                if let Some(keys) = auto_keys {
                    let _ = write_keys_in_state(&st_arc, host_done.as_ref(), &keys);
                }
                let (run_cbs, fin_cbs) = {
                    let mut st = st_arc.lock().expect("inline state");
                    if let Some(run) = st.run.as_mut()
                        && let Some(eng) = &run.engine
                        && !eng.running()
                    {
                        run.cost = eng.cost();
                        run.cost_known = eng.cost_known();
                        run.engine = None;
                    }
                    (
                        st.callbacks.on_run_changed.clone(),
                        st.callbacks.on_finished.clone(),
                    )
                };
                for cb in run_cbs {
                    cb();
                }
                for cb in fin_cbs {
                    cb(end_str);
                }
            })),
            parallel: PARALLEL_LIMIT,
            project: self.host.project_folder(doc_id),
        }
    }

    fn write_keys(&self, keys: &[u64]) -> bool {
        write_keys_in_state(&self.state, self.host.as_ref(), keys)
    }

    fn emit_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("inline state")
            .callbacks
            .on_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_run_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("inline state")
            .callbacks
            .on_run_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_synonyms_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("inline state")
            .callbacks
            .on_synonyms_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }
}

/// The last translated Lines before `first`, oldest first.
fn translations_before(doc: &SubtitleDocument, first: Option<LineId>) -> Vec<String> {
    let Some(row) = first.and_then(|first| doc.row(first)) else {
        return Vec::new();
    };
    let translated: Vec<String> = doc
        .lines()
        .take(row)
        .filter(|line| !line.comment && !line.translation().is_empty())
        .map(|line| stripped(&utf8(line.translation())))
        .collect();
    translated[translated.len().saturating_sub(BEFORE_KEPT)..].to_vec()
}

fn read_max_cps(settings: &Arc<Mutex<AiSettingsStore>>) -> i32 {
    match settings
        .lock()
        .expect("settings")
        .value(setting_ids::GRID_CPS_WARNING)
    {
        SettingValue::Int(n) if n > 0 => i32::try_from(n).unwrap_or(15),
        _ => 15,
    }
}

#[must_use = "drop the Lines from the engine once the controller's lock is released"]
#[derive(Default)]
struct EditedWhileWaiting {
    engine: Option<ActiveEngine>,
    keys: Vec<u64>,
}

impl EditedWhileWaiting {
    fn drop_from_engine(self) {
        if let Some(engine) = self.engine {
            for key in self.keys {
                engine.drop_line(key);
            }
        }
    }
}

fn sync_revision_in_run(run: &mut ActiveRun, host: &dyn InlineDocumentHost) -> EditedWhileWaiting {
    let rev = host.revision(run.document);
    if rev == run.last_revision {
        return EditedWhileWaiting::default();
    }
    run.last_revision = rev;
    let doc = host.document(run.document);
    let mut keys = Vec::new();
    for line in &mut run.lines {
        if line.state != LineState::Waiting && line.state != LineState::Changed {
            continue;
        }
        let now = doc.as_ref().and_then(|d| d.line(line.id));
        if now.is_some_and(|n| n.text.as_slice() == line.before.as_bytes()) {
            continue;
        }
        if line.state == LineState::Waiting {
            keys.push(line.key);
        }
        line.state = LineState::Edited;
    }
    EditedWhileWaiting {
        engine: run.engine.as_ref().map(ActiveEngine::clone_handle),
        keys,
    }
}

fn replace_by_name(kept: &mut Vec<TranslationProjectFile>, newer: Vec<TranslationProjectFile>) {
    kept.retain(|old| newer.iter().all(|file| file.name != old.name));
    kept.extend(newer);
}

fn apply_result_in_run(run: &mut ActiveRun, result: &InlineResult, doc: Option<&SubtitleDocument>) {
    let Some(&idx) = run.index_by_key.get(&result.key) else {
        return;
    };
    let target = &mut run.lines[idx];
    if let Some(err) = &result.error {
        target.state = LineState::Failed;
        target.error = if err.detail.is_empty() {
            error_kind_id(err.kind).to_owned()
        } else {
            err.detail.clone()
        };
        return;
    }
    target.needs_review = result.needs_review;
    target.issues = result.issues.clone();
    match result.answer.outcome {
        Outcome::Changed => {
            target.state = LineState::Changed;
            target.after = result.answer.text.clone();
        }
        Outcome::Same => target.state = LineState::Same,
        Outcome::DroppedTag => target.state = LineState::DroppedTag,
        Outcome::Empty => target.state = LineState::Empty,
    }
    if target.state == LineState::Changed {
        let now = doc.and_then(|d| d.line(target.id));
        if now.is_none_or(|n| n.text.as_slice() != target.before.as_bytes()) {
            target.state = LineState::Edited;
        }
    }
}

fn write_keys_in_state(
    state: &Arc<Mutex<ControllerState>>,
    host: &dyn InlineDocumentHost,
    keys: &[u64],
) -> bool {
    let wanted: HashSet<u64> = keys.iter().copied().collect();
    let prepared = {
        let mut st = state.lock().expect("inline state");
        let Some(run) = st.run.as_mut() else {
            return false;
        };
        let Some(doc) = host.document(run.document) else {
            return false;
        };
        let mut edits = Vec::new();
        let mut written_indices = Vec::new();
        for (idx, line) in run.lines.iter_mut().enumerate() {
            if line.state != LineState::Changed || !wanted.contains(&line.key) {
                continue;
            }
            let now = doc.line(line.id);
            if now.is_none_or(|n| n.text.as_slice() != line.before.as_bytes()) {
                line.state = LineState::Edited;
                continue;
            }
            let edit = if run.translation_mode {
                InlineLineEdit {
                    line_id: line.id,
                    text: None,
                    translation: Some(line.after.clone()),
                    unconfirmed: if line.needs_review { Some(true) } else { None },
                }
            } else {
                InlineLineEdit {
                    line_id: line.id,
                    text: Some(line.after.clone()),
                    translation: None,
                    unconfirmed: None,
                }
            };
            edits.push(edit);
            line.state = LineState::Written;
            written_indices.push(idx);
        }
        if edits.is_empty() {
            return false;
        }
        let noun = if edits.len() == 1 { "line" } else { "lines" };
        let history_name = format!("{} ({} {noun})", run.label, edits.len());
        let mut review_turn = run.label.clone();
        if !run.parsed.instruction.is_empty() && run.parsed.action != Action::Custom {
            review_turn.push_str(" · ");
            review_turn.push_str(&run.parsed.instruction);
        } else if run.parsed.action == Action::Translate {
            review_turn.push_str(" · ");
            review_turn.push_str(&run.parsed.language);
        }
        let doc_id = run.document;
        let rev = host.revision(doc_id);
        let project_files = std::mem::take(&mut run.project_files);
        (
            doc_id,
            rev,
            history_name,
            review_turn,
            edits,
            written_indices,
            project_files,
        )
    };

    let (doc_id, rev, history_name, review_turn, edits, written_indices, project_files) = prepared;
    let ok = host.apply_edits(doc_id, rev, &history_name, &review_turn, &edits);
    {
        let mut st = state.lock().expect("inline state");
        if let Some(run) = st.run.as_mut() {
            if !ok {
                for idx in written_indices {
                    if let Some(line) = run.lines.get_mut(idx) {
                        line.state = LineState::NotWritten;
                    }
                }
            }
            run.last_revision = host.revision(doc_id);
        }
    }
    if ok {
        for file in project_files {
            host.write_project_file(doc_id, &file.name, &file.data);
        }
    }
    ok
}

pub fn config_snapshot_from(cfg: Option<&Config>) -> Option<Config> {
    cfg.cloned()
}

pub fn make_inline_ask(action: impl Into<String>) -> InlineAsk {
    InlineAsk {
        action: action.into(),
        ..InlineAsk::default()
    }
}

pub fn make_rewrite_ask(instruction: impl Into<String>) -> InlineAsk {
    InlineAsk {
        action: "rewrite".to_owned(),
        instruction: instruction.into(),
        ..InlineAsk::default()
    }
}

pub fn make_translate_ask(language: impl Into<String>) -> InlineAsk {
    InlineAsk {
        action: "translate".to_owned(),
        language: language.into(),
        ..InlineAsk::default()
    }
}

pub fn make_custom_ask(index: usize, instruction: impl Into<String>) -> InlineAsk {
    InlineAsk {
        action: "custom".to_owned(),
        instruction: instruction.into(),
        custom: Some(index),
        ..InlineAsk::default()
    }
}

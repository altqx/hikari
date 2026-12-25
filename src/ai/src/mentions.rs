use std::fs;
use std::path::Path;

use hikari_thread_store::QueuedAttachment;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_DROPPED_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SERIALIZED_CHARS: usize = 32_000;
const SYSTEM_TOOLS_BASELINE_TOKENS: u64 = 4_000;
const BUDGET_WARNING_RATIO: f32 = 0.70;
const BUDGET_CRITICAL_RATIO: f32 = 0.90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MentionKind {
    Lines,
    Selection,
    Style,
    Hss,
    Frame,
    Video,
    Audio,
    Glossary,
    Skill,
    Thread,
    Tab,
    Image,
}

impl MentionKind {
    pub const DOMAIN_KINDS: [Self; 11] = [
        Self::Lines,
        Self::Selection,
        Self::Style,
        Self::Hss,
        Self::Frame,
        Self::Video,
        Self::Audio,
        Self::Glossary,
        Self::Skill,
        Self::Thread,
        Self::Tab,
    ];

    pub fn token(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Selection => "selection",
            Self::Style => "style",
            Self::Hss => "hss",
            Self::Frame => "frame",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Glossary => "glossary",
            Self::Skill => "skill",
            Self::Thread => "thread",
            Self::Tab => "tab",
            Self::Image => "image",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        match token
            .trim()
            .trim_start_matches('@')
            .to_ascii_lowercase()
            .as_str()
        {
            "lines" | "line" => Some(Self::Lines),
            "selection" | "sel" => Some(Self::Selection),
            "style" | "styles" => Some(Self::Style),
            "hss" | "node" | "node-effect" => Some(Self::Hss),
            "frame" => Some(Self::Frame),
            "video" | "clip" => Some(Self::Video),
            "audio" => Some(Self::Audio),
            "glossary" | "bible" => Some(Self::Glossary),
            "skill" => Some(Self::Skill),
            "thread" => Some(Self::Thread),
            "tab" | "file" => Some(Self::Tab),
            "image" => Some(Self::Image),
            _ => None,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Lines => "line-history",
            Self::Selection => "go-to-selection",
            Self::Style => "fonts-from-subtitles",
            Self::Hss => "node-editor",
            Self::Frame => "frame-snapshot",
            Self::Video => "file-video",
            Self::Audio => "file-audio",
            Self::Glossary => "dictionary",
            Self::Skill => "builtin-script",
            Self::Thread => "history",
            Self::Tab => "file-subtitles",
            Self::Image => "frame-copy",
        }
    }

    pub fn default_estimated_tokens(self) -> u64 {
        match self {
            Self::Lines => 480,
            Self::Selection => 220,
            Self::Style => 120,
            Self::Hss => 340,
            Self::Frame => 360,
            Self::Video => 1_800,
            Self::Audio => 320,
            Self::Glossary => 600,
            Self::Skill => 450,
            Self::Thread => 900,
            Self::Tab => 640,
            Self::Image => 360,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionTrigger {
    pub start_byte: usize,
    pub end_byte: usize,
    pub raw_query: String,
    pub kind_prefix: String,
    pub argument: String,
}

/// Finds an active `@mention` token immediately preceding `cursor_byte` (or end of `text`).
pub fn parse_mention_trigger(text: &str, cursor_byte: usize) -> Option<MentionTrigger> {
    let end = cursor_byte.min(text.len());
    let mut end = end;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let slice = &text[..end];
    let at_pos = slice.rfind('@')?;
    if at_pos > 0 {
        let prev = slice[..at_pos].chars().next_back()?;
        if !prev.is_whitespace() && !matches!(prev, '(' | '[' | '{' | ',' | ';') {
            return None;
        }
    }
    let query = &slice[at_pos + 1..];
    if query.contains('\n') || query.contains('\r') {
        return None;
    }
    if query.chars().filter(|&c| c.is_whitespace()).count() > 1 {
        return None;
    }
    let (kind_prefix, argument) = match query.split_once(char::is_whitespace) {
        Some((k, arg)) => (k.to_owned(), arg.trim().to_owned()),
        None => (query.to_owned(), String::new()),
    };
    Some(MentionTrigger {
        start_byte: at_pos,
        end_byte: end,
        raw_query: query.to_owned(),
        kind_prefix,
        argument,
    })
}

pub fn strip_mention_trigger(text: &str, trigger: &MentionTrigger) -> String {
    let start = trigger.start_byte.min(text.len());
    let end = trigger.end_byte.min(text.len());
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MentionTabEntry {
    pub document_id: u64,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MentionThreadEntry {
    pub id: String,
    pub title: String,
    pub preview: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MentionCatalog {
    pub active_document_id: Option<u64>,
    pub active_document_title: String,
    pub selection_line_count: usize,
    pub playhead_timecode: String,
    pub tabs: Vec<MentionTabEntry>,
    pub styles: Vec<String>,
    pub hss_blocks: Vec<String>,
    pub skills: Vec<String>,
    pub threads: Vec<MentionThreadEntry>,
    pub has_glossary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionCandidate {
    pub id: String,
    pub kind: MentionKind,
    pub token: String,
    pub argument: String,
    pub detail: String,
    pub estimated_tokens: u64,
    pub document_id: Option<u64>,
    pub thread_id: Option<String>,
}

fn fuzzy_contains(needle: &str, haystack: &str) -> bool {
    let query: Vec<char> = needle
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return true;
    }
    let mut qi = 0;
    for ch in haystack.chars().flat_map(char::to_lowercase) {
        if ch == query[qi] {
            qi += 1;
            if qi == query.len() {
                return true;
            }
        }
    }
    false
}

/// Builds filtered, ordered autocomplete candidates for the current `@` mention query.
pub fn mention_suggestions(
    trigger: &MentionTrigger,
    catalog: &MentionCatalog,
) -> Vec<MentionCandidate> {
    let prefix = trigger.kind_prefix.trim().to_ascii_lowercase();
    let arg = trigger.argument.trim();
    let exact_kind = MentionKind::from_token(&prefix);
    let mut out = Vec::new();

    let push_kind = |out: &mut Vec<MentionCandidate>, kind: MentionKind| {
        let token = format!("@{}", kind.token());
        match kind {
            MentionKind::Tab => {
                for tab in &catalog.tabs {
                    if !arg.is_empty() && !fuzzy_contains(arg, &tab.title) {
                        continue;
                    }
                    out.push(MentionCandidate {
                        id: format!("tab:{}", tab.document_id),
                        kind: MentionKind::Tab,
                        token: format!("@tab {}", tab.title),
                        argument: tab.title.clone(),
                        detail: tab.title.clone(),
                        estimated_tokens: kind.default_estimated_tokens(),
                        document_id: Some(tab.document_id),
                        thread_id: None,
                    });
                }
                if catalog.tabs.is_empty() && arg.is_empty() && exact_kind.is_none() {
                    out.push(MentionCandidate {
                        id: "kind:tab".to_owned(),
                        kind: MentionKind::Tab,
                        token,
                        argument: String::new(),
                        detail: catalog.active_document_title.clone(),
                        estimated_tokens: kind.default_estimated_tokens(),
                        document_id: catalog.active_document_id,
                        thread_id: None,
                    });
                }
            }
            MentionKind::Style
                if !catalog.styles.is_empty()
                    && (exact_kind == Some(MentionKind::Style) || !arg.is_empty()) =>
            {
                for style in &catalog.styles {
                    if !arg.is_empty() && !fuzzy_contains(arg, style) {
                        continue;
                    }
                    out.push(MentionCandidate {
                        id: format!("style:{style}"),
                        kind: MentionKind::Style,
                        token: format!("@style {style}"),
                        argument: style.clone(),
                        detail: style.clone(),
                        estimated_tokens: kind.default_estimated_tokens(),
                        document_id: catalog.active_document_id,
                        thread_id: None,
                    });
                }
            }
            MentionKind::Skill
                if !catalog.skills.is_empty()
                    && (exact_kind == Some(MentionKind::Skill) || !arg.is_empty()) =>
            {
                for skill in &catalog.skills {
                    if !arg.is_empty() && !fuzzy_contains(arg, skill) {
                        continue;
                    }
                    out.push(MentionCandidate {
                        id: format!("skill:{skill}"),
                        kind: MentionKind::Skill,
                        token: format!("@skill {skill}"),
                        argument: skill.clone(),
                        detail: skill.clone(),
                        estimated_tokens: kind.default_estimated_tokens(),
                        document_id: None,
                        thread_id: None,
                    });
                }
            }
            MentionKind::Thread
                if !catalog.threads.is_empty()
                    && (exact_kind == Some(MentionKind::Thread) || !arg.is_empty()) =>
            {
                for thread in catalog.threads.iter().take(8) {
                    if !arg.is_empty()
                        && !fuzzy_contains(arg, &thread.title)
                        && !fuzzy_contains(arg, &thread.preview)
                    {
                        continue;
                    }
                    out.push(MentionCandidate {
                        id: format!("thread:{}", thread.id),
                        kind: MentionKind::Thread,
                        token: format!("@thread {}", thread.title),
                        argument: thread.title.clone(),
                        detail: thread.title.clone(),
                        estimated_tokens: kind.default_estimated_tokens(),
                        document_id: None,
                        thread_id: Some(thread.id.clone()),
                    });
                }
            }
            MentionKind::Hss
                if !catalog.hss_blocks.is_empty()
                    && (exact_kind == Some(MentionKind::Hss) || !arg.is_empty()) =>
            {
                for block in &catalog.hss_blocks {
                    if !arg.is_empty() && !fuzzy_contains(arg, block) {
                        continue;
                    }
                    out.push(MentionCandidate {
                        id: format!("hss:{block}"),
                        kind: MentionKind::Hss,
                        token: format!("@hss {block}"),
                        argument: block.clone(),
                        detail: block.clone(),
                        estimated_tokens: kind.default_estimated_tokens(),
                        document_id: catalog.active_document_id,
                        thread_id: None,
                    });
                }
            }
            _ => {
                let detail = match kind {
                    MentionKind::Frame if !arg.is_empty() => arg.to_owned(),
                    MentionKind::Frame => catalog.playhead_timecode.clone(),
                    MentionKind::Selection if catalog.selection_line_count > 0 => {
                        catalog.selection_line_count.to_string()
                    }
                    _ => arg.to_owned(),
                };
                let candidate_token = if arg.is_empty() {
                    token
                } else {
                    format!("@{} {arg}", kind.token())
                };
                out.push(MentionCandidate {
                    id: format!("kind:{}:{arg}", kind.token()),
                    kind,
                    token: candidate_token,
                    argument: arg.to_owned(),
                    detail,
                    estimated_tokens: kind.default_estimated_tokens(),
                    document_id: catalog.active_document_id,
                    thread_id: None,
                });
            }
        }
    };

    if let Some(kind) = exact_kind {
        push_kind(&mut out, kind);
    } else {
        for kind in MentionKind::DOMAIN_KINDS {
            if prefix.is_empty() || fuzzy_contains(&prefix, kind.token()) {
                push_kind(&mut out, kind);
            }
        }
        if !prefix.is_empty() {
            for tab in &catalog.tabs {
                if fuzzy_contains(&prefix, &tab.title)
                    && !out.iter().any(|c| {
                        c.document_id == Some(tab.document_id) && c.kind == MentionKind::Tab
                    })
                {
                    out.push(MentionCandidate {
                        id: format!("tab:{}", tab.document_id),
                        kind: MentionKind::Tab,
                        token: format!("@tab {}", tab.title),
                        argument: tab.title.clone(),
                        detail: tab.title.clone(),
                        estimated_tokens: MentionKind::Tab.default_estimated_tokens(),
                        document_id: Some(tab.document_id),
                        thread_id: None,
                    });
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ContextPayload {
    Lines {
        document_id: Option<u64>,
        range: String,
        line_ids: Vec<i64>,
        serialized: String,
    },
    Selection {
        document_id: Option<u64>,
        line_ids: Vec<i64>,
        serialized: String,
    },
    Style {
        document_id: Option<u64>,
        style_name: String,
        serialized: String,
    },
    Hss {
        path: Option<String>,
        name: String,
        serialized: String,
    },
    Frame {
        time_ms: Option<i64>,
        timecode: String,
        with_subs: bool,
        width: u32,
        height: u32,
        media_type: Option<String>,
        base64: Option<String>,
    },
    VideoClip {
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        range: String,
        path: Option<String>,
        keyframe_fallback: bool,
    },
    AudioSlice {
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        range: String,
        path: Option<String>,
    },
    Glossary {
        project: String,
        locked_terms: usize,
        serialized: String,
    },
    Skill {
        name: String,
        path: Option<String>,
        body: String,
    },
    ThreadRef {
        thread_id: String,
        title: String,
        summary: String,
    },
    Tab {
        document_id: u64,
        title: String,
    },
    Image {
        name: String,
        media_type: String,
        width: u32,
        height: u32,
        base64: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextAttachment {
    pub id: u64,
    pub kind: MentionKind,
    pub label: String,
    pub estimated_tokens: u64,
    pub payload: ContextPayload,
}

impl ContextAttachment {
    pub fn to_queued_attachment(&self) -> QueuedAttachment {
        QueuedAttachment {
            kind: self.kind.token().to_owned(),
            label: self.label.clone(),
            metadata: json!({
                "id": self.id,
                "estimatedTokens": self.estimated_tokens,
                "payload": self.payload,
            }),
        }
    }

    pub fn from_queued_attachment(qa: &QueuedAttachment) -> Option<Self> {
        let kind = MentionKind::from_token(&qa.kind)?;
        let id = qa.metadata.get("id").and_then(Value::as_u64).unwrap_or(0);
        let estimated_tokens = qa
            .metadata
            .get("estimatedTokens")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| kind.default_estimated_tokens());
        let payload = qa
            .metadata
            .get("payload")
            .and_then(|v| serde_json::from_value::<ContextPayload>(v.clone()).ok())?;
        Some(Self {
            id,
            kind,
            label: qa.label.clone(),
            estimated_tokens,
            payload,
        })
    }

    pub fn to_prompt_parts(&self) -> Vec<Value> {
        match &self.payload {
            ContextPayload::Image {
                name,
                media_type,
                width,
                height,
                base64,
            } => {
                let mut parts = vec![json!({
                    "type": "text",
                    "text": format!("<context kind=\"image\" name=\"{name}\" size=\"{width}x{height}\" />"),
                })];
                if !base64.is_empty() {
                    parts.push(json!({
                        "type": "image",
                        "mediaType": media_type,
                        "base64": base64,
                    }));
                }
                parts
            }
            ContextPayload::Frame {
                time_ms,
                timecode,
                with_subs,
                width,
                height,
                media_type,
                base64,
            } => {
                let ms_attr = time_ms.map(|m| m.to_string()).unwrap_or_default();
                let mut parts = vec![json!({
                    "type": "text",
                    "text": format!(
                        "<context kind=\"frame\" timecode=\"{timecode}\" timeMs=\"{ms_attr}\" withSubs=\"{with_subs}\" size=\"{width}x{height}\" />"
                    ),
                })];
                if let (Some(mt), Some(data)) = (media_type, base64)
                    && !data.is_empty()
                {
                    parts.push(json!({
                        "type": "image",
                        "mediaType": mt,
                        "base64": data,
                    }));
                }
                parts
            }
            ContextPayload::Lines {
                document_id,
                range,
                line_ids,
                serialized,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"lines\" document=\"{}\" range=\"{range}\" count=\"{}\">\n{serialized}\n</context>",
                    document_id.map(|d| d.to_string()).unwrap_or_default(),
                    line_ids.len(),
                ),
            })],
            ContextPayload::Selection {
                document_id,
                line_ids,
                serialized,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"selection\" document=\"{}\" count=\"{}\">\n{serialized}\n</context>",
                    document_id.map(|d| d.to_string()).unwrap_or_default(),
                    line_ids.len(),
                ),
            })],
            ContextPayload::Style {
                document_id,
                style_name,
                serialized,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"style\" document=\"{}\" name=\"{style_name}\">\n{serialized}\n</context>",
                    document_id.map(|d| d.to_string()).unwrap_or_default(),
                ),
            })],
            ContextPayload::Hss {
                path,
                name,
                serialized,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"hss\" name=\"{name}\" path=\"{}\">\n{serialized}\n</context>",
                    path.as_deref().unwrap_or(""),
                ),
            })],
            ContextPayload::VideoClip {
                start_ms,
                end_ms,
                range,
                path,
                keyframe_fallback,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"video\" range=\"{range}\" startMs=\"{}\" endMs=\"{}\" path=\"{}\" keyframeFallback=\"{keyframe_fallback}\" />",
                    start_ms.map(|m| m.to_string()).unwrap_or_default(),
                    end_ms.map(|m| m.to_string()).unwrap_or_default(),
                    path.as_deref().unwrap_or(""),
                ),
            })],
            ContextPayload::AudioSlice {
                start_ms,
                end_ms,
                range,
                path,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"audio\" range=\"{range}\" startMs=\"{}\" endMs=\"{}\" path=\"{}\" />",
                    start_ms.map(|m| m.to_string()).unwrap_or_default(),
                    end_ms.map(|m| m.to_string()).unwrap_or_default(),
                    path.as_deref().unwrap_or(""),
                ),
            })],
            ContextPayload::Glossary {
                project,
                locked_terms,
                serialized,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"glossary\" project=\"{project}\" lockedTerms=\"{locked_terms}\">\n{serialized}\n</context>"
                ),
            })],
            ContextPayload::Skill { name, path, body } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"skill\" name=\"{name}\" path=\"{}\">\n{body}\n</context>",
                    path.as_deref().unwrap_or(""),
                ),
            })],
            ContextPayload::ThreadRef {
                thread_id,
                title,
                summary,
            } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"thread\" id=\"{thread_id}\" title=\"{title}\">\n{summary}\n</context>"
                ),
            })],
            ContextPayload::Tab { document_id, title } => vec![json!({
                "type": "text",
                "text": format!(
                    "<context kind=\"tab\" document=\"{document_id}\" title=\"{title}\" />"
                ),
            })],
        }
    }
}

pub fn queued_attachments_to_prompt_parts(attachments: &[QueuedAttachment]) -> Vec<Value> {
    let mut parts = Vec::new();
    for qa in attachments {
        if let Some(att) = ContextAttachment::from_queued_attachment(qa) {
            parts.extend(att.to_prompt_parts());
        } else if !qa.label.is_empty() {
            parts.push(json!({
                "type": "text",
                "text": format!("<context kind=\"{}\" label=\"{}\" />", qa.kind, qa.label),
            }));
        }
    }
    parts
}

pub fn estimate_text_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut ascii = 0usize;
    let mut non_ascii = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            non_ascii += 1;
        }
    }
    let est = ascii.div_ceil(4) + non_ascii.div_ceil(2);
    (est as u64).max(1)
}

pub fn estimate_image_tokens(width: u32, height: u32) -> u64 {
    if width == 0 || height == 0 {
        return 360;
    }
    let tiles_x = u64::from(width.div_ceil(512));
    let tiles_y = u64::from(height.div_ceil(512));
    (tiles_x * tiles_y * 170 + 85).max(255)
}

pub fn estimate_video_tokens(duration_ms: i64, keyframe_fallback: bool) -> u64 {
    let secs = (duration_ms.max(1_000) as u64).div_ceil(1_000);
    if keyframe_fallback {
        let frames = secs.clamp(1, 16);
        frames * 255
    } else {
        secs * 260
    }
}

pub fn estimate_audio_tokens(duration_ms: i64) -> u64 {
    let secs = (duration_ms.max(1_000) as u64).div_ceil(1_000);
    (secs * 32).max(64)
}

pub fn parse_line_range(spec: &str) -> Option<(i64, i64)> {
    let clean = spec.trim().trim_start_matches(['L', 'l', '#']);
    if clean.is_empty() {
        return None;
    }
    if let Some((a, b)) = clean.split_once('-').or_else(|| clean.split_once('–')) {
        let start = a
            .trim()
            .trim_start_matches(['L', 'l'])
            .parse::<i64>()
            .ok()?;
        let end = b
            .trim()
            .trim_start_matches(['L', 'l'])
            .parse::<i64>()
            .ok()?;
        if start <= 0 || end <= 0 {
            return None;
        }
        Some((start.min(end), start.max(end)))
    } else {
        let single = clean.parse::<i64>().ok()?;
        (single > 0).then_some((single, single))
    }
}

pub fn parse_timecode_ms(spec: &str) -> Option<i64> {
    let clean = spec.trim();
    if clean.is_empty() {
        return None;
    }
    let parts: Vec<&str> = clean.split(':').collect();
    let (hours, mins, sec_part) = match parts.as_slice() {
        [m, s] => (0i64, m.parse::<i64>().ok()?, *s),
        [h, m, s] => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?, *s),
        _ => return None,
    };
    if hours < 0 || !(0..60).contains(&mins) {
        return None;
    }
    let (secs, ms) = match sec_part.split_once('.') {
        Some((s, frac)) => {
            let s = s.parse::<i64>().ok()?;
            let digits: String = frac.chars().take(3).collect();
            let frac_val = digits.parse::<i64>().ok()?;
            let ms = match digits.len() {
                1 => frac_val * 100,
                2 => frac_val * 10,
                3 => frac_val,
                _ => 0,
            };
            (s, ms)
        }
        None => (sec_part.parse::<i64>().ok()?, 0),
    };
    if !(0..60).contains(&secs) {
        return None;
    }
    Some(((hours * 60 + mins) * 60 + secs) * 1_000 + ms)
}

pub fn parse_time_range_ms(spec: &str) -> Option<(i64, i64)> {
    let (a, b) = spec
        .trim()
        .split_once('-')
        .or_else(|| spec.trim().split_once('–'))?;
    let start = parse_timecode_ms(a)?;
    let end = parse_timecode_ms(b)?;
    Some((start.min(end), start.max(end)))
}

pub fn format_timecode_ms(ms: i64) -> String {
    let clamped = ms.max(0);
    let total_secs = clamped / 1_000;
    let cs = (clamped % 1_000) / 10;
    let hours = total_secs / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{cs:02}")
    } else {
        format!("{mins:02}:{secs:02}.{cs:02}")
    }
}

fn clipped_text(text: &str) -> String {
    if text.len() <= MAX_SERIALIZED_CHARS {
        return text.to_owned();
    }
    let mut end = MAX_SERIALIZED_CHARS;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn attachment_from_clipboard_image(
    id: u64,
    media_type: &str,
    bytes: &[u8],
    width: u32,
    height: u32,
) -> ContextAttachment {
    let base64 = hikari_base64::encode(bytes);
    let estimated_tokens = estimate_image_tokens(width, height);
    let name = match media_type {
        "image/jpeg" => "clipboard.jpg",
        "image/webp" => "clipboard.webp",
        _ => "clipboard.png",
    }
    .to_owned();
    ContextAttachment {
        id,
        kind: MentionKind::Image,
        label: format!("@image {name}"),
        estimated_tokens,
        payload: ContextPayload::Image {
            name,
            media_type: media_type.to_owned(),
            width,
            height,
            base64,
        },
    }
}

pub fn classify_dropped_path(id: u64, path: &Path) -> Option<ContextAttachment> {
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let path_str = path.to_string_lossy().into_owned();

    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" => {
            let media_type = match ext.as_str() {
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                _ => "image/png",
            };
            let bytes = fs::metadata(path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_DROPPED_FILE_BYTES)
                .and_then(|_| fs::read(path).ok())
                .unwrap_or_default();
            let base64 = if bytes.is_empty() {
                String::new()
            } else {
                hikari_base64::encode(&bytes)
            };
            Some(ContextAttachment {
                id,
                kind: MentionKind::Image,
                label: format!("@image {file_name}"),
                estimated_tokens: estimate_image_tokens(0, 0),
                payload: ContextPayload::Image {
                    name: file_name,
                    media_type: media_type.to_owned(),
                    width: 0,
                    height: 0,
                    base64,
                },
            })
        }
        "hss" => {
            let content = fs::metadata(path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_DROPPED_FILE_BYTES)
                .and_then(|_| fs::read_to_string(path).ok())
                .map(|s| clipped_text(&s))
                .unwrap_or_default();
            let estimated_tokens =
                estimate_text_tokens(&content).max(MentionKind::Hss.default_estimated_tokens());
            Some(ContextAttachment {
                id,
                kind: MentionKind::Hss,
                label: format!("@hss {file_name}"),
                estimated_tokens,
                payload: ContextPayload::Hss {
                    path: Some(path_str),
                    name: file_name,
                    serialized: content,
                },
            })
        }
        "mkv" | "mp4" | "webm" | "mov" | "avi" => Some(ContextAttachment {
            id,
            kind: MentionKind::Video,
            label: format!("@video {file_name}"),
            estimated_tokens: MentionKind::Video.default_estimated_tokens(),
            payload: ContextPayload::VideoClip {
                start_ms: None,
                end_ms: None,
                range: String::new(),
                path: Some(path_str),
                keyframe_fallback: false,
            },
        }),
        "wav" | "flac" | "mp3" | "opus" | "m4a" | "ogg" | "aac" => Some(ContextAttachment {
            id,
            kind: MentionKind::Audio,
            label: format!("@audio {file_name}"),
            estimated_tokens: MentionKind::Audio.default_estimated_tokens(),
            payload: ContextPayload::AudioSlice {
                start_ms: None,
                end_ms: None,
                range: String::new(),
                path: Some(path_str),
            },
        }),
        "md" => {
            let upper = file_name.to_ascii_uppercase();
            let content = fs::metadata(path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_DROPPED_FILE_BYTES)
                .and_then(|_| fs::read_to_string(path).ok())
                .map(|s| clipped_text(&s))
                .unwrap_or_default();
            if upper.contains("SKILL") {
                let stem = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file_name.clone());
                let estimated_tokens = estimate_text_tokens(&content)
                    .max(MentionKind::Skill.default_estimated_tokens());
                Some(ContextAttachment {
                    id,
                    kind: MentionKind::Skill,
                    label: format!("@skill {stem}"),
                    estimated_tokens,
                    payload: ContextPayload::Skill {
                        name: stem,
                        path: Some(path_str),
                        body: content,
                    },
                })
            } else {
                let locked_terms = content
                    .lines()
                    .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                    .count();
                let estimated_tokens = estimate_text_tokens(&content)
                    .max(MentionKind::Glossary.default_estimated_tokens());
                Some(ContextAttachment {
                    id,
                    kind: MentionKind::Glossary,
                    label: format!("@glossary {file_name}"),
                    estimated_tokens,
                    payload: ContextPayload::Glossary {
                        project: path_str,
                        locked_terms,
                        serialized: content,
                    },
                })
            }
        }
        "ass" | "ssa" | "srt" | "vtt" => {
            let content = fs::metadata(path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_DROPPED_FILE_BYTES)
                .and_then(|_| fs::read_to_string(path).ok())
                .map(|s| clipped_text(&s))
                .unwrap_or_default();
            let line_count = content.lines().count();
            let estimated_tokens =
                estimate_text_tokens(&content).max(MentionKind::Tab.default_estimated_tokens());
            Some(ContextAttachment {
                id,
                kind: MentionKind::Lines,
                label: format!("@lines {file_name}"),
                estimated_tokens,
                payload: ContextPayload::Lines {
                    document_id: None,
                    range: format!("1-{line_count}"),
                    line_ids: Vec::new(),
                    serialized: content,
                },
            })
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BudgetLevel {
    #[default]
    Normal,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ContextBudget {
    pub window_tokens: u64,
    pub system_tools_tokens: u64,
    pub conversation_tokens: u64,
    pub attached_tokens: u64,
    pub remaining_tokens: u64,
    pub total_used_tokens: u64,
    pub fill_ratio: f32,
    pub system_fraction: f32,
    pub conversation_fraction: f32,
    pub attached_fraction: f32,
    pub level: BudgetLevel,
    pub show_compact: bool,
}

pub fn compute_context_budget(
    window_tokens: u64,
    context_tokens: u64,
    attachments: &[ContextAttachment],
    attached_doc_count: usize,
    draft_text: &str,
) -> ContextBudget {
    let attachment_sum: u64 = attachments.iter().map(|a| a.estimated_tokens).sum();
    let attached_docs_est =
        (attached_doc_count as u64) * MentionKind::Tab.default_estimated_tokens();
    let draft_tokens = estimate_text_tokens(draft_text);
    let attached_tokens = attachment_sum + attached_docs_est + draft_tokens;

    let (system_tools_tokens, conversation_tokens) = if context_tokens > 0 {
        let sys = context_tokens.min(SYSTEM_TOOLS_BASELINE_TOKENS);
        (sys, context_tokens.saturating_sub(sys))
    } else if window_tokens > 0 {
        (SYSTEM_TOOLS_BASELINE_TOKENS.min(window_tokens / 8), 0)
    } else {
        (0, 0)
    };

    let total_used_tokens = system_tools_tokens
        .saturating_add(conversation_tokens)
        .saturating_add(attached_tokens);
    let remaining_tokens = window_tokens.saturating_sub(total_used_tokens);

    if window_tokens == 0 {
        return ContextBudget {
            window_tokens: 0,
            system_tools_tokens,
            conversation_tokens,
            attached_tokens,
            remaining_tokens: 0,
            total_used_tokens,
            fill_ratio: 0.0,
            system_fraction: 0.0,
            conversation_fraction: 0.0,
            attached_fraction: 0.0,
            level: BudgetLevel::Normal,
            show_compact: false,
        };
    }

    let denom = window_tokens as f32;
    let fill_ratio = (total_used_tokens as f32 / denom).min(1.0);
    let raw_sys = (system_tools_tokens as f32 / denom).min(1.0);
    let raw_conv = (conversation_tokens as f32 / denom).min(1.0 - raw_sys);
    let raw_att = (attached_tokens as f32 / denom).min((1.0 - raw_sys - raw_conv).max(0.0));
    let level = if fill_ratio >= BUDGET_CRITICAL_RATIO {
        BudgetLevel::Critical
    } else if fill_ratio >= BUDGET_WARNING_RATIO {
        BudgetLevel::Warning
    } else {
        BudgetLevel::Normal
    };
    let show_compact = level != BudgetLevel::Normal;

    ContextBudget {
        window_tokens,
        system_tools_tokens,
        conversation_tokens,
        attached_tokens,
        remaining_tokens,
        total_used_tokens,
        fill_ratio,
        system_fraction: raw_sys,
        conversation_fraction: raw_conv,
        attached_fraction: raw_att,
        level,
        show_compact,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn mention_trigger_parses_domain_tokens_and_ignores_emails() {
        assert_eq!(parse_mention_trigger("email user@example.com", 22), None);
        let t = parse_mention_trigger("fix @fr", 7).expect("trigger");
        assert_eq!(t.start_byte, 4);
        assert_eq!(t.end_byte, 7);
        assert_eq!(t.kind_prefix, "fr");
        assert_eq!(t.argument, "");
        assert_eq!(strip_mention_trigger("fix @fr", &t), "fix ");

        let with_arg = parse_mention_trigger("check @lines 120-180", 20).expect("arg trigger");
        assert_eq!(with_arg.kind_prefix, "lines");
        assert_eq!(with_arg.argument, "120-180");

        assert_eq!(
            parse_mention_trigger("check @lines 120-180 more words", 31),
            None
        );
    }

    #[test]
    fn mention_suggestions_filter_across_all_domain_kinds_and_catalog_items() {
        let catalog = MentionCatalog {
            active_document_id: Some(1),
            active_document_title: "ep04.ass".to_owned(),
            selection_line_count: 5,
            playhead_timecode: "04:12.40".to_owned(),
            tabs: vec![
                MentionTabEntry {
                    document_id: 2,
                    title: "ep04_jp.ass".to_owned(),
                },
                MentionTabEntry {
                    document_id: 3,
                    title: "op_signs.ass".to_owned(),
                },
            ],
            styles: vec!["Default".to_owned(), "Sign-Neon".to_owned()],
            hss_blocks: vec!["op-glow.hss".to_owned()],
            skills: vec!["ass-typesetting".to_owned(), "honya-translation".to_owned()],
            threads: vec![MentionThreadEntry {
                id: "t-1".to_owned(),
                title: "Ep 04 Timing".to_owned(),
                preview: "snapped keyframes".to_owned(),
            }],
            has_glossary: true,
        };

        let all = mention_suggestions(&parse_mention_trigger("@", 1).unwrap(), &catalog);
        for kind in MentionKind::DOMAIN_KINDS {
            assert!(
                all.iter().any(|c| c.kind == kind),
                "missing domain kind {:?}",
                kind
            );
        }

        let styles =
            mention_suggestions(&parse_mention_trigger("@style neon", 11).unwrap(), &catalog);
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].kind, MentionKind::Style);
        assert_eq!(styles[0].argument, "Sign-Neon");

        let tabs = mention_suggestions(&parse_mention_trigger("@tab jp", 7).unwrap(), &catalog);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].document_id, Some(2));

        let skills = mention_suggestions(
            &parse_mention_trigger("@skill honya", 12).unwrap(),
            &catalog,
        );
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].argument, "honya-translation");
    }

    #[test]
    fn context_attachment_roundtrips_through_queued_attachment_and_prompt_parts() {
        let att = ContextAttachment {
            id: 7,
            kind: MentionKind::Frame,
            label: "@frame 04:12.40".to_owned(),
            estimated_tokens: estimate_image_tokens(1280, 720),
            payload: ContextPayload::Frame {
                time_ms: Some(252_400),
                timecode: "04:12.40".to_owned(),
                with_subs: true,
                width: 1280,
                height: 720,
                media_type: Some("image/png".to_owned()),
                base64: Some("AAAA".to_owned()),
            },
        };
        let queued = att.to_queued_attachment();
        let restored = ContextAttachment::from_queued_attachment(&queued).expect("roundtrip");
        assert_eq!(restored, att);
        let parts = restored.to_prompt_parts();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1]["type"], "image");
        assert_eq!(parts[1]["base64"], "AAAA");
    }

    #[test]
    fn context_budget_segments_and_thresholds_match_limits() {
        let chip = ContextAttachment {
            id: 1,
            kind: MentionKind::Lines,
            label: "@lines 1-100".to_owned(),
            estimated_tokens: 20_000,
            payload: ContextPayload::Lines {
                document_id: Some(1),
                range: "1-100".to_owned(),
                line_ids: vec![1, 2],
                serialized: String::new(),
            },
        };

        let normal = compute_context_budget(200_000, 30_000, std::slice::from_ref(&chip), 0, "");
        assert_eq!(normal.level, BudgetLevel::Normal);
        assert!(!normal.show_compact);
        assert_eq!(normal.system_tools_tokens, 4_000);
        assert_eq!(normal.conversation_tokens, 26_000);
        assert_eq!(normal.attached_tokens, 20_000);
        assert_eq!(normal.remaining_tokens, 150_000);

        let warning = compute_context_budget(200_000, 130_000, std::slice::from_ref(&chip), 0, "");
        assert_eq!(warning.level, BudgetLevel::Warning);
        assert!(warning.show_compact);

        let critical = compute_context_budget(200_000, 170_000, &[chip], 0, "");
        assert_eq!(critical.level, BudgetLevel::Critical);
        assert!(critical.show_compact);
        assert!(
            critical.system_fraction + critical.conversation_fraction + critical.attached_fraction
                <= 1.0001
        );
    }

    #[test]
    fn range_timecode_and_dropped_file_classification() {
        assert_eq!(parse_line_range("L180-L120"), Some((120, 180)));
        assert_eq!(parse_line_range("42"), Some((42, 42)));
        assert_eq!(parse_timecode_ms("04:12.40"), Some(252_400));
        assert_eq!(parse_time_range_ms("01:12-01:24"), Some((72_000, 84_000)));
        assert_eq!(format_timecode_ms(252_400), "04:12.40");

        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hikari-mentions-{}-{seq}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let hss_path = dir.join("neon.hss");
        fs::write(&hss_path, "node glow { blur: 2.0 }").expect("write hss");
        let hss = classify_dropped_path(10, &hss_path).expect("hss chip");
        assert_eq!(hss.kind, MentionKind::Hss);
        assert_eq!(hss.label, "@hss neon.hss");
        let _ = fs::remove_dir_all(&dir);
    }
}

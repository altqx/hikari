use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::{ThreadIndexRow, ThreadKind, WorkflowMode, is_valid_thread_id};

pub const FTS_FILE: &str = "fts.json";
const FTS_VERSION: u32 = 3;
const MAX_TURN_TEXT_CHARS: usize = 2_000;
const MAX_INDEXED_TURNS_PER_THREAD: usize = 256;
const MAX_BODY_TOKENS_PER_THREAD: usize = 4_096;
const MAX_GLOSSARY_CHARS: usize = 4_000;
const EXCERPT_CHARS: usize = 120;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadFilter {
    pub project: Option<String>,
    pub group_id: Option<String>,
    pub kind: Option<ThreadKind>,
    pub workflow_mode: Option<WorkflowMode>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    pub unread: Option<bool>,
    pub file: Option<String>,
    pub include_subagents: bool,
}

impl ThreadFilter {
    pub fn matches(&self, row: &ThreadIndexRow) -> bool {
        if !self.include_subagents && !row.task_json.is_empty() {
            return false;
        }
        if let Some(ref project) = self.project
            && &row.project != project
        {
            return false;
        }
        if let Some(ref group_id) = self.group_id
            && row.group_id.as_deref() != Some(group_id.as_str())
        {
            return false;
        }
        if let Some(kind) = self.kind
            && row.kind != kind
        {
            return false;
        }
        if let Some(workflow_mode) = self.workflow_mode
            && row.workflow_mode != workflow_mode
        {
            return false;
        }
        if let Some(pinned) = self.pinned
            && row.pinned != pinned
        {
            return false;
        }
        if let Some(archived) = self.archived
            && row.archived != archived
        {
            return false;
        }
        if let Some(unread) = self.unread
            && row.unread != unread
        {
            return false;
        }
        if let Some(ref file) = self.file {
            let needle = normalize_text(file);
            if !row
                .files
                .iter()
                .any(|f| normalize_text(f).contains(&needle))
            {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadSearchHit {
    pub row: ThreadIndexRow,
    pub score: u32,
    pub matched_title: bool,
    pub matched_file: bool,
    pub matched_body: bool,
    pub matched_excerpt: String,
    pub turn_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnSnippet {
    #[serde(default)]
    turn_index: Option<usize>,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FtsDoc {
    id: String,
    file_len: u64,
    file_mtime_secs: i64,
    file_mtime_nanos: u32,
    #[serde(default)]
    has_journal: bool,
    title_norm: String,
    files_norm: Vec<String>,
    #[serde(default)]
    glossary_norm: String,
    turns: Vec<TurnSnippet>,
    title_tokens: Vec<String>,
    file_tokens: Vec<String>,
    body_tokens: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FtsCacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    docs: Vec<FtsDoc>,
}

#[derive(Debug, Clone, Copy, Default)]
struct FieldFlags {
    in_title: bool,
    in_file: bool,
    in_body: bool,
}

#[derive(Debug, Clone)]
enum QueryClause {
    Word(String),
    CjkRun { run: String, tokens: Vec<String> },
}

fn normalize_char(c: char) -> char {
    let code = c as u32;
    if (0xFF01..=0xFF5E).contains(&code) {
        char::from_u32(code - 0xFEE0).unwrap_or(c)
    } else if c == '\u{3000}' {
        ' '
    } else {
        c
    }
}

pub(crate) fn normalize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let nc = normalize_char(c);
        for lc in nc.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

fn is_cjk_or_no_space(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11FF // Hangul Jamo
            | 0x2E80..=0x2FFF // CJK Radicals
            | 0x3005..=0x3007 // Iteration & zero marks
            | 0x3040..=0x309F // Hiragana
            | 0x30A0..=0x30FF // Katakana
            | 0x3130..=0x318F // Hangul Compatibility Jamo
            | 0x31F0..=0x31FF // Katakana Phonetic Extensions
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFF65..=0xFF9F // Halfwidth Katakana
            | 0x0E01..=0x0E5B // Thai
            | 0x0E81..=0x0EDF // Lao
            | 0x20000..=0x2CEAF // CJK Extensions B-E
    )
}

fn is_word_char(c: char) -> bool {
    !is_cjk_or_no_space(c) && (c.is_alphanumeric() || c == '_')
}

/// Tokenizes Unicode text into lowercased Latin/alphanumeric words plus CJK/Thai/Korean unigrams and bigrams.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut seen = HashSet::new();
    let mut push_tok = |tok: String| {
        if !tok.is_empty() && seen.insert(tok.clone()) {
            tokens.push(tok);
        }
    };

    let norm = normalize_text(text);
    let chars: Vec<char> = norm.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk_or_no_space(c) {
            let start = i;
            while i < chars.len() && is_cjk_or_no_space(chars[i]) {
                i += 1;
            }
            let run = &chars[start..i];
            for &ch in run {
                push_tok(ch.to_string());
            }
            for pair in run.windows(2) {
                let mut bg = String::with_capacity(8);
                bg.push(pair[0]);
                bg.push(pair[1]);
                push_tok(bg);
            }
        } else if is_word_char(c) {
            let start = i;
            while i < chars.len() && is_word_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            push_tok(word);
        } else {
            i += 1;
        }
    }
    tokens
}

fn parse_query_clauses(query: &str) -> Vec<QueryClause> {
    let norm = normalize_text(query);
    let chars: Vec<char> = norm.chars().collect();
    let mut clauses = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk_or_no_space(c) {
            let start = i;
            while i < chars.len() && is_cjk_or_no_space(chars[i]) {
                i += 1;
            }
            let run_chars = &chars[start..i];
            let run: String = run_chars.iter().collect();
            let tokens = if run_chars.len() == 1 {
                vec![run.clone()]
            } else {
                let mut seen = HashSet::new();
                let mut bgs = Vec::with_capacity(run_chars.len() - 1);
                for pair in run_chars.windows(2) {
                    let mut bg = String::with_capacity(8);
                    bg.push(pair[0]);
                    bg.push(pair[1]);
                    if seen.insert(bg.clone()) {
                        bgs.push(bg);
                    }
                }
                bgs
            };
            clauses.push(QueryClause::CjkRun { run, tokens });
        } else if is_word_char(c) {
            let start = i;
            while i < chars.len() && is_word_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            clauses.push(QueryClause::Word(word));
        } else {
            i += 1;
        }
    }
    clauses
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    let mut count = 0usize;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                count += 1;
                prev_space = true;
            }
        } else {
            out.push(ch);
            count += 1;
            prev_space = false;
        }
        if count >= max_chars {
            break;
        }
    }
    out.trim().to_owned()
}

fn append_fragment_capped(buf: &mut String, text: &str, max_chars: usize) {
    let trimmed = text.trim();
    if trimmed.is_empty() || buf.chars().count() >= max_chars {
        return;
    }
    if !buf.is_empty() {
        buf.push(' ');
    }
    let remaining = max_chars.saturating_sub(buf.chars().count());
    buf.push_str(&clip_chars(trimmed, remaining));
}

fn append_fragment(buf: &mut String, text: &str) {
    append_fragment_capped(buf, text, MAX_TURN_TEXT_CHARS);
}

fn extract_item_text(item: &Value, buf: &mut String) {
    let Some(obj) = item.as_object() else {
        return;
    };
    let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "user" | "text" => {
            if let Some(t) = obj.get("text").and_then(Value::as_str) {
                append_fragment(buf, t);
            }
        }
        "tool" => {
            for key in ["name", "tool", "summary", "output"] {
                if let Some(t) = obj.get(key).and_then(Value::as_str) {
                    append_fragment(buf, t);
                }
            }
        }
        "script" => {
            for key in ["file", "name", "summary"] {
                if let Some(t) = obj.get(key).and_then(Value::as_str) {
                    append_fragment(buf, t);
                }
            }
        }
        "change" => {
            for key in ["name", "title"] {
                if let Some(t) = obj.get(key).and_then(Value::as_str) {
                    append_fragment(buf, t);
                }
            }
        }
        "proposal" => {
            for key in ["name", "summary"] {
                if let Some(t) = obj.get(key).and_then(Value::as_str) {
                    append_fragment(buf, t);
                }
            }
            if let Some(rows) = obj.get("rows").and_then(Value::as_array) {
                for row in rows {
                    for key in ["before", "after", "what"] {
                        if let Some(t) = row.get(key).and_then(Value::as_str) {
                            append_fragment(buf, t);
                        }
                    }
                }
            }
        }
        "compaction" => {
            if let Some(t) = obj.get("summary").and_then(Value::as_str) {
                append_fragment(buf, t);
            }
        }
        _ => {
            if let Some(t) = obj.get("text").and_then(Value::as_str) {
                append_fragment(buf, t);
            }
        }
    }
}

fn extract_turns(obj: &Map<String, Value>) -> Vec<TurnSnippet> {
    let mut turns: Vec<TurnSnippet> = Vec::new();
    let mut current_turn: Option<usize> = None;
    let mut next_user_turn = 0usize;
    let mut current_buf = String::new();

    if let Some(items) = obj.get("items").and_then(Value::as_array) {
        for item in items {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
            let is_new_turn = kind == "user" && item.get("steered").is_none();
            if is_new_turn {
                if !current_buf.is_empty() {
                    turns.push(TurnSnippet {
                        turn_index: current_turn,
                        text: std::mem::take(&mut current_buf),
                    });
                }
                current_turn = Some(next_user_turn);
                next_user_turn += 1;
            }
            extract_item_text(item, &mut current_buf);
        }
        if !current_buf.is_empty() {
            turns.push(TurnSnippet {
                turn_index: current_turn,
                text: current_buf,
            });
        }
    }

    if turns.is_empty()
        && next_user_turn == 0
        && let Some(history) = obj.get("history").and_then(Value::as_array)
    {
        let mut turn_idx: Option<usize> = None;
        let mut next_hist_turn = 0usize;
        let mut buf = String::new();
        for msg in history {
            let author = msg.get("author").and_then(Value::as_str).unwrap_or("");
            if author == "user" {
                if !buf.is_empty() {
                    turns.push(TurnSnippet {
                        turn_index: turn_idx,
                        text: std::mem::take(&mut buf),
                    });
                }
                turn_idx = Some(next_hist_turn);
                next_hist_turn += 1;
            }
            if let Some(parts) = msg.get("parts").and_then(Value::as_array) {
                for part in parts {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        append_fragment(&mut buf, t);
                    }
                }
            }
        }
        if !buf.is_empty() {
            turns.push(TurnSnippet {
                turn_index: turn_idx,
                text: buf,
            });
        }
    }

    if turns.len() > MAX_INDEXED_TURNS_PER_THREAD {
        let drop_count = turns.len() - MAX_INDEXED_TURNS_PER_THREAD;
        turns.drain(..drop_count);
    }
    turns
}

fn build_doc(id: &str, value: &Value, stamp: (u64, i64, u32), has_journal: bool) -> Option<FtsDoc> {
    let obj = value.as_object()?;
    let title = obj.get("title").and_then(Value::as_str).unwrap_or("");
    let files: Vec<String> = obj
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let turns = extract_turns(obj);

    let title_tokens = tokenize(title);
    let mut file_seen = HashSet::new();
    let mut file_tokens = Vec::new();
    let mut files_norm = Vec::with_capacity(files.len());
    for file in &files {
        files_norm.push(normalize_text(file));
        for tok in tokenize(file) {
            if file_seen.insert(tok.clone()) {
                file_tokens.push(tok);
            }
        }
    }

    let mut body_seen = HashSet::new();
    let mut body_tokens = Vec::new();
    for turn in turns.iter().rev() {
        for tok in tokenize(&turn.text) {
            if body_tokens.len() >= MAX_BODY_TOKENS_PER_THREAD {
                break;
            }
            if body_seen.insert(tok.clone()) {
                body_tokens.push(tok);
            }
        }
        if body_tokens.len() >= MAX_BODY_TOKENS_PER_THREAD {
            break;
        }
    }
    let mut glossary_buf = String::new();
    if let Some(glossary) = obj.get("glossary").and_then(Value::as_array) {
        for entry in glossary {
            if let Some(s) = entry.as_str() {
                append_fragment_capped(&mut glossary_buf, s, MAX_GLOSSARY_CHARS);
            } else if let Some(m) = entry.as_object() {
                for key in ["source", "target", "term", "translation", "note"] {
                    if let Some(s) = m.get(key).and_then(Value::as_str) {
                        append_fragment_capped(&mut glossary_buf, s, MAX_GLOSSARY_CHARS);
                    }
                }
            }
        }
    }
    let glossary_norm = normalize_text(&glossary_buf);
    if !glossary_norm.is_empty() && body_tokens.len() < MAX_BODY_TOKENS_PER_THREAD {
        for tok in tokenize(&glossary_norm) {
            if body_tokens.len() >= MAX_BODY_TOKENS_PER_THREAD {
                break;
            }
            if body_seen.insert(tok.clone()) {
                body_tokens.push(tok);
            }
        }
    }

    Some(FtsDoc {
        id: id.to_owned(),
        file_len: stamp.0,
        file_mtime_secs: stamp.1,
        file_mtime_nanos: stamp.2,
        has_journal,
        title_norm: normalize_text(title),
        files_norm,
        glossary_norm,
        turns,
        title_tokens,
        file_tokens,
        body_tokens,
    })
}

fn excerpt_around(text: &str, needles: &[&str]) -> String {
    let norm = normalize_text(text);
    let hit_char_pos = needles
        .iter()
        .filter(|n| !n.is_empty())
        .filter_map(|n| {
            norm.find(n)
                .map(|byte_idx| norm[..byte_idx].chars().count())
        })
        .min();

    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= EXCERPT_CHARS {
        return text.trim().to_owned();
    }
    let start = hit_char_pos
        .map(|pos| pos.saturating_sub(EXCERPT_CHARS / 3))
        .unwrap_or(0)
        .min(chars.len().saturating_sub(EXCERPT_CHARS));
    let end = (start + EXCERPT_CHARS).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for &ch in &chars[start..end] {
        out.push(ch);
    }
    if end < chars.len() {
        out.push('…');
    }
    out.trim().to_owned()
}

pub(crate) struct FtsIndex {
    docs: HashMap<String, FtsDoc>,
    postings: BTreeMap<String, HashMap<String, FieldFlags>>,
    dirty: bool,
}

impl FtsIndex {
    pub(crate) fn load(folder: &Path) -> Self {
        let mut index = Self {
            docs: HashMap::new(),
            postings: BTreeMap::new(),
            dirty: false,
        };
        let Ok(bytes) = std::fs::read(folder.join(FTS_FILE)) else {
            return index;
        };
        let Some(parsed) = serde_json::from_slice::<FtsCacheFile>(&bytes)
            .ok()
            .filter(|parsed| parsed.version == FTS_VERSION)
        else {
            index.dirty = true;
            return index;
        };
        for doc in parsed.docs {
            if is_valid_thread_id(&doc.id) {
                index.insert_postings(&doc);
                index.docs.insert(doc.id.clone(), doc);
            }
        }
        index
    }

    pub(crate) fn persist_if_dirty(&mut self, folder: &Path) {
        if !self.dirty {
            return;
        }
        let mut docs: Vec<FtsDoc> = self.docs.values().cloned().collect();
        docs.sort_by(|a, b| a.id.cmp(&b.id));
        let cache = FtsCacheFile {
            version: FTS_VERSION,
            docs,
        };
        if let Ok(bytes) = serde_json::to_vec(&cache)
            && crate::atomic_write(&folder.join(FTS_FILE), &bytes).is_ok()
        {
            self.dirty = false;
        }
    }

    pub(crate) fn matches_stamp(
        &self,
        id: &str,
        stamp: (u64, i64, u32),
        has_journal: bool,
    ) -> bool {
        if has_journal {
            return false;
        }
        self.docs.get(id).is_some_and(|doc| {
            !doc.has_journal
                && doc.file_len == stamp.0
                && doc.file_mtime_secs == stamp.1
                && doc.file_mtime_nanos == stamp.2
        })
    }

    pub(crate) fn upsert_thread(
        &mut self,
        id: &str,
        value: &Value,
        stamp: (u64, i64, u32),
        has_journal: bool,
    ) {
        self.remove_thread(id);
        if let Some(doc) = build_doc(id, value, stamp, has_journal) {
            self.insert_postings(&doc);
            self.docs.insert(id.to_owned(), doc);
            self.dirty = true;
        }
    }

    pub(crate) fn remove_thread(&mut self, id: &str) -> bool {
        let Some(old) = self.docs.remove(id) else {
            return false;
        };
        for tok in old
            .title_tokens
            .iter()
            .chain(&old.file_tokens)
            .chain(&old.body_tokens)
        {
            if let Some(map) = self.postings.get_mut(tok) {
                map.remove(id);
                if map.is_empty() {
                    self.postings.remove(tok);
                }
            }
        }
        self.dirty = true;
        true
    }

    pub(crate) fn retain_ids(&mut self, valid_ids: &HashSet<String>) {
        let stale: Vec<String> = self
            .docs
            .keys()
            .filter(|id| !valid_ids.contains(*id))
            .cloned()
            .collect();
        for id in stale {
            self.remove_thread(&id);
        }
    }

    fn insert_postings(&mut self, doc: &FtsDoc) {
        for tok in &doc.title_tokens {
            self.postings
                .entry(tok.clone())
                .or_default()
                .entry(doc.id.clone())
                .or_default()
                .in_title = true;
        }
        for tok in &doc.file_tokens {
            self.postings
                .entry(tok.clone())
                .or_default()
                .entry(doc.id.clone())
                .or_default()
                .in_file = true;
        }
        for tok in &doc.body_tokens {
            self.postings
                .entry(tok.clone())
                .or_default()
                .entry(doc.id.clone())
                .or_default()
                .in_body = true;
        }
    }

    fn collect_word_matches(&self, word: &str) -> HashMap<String, (FieldFlags, bool)> {
        let mut out: HashMap<String, (FieldFlags, bool)> = HashMap::new();
        if let Some(exact) = self.postings.get(word) {
            for (id, &flags) in exact {
                out.insert(id.clone(), (flags, true));
            }
        }
        if word.chars().count() >= 2 {
            for (term, posting) in self.postings.range(word.to_owned()..) {
                if !term.starts_with(word) {
                    break;
                }
                if term == word {
                    continue;
                }
                for (id, &flags) in posting {
                    out.entry(id.clone())
                        .and_modify(|(existing, _)| {
                            existing.in_title |= flags.in_title;
                            existing.in_file |= flags.in_file;
                            existing.in_body |= flags.in_body;
                        })
                        .or_insert((flags, false));
                }
            }
        }
        out
    }

    fn collect_cjk_matches(
        &self,
        run: &str,
        tokens: &[String],
    ) -> HashMap<String, (FieldFlags, bool)> {
        let mut iter = tokens.iter();
        let Some(first_tok) = iter.next() else {
            return HashMap::new();
        };
        let Some(first_posting) = self.postings.get(first_tok) else {
            return HashMap::new();
        };
        let mut candidates: HashMap<String, FieldFlags> = first_posting.clone();

        for tok in iter {
            let Some(posting) = self.postings.get(tok) else {
                return HashMap::new();
            };
            candidates.retain(|id, flags| {
                if let Some(other) = posting.get(id) {
                    flags.in_title &= other.in_title;
                    flags.in_file &= other.in_file;
                    flags.in_body &= other.in_body;
                    flags.in_title || flags.in_file || flags.in_body
                } else {
                    false
                }
            });
            if candidates.is_empty() {
                return HashMap::new();
            }
        }

        let verify_run = run.chars().count() >= 3;
        let mut out = HashMap::with_capacity(candidates.len());
        for (id, mut flags) in candidates {
            if verify_run && let Some(doc) = self.docs.get(&id) {
                let in_title = doc.title_norm.contains(run);
                let in_file = doc.files_norm.iter().any(|f| f.contains(run));
                let in_body = doc.glossary_norm.contains(run)
                    || doc
                        .turns
                        .iter()
                        .any(|t| normalize_text(&t.text).contains(run));
                if !in_title && !in_file && !in_body {
                    continue;
                }
                flags = FieldFlags {
                    in_title,
                    in_file,
                    in_body,
                };
            }
            out.insert(id, (flags, true));
        }
        out
    }

    pub(crate) fn search(
        &self,
        query: &str,
        filter: &ThreadFilter,
        rows_by_id: &HashMap<String, ThreadIndexRow>,
    ) -> Vec<ThreadSearchHit> {
        let clauses = parse_query_clauses(query);
        if query.trim().is_empty() {
            let mut hits: Vec<ThreadSearchHit> = rows_by_id
                .values()
                .filter(|row| filter.matches(row))
                .map(|row| ThreadSearchHit {
                    matched_excerpt: if row.preview.is_empty() {
                        row.title.clone()
                    } else {
                        row.preview.clone()
                    },
                    row: row.clone(),
                    score: 0,
                    matched_title: false,
                    matched_file: false,
                    matched_body: false,
                    turn_index: None,
                })
                .collect();
            hits.sort_by(|a, b| {
                b.row
                    .pinned
                    .cmp(&a.row.pinned)
                    .then_with(|| b.row.updated.cmp(&a.row.updated))
                    .then_with(|| a.row.id.cmp(&b.row.id))
            });
            return hits;
        }
        if clauses.is_empty() {
            return Vec::new();
        }

        let mut clause_results: Vec<HashMap<String, (FieldFlags, bool)>> =
            Vec::with_capacity(clauses.len());
        let mut needles: Vec<String> = Vec::with_capacity(clauses.len());
        for clause in &clauses {
            let matches = match clause {
                QueryClause::Word(word) => {
                    needles.push(word.clone());
                    self.collect_word_matches(word)
                }
                QueryClause::CjkRun { run, tokens } => {
                    needles.push(run.clone());
                    self.collect_cjk_matches(run, tokens)
                }
            };
            if matches.is_empty() {
                return Vec::new();
            }
            clause_results.push(matches);
        }

        clause_results.sort_by_key(HashMap::len);
        let first = &clause_results[0];
        let rest = &clause_results[1..];
        let needle_refs: Vec<&str> = needles.iter().map(String::as_str).collect();
        let norm_query = normalize_text(query.trim());

        let mut hits = Vec::new();
        for (id, &(first_flags, first_exact)) in first {
            let Some(row) = rows_by_id.get(id) else {
                continue;
            };
            if !filter.matches(row) {
                continue;
            }
            let mut score = 0u32;
            let mut matched_title = first_flags.in_title;
            let mut matched_file = first_flags.in_file;
            let mut matched_body = first_flags.in_body;
            let mut all_in_title = first_flags.in_title;

            score += clause_score(first_flags, first_exact);
            let mut all_matched = true;
            for other in rest {
                if let Some(&(flags, exact)) = other.get(id) {
                    matched_title |= flags.in_title;
                    matched_file |= flags.in_file;
                    matched_body |= flags.in_body;
                    all_in_title &= flags.in_title;
                    score += clause_score(flags, exact);
                } else {
                    all_matched = false;
                    break;
                }
            }
            if !all_matched {
                continue;
            }

            if all_in_title {
                score += 600;
            }
            let (matched_excerpt, turn_index) = if let Some(doc) = self.docs.get(id) {
                if !norm_query.is_empty() && doc.title_norm.contains(&norm_query) {
                    score += 400;
                }
                best_turn_excerpt(doc, &needle_refs, row)
            } else {
                (row.preview.clone(), None)
            };

            hits.push(ThreadSearchHit {
                row: row.clone(),
                score,
                matched_title,
                matched_file,
                matched_body,
                matched_excerpt,
                turn_index,
            });
        }

        hits.sort_by(|a, b| {
            b.matched_title
                .cmp(&a.matched_title)
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| b.row.updated.cmp(&a.row.updated))
                .then_with(|| a.row.id.cmp(&b.row.id))
        });
        hits
    }
}

fn clause_score(flags: FieldFlags, exact: bool) -> u32 {
    let mut score = 0u32;
    if flags.in_title {
        score += if exact { 1000 } else { 500 };
    }
    if flags.in_file {
        score += if exact { 400 } else { 200 };
    }
    if flags.in_body {
        score += if exact { 150 } else { 75 };
    }
    score
}

fn best_turn_excerpt(
    doc: &FtsDoc,
    needles: &[&str],
    row: &ThreadIndexRow,
) -> (String, Option<usize>) {
    let mut best: Option<(usize, &TurnSnippet)> = None;
    for turn in &doc.turns {
        let norm = normalize_text(&turn.text);
        let hits = needles.iter().filter(|n| norm.contains(**n)).count();
        if hits == 0 {
            continue;
        }
        match best {
            Some((best_hits, _)) if hits <= best_hits => {}
            _ => best = Some((hits, turn)),
        }
    }
    if let Some((_, turn)) = best {
        (excerpt_around(&turn.text, needles), turn.turn_index)
    } else if !row.preview.is_empty() {
        (row.preview.clone(), None)
    } else {
        (row.title.clone(), None)
    }
}

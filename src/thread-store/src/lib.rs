#![forbid(unsafe_code)]

pub mod fts;
pub mod groups;

pub use fts::{FTS_FILE, ThreadFilter, ThreadSearchHit, tokenize};
pub use groups::{
    EpisodeGroupingPlan, GROUPS_FILE, ThreadGroup, is_group_tucked, is_valid_group_id,
    normalize_episode_key, plan_episode_auto_grouping,
};

use fts::FtsIndex;
use groups::{persist_groups, read_groups_file, sort_groups};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const INDEX_FILE: &str = "index.json";
const INDEX_VERSION: u32 = 2;
const SPEND_FILE: &str = "spend.json";
const PREVIEW_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadKind {
    #[default]
    Chat,
    Honya,
    Typeset,
    Swarm,
}

impl ThreadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Honya => "honya",
            Self::Typeset => "typeset",
            Self::Swarm => "swarm",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "chat" => Some(Self::Chat),
            "honya" => Some(Self::Honya),
            "typeset" => Some(Self::Typeset),
            "swarm" => Some(Self::Swarm),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkflowMode {
    Ask,
    #[default]
    Edit,
    Plan,
    Honya,
    Swarm,
}

impl WorkflowMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Edit => "edit",
            Self::Plan => "plan",
            Self::Honya => "honya",
            Self::Swarm => "swarm",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "ask" => Some(Self::Ask),
            "edit" => Some(Self::Edit),
            "plan" => Some(Self::Plan),
            "honya" => Some(Self::Honya),
            "swarm" => Some(Self::Swarm),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueuedMessageMode {
    #[default]
    Queue,
    Steer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedAttachment {
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metadata: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessage {
    pub id: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<QueuedAttachment>,
    #[serde(default)]
    pub mode: QueuedMessageMode,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadIndexRow {
    pub id: String,
    pub title: String,
    pub renamed: bool,
    pub created: i64,
    pub updated: i64,
    pub mode: String,
    pub model_provider: String,
    pub model_id: String,
    pub files: Vec<String>,
    pub cost: f64,
    pub cost_unknown: bool,
    pub context_tokens: i64,
    pub cap: f64,
    pub project: String,
    pub task_json: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub kind: ThreadKind,
    #[serde(default)]
    pub workflow_mode: WorkflowMode,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub forked_from_turn: Option<usize>,
    #[serde(default)]
    pub turn_count: u32,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub swarm_workers: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexEntry {
    #[serde(flatten)]
    row: ThreadIndexRow,
    file_len: u64,
    file_mtime_secs: i64,
    file_mtime_nanos: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexFile {
    version: u32,
    threads: Vec<IndexEntry>,
}

pub fn is_valid_thread_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.eq_ignore_ascii_case("spend")
        && !id.eq_ignore_ascii_case("index")
        && !id.eq_ignore_ascii_case("groups")
        && !id.eq_ignore_ascii_case("fts")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn file_stamp(path: &Path) -> Option<(u64, i64, u32)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta.modified().ok()?;
    let (secs, nanos) = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => (-(e.duration().as_secs() as i64), 0),
    };
    Some((meta.len(), secs, nanos))
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let tmp = path.with_file_name(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
    let write_res = (|| -> io::Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                if attempt + 1 < 5 {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
}

fn str_field(obj: &Map<String, Value>, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn opt_str_field(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn bool_field(obj: &Map<String, Value>, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn i64_field(obj: &Map<String, Value>, key: &str) -> i64 {
    obj.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
}

fn f64_field(obj: &Map<String, Value>, key: &str) -> f64 {
    obj.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn collapse_preview(text: &str) -> String {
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
        if count >= PREVIEW_CHARS {
            break;
        }
    }
    out.trim().to_owned()
}

pub fn derive_preview(value: &Value) -> String {
    let Some(obj) = value.as_object() else {
        return String::new();
    };
    if let Some(items) = obj.get("items").and_then(Value::as_array) {
        for item in items.iter().rev() {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
            if matches!(kind, "text" | "user")
                && let Some(text) = item.get("text").and_then(Value::as_str)
            {
                let collapsed = collapse_preview(text);
                if !collapsed.is_empty() {
                    return collapsed;
                }
            }
        }
    }
    if let Some(history) = obj.get("history").and_then(Value::as_array) {
        for msg in history.iter().rev() {
            if let Some(parts) = msg.get("parts").and_then(Value::as_array) {
                for part in parts.iter().rev() {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        let collapsed = collapse_preview(text);
                        if !collapsed.is_empty() {
                            return collapsed;
                        }
                    }
                }
            }
        }
    }
    String::new()
}

fn count_turns(obj: &Map<String, Value>) -> u32 {
    if let Some(items) = obj.get("items").and_then(Value::as_array) {
        let count = items
            .iter()
            .filter(|item| {
                item.get("kind").and_then(Value::as_str) == Some("user")
                    && item.get("steered").is_none()
            })
            .count();
        if count > 0 {
            return u32::try_from(count).unwrap_or(u32::MAX);
        }
    }
    if let Some(history) = obj.get("history").and_then(Value::as_array) {
        let count = history
            .iter()
            .filter(|msg| msg.get("author").and_then(Value::as_str) == Some("user"))
            .count();
        return u32::try_from(count).unwrap_or(u32::MAX);
    }
    0
}

pub fn extract_index_row(value: &Value) -> Option<ThreadIndexRow> {
    let obj = value.as_object()?;
    let id = str_field(obj, "id");
    if id.is_empty() {
        return None;
    }
    let (model_provider, model_id) = obj
        .get("model")
        .and_then(Value::as_object)
        .map(|m| (str_field(m, "providerId"), str_field(m, "model")))
        .unwrap_or_default();
    let files = obj
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let task_json = obj
        .get("task")
        .filter(|v| v.is_object())
        .and_then(|v| serde_json::to_string(v).ok())
        .unwrap_or_default();
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .and_then(ThreadKind::from_str_opt)
        .unwrap_or_default();
    let workflow_mode = obj
        .get("workflowMode")
        .and_then(Value::as_str)
        .and_then(WorkflowMode::from_str_opt)
        .unwrap_or_default();
    let parent_id = opt_str_field(obj, "parentId").or_else(|| {
        obj.get("task")
            .and_then(Value::as_object)
            .and_then(|t| opt_str_field(t, "parent"))
    });
    let forked_from_turn = obj
        .get("forkedFromTurn")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());
    let has_messages = obj.get("items").is_some_and(Value::is_array)
        || obj.get("history").is_some_and(Value::is_array);
    let turn_count = if has_messages {
        count_turns(obj)
    } else {
        obj.get("turnCount")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    };
    let derived_preview = derive_preview(value);
    let preview = if !derived_preview.is_empty() {
        derived_preview
    } else {
        opt_str_field(obj, "preview").unwrap_or_default()
    };
    let swarm_workers = obj
        .get("swarmWorkers")
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .unwrap_or(0);

    Some(ThreadIndexRow {
        id,
        title: str_field(obj, "title"),
        renamed: bool_field(obj, "renamed"),
        created: i64_field(obj, "created"),
        updated: i64_field(obj, "updated"),
        mode: str_field(obj, "mode"),
        model_provider,
        model_id,
        files,
        cost: f64_field(obj, "cost"),
        cost_unknown: bool_field(obj, "costUnknown"),
        context_tokens: i64_field(obj, "contextTokens"),
        cap: f64_field(obj, "cap"),
        project: str_field(obj, "project"),
        task_json,
        pinned: bool_field(obj, "pinned"),
        archived: bool_field(obj, "archived"),
        unread: bool_field(obj, "unread"),
        group_id: opt_str_field(obj, "groupId"),
        kind,
        workflow_mode,
        parent_id,
        forked_from_turn,
        turn_count,
        preview,
        swarm_workers,
    })
}

type SearchCallback = Box<dyn FnOnce(Vec<ThreadSearchHit>) + Send + 'static>;

enum WorkerOp {
    SaveSnapshot {
        id: String,
        json_bytes: Vec<u8>,
        done: Sender<bool>,
    },
    RemoveThread {
        id: String,
    },
    WriteIndex {
        entries: Vec<IndexEntry>,
    },
    LoadGroups {
        reply: Sender<Vec<ThreadGroup>>,
    },
    SaveGroups {
        groups: Vec<ThreadGroup>,
        done: Sender<bool>,
    },
    Search {
        query: String,
        filter: ThreadFilter,
        reply: Sender<Vec<ThreadSearchHit>>,
    },
    SearchAsync {
        query: String,
        filter: ThreadFilter,
        cb: SearchCallback,
    },
    Flush(Sender<()>),
    Shutdown,
}

fn read_index_file(folder: &Path) -> (u32, HashMap<String, IndexEntry>) {
    let mut map = HashMap::new();
    let Ok(bytes) = fs::read(folder.join(INDEX_FILE)) else {
        return (0, map);
    };
    let Ok(parsed) = serde_json::from_slice::<IndexFile>(&bytes) else {
        return (0, map);
    };
    if parsed.version != 1 && parsed.version != INDEX_VERSION {
        return (0, map);
    }
    for entry in parsed.threads {
        if is_valid_thread_id(&entry.row.id) {
            map.insert(entry.row.id.clone(), entry);
        }
    }
    (parsed.version, map)
}

fn persist_index(folder: &Path, entries: &HashMap<String, IndexEntry>) {
    let mut list: Vec<IndexEntry> = entries.values().cloned().collect();
    list.sort_by(|a, b| {
        b.row
            .updated
            .cmp(&a.row.updated)
            .then_with(|| a.row.id.cmp(&b.row.id))
    });
    let file = IndexFile {
        version: INDEX_VERSION,
        threads: list,
    };
    if let Ok(bytes) = serde_json::to_vec(&file) {
        let _ = atomic_write(&folder.join(INDEX_FILE), &bytes);
    }
}

fn scan_thread_ids(folder: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(read_dir) = fs::read_dir(folder) else {
        return ids;
    };
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case(INDEX_FILE)
            || name.eq_ignore_ascii_case(SPEND_FILE)
            || name.eq_ignore_ascii_case(GROUPS_FILE)
            || name.eq_ignore_ascii_case(FTS_FILE)
            || name.starts_with('.')
        {
            continue;
        }
        if let Some(id) = name.strip_suffix(".json")
            && is_valid_thread_id(id)
        {
            ids.insert(id.to_owned());
        }
    }
    ids
}

struct WorkerState {
    folder: PathBuf,
    index_cache: Option<HashMap<String, IndexEntry>>,
    index_version: u32,
    groups_cache: Option<Vec<ThreadGroup>>,
    fts_index: Option<FtsIndex>,
}

impl WorkerState {
    fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            index_cache: None,
            index_version: 0,
            groups_cache: None,
            fts_index: None,
        }
    }

    fn ensure_index_loaded(&mut self) {
        if self.index_cache.is_none() {
            let (ver, map) = read_index_file(&self.folder);
            self.index_version = ver;
            self.index_cache = Some(map);
        }
    }

    fn ensure_index_v2_ready(&mut self) {
        self.ensure_index_loaded();
        if self.index_version != INDEX_VERSION {
            let _ = self.reconcile();
        }
    }

    fn flush_dirty_fts(&mut self) {
        if let Some(fts) = self.fts_index.as_mut() {
            fts.persist_if_dirty(&self.folder);
        }
    }

    fn ensure_groups_loaded(&mut self) -> &mut Vec<ThreadGroup> {
        if self.groups_cache.is_none() {
            self.groups_cache = Some(read_groups_file(&self.folder));
        }
        self.groups_cache.as_mut().expect("groups loaded")
    }

    fn ensure_fts_loaded(&mut self) -> &mut FtsIndex {
        if self.fts_index.is_none() {
            self.fts_index = Some(FtsIndex::load(&self.folder));
        }
        self.fts_index.as_mut().expect("fts loaded")
    }

    fn reconcile(&mut self) -> HashMap<String, ThreadIndexRow> {
        let all_ids = scan_thread_ids(&self.folder);

        self.ensure_index_loaded();
        let needs_migration = self.index_version != INDEX_VERSION;
        let had_index = self.folder.join(INDEX_FILE).is_file();
        let mut index_dirty = (needs_migration || !had_index) && !all_ids.is_empty();

        if let Some(cache) = self.index_cache.as_mut() {
            let before = cache.len();
            cache.retain(|id, _| all_ids.contains(id));
            if cache.len() != before {
                index_dirty = true;
            }
        }
        self.ensure_fts_loaded().retain_ids(&all_ids);

        let mut rows_by_id = HashMap::with_capacity(all_ids.len());
        let mut next_entries: HashMap<String, IndexEntry> = HashMap::with_capacity(all_ids.len());

        for id in all_ids {
            let snap_path = self.folder.join(format!("{id}.json"));
            let stamp = file_stamp(&snap_path);

            let cached_entry = if !needs_migration {
                self.index_cache
                    .as_ref()
                    .and_then(|c| c.get(&id))
                    .filter(|e| {
                        stamp.is_some_and(|(len, secs, nanos)| {
                            e.file_len == len
                                && e.file_mtime_secs == secs
                                && e.file_mtime_nanos == nanos
                        })
                    })
                    .cloned()
            } else {
                None
            };

            let fts_fresh = stamp.is_some_and(|st| {
                self.fts_index
                    .as_ref()
                    .is_some_and(|fts| fts.matches_stamp(&id, st))
            });

            if let Some(entry) = cached_entry
                && fts_fresh
            {
                rows_by_id.insert(id.clone(), entry.row.clone());
                next_entries.insert(id, entry);
                continue;
            }

            let bytes = fs::read(&snap_path).unwrap_or_default();
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let Some(row) = extract_index_row(&value) else {
                continue;
            };
            if row.id != id {
                continue;
            }
            let eff_stamp = stamp.unwrap_or((bytes.len() as u64, row.updated, 0));
            if !fts_fresh {
                self.ensure_fts_loaded()
                    .upsert_thread(&id, &value, eff_stamp);
            }
            if let Some((len, secs, nanos)) = stamp {
                index_dirty = true;
                next_entries.insert(
                    id.clone(),
                    IndexEntry {
                        row: row.clone(),
                        file_len: len,
                        file_mtime_secs: secs,
                        file_mtime_nanos: nanos,
                    },
                );
            }
            rows_by_id.insert(id, row);
        }

        if index_dirty {
            persist_index(&self.folder, &next_entries);
            self.index_version = INDEX_VERSION;
            self.index_cache = Some(next_entries);
        } else if self.index_version != INDEX_VERSION {
            self.index_version = INDEX_VERSION;
        }
        let folder = self.folder.clone();
        self.ensure_fts_loaded().persist_if_dirty(&folder);

        rows_by_id
    }

    fn save_snapshot_inner(&mut self, id: &str, json_bytes: &[u8]) -> bool {
        if !is_valid_thread_id(id) {
            return false;
        }
        let target = self.folder.join(format!("{id}.json"));
        if atomic_write(&target, json_bytes).is_err() {
            return false;
        }
        if let Ok(value) = serde_json::from_slice::<Value>(json_bytes)
            && let Some(row) = extract_index_row(&value)
            && row.id == id
            && let Some((len, secs, nanos)) = file_stamp(&target)
        {
            self.ensure_index_v2_ready();
            if let Some(cache) = self.index_cache.as_mut() {
                cache.insert(
                    id.to_owned(),
                    IndexEntry {
                        row,
                        file_len: len,
                        file_mtime_secs: secs,
                        file_mtime_nanos: nanos,
                    },
                );
                persist_index(&self.folder, cache);
                self.index_version = INDEX_VERSION;
            }
            if let Some(fts) = self.fts_index.as_mut() {
                fts.upsert_thread(id, &value, (len, secs, nanos));
            }
        }
        true
    }
}

fn worker_loop(folder: PathBuf, rx: mpsc::Receiver<WorkerOp>) {
    let mut state = WorkerState::new(folder);

    while let Ok(op) = rx.recv() {
        match op {
            WorkerOp::SaveSnapshot {
                id,
                json_bytes,
                done,
            } => {
                let ok = state.save_snapshot_inner(&id, &json_bytes);
                let _ = done.send(ok);
            }
            WorkerOp::RemoveThread { id } => {
                if !is_valid_thread_id(&id) {
                    continue;
                }
                let _ = fs::remove_file(state.folder.join(format!("{id}.json")));
                state.ensure_index_v2_ready();
                if let Some(cache) = state.index_cache.as_mut()
                    && cache.remove(&id).is_some()
                {
                    persist_index(&state.folder, cache);
                }
                state.ensure_fts_loaded().remove_thread(&id);
            }
            WorkerOp::WriteIndex { entries } => {
                let mut map = HashMap::with_capacity(entries.len());
                for e in entries {
                    map.insert(e.row.id.clone(), e);
                }
                persist_index(&state.folder, &map);
                state.index_version = INDEX_VERSION;
                state.index_cache = Some(map);
            }
            WorkerOp::LoadGroups { reply } => {
                let groups = state.ensure_groups_loaded().clone();
                let _ = reply.send(groups);
            }
            WorkerOp::SaveGroups { groups, done } => {
                let mut seen = HashSet::new();
                let mut clean = Vec::with_capacity(groups.len());
                for mut g in groups {
                    g.name = g.name.trim().to_owned();
                    if is_valid_group_id(&g.id) && !g.name.is_empty() && seen.insert(g.id.clone()) {
                        clean.push(g);
                    }
                }
                sort_groups(&mut clean);
                let ok = persist_groups(&state.folder, &clean);
                if ok {
                    state.groups_cache = Some(clean);
                }
                let _ = done.send(ok);
            }
            WorkerOp::Search {
                query,
                filter,
                reply,
            } => {
                let rows_by_id = state.reconcile();
                let hits = state
                    .ensure_fts_loaded()
                    .search(&query, &filter, &rows_by_id);
                let _ = reply.send(hits);
            }
            WorkerOp::SearchAsync { query, filter, cb } => {
                let rows_by_id = state.reconcile();
                let hits = state
                    .ensure_fts_loaded()
                    .search(&query, &filter, &rows_by_id);
                cb(hits);
            }
            WorkerOp::Flush(reply) => {
                state.flush_dirty_fts();
                let _ = reply.send(());
            }
            WorkerOp::Shutdown => {
                state.flush_dirty_fts();
                break;
            }
        }
    }
}

pub struct ThreadStore {
    folder: PathBuf,
    tx: Option<Sender<WorkerOp>>,
    worker: Option<JoinHandle<()>>,
}

impl ThreadStore {
    pub fn open(folder: &str) -> Self {
        let path = PathBuf::from(folder);
        if folder.is_empty() {
            return Self {
                folder: path,
                tx: None,
                worker: None,
            };
        }
        let (tx, rx) = mpsc::channel();
        let worker_folder = path.clone();
        let worker = thread::Builder::new()
            .name("hikari-thread-store".to_owned())
            .spawn(move || worker_loop(worker_folder, rx))
            .ok();
        let tx = if worker.is_some() { Some(tx) } else { None };
        Self {
            folder: path,
            tx,
            worker,
        }
    }

    pub fn flush(&self) {
        let Some(tx) = &self.tx else {
            return;
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx.send(WorkerOp::Flush(reply_tx)).is_ok() {
            let _ = reply_rx.recv();
        }
    }

    pub fn save_snapshot(&self, id: &str, json_bytes: &[u8]) -> bool {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) {
            return false;
        }
        if let Some(tx) = &self.tx {
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx
                .send(WorkerOp::SaveSnapshot {
                    id: id.to_owned(),
                    json_bytes: json_bytes.to_vec(),
                    done: reply_tx,
                })
                .is_err()
            {
                return false;
            }
            return reply_rx.recv().unwrap_or(false);
        }
        atomic_write(&self.folder.join(format!("{id}.json")), json_bytes).is_ok()
    }

    pub fn remove_thread(&self, id: &str) {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(WorkerOp::RemoveThread { id: id.to_owned() });
            return;
        }
        let _ = fs::remove_file(self.folder.join(format!("{id}.json")));
    }

    pub fn load_groups(&self) -> Vec<ThreadGroup> {
        if self.folder.as_os_str().is_empty() {
            return Vec::new();
        }
        if let Some(tx) = &self.tx {
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx.send(WorkerOp::LoadGroups { reply: reply_tx }).is_ok() {
                return reply_rx.recv().unwrap_or_default();
            }
        }
        read_groups_file(&self.folder)
    }

    pub fn save_groups(&self, groups: &[ThreadGroup]) -> bool {
        if self.folder.as_os_str().is_empty() {
            return false;
        }
        if let Some(tx) = &self.tx {
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx
                .send(WorkerOp::SaveGroups {
                    groups: groups.to_vec(),
                    done: reply_tx,
                })
                .is_err()
            {
                return false;
            }
            return reply_rx.recv().unwrap_or(false);
        }
        persist_groups(&self.folder, groups)
    }

    /// Runs a full-text search on the store's background worker thread and waits for results.
    pub fn search(&self, query: &str, filter: &ThreadFilter) -> Vec<ThreadSearchHit> {
        if self.folder.as_os_str().is_empty() {
            return Vec::new();
        }
        let Some(tx) = &self.tx else {
            return Vec::new();
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx
            .send(WorkerOp::Search {
                query: query.to_owned(),
                filter: filter.clone(),
                reply: reply_tx,
            })
            .is_err()
        {
            return Vec::new();
        }
        reply_rx.recv().unwrap_or_default()
    }

    /// Dispatches a full-text search to the background worker without blocking the caller thread.
    pub fn search_async(
        &self,
        query: impl Into<String>,
        filter: ThreadFilter,
        cb: impl FnOnce(Vec<ThreadSearchHit>) + Send + 'static,
    ) -> bool {
        if self.folder.as_os_str().is_empty() {
            return false;
        }
        let Some(tx) = &self.tx else {
            return false;
        };
        tx.send(WorkerOp::SearchAsync {
            query: query.into(),
            filter,
            cb: Box::new(cb),
        })
        .is_ok()
    }

    pub fn load_thread(&self, id: &str) -> Option<Vec<u8>> {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) {
            return None;
        }
        self.flush();
        fs::read(self.folder.join(format!("{id}.json"))).ok()
    }

    pub fn load_index(&self) -> Vec<ThreadIndexRow> {
        if self.folder.as_os_str().is_empty() {
            return Vec::new();
        }
        self.flush();
        let all_ids = scan_thread_ids(&self.folder);

        let index_path = self.folder.join(INDEX_FILE);
        let had_index = index_path.is_file();
        let (cached_version, cached) = read_index_file(&self.folder);
        let needs_migration = cached_version != INDEX_VERSION;
        let mut dirty = (needs_migration || !had_index) && !all_ids.is_empty();
        if cached.keys().any(|id| !all_ids.contains(id)) {
            dirty = true;
        }

        let mut next_entries = Vec::with_capacity(all_ids.len());
        let mut rows = Vec::with_capacity(all_ids.len());

        for id in all_ids {
            let snap_path = self.folder.join(format!("{id}.json"));
            let stamp = file_stamp(&snap_path);

            if !needs_migration
                && let (Some(entry), Some((len, secs, nanos))) = (cached.get(&id), stamp)
                && entry.file_len == len
                && entry.file_mtime_secs == secs
                && entry.file_mtime_nanos == nanos
            {
                rows.push(entry.row.clone());
                next_entries.push(entry.clone());
                continue;
            }

            dirty = true;
            let bytes = fs::read(&snap_path).unwrap_or_default();
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let Some(row) = extract_index_row(&value) else {
                continue;
            };
            if row.id != id {
                continue;
            }
            rows.push(row.clone());
            if let Some((len, secs, nanos)) = stamp {
                next_entries.push(IndexEntry {
                    row,
                    file_len: len,
                    file_mtime_secs: secs,
                    file_mtime_nanos: nanos,
                });
            }
        }

        if dirty {
            if let Some(tx) = &self.tx {
                let _ = tx.send(WorkerOp::WriteIndex {
                    entries: next_entries,
                });
            } else {
                let map: HashMap<String, IndexEntry> = next_entries
                    .into_iter()
                    .map(|e| (e.row.id.clone(), e))
                    .collect();
                persist_index(&self.folder, &map);
            }
        }

        rows.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
        rows
    }
}

impl Drop for ThreadStore {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WorkerOp::Shutdown);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "hikari-thread-store-{tag}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }

        fn path_str(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn v1_thread_json(id: &str, title: &str, updated: i64) -> String {
        format!(
            r#"{{"version":1,"id":"{id}","title":"{title}","renamed":false,"created":1000,"updated":{updated},"mode":"auto","history":[{{"author":"user","parts":[{{"type":"text","text":"hi"}}]}}],"items":[{{"kind":"user","text":"hi"}}],"files":["ep01.ass"],"cost":0.12,"costUnknown":false,"contextTokens":500,"cap":2.0,"allowed":["commands.run:GLOBAL_UNDO"],"project":"/work/show"}}"#
        )
    }

    #[test]
    fn compacted_snapshot_preserves_byte_identical_v1_json() {
        let dir = TempDir::new("v1-bytes");
        let original = v1_thread_json("t1", "Fix timing", 2000);
        let store = ThreadStore::open(&dir.path_str());
        assert!(store.save_snapshot("t1", original.as_bytes()));
        let on_disk = fs::read_to_string(dir.0.join("t1.json")).expect("read t1.json");
        assert_eq!(on_disk, original);
        assert_eq!(
            store.load_thread("t1").as_deref(),
            Some(original.as_bytes())
        );
    }

    #[test]
    fn old_store_without_index_loads_all_threads_and_builds_index() {
        let dir = TempDir::new("legacy-no-index");
        fs::write(dir.0.join("t1.json"), v1_thread_json("t1", "Older", 1500)).expect("write t1");
        fs::write(dir.0.join("t2.json"), v1_thread_json("t2", "Newer", 2500)).expect("write t2");
        fs::write(dir.0.join("spend.json"), r#"{"2026-12-10":1.5}"#).expect("write spend");
        assert!(!dir.0.join(INDEX_FILE).exists());

        let store = ThreadStore::open(&dir.path_str());
        let rows = store.load_index();
        store.flush();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "t2");
        assert_eq!(rows[0].title, "Newer");
        assert_eq!(rows[1].id, "t1");
        assert_eq!(rows[1].project, "/work/show");
        assert!(dir.0.join(INDEX_FILE).is_file());

        let rows_cached = store.load_index();
        assert_eq!(rows_cached, rows);
    }

    #[test]
    fn invalid_thread_ids_are_rejected() {
        let dir = TempDir::new("bad-ids");
        let store = ThreadStore::open(&dir.path_str());
        let too_long = "a".repeat(129);
        for bad in [
            "",
            "../escape",
            "a/b",
            "spend",
            "Spend",
            "index",
            "INDEX",
            "groups",
            "Groups",
            "fts",
            "FTS",
            "t1.json",
            too_long.as_str(),
        ] {
            assert!(!is_valid_thread_id(bad), "expected rejection for {bad}");
            assert!(!store.save_snapshot(bad, b"{}"));
            assert!(store.load_thread(bad).is_none());
        }
    }

    #[test]
    fn v1_index_and_threads_migrate_losslessly_to_v2_and_recover_corrupt_index() {
        let dir = TempDir::new("v1-to-v2");
        let v1_row_json = r#"{"id":"legacy1","title":"V1 Thread","renamed":true,"created":100,"updated":500,"mode":"manual","modelProvider":"anthropic","modelId":"claude","files":["ep01.ass"],"cost":0.42,"costUnknown":false,"contextTokens":900,"cap":3.0,"project":"/shows/frieren","taskJson":""}"#;
        let parsed_row: ThreadIndexRow =
            serde_json::from_str(v1_row_json).expect("v1 row deserializes with v2 defaults");
        assert!(!parsed_row.pinned);
        assert!(!parsed_row.archived);
        assert!(!parsed_row.unread);
        assert_eq!(parsed_row.group_id, None);
        assert_eq!(parsed_row.kind, ThreadKind::Chat);
        assert_eq!(parsed_row.workflow_mode, WorkflowMode::Edit);
        assert_eq!(parsed_row.parent_id, None);
        assert_eq!(parsed_row.forked_from_turn, None);
        assert_eq!(parsed_row.preview, "");

        let t1 = serde_json::json!({
            "version": 1,
            "id": "t1",
            "title": "Episode 1 Timing",
            "renamed": true,
            "created": 1000,
            "updated": 2000,
            "mode": "auto",
            "model": { "providerId": "openai", "model": "gpt-5" },
            "history": [
                { "author": "user", "parts": [{ "type": "text", "text": "Shift lines" }] },
                { "author": "assistant", "parts": [{ "type": "text", "text": "Shifted 12 lines by 150ms." }] }
            ],
            "items": [
                { "kind": "user", "text": "Shift lines" },
                { "kind": "text", "text": "Shifted 12 lines by 150ms." }
            ],
            "files": ["ep01.ass"],
            "cost": 0.15,
            "costUnknown": false,
            "contextTokens": 600,
            "cap": 2.0,
            "project": "/shows/frieren"
        });
        let t1_bytes = serde_json::to_vec(&t1).expect("t1 bytes");
        fs::write(dir.0.join("t1.json"), &t1_bytes).expect("write t1");

        let v1_index = serde_json::json!({
            "version": 1,
            "threads": [{
                "id": "t1",
                "title": "Episode 1 Timing",
                "renamed": true,
                "created": 1000,
                "updated": 2000,
                "mode": "auto",
                "modelProvider": "openai",
                "modelId": "gpt-5",
                "files": ["ep01.ass"],
                "cost": 0.15,
                "costUnknown": false,
                "contextTokens": 600,
                "cap": 2.0,
                "project": "/shows/frieren",
                "taskJson": "",
                "fileLen": t1_bytes.len() as u64,
                "fileMtimeSecs": 0,
                "fileMtimeNanos": 0
            }]
        });
        fs::write(
            dir.0.join(INDEX_FILE),
            serde_json::to_vec(&v1_index).expect("v1 index"),
        )
        .expect("write v1 index");
        fs::write(dir.0.join(".index.json.tmp.99999"), b"{partial crash").expect("write stale tmp");

        let store = ThreadStore::open(&dir.path_str());
        let rows = store.load_index();
        store.flush();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "t1");
        assert_eq!(rows[0].title, "Episode 1 Timing");
        assert_eq!(rows[0].model_provider, "openai");
        assert_eq!(rows[0].model_id, "gpt-5");
        assert_eq!(rows[0].preview, "Shifted 12 lines by 150ms.");
        assert_eq!(rows[0].turn_count, 1);
        assert_eq!(rows[0].kind, ThreadKind::Chat);
        assert_eq!(rows[0].workflow_mode, WorkflowMode::Edit);

        let migrated_index: Value =
            serde_json::from_slice(&fs::read(dir.0.join(INDEX_FILE)).expect("read v2 index"))
                .expect("valid v2 index");
        assert_eq!(migrated_index["version"], 2);

        fs::write(dir.0.join(INDEX_FILE), b"{corrupt truncated").expect("corrupt index");
        let recovered_rows = store.load_index();
        store.flush();
        assert_eq!(recovered_rows, rows);
        let rebuilt: Value =
            serde_json::from_slice(&fs::read(dir.0.join(INDEX_FILE)).expect("rebuilt index"))
                .expect("valid rebuilt index");
        assert_eq!(rebuilt["version"], 2);
    }

    #[test]
    fn fts_handles_cjk_thai_korean_latin_filters_incremental_updates_and_eviction() {
        let dir = TempDir::new("fts-multilingual");
        let store = ThreadStore::open(&dir.path_str());

        let t_jp = serde_json::json!({
            "version": 2,
            "id": "jp1",
            "title": "Episode 04 Honya",
            "renamed": true,
            "created": 1000,
            "updated": 3000,
            "mode": "auto",
            "kind": "honya",
            "workflowMode": "honya",
            "pinned": true,
            "archived": false,
            "unread": true,
            "groupId": "grp-ep04",
            "files": ["ep04.ass"],
            "project": "/shows/frieren",
            "items": [
                { "kind": "user", "text": "フリーレンの台詞を確認して" },
                { "kind": "text", "text": "魔王城の結界と剣の訳語を統一しました。" }
            ],
            "history": []
        });
        let t_jp_split = serde_json::json!({
            "version": 2,
            "id": "jp2",
            "title": "Unrelated Fantasy",
            "renamed": false,
            "created": 1000,
            "updated": 2500,
            "mode": "auto",
            "kind": "chat",
            "workflowMode": "ask",
            "files": ["ep05.ass"],
            "project": "/shows/frieren",
            "items": [
                { "kind": "user", "text": "魔法の詠唱について" },
                { "kind": "text", "text": "王国の歴史をまとめました。" }
            ],
            "history": []
        });
        let t_multi = serde_json::json!({
            "version": 2,
            "id": "multi1",
            "title": "Billboard Sign Sync",
            "renamed": true,
            "created": 1000,
            "updated": 4000,
            "mode": "auto",
            "kind": "typeset",
            "workflowMode": "edit",
            "archived": true,
            "files": ["ep04_signs.ass"],
            "project": "/shows/other",
            "items": [
                { "kind": "user", "text": "请调整繁體中文字幕时间轴" },
                { "kind": "text", "text": "자막 싱크를 200ms 맞춰주세요 and ปรับเวลาซับไตเติลให้ตรงเสียง" },
                { "kind": "user", "text": "Check neon billboard perspective" },
                { "kind": "text", "text": "Matched billboard quad at 04:12.40." }
            ],
            "history": []
        });

        assert!(store.save_snapshot("jp1", &serde_json::to_vec(&t_jp).unwrap()));
        assert!(store.save_snapshot("jp2", &serde_json::to_vec(&t_jp_split).unwrap()));
        assert!(store.save_snapshot("multi1", &serde_json::to_vec(&t_multi).unwrap()));

        let all = ThreadFilter::default();

        let maou_hits = store.search("魔王城", &all);
        assert_eq!(maou_hits.len(), 1);
        assert_eq!(maou_hits[0].row.id, "jp1");
        assert_eq!(maou_hits[0].turn_index, Some(0));
        assert!(maou_hits[0].matched_excerpt.contains("魔王城"));

        let bigram_precision = store.search("魔王", &all);
        assert_eq!(bigram_precision.len(), 1);
        assert_eq!(bigram_precision[0].row.id, "jp1");

        let single_kanji = store.search("剣", &all);
        assert_eq!(single_kanji.len(), 1);
        assert_eq!(single_kanji[0].row.id, "jp1");

        let katakana_prolonged = store.search("フリーレン", &all);
        assert_eq!(katakana_prolonged.len(), 1);
        assert_eq!(katakana_prolonged[0].row.id, "jp1");

        for query in ["时间轴", "繁體中文", "싱크", "ซับไตเติล", "billb", "ＥＰ０４"]
        {
            let hits = store.search(query, &all);
            assert!(
                hits.iter()
                    .any(|h| h.row.id == "multi1" || (query == "ＥＰ０４" && h.row.id == "jp1")),
                "expected hit for query {query}"
            );
        }

        let turn1_hits = store.search("perspective", &all);
        assert_eq!(turn1_hits.len(), 1);
        assert_eq!(turn1_hits[0].row.id, "multi1");
        assert_eq!(turn1_hits[0].turn_index, Some(1));

        let honya_filter = ThreadFilter {
            project: Some("/shows/frieren".to_owned()),
            kind: Some(ThreadKind::Honya),
            pinned: Some(true),
            archived: Some(false),
        };
        let filtered = store.search("結界", &honya_filter);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].row.id, "jp1");

        let active_only = ThreadFilter {
            archived: Some(false),
            ..ThreadFilter::default()
        };
        assert!(store.search("ซับไตเติล", &active_only).is_empty());

        let (tx, rx) = mpsc::channel();
        assert!(store.search_async("フリーレン", all.clone(), move |hits| {
            let _ = tx.send(hits);
        }));
        let async_hits = rx.recv().expect("async fts hits");
        assert_eq!(async_hits.len(), 1);
        assert_eq!(async_hits[0].row.id, "jp1");

        let mut updated_jp1 = t_jp.clone();
        updated_jp1["items"] = serde_json::json!([
            { "kind": "user", "text": "新しい用語に変更" },
            { "kind": "text", "text": "星屑の魔法へ差し替えました。" }
        ]);
        assert!(store.save_snapshot("jp1", &serde_json::to_vec(&updated_jp1).unwrap()));
        assert!(store.search("魔王城", &all).is_empty());
        let new_hits = store.search("星屑", &all);
        assert_eq!(new_hits.len(), 1);
        assert_eq!(new_hits[0].row.id, "jp1");

        store.remove_thread("multi1");
        store.flush();
        assert!(store.search("ซับไตเติล", &all).is_empty());
        assert!(store.search("billboard", &all).is_empty());
        drop(store);

        let reopened = ThreadStore::open(&dir.path_str());
        assert!(reopened.search("ซับไตเติล", &all).is_empty());
        assert!(reopened.search("???", &all).is_empty());
        let persisted_hits = reopened.search("星屑", &all);
        assert_eq!(persisted_hits.len(), 1);
        assert_eq!(persisted_hits[0].row.id, "jp1");
        drop(reopened);

        fs::write(dir.0.join(FTS_FILE), b"{corrupt fts").expect("corrupt fts");
        let recovered = ThreadStore::open(&dir.path_str());
        let rebuilt_hits = recovered.search("星屑", &all);
        assert_eq!(rebuilt_hits.len(), 1);
        assert_eq!(rebuilt_hits[0].row.id, "jp1");
    }

    #[test]
    fn v1_save_and_remove_before_load_index_still_migrate_untouched_threads() {
        let dir = TempDir::new("v1-premature-bump");
        let t1_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "id": "t1",
            "title": "First",
            "renamed": false,
            "created": 1000,
            "updated": 2000,
            "mode": "auto",
            "items": [{ "kind": "user", "text": "Hello" }],
            "history": [],
            "files": ["ep01.ass"],
            "project": "/shows/s1"
        }))
        .unwrap();
        let t2_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "id": "t2",
            "title": "Untouched Child",
            "renamed": true,
            "created": 1000,
            "updated": 2100,
            "mode": "auto",
            "task": { "parent": "root01", "id": "sub1", "status": "done" },
            "items": [
                { "kind": "user", "text": "Turn zero" },
                { "kind": "text", "text": "Reply zero" },
                { "kind": "user", "text": "Turn one" },
                { "kind": "text", "text": "Migrated preview text" }
            ],
            "history": [],
            "files": ["ep02.ass"],
            "project": "/shows/s1"
        }))
        .unwrap();
        let t1_path = dir.0.join("t1.json");
        let t2_path = dir.0.join("t2.json");
        fs::write(&t1_path, &t1_bytes).unwrap();
        fs::write(&t2_path, &t2_bytes).unwrap();
        let (t1_len, t1_secs, t1_nanos) = file_stamp(&t1_path).unwrap();
        let (t2_len, t2_secs, t2_nanos) = file_stamp(&t2_path).unwrap();

        let v1_index = serde_json::json!({
            "version": 1,
            "threads": [
                {
                    "id": "t1", "title": "First", "renamed": false, "created": 1000,
                    "updated": 2000, "mode": "auto", "modelProvider": "", "modelId": "",
                    "files": ["ep01.ass"], "cost": 0.0, "costUnknown": false,
                    "contextTokens": 0, "cap": 2.0, "project": "/shows/s1", "taskJson": "",
                    "fileLen": t1_len, "fileMtimeSecs": t1_secs, "fileMtimeNanos": t1_nanos
                },
                {
                    "id": "t2", "title": "Untouched Child", "renamed": true, "created": 1000,
                    "updated": 2100, "mode": "auto", "modelProvider": "", "modelId": "",
                    "files": ["ep02.ass"], "cost": 0.0, "costUnknown": false,
                    "contextTokens": 0, "cap": 2.0, "project": "/shows/s1", "taskJson": "",
                    "fileLen": t2_len, "fileMtimeSecs": t2_secs, "fileMtimeNanos": t2_nanos
                }
            ]
        });
        fs::write(
            dir.0.join(INDEX_FILE),
            serde_json::to_vec(&v1_index).unwrap(),
        )
        .unwrap();

        {
            let store = ThreadStore::open(&dir.path_str());
            let mut t1_new: Value = serde_json::from_slice(&t1_bytes).unwrap();
            t1_new["version"] = serde_json::json!(2);
            t1_new["updated"] = serde_json::json!(2500);
            t1_new["turnCount"] = serde_json::json!(1);
            t1_new["preview"] = serde_json::json!("Old preview");
            assert!(store.save_snapshot("t1", &serde_json::to_vec(&t1_new).unwrap()));
        }

        let reopened = ThreadStore::open(&dir.path_str());
        let rows = reopened.load_index();
        let row_t2 = rows.iter().find(|r| r.id == "t2").expect("t2 row");
        assert_eq!(row_t2.preview, "Migrated preview text");
        assert_eq!(row_t2.turn_count, 2);
        assert_eq!(row_t2.parent_id.as_deref(), Some("root01"));

        let dir2 = TempDir::new("v1-remove-before-load");
        let d2_t1 = dir2.0.join("t1.json");
        let d2_t2 = dir2.0.join("t2.json");
        fs::write(&d2_t1, &t1_bytes).unwrap();
        fs::write(&d2_t2, &t2_bytes).unwrap();
        let (l1, s1, n1) = file_stamp(&d2_t1).unwrap();
        let (l2, s2, n2) = file_stamp(&d2_t2).unwrap();
        let mut idx2 = v1_index;
        idx2["threads"][0]["fileLen"] = serde_json::json!(l1);
        idx2["threads"][0]["fileMtimeSecs"] = serde_json::json!(s1);
        idx2["threads"][0]["fileMtimeNanos"] = serde_json::json!(n1);
        idx2["threads"][1]["fileLen"] = serde_json::json!(l2);
        idx2["threads"][1]["fileMtimeSecs"] = serde_json::json!(s2);
        idx2["threads"][1]["fileMtimeNanos"] = serde_json::json!(n2);
        fs::write(dir2.0.join(INDEX_FILE), serde_json::to_vec(&idx2).unwrap()).unwrap();

        {
            let store2 = ThreadStore::open(&dir2.path_str());
            store2.remove_thread("t1");
            store2.flush();
        }
        let reopened2 = ThreadStore::open(&dir2.path_str());
        let rows2 = reopened2.load_index();
        assert_eq!(rows2.len(), 1);
        assert_eq!(rows2[0].id, "t2");
        assert_eq!(rows2[0].preview, "Migrated preview text");
        assert_eq!(rows2[0].turn_count, 2);
    }

    #[test]
    fn fts_turn_index_aligns_with_user_turns_and_enforces_turn_bounds() {
        let dir = TempDir::new("fts-turn-index-and-bounds");
        let store = ThreadStore::open(&dir.path_str());

        let leading_and_empty = serde_json::json!({
            "version": 2,
            "id": "turns1",
            "title": "Compacted Branch",
            "renamed": true,
            "created": 1000,
            "updated": 3000,
            "mode": "auto",
            "files": ["ep04.ass"],
            "project": "/shows/frieren",
            "items": [
                { "kind": "compaction", "summary": "Earlier compacted backstory" },
                { "kind": "notice", "notice": "info" },
                { "kind": "user", "text": "" },
                { "kind": "user", "text": "Fix billboard perspective" },
                { "kind": "text", "text": "Adjusted neon quad." },
                { "kind": "user", "text": "Snap karaoke syllables" },
                { "kind": "text", "text": "Aligned all lyrics." }
            ],
            "history": []
        });
        assert!(store.save_snapshot("turns1", &serde_json::to_vec(&leading_and_empty).unwrap()));

        let all = ThreadFilter::default();
        let summary_hits = store.search("backstory", &all);
        assert_eq!(summary_hits.len(), 1);
        assert_eq!(summary_hits[0].turn_index, None);

        let turn1_hits = store.search("billboard", &all);
        assert_eq!(turn1_hits.len(), 1);
        assert_eq!(turn1_hits[0].turn_index, Some(1));

        let turn2_hits = store.search("syllables", &all);
        assert_eq!(turn2_hits.len(), 1);
        assert_eq!(turn2_hits[0].turn_index, Some(2));

        let mut large_items = Vec::new();
        for idx in 0..270usize {
            large_items.push(serde_json::json!({
                "kind": "user",
                "text": format!("turn_marker_{idx:03} dialogue line")
            }));
        }
        let bounded_doc = serde_json::json!({
            "version": 2,
            "id": "bounded1",
            "title": "Long Honya Thread",
            "renamed": true,
            "created": 1000,
            "updated": 4000,
            "mode": "auto",
            "files": ["ep12.ass"],
            "project": "/shows/frieren",
            "items": large_items,
            "history": []
        });
        assert!(store.save_snapshot("bounded1", &serde_json::to_vec(&bounded_doc).unwrap()));

        let recent_turn = store.search("turn_marker_269", &all);
        assert_eq!(recent_turn.len(), 1);
        assert_eq!(recent_turn[0].turn_index, Some(269));
        assert!(store.search("turn_marker_000", &all).is_empty());

        let han = |range: std::ops::Range<u32>| -> String {
            range.filter_map(|n| char::from_u32(0x4e00 + n)).collect()
        };
        let mut long_items: Vec<Value> = (0..4)
            .map(|part| {
                serde_json::json!({ "kind": "user", "text": han(part * 1500..(part + 1) * 1500) })
            })
            .collect();
        long_items.push(serde_json::json!({ "kind": "user", "text": "フリーレンの台詞" }));
        let long_thread = serde_json::json!({
            "version": 2,
            "id": "long1",
            "title": "Long Japanese Thread",
            "renamed": true,
            "created": 1000,
            "updated": 5000,
            "mode": "auto",
            "files": [],
            "project": "/shows/frieren",
            "items": long_items,
            "history": []
        });
        assert!(store.save_snapshot("long1", &serde_json::to_vec(&long_thread).unwrap()));
        let newest_words = store.search("フリーレン", &all);
        assert_eq!(newest_words.len(), 1);
        assert_eq!(newest_words[0].turn_index, Some(4));
    }

    #[test]
    fn removing_a_thread_before_any_search_leaves_none_of_its_text_on_disk() {
        let dir = TempDir::new("remove-scrubs-search-index");
        let secret = "billboard confession";
        let index_text = || fs::read_to_string(dir.0.join(FTS_FILE)).expect("search index");
        for (id, version) in [("current", 3), ("older", 2)] {
            let store = ThreadStore::open(&dir.path_str());
            let thread = v1_thread_json(id, secret, 2000);
            assert!(store.save_snapshot(id, thread.as_bytes()));
            assert_eq!(store.search(secret, &ThreadFilter::default()).len(), 1);
            drop(store);
            let index = index_text();
            assert!(index.contains(secret));
            let version = format!("\"version\":{version}");
            let stored = index.replacen("\"version\":3", &version, 1);
            fs::write(dir.0.join(FTS_FILE), stored).unwrap();

            let reopened = ThreadStore::open(&dir.path_str());
            reopened.remove_thread(id);
            reopened.flush();
            assert!(!index_text().contains(secret), "{id}");
        }
    }

    #[test]
    fn save_groups_drops_duplicate_ids() {
        let dir = TempDir::new("groups-duplicate-ids");
        let store = ThreadStore::open(&dir.path_str());
        let group = ThreadGroup {
            id: "custom-qc".to_owned(),
            name: "QC Pass".to_owned(),
            project_root: "/shows/frieren".to_owned(),
            linked_episode: None,
            auto_tuck: false,
            collapsed: false,
            sort_order: 10,
            created_at: 3500,
            updated_at: 3500,
        };
        assert!(store.save_groups(&[group.clone(), group.clone()]));
        assert_eq!(store.load_groups(), [group]);
    }
}

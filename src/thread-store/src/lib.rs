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
use std::fs::{self, File, OpenOptions};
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
const JOURNAL_SUFFIX: &str = ".journal.jsonl";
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
    pub const OFFERED: [Self; 4] = [Self::Ask, Self::Edit, Self::Plan, Self::Honya];

    pub fn is_offered(self) -> bool {
        Self::OFFERED.contains(&self)
    }

    pub fn next_offered(self) -> Self {
        let next = Self::OFFERED
            .iter()
            .position(|&mode| mode == self)
            .map_or(0, |at| (at + 1) % Self::OFFERED.len());
        Self::OFFERED[next]
    }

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadMetaPatch {
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    pub unread: Option<bool>,
    pub group_id: Option<Option<String>>,
    pub kind: Option<ThreadKind>,
    pub workflow_mode: Option<WorkflowMode>,
    pub title: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedThread {
    pub found: bool,
    pub json_bytes: Vec<u8>,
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

fn append_line(path: &Path, line_bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line_bytes)?;
    if !line_bytes.ends_with(b"\n") {
        file.write_all(b"\n")?;
    }
    file.flush()?;
    Ok(())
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

fn apply_journal_record(root: &mut Map<String, Value>, record: &Map<String, Value>) -> bool {
    let Some(op) = record.get("op").and_then(Value::as_str) else {
        return false;
    };
    match op {
        "snapshot" => {
            let Some(thread) = record.get("thread").and_then(Value::as_object) else {
                return false;
            };
            *root = thread.clone();
            true
        }
        "push_item" => {
            let Some(item) = record.get("item").cloned() else {
                return false;
            };
            let items = root
                .entry("items".to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            if !items.is_array() {
                *items = Value::Array(Vec::new());
            }
            if let Some(arr) = items.as_array_mut() {
                arr.push(item);
            }
            if let Some(updated) = record.get("updated") {
                root.insert("updated".to_owned(), updated.clone());
            }
            true
        }
        "set_item" => {
            let Some(index) = record.get("index").and_then(Value::as_u64) else {
                return false;
            };
            let Some(item) = record.get("item").cloned() else {
                return false;
            };
            let idx = index as usize;
            let items = root
                .entry("items".to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = items.as_array_mut() {
                if idx < arr.len() {
                    arr[idx] = item;
                } else if idx == arr.len() {
                    arr.push(item);
                } else {
                    return false;
                }
            } else {
                return false;
            }
            if let Some(updated) = record.get("updated") {
                root.insert("updated".to_owned(), updated.clone());
            }
            true
        }
        "push_history" => {
            let Some(message) = record.get("message").cloned() else {
                return false;
            };
            let history = root
                .entry("history".to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            if !history.is_array() {
                *history = Value::Array(Vec::new());
            }
            if let Some(arr) = history.as_array_mut() {
                arr.push(message);
            }
            true
        }
        "replace_history" => {
            let Some(history) = record.get("history").filter(|v| v.is_array()).cloned() else {
                return false;
            };
            root.insert("history".to_owned(), history);
            true
        }
        "meta" => {
            const ALLOWED_META_KEYS: &[&str] = &[
                "title",
                "renamed",
                "updated",
                "mode",
                "model",
                "files",
                "cost",
                "costUnknown",
                "contextTokens",
                "cap",
                "allowed",
                "project",
                "task",
                "pinned",
                "archived",
                "unread",
                "groupId",
                "kind",
                "workflowMode",
                "parentId",
                "forkedFromTurn",
                "turnCount",
                "preview",
                "swarmWorkers",
                "queuedMessages",
            ];
            for &key in ALLOWED_META_KEYS {
                if let Some(val) = record.get(key) {
                    if val.is_null()
                        && matches!(
                            key,
                            "model"
                                | "project"
                                | "task"
                                | "groupId"
                                | "parentId"
                                | "forkedFromTurn"
                        )
                    {
                        root.remove(key);
                    } else {
                        root.insert(key.to_owned(), val.clone());
                    }
                }
            }
            true
        }
        _ => false,
    }
}

/// Recovers a thread's JSON bytes from a base snapshot and an optional JSONL journal.
/// Corrupt or truncated journal lines stop replay cleanly without losing the base snapshot.
pub fn recover_thread_bytes(snapshot: &[u8], journal: &[u8]) -> Option<Vec<u8>> {
    let base_value = if snapshot.is_empty() {
        None
    } else {
        serde_json::from_slice::<Value>(snapshot)
            .ok()
            .filter(Value::is_object)
    };
    if journal.is_empty() {
        return base_value.map(|_| snapshot.to_vec());
    }
    let snapshot_updated = base_value
        .as_ref()
        .and_then(Value::as_object)
        .map(|o| i64_field(o, "updated"));

    let mut root: Option<Map<String, Value>> = base_value.and_then(|v| match v {
        Value::Object(map) => Some(map),
        _ => None,
    });
    let mut applied_any = false;
    let mut checked_base = false;

    for raw_line in journal.split(|&b| b == b'\n') {
        let trimmed = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(line_str) = std::str::from_utf8(trimmed) else {
            break;
        };
        let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line_str) else {
            break;
        };
        if !checked_base {
            checked_base = true;
            if let (Some(snap_u), Some(base_u)) = (
                snapshot_updated,
                record.get("baseUpdated").and_then(Value::as_i64),
            ) && base_u != snap_u
            {
                return Some(snapshot.to_vec());
            }
        }
        let Some(op) = record.get("op").and_then(Value::as_str) else {
            break;
        };
        if root.is_none() {
            if op == "snapshot" {
                let mut fresh = Map::new();
                if !apply_journal_record(&mut fresh, &record) {
                    break;
                }
                root = Some(fresh);
                applied_any = true;
                continue;
            }
            break;
        }
        if let Some(map) = root.as_mut() {
            if !apply_journal_record(map, &record) {
                break;
            }
            applied_any = true;
        }
    }

    if !applied_any {
        return if snapshot.is_empty() {
            None
        } else {
            root.map(|_| snapshot.to_vec())
        };
    }
    let final_map = root?;
    if str_field(&final_map, "id").is_empty() {
        return if !snapshot.is_empty() {
            Some(snapshot.to_vec())
        } else {
            None
        };
    }
    serde_json::to_vec(&Value::Object(final_map)).ok()
}

type SearchCallback = Box<dyn FnOnce(Vec<ThreadSearchHit>) + Send + 'static>;

enum GroupUpdate {
    Rename(String),
    SetCollapsed(bool),
    ToggleCollapsed,
    SetAutoTuck(bool),
}

enum WorkerOp {
    AppendJournal {
        id: String,
        line_bytes: Vec<u8>,
    },
    SaveSnapshot {
        id: String,
        json_bytes: Vec<u8>,
        done: Option<Sender<bool>>,
    },
    RemoveThread {
        id: String,
    },
    WriteIndex {
        entries: Vec<IndexEntry>,
    },
    PatchThreadMeta {
        id: String,
        patch: ThreadMetaPatch,
        now_ms: i64,
        done: Sender<bool>,
    },
    LoadGroups {
        reply: Sender<Vec<ThreadGroup>>,
    },
    SaveGroups {
        groups: Vec<ThreadGroup>,
        done: Option<Sender<bool>>,
    },
    CreateGroup {
        group: ThreadGroup,
        reply: Sender<Option<ThreadGroup>>,
    },
    UpdateGroup {
        group_id: String,
        update: GroupUpdate,
        now_ms: i64,
        reply: Sender<Option<ThreadGroup>>,
    },
    DeleteGroup {
        group_id: String,
        now_ms: i64,
        reply: Sender<bool>,
    },
    AutoGroupEpisodes {
        now_ms: i64,
        reply: Sender<EpisodeGroupingPlan>,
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

fn scan_thread_ids(folder: &Path) -> (HashSet<String>, HashSet<String>) {
    let mut json_ids = HashSet::new();
    let mut journal_ids = HashSet::new();
    let Ok(read_dir) = fs::read_dir(folder) else {
        return (json_ids, journal_ids);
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
        if let Some(id) = name.strip_suffix(JOURNAL_SUFFIX) {
            if is_valid_thread_id(id) {
                journal_ids.insert(id.to_owned());
            }
        } else if let Some(id) = name.strip_suffix(".json")
            && is_valid_thread_id(id)
        {
            json_ids.insert(id.to_owned());
        }
    }
    (json_ids, journal_ids)
}

fn apply_meta_patch(root: &mut Map<String, Value>, patch: &ThreadMetaPatch, now_ms: i64) {
    if let Some(pinned) = patch.pinned {
        root.insert("pinned".to_owned(), Value::Bool(pinned));
    }
    if let Some(archived) = patch.archived {
        root.insert("archived".to_owned(), Value::Bool(archived));
    }
    if let Some(unread) = patch.unread {
        root.insert("unread".to_owned(), Value::Bool(unread));
    }
    if let Some(ref group_id) = patch.group_id {
        match group_id {
            Some(gid) if is_valid_group_id(gid) => {
                root.insert("groupId".to_owned(), Value::String(gid.clone()));
            }
            None => {
                root.remove("groupId");
            }
            Some(gid) if gid.is_empty() => {
                root.remove("groupId");
            }
            Some(_) => {}
        }
    }
    if let Some(kind) = patch.kind {
        root.insert("kind".to_owned(), Value::String(kind.as_str().to_owned()));
    }
    if let Some(workflow_mode) = patch.workflow_mode {
        root.insert(
            "workflowMode".to_owned(),
            Value::String(workflow_mode.as_str().to_owned()),
        );
    }
    if let Some(ref title) = patch.title {
        root.insert("title".to_owned(), Value::String(title.clone()));
        root.insert("renamed".to_owned(), Value::Bool(true));
    }
    if now_ms > 0 {
        root.insert("updated".to_owned(), Value::from(now_ms));
    }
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
        let (json_ids, journal_ids) = scan_thread_ids(&self.folder);
        let mut all_ids = json_ids;
        all_ids.extend(journal_ids.iter().cloned());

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
            let has_journal = journal_ids.contains(&id);
            let stamp = file_stamp(&snap_path);

            let cached_entry = if !has_journal && !needs_migration {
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
                    .is_some_and(|fts| fts.matches_stamp(&id, st, has_journal))
            });

            if let Some(entry) = cached_entry
                && fts_fresh
            {
                rows_by_id.insert(id.clone(), entry.row.clone());
                next_entries.insert(id, entry);
                continue;
            }

            let snapshot = fs::read(&snap_path).unwrap_or_default();
            let journal = if has_journal {
                fs::read(self.folder.join(format!("{id}{JOURNAL_SUFFIX}"))).unwrap_or_default()
            } else {
                Vec::new()
            };
            let Some(bytes) = recover_thread_bytes(&snapshot, &journal) else {
                continue;
            };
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
                    .upsert_thread(&id, &value, eff_stamp, has_journal);
            }
            if !has_journal && let Some((len, secs, nanos)) = stamp {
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

    fn save_snapshot_inner(
        &mut self,
        id: &str,
        json_bytes: &[u8],
        persist_index_now: bool,
    ) -> bool {
        if !is_valid_thread_id(id) {
            return false;
        }
        let target = self.folder.join(format!("{id}.json"));
        if atomic_write(&target, json_bytes).is_err() {
            return false;
        }
        let _ = fs::remove_file(self.folder.join(format!("{id}{JOURNAL_SUFFIX}")));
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
                if persist_index_now {
                    persist_index(&self.folder, cache);
                }
                self.index_version = INDEX_VERSION;
            }
            if let Some(fts) = self.fts_index.as_mut() {
                fts.upsert_thread(id, &value, (len, secs, nanos), false);
            }
        }
        true
    }

    fn patch_thread_meta_inner(
        &mut self,
        id: &str,
        patch: &ThreadMetaPatch,
        now_ms: i64,
        persist_index_now: bool,
    ) -> bool {
        if !is_valid_thread_id(id) {
            return false;
        }
        if let Some(Some(ref gid)) = patch.group_id
            && !gid.is_empty()
            && !is_valid_group_id(gid)
        {
            return false;
        }
        let snap_path = self.folder.join(format!("{id}.json"));
        let journal_path = self.folder.join(format!("{id}{JOURNAL_SUFFIX}"));
        let snapshot = fs::read(&snap_path).unwrap_or_default();
        let journal = fs::read(&journal_path).unwrap_or_default();
        let Some(bytes) = recover_thread_bytes(&snapshot, &journal) else {
            return false;
        };
        let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
            return false;
        };
        let Some(obj) = value.as_object_mut() else {
            return false;
        };
        if str_field(obj, "id") != id {
            return false;
        }
        apply_meta_patch(obj, patch, now_ms);
        let Ok(out_bytes) = serde_json::to_vec(&value) else {
            return false;
        };
        self.save_snapshot_inner(id, &out_bytes, persist_index_now)
    }
}

fn worker_loop(folder: PathBuf, rx: mpsc::Receiver<WorkerOp>) {
    let mut state = WorkerState::new(folder);

    while let Ok(op) = rx.recv() {
        match op {
            WorkerOp::AppendJournal { id, line_bytes } => {
                if !is_valid_thread_id(&id) {
                    continue;
                }
                let journal_path = state.folder.join(format!("{id}{JOURNAL_SUFFIX}"));
                let _ = append_line(&journal_path, &line_bytes);
            }
            WorkerOp::SaveSnapshot {
                id,
                json_bytes,
                done,
            } => {
                let ok = state.save_snapshot_inner(&id, &json_bytes, true);
                if let Some(reply) = done {
                    let _ = reply.send(ok);
                }
            }
            WorkerOp::RemoveThread { id } => {
                if !is_valid_thread_id(&id) {
                    continue;
                }
                let _ = fs::remove_file(state.folder.join(format!("{id}.json")));
                let _ = fs::remove_file(state.folder.join(format!("{id}{JOURNAL_SUFFIX}")));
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
            WorkerOp::PatchThreadMeta {
                id,
                patch,
                now_ms,
                done,
            } => {
                let ok = state.patch_thread_meta_inner(&id, &patch, now_ms, true);
                let _ = done.send(ok);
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
                if let Some(reply) = done {
                    let _ = reply.send(ok);
                }
            }
            WorkerOp::CreateGroup { mut group, reply } => {
                group.name = group.name.trim().to_owned();
                if !is_valid_group_id(&group.id) || group.name.is_empty() {
                    let _ = reply.send(None);
                    continue;
                }
                let folder = state.folder.clone();
                let mut next = state.ensure_groups_loaded().clone();
                if next.iter().any(|g| g.id == group.id) {
                    let _ = reply.send(None);
                    continue;
                }
                if group.sort_order == 0 && !next.is_empty() {
                    group.sort_order = next
                        .iter()
                        .map(|g| g.sort_order)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                }
                next.push(group.clone());
                sort_groups(&mut next);
                let ok = persist_groups(&folder, &next);
                if ok {
                    state.groups_cache = Some(next);
                }
                let _ = reply.send(ok.then_some(group));
            }
            WorkerOp::UpdateGroup {
                group_id,
                update,
                now_ms,
                reply,
            } => {
                let folder = state.folder.clone();
                let mut next = state.ensure_groups_loaded().clone();
                let updated = if let Some(group) = next.iter_mut().find(|g| g.id == group_id) {
                    match update {
                        GroupUpdate::Rename(name) => {
                            let trimmed = name.trim();
                            if trimmed.is_empty() {
                                None
                            } else {
                                group.name = trimmed.to_owned();
                                Some(())
                            }
                        }
                        GroupUpdate::SetCollapsed(collapsed) => {
                            group.collapsed = collapsed;
                            Some(())
                        }
                        GroupUpdate::ToggleCollapsed => {
                            group.collapsed = !group.collapsed;
                            Some(())
                        }
                        GroupUpdate::SetAutoTuck(auto_tuck) => {
                            group.auto_tuck = auto_tuck;
                            Some(())
                        }
                    }
                    .map(|()| {
                        if now_ms > 0 {
                            group.updated_at = now_ms;
                        }
                        group.clone()
                    })
                } else {
                    None
                };
                if let Some(g) = updated {
                    sort_groups(&mut next);
                    let ok = persist_groups(&folder, &next);
                    if ok {
                        state.groups_cache = Some(next);
                    }
                    let _ = reply.send(ok.then_some(g));
                } else {
                    let _ = reply.send(None);
                }
            }
            WorkerOp::DeleteGroup {
                group_id,
                now_ms,
                reply,
            } => {
                let folder = state.folder.clone();
                let mut next = state.ensure_groups_loaded().clone();
                let before = next.len();
                next.retain(|g| g.id != group_id);
                let removed = if next.len() != before && persist_groups(&folder, &next) {
                    state.groups_cache = Some(next);
                    true
                } else {
                    false
                };
                if removed {
                    let rows = state.reconcile();
                    let unassign = ThreadMetaPatch {
                        group_id: Some(None),
                        ..ThreadMetaPatch::default()
                    };
                    let mut patched_any = false;
                    for row in rows.values() {
                        if row.group_id.as_deref() == Some(group_id.as_str())
                            && state.patch_thread_meta_inner(&row.id, &unassign, now_ms, false)
                        {
                            patched_any = true;
                        }
                    }
                    if patched_any && let Some(cache) = state.index_cache.as_ref() {
                        persist_index(&state.folder, cache);
                    }
                }
                let _ = reply.send(removed);
            }
            WorkerOp::AutoGroupEpisodes { now_ms, reply } => {
                let rows_map = state.reconcile();
                let rows: Vec<ThreadIndexRow> = rows_map.into_values().collect();
                let existing = state.ensure_groups_loaded().clone();
                let plan = plan_episode_auto_grouping(&rows, &existing, now_ms);
                if !plan.created_groups.is_empty() {
                    let folder = state.folder.clone();
                    let mut next = existing;
                    next.extend(plan.created_groups.iter().cloned());
                    sort_groups(&mut next);
                    if persist_groups(&folder, &next) {
                        state.groups_cache = Some(next);
                    } else {
                        let _ = reply.send(EpisodeGroupingPlan::default());
                        continue;
                    }
                }
                let mut patched_any = false;
                for (thread_id, group_id) in &plan.assignments {
                    let patch = ThreadMetaPatch {
                        group_id: Some(Some(group_id.clone())),
                        ..ThreadMetaPatch::default()
                    };
                    if state.patch_thread_meta_inner(thread_id, &patch, now_ms, false) {
                        patched_any = true;
                    }
                }
                if patched_any && let Some(cache) = state.index_cache.as_ref() {
                    persist_index(&state.folder, cache);
                }
                let _ = reply.send(plan);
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

    pub fn append_journal(&self, id: &str, record_json: &[u8]) -> bool {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) || record_json.is_empty() {
            return false;
        }
        if let Some(tx) = &self.tx {
            return tx
                .send(WorkerOp::AppendJournal {
                    id: id.to_owned(),
                    line_bytes: record_json.to_vec(),
                })
                .is_ok();
        }
        append_line(
            &self.folder.join(format!("{id}{JOURNAL_SUFFIX}")),
            record_json,
        )
        .is_ok()
    }

    pub fn save_snapshot(&self, id: &str, json_bytes: &[u8], sync: bool) -> bool {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) {
            return false;
        }
        if let Some(tx) = &self.tx {
            if sync {
                let (reply_tx, reply_rx) = mpsc::channel();
                if tx
                    .send(WorkerOp::SaveSnapshot {
                        id: id.to_owned(),
                        json_bytes: json_bytes.to_vec(),
                        done: Some(reply_tx),
                    })
                    .is_err()
                {
                    return false;
                }
                return reply_rx.recv().unwrap_or(false);
            }
            return tx
                .send(WorkerOp::SaveSnapshot {
                    id: id.to_owned(),
                    json_bytes: json_bytes.to_vec(),
                    done: None,
                })
                .is_ok();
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
        let _ = fs::remove_file(self.folder.join(format!("{id}{JOURNAL_SUFFIX}")));
    }

    pub fn patch_thread_meta(&self, id: &str, patch: ThreadMetaPatch, now_ms: i64) -> bool {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) {
            return false;
        }
        if let Some(Some(ref gid)) = patch.group_id
            && !gid.is_empty()
            && !is_valid_group_id(gid)
        {
            return false;
        }
        if let Some(tx) = &self.tx {
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx
                .send(WorkerOp::PatchThreadMeta {
                    id: id.to_owned(),
                    patch,
                    now_ms,
                    done: reply_tx,
                })
                .is_err()
            {
                return false;
            }
            return reply_rx.recv().unwrap_or(false);
        }
        false
    }

    pub fn set_pinned(&self, id: &str, pinned: bool, now_ms: i64) -> bool {
        self.patch_thread_meta(
            id,
            ThreadMetaPatch {
                pinned: Some(pinned),
                ..ThreadMetaPatch::default()
            },
            now_ms,
        )
    }

    pub fn set_archived(&self, id: &str, archived: bool, now_ms: i64) -> bool {
        self.patch_thread_meta(
            id,
            ThreadMetaPatch {
                archived: Some(archived),
                ..ThreadMetaPatch::default()
            },
            now_ms,
        )
    }

    pub fn set_unread(&self, id: &str, unread: bool, now_ms: i64) -> bool {
        self.patch_thread_meta(
            id,
            ThreadMetaPatch {
                unread: Some(unread),
                ..ThreadMetaPatch::default()
            },
            now_ms,
        )
    }

    pub fn assign_thread_group(&self, id: &str, group_id: Option<&str>, now_ms: i64) -> bool {
        let gid = match group_id.filter(|s| !s.is_empty()) {
            Some(s) if is_valid_group_id(s) => Some(s.to_owned()),
            Some(_) => return false,
            None => None,
        };
        self.patch_thread_meta(
            id,
            ThreadMetaPatch {
                group_id: Some(gid),
                ..ThreadMetaPatch::default()
            },
            now_ms,
        )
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

    pub fn save_groups(&self, groups: &[ThreadGroup], sync: bool) -> bool {
        if self.folder.as_os_str().is_empty() {
            return false;
        }
        if let Some(tx) = &self.tx {
            if sync {
                let (reply_tx, reply_rx) = mpsc::channel();
                if tx
                    .send(WorkerOp::SaveGroups {
                        groups: groups.to_vec(),
                        done: Some(reply_tx),
                    })
                    .is_err()
                {
                    return false;
                }
                return reply_rx.recv().unwrap_or(false);
            }
            return tx
                .send(WorkerOp::SaveGroups {
                    groups: groups.to_vec(),
                    done: None,
                })
                .is_ok();
        }
        persist_groups(&self.folder, groups)
    }

    pub fn create_group(&self, mut group: ThreadGroup) -> Option<ThreadGroup> {
        group.name = group.name.trim().to_owned();
        if self.folder.as_os_str().is_empty()
            || !is_valid_group_id(&group.id)
            || group.name.is_empty()
        {
            return None;
        }
        let tx = self.tx.as_ref()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerOp::CreateGroup {
            group,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub fn rename_group(&self, group_id: &str, name: &str, now_ms: i64) -> Option<ThreadGroup> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let tx = self.tx.as_ref()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerOp::UpdateGroup {
            group_id: group_id.to_owned(),
            update: GroupUpdate::Rename(trimmed.to_owned()),
            now_ms,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub fn set_group_collapsed(
        &self,
        group_id: &str,
        collapsed: bool,
        now_ms: i64,
    ) -> Option<ThreadGroup> {
        let tx = self.tx.as_ref()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerOp::UpdateGroup {
            group_id: group_id.to_owned(),
            update: GroupUpdate::SetCollapsed(collapsed),
            now_ms,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub fn toggle_group_collapsed(&self, group_id: &str, now_ms: i64) -> Option<bool> {
        let tx = self.tx.as_ref()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerOp::UpdateGroup {
            group_id: group_id.to_owned(),
            update: GroupUpdate::ToggleCollapsed,
            now_ms,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten().map(|g| g.collapsed)
    }

    pub fn set_group_auto_tuck(
        &self,
        group_id: &str,
        auto_tuck: bool,
        now_ms: i64,
    ) -> Option<ThreadGroup> {
        let tx = self.tx.as_ref()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerOp::UpdateGroup {
            group_id: group_id.to_owned(),
            update: GroupUpdate::SetAutoTuck(auto_tuck),
            now_ms,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    /// Deletes a group from `groups.json` and unassigns any threads pointing to it.
    pub fn delete_group(&self, group_id: &str, now_ms: i64) -> bool {
        let Some(tx) = &self.tx else {
            return false;
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx
            .send(WorkerOp::DeleteGroup {
                group_id: group_id.to_owned(),
                now_ms,
                reply: reply_tx,
            })
            .is_err()
        {
            return false;
        }
        reply_rx.recv().unwrap_or(false)
    }

    pub fn apply_episode_auto_grouping(&self, now_ms: i64) -> EpisodeGroupingPlan {
        let Some(tx) = &self.tx else {
            return EpisodeGroupingPlan::default();
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx
            .send(WorkerOp::AutoGroupEpisodes {
                now_ms,
                reply: reply_tx,
            })
            .is_err()
        {
            return EpisodeGroupingPlan::default();
        }
        reply_rx.recv().unwrap_or_default()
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

    pub fn load_thread(&self, id: &str) -> LoadedThread {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) {
            return LoadedThread {
                found: false,
                json_bytes: Vec::new(),
            };
        }
        self.flush();
        let snap_path = self.folder.join(format!("{id}.json"));
        let journal_path = self.folder.join(format!("{id}{JOURNAL_SUFFIX}"));
        let snapshot = fs::read(&snap_path).unwrap_or_default();
        let journal = fs::read(&journal_path).unwrap_or_default();
        match recover_thread_bytes(&snapshot, &journal) {
            Some(bytes) => {
                if let Ok(value) = serde_json::from_slice::<Value>(&bytes)
                    && let Some(row) = extract_index_row(&value)
                    && row.id == id
                {
                    return LoadedThread {
                        found: true,
                        json_bytes: bytes,
                    };
                }
                LoadedThread {
                    found: false,
                    json_bytes: Vec::new(),
                }
            }
            None => LoadedThread {
                found: false,
                json_bytes: Vec::new(),
            },
        }
    }

    pub fn load_index(&self) -> Vec<ThreadIndexRow> {
        if self.folder.as_os_str().is_empty() {
            return Vec::new();
        }
        self.flush();
        let (json_ids, journal_ids) = scan_thread_ids(&self.folder);
        let mut all_ids = json_ids;
        all_ids.extend(journal_ids.iter().cloned());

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
            let has_journal = journal_ids.contains(&id);
            let stamp = file_stamp(&snap_path);

            if !has_journal
                && !needs_migration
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
            let snapshot = fs::read(&snap_path).unwrap_or_default();
            let journal = if has_journal {
                fs::read(self.folder.join(format!("{id}{JOURNAL_SUFFIX}"))).unwrap_or_default()
            } else {
                Vec::new()
            };
            let Some(bytes) = recover_thread_bytes(&snapshot, &journal) else {
                continue;
            };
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
            if !has_journal && let Some((len, secs, nanos)) = stamp {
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
        assert!(store.save_snapshot("t1", original.as_bytes(), true));
        let on_disk = fs::read_to_string(dir.0.join("t1.json")).expect("read t1.json");
        assert_eq!(on_disk, original);
        let loaded = store.load_thread("t1");
        assert!(loaded.found);
        assert_eq!(loaded.json_bytes, original.as_bytes());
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
    fn crash_mid_journal_replays_committed_records() {
        let dir = TempDir::new("crash-mid-journal");
        let base = v1_thread_json("t1", "Initial", 2000);
        {
            let store = ThreadStore::open(&dir.path_str());
            assert!(store.save_snapshot("t1", base.as_bytes(), true));
            assert!(store.append_journal(
                "t1",
                br#"{"op":"push_item","baseUpdated":2000,"updated":2100,"item":{"kind":"tool","id":"c1","status":"running"}}"#
            ));
            assert!(store.append_journal(
                "t1",
                br#"{"op":"set_item","index":1,"updated":2200,"item":{"kind":"tool","id":"c1","status":"done","output":"ok"}}"#
            ));
            assert!(store.append_journal(
                "t1",
                br#"{"op":"push_history","message":{"author":"assistant","parts":[{"type":"text","text":"done"}]}}"#
            ));
            assert!(store.append_journal(
                "t1",
                br#"{"op":"meta","updated":2300,"cost":0.5,"contextTokens":1200}"#
            ));
            store.flush();
        }

        let reopened = ThreadStore::open(&dir.path_str());
        let rows = reopened.load_index();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].updated, 2300);
        assert!((rows[0].cost - 0.5).abs() < 1e-9);
        assert_eq!(rows[0].context_tokens, 1200);

        let loaded = reopened.load_thread("t1");
        assert!(loaded.found);
        let parsed: Value = serde_json::from_slice(&loaded.json_bytes).expect("valid json");
        assert_eq!(parsed["items"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["items"][1]["status"], "done");
        assert_eq!(parsed["history"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["updated"], 2300);
    }

    #[test]
    fn corrupt_or_truncated_journal_preserves_last_good_snapshot() {
        let dir = TempDir::new("corrupt-journal");
        let base = v1_thread_json("t1", "Last Good", 2000);
        fs::write(dir.0.join("t1.json"), &base).expect("write base");

        fs::write(dir.0.join("t1.journal.jsonl"), b"\xff\xfe{not json\n").expect("write bad");
        let store = ThreadStore::open(&dir.path_str());
        let loaded = store.load_thread("t1");
        assert!(loaded.found);
        assert_eq!(loaded.json_bytes, base.as_bytes());
        assert_eq!(fs::read_to_string(dir.0.join("t1.json")).unwrap(), base);

        fs::write(
            dir.0.join("t1.journal.jsonl"),
            b"{\"op\":\"meta\",\"baseUpdated\":2000,\"updated\":2050,\"cost\":0.3}\n{\"op\":\"push_item\",\"item\":{\"kind\":\"text\",\"tex",
        )
        .expect("write truncated");
        let recovered = store.load_thread("t1");
        assert!(recovered.found);
        let parsed: Value = serde_json::from_slice(&recovered.json_bytes).expect("valid json");
        assert_eq!(parsed["title"], "Last Good");
        assert_eq!(parsed["updated"], 2050);
        assert!((parsed["cost"].as_f64().unwrap() - 0.3).abs() < 1e-9);
        assert_eq!(parsed["items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn stale_journal_after_compaction_is_not_replayed_twice() {
        let dir = TempDir::new("stale-journal");
        let compacted = v1_thread_json("t1", "Compacted", 3000);
        fs::write(dir.0.join("t1.json"), &compacted).expect("write compacted");
        fs::write(
            dir.0.join("t1.journal.jsonl"),
            b"{\"op\":\"push_item\",\"baseUpdated\":2000,\"item\":{\"kind\":\"text\",\"text\":\"old\"}}\n",
        )
        .expect("write stale journal");

        let store = ThreadStore::open(&dir.path_str());
        let loaded = store.load_thread("t1");
        assert!(loaded.found);
        assert_eq!(loaded.json_bytes, compacted.as_bytes());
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
            assert!(!store.save_snapshot(bad, b"{}", true));
            assert!(!store.append_journal(bad, b"{}"));
            assert!(!store.load_thread(bad).found);
        }
    }

    #[test]
    fn drop_drains_queued_writes_cleanly() {
        let dir = TempDir::new("drop-drain");
        let payload = v1_thread_json("t9", "Queued", 4000);
        {
            let store = ThreadStore::open(&dir.path_str());
            assert!(store.save_snapshot("t9", payload.as_bytes(), false));
        }
        let on_disk = fs::read_to_string(dir.0.join("t9.json")).expect("t9.json written");
        assert_eq!(on_disk, payload);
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

        assert!(store.save_snapshot("jp1", &serde_json::to_vec(&t_jp).unwrap(), true));
        assert!(store.save_snapshot("jp2", &serde_json::to_vec(&t_jp_split).unwrap(), true));
        assert!(store.save_snapshot("multi1", &serde_json::to_vec(&t_multi).unwrap(), true));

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
            group_id: Some("grp-ep04".to_owned()),
            kind: Some(ThreadKind::Honya),
            pinned: Some(true),
            archived: Some(false),
            unread: Some(true),
            ..ThreadFilter::default()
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
        assert!(store.save_snapshot("jp1", &serde_json::to_vec(&updated_jp1).unwrap(), true));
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
    fn v1_save_and_remove_before_load_index_still_migrate_untouched_threads_and_journal_updates_preview()
     {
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
            assert!(store.save_snapshot("t1", &serde_json::to_vec(&t1_new).unwrap(), true));
        }

        let reopened = ThreadStore::open(&dir.path_str());
        let rows = reopened.load_index();
        let row_t2 = rows.iter().find(|r| r.id == "t2").expect("t2 row");
        assert_eq!(row_t2.preview, "Migrated preview text");
        assert_eq!(row_t2.turn_count, 2);
        assert_eq!(row_t2.parent_id.as_deref(), Some("root01"));

        assert!(reopened.append_journal(
            "t1",
            br#"{"op":"push_item","baseUpdated":2500,"updated":2600,"item":{"kind":"user","text":"Second prompt"}}"#
        ));
        assert!(reopened.append_journal(
            "t1",
            br#"{"op":"push_item","updated":2700,"item":{"kind":"text","text":"Fresh journal reply"}}"#
        ));
        let journal_rows = reopened.load_index();
        let row_t1 = journal_rows.iter().find(|r| r.id == "t1").expect("t1 row");
        assert_eq!(row_t1.turn_count, 2);
        assert_eq!(row_t1.preview, "Fresh journal reply");
        drop(reopened);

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
    fn fts_turn_index_aligns_with_user_turns_and_enforces_glossary_and_turn_bounds() {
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
        assert!(store.save_snapshot(
            "turns1",
            &serde_json::to_vec(&leading_and_empty).unwrap(),
            true
        ));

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
        let filler = "用語".repeat(2500);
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
            "glossary": [
                { "source": "星屑城", "target": "Starlight Castle" },
                { "source": filler, "target": "overflow" },
                { "source": "深淵魔王城", "target": "Abyss Castle" }
            ],
            "history": []
        });
        assert!(store.save_snapshot("bounded1", &serde_json::to_vec(&bounded_doc).unwrap(), true));

        let recent_turn = store.search("turn_marker_269", &all);
        assert_eq!(recent_turn.len(), 1);
        assert_eq!(recent_turn[0].turn_index, Some(269));
        assert!(store.search("turn_marker_000", &all).is_empty());

        let in_cap_glossary = store.search("星屑城", &all);
        assert_eq!(in_cap_glossary.len(), 1);
        assert_eq!(in_cap_glossary[0].row.id, "bounded1");
        assert!(store.search("深淵魔王城", &all).is_empty());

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
        assert!(store.save_snapshot("long1", &serde_json::to_vec(&long_thread).unwrap(), true));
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
            assert!(store.save_snapshot(id, thread.as_bytes(), true));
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
    fn episode_auto_grouping_tucking_and_group_crud_persist_across_restart() {
        let dir = TempDir::new("groups-lifecycle");
        let make_thread = |id: &str, file: &str, project: &str, updated: i64| {
            serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "id": id,
                "title": format!("Work on {id}"),
                "renamed": false,
                "created": 1000,
                "updated": updated,
                "mode": "auto",
                "files": [file],
                "project": project,
                "items": [{ "kind": "user", "text": "check" }],
                "history": []
            }))
            .unwrap()
        };

        let store = ThreadStore::open(&dir.path_str());
        assert!(store.save_snapshot(
            "t1",
            &make_thread("t1", "/shows/frieren/Ep04.ass", "/shows/frieren", 2000),
            true
        ));
        assert!(store.save_snapshot(
            "t2",
            &make_thread("t2", "ep04.ass", "/shows/frieren", 2100),
            true
        ));
        assert!(store.save_snapshot(
            "t3",
            &make_thread("t3", "ep05.ass", "/shows/frieren", 2200),
            true
        ));
        assert!(store.save_snapshot(
            "t4",
            &make_thread("t4", "ep04.ass", "/shows/other", 2300),
            true
        ));

        let plan1 = store.apply_episode_auto_grouping(3000);
        assert_eq!(plan1.created_groups.len(), 1);
        let ep4_gid = plan1.created_groups[0].id.clone();
        assert_eq!(
            plan1.created_groups[0].linked_episode.as_deref(),
            Some("ep04.ass")
        );
        assert!(plan1.created_groups[0].auto_tuck);
        assert_eq!(
            plan1.assignments,
            vec![
                ("t1".to_owned(), ep4_gid.clone()),
                ("t2".to_owned(), ep4_gid.clone()),
            ]
        );

        assert!(store.save_snapshot(
            "t5",
            &make_thread("t5", "EP04.ASS", "/shows/frieren", 3100),
            true
        ));
        let plan2 = store.apply_episode_auto_grouping(3200);
        assert!(plan2.created_groups.is_empty());
        assert_eq!(plan2.assignments, vec![("t5".to_owned(), ep4_gid.clone())]);

        assert!(store.set_pinned("t1", true, 3300));
        assert!(store.set_unread("t1", true, 3310));
        assert!(store.set_archived("t1", true, 3320));
        assert!(store.set_archived("t2", true, 3330));

        let rows_partial = store.load_index();
        let groups = store.load_groups();
        let ep4_group = groups.iter().find(|g| g.id == ep4_gid).unwrap();
        let members_partial: Vec<&ThreadIndexRow> = rows_partial
            .iter()
            .filter(|r| r.group_id.as_deref() == Some(ep4_gid.as_str()))
            .collect();
        assert_eq!(members_partial.len(), 3);
        assert!(!is_group_tucked(ep4_group, &members_partial));

        assert!(store.set_archived("t5", true, 3340));
        let rows_settled = store.load_index();
        let members_settled: Vec<&ThreadIndexRow> = rows_settled
            .iter()
            .filter(|r| r.group_id.as_deref() == Some(ep4_gid.as_str()))
            .collect();
        assert!(is_group_tucked(ep4_group, &members_settled));

        assert!(store.set_archived("t2", false, 3350));
        let rows_resurfaced = store.load_index();
        let members_resurfaced: Vec<&ThreadIndexRow> = rows_resurfaced
            .iter()
            .filter(|r| r.group_id.as_deref() == Some(ep4_gid.as_str()))
            .collect();
        assert!(!is_group_tucked(ep4_group, &members_resurfaced));

        let renamed = store
            .rename_group(&ep4_gid, "Episode 04 Production", 3400)
            .expect("rename group");
        assert_eq!(renamed.name, "Episode 04 Production");
        assert_eq!(store.toggle_group_collapsed(&ep4_gid, 3410), Some(true));

        let custom = store
            .create_group(ThreadGroup {
                id: "custom-qc".to_owned(),
                name: "  QC Pass  ".to_owned(),
                project_root: "/shows/frieren".to_owned(),
                linked_episode: None,
                auto_tuck: false,
                collapsed: false,
                sort_order: 10,
                created_at: 3500,
                updated_at: 3500,
            })
            .expect("create custom group");
        assert_eq!(custom.name, "QC Pass");
        assert!(
            store
                .create_group(ThreadGroup {
                    id: "blank-name".to_owned(),
                    name: "   ".to_owned(),
                    project_root: String::new(),
                    linked_episode: None,
                    auto_tuck: true,
                    collapsed: false,
                    sort_order: 0,
                    created_at: 3500,
                    updated_at: 3500,
                })
                .is_none()
        );
        assert!(!store.assign_thread_group("t3", Some("../escape"), 3505));
        assert!(store.assign_thread_group("t3", Some(&custom.id), 3510));
        let saved_ep4 = store
            .load_groups()
            .into_iter()
            .find(|g| g.id == ep4_gid)
            .unwrap();
        let dup_saved = store.save_groups(&[custom.clone(), custom.clone()], true);
        assert!(dup_saved);
        assert_eq!(store.load_groups().len(), 1);
        assert!(store.save_groups(&[saved_ep4, custom], true));
        drop(store);

        let reopened = ThreadStore::open(&dir.path_str());
        let persisted_groups = reopened.load_groups();
        assert_eq!(persisted_groups.len(), 2);
        let g_ep4 = persisted_groups.iter().find(|g| g.id == ep4_gid).unwrap();
        assert_eq!(g_ep4.name, "Episode 04 Production");
        assert!(g_ep4.collapsed);

        let rows_after = reopened.load_index();
        let row_t1 = rows_after.iter().find(|r| r.id == "t1").unwrap();
        assert!(row_t1.pinned);
        assert!(row_t1.archived);
        assert!(row_t1.unread);
        let row_t3 = rows_after.iter().find(|r| r.id == "t3").unwrap();
        assert_eq!(row_t3.group_id.as_deref(), Some("custom-qc"));

        assert!(reopened.delete_group(&ep4_gid, 3600));
        assert_eq!(reopened.load_groups().len(), 1);
        let rows_ungrouped = reopened.load_index();
        for tid in ["t1", "t2", "t5"] {
            let row = rows_ungrouped.iter().find(|r| r.id == tid).unwrap();
            assert_eq!(row.group_id, None);
        }
    }
}

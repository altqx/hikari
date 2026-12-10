#![forbid(unsafe_code)]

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
const SPEND_FILE: &str = "spend.json";
const JOURNAL_SUFFIX: &str = ".journal.jsonl";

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
        && id != "spend"
        && id != "index"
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

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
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
            ];
            for &key in ALLOWED_META_KEYS {
                if let Some(val) = record.get(key) {
                    if val.is_null() && matches!(key, "model" | "project" | "task") {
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

/// Recovers a thread's v1 JSON bytes from a base snapshot and an optional JSONL journal.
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

enum WriteOp {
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
    Flush(Sender<()>),
    Shutdown,
}

fn read_index_file(folder: &Path) -> HashMap<String, IndexEntry> {
    let mut map = HashMap::new();
    let Ok(bytes) = fs::read(folder.join(INDEX_FILE)) else {
        return map;
    };
    let Ok(parsed) = serde_json::from_slice::<IndexFile>(&bytes) else {
        return map;
    };
    if parsed.version != 1 {
        return map;
    }
    for entry in parsed.threads {
        if is_valid_thread_id(&entry.row.id) {
            map.insert(entry.row.id.clone(), entry);
        }
    }
    map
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
        version: 1,
        threads: list,
    };
    if let Ok(bytes) = serde_json::to_vec(&file) {
        let _ = atomic_write(&folder.join(INDEX_FILE), &bytes);
    }
}

fn worker_loop(folder: PathBuf, rx: mpsc::Receiver<WriteOp>) {
    let mut index_cache: Option<HashMap<String, IndexEntry>> = None;

    while let Ok(op) = rx.recv() {
        match op {
            WriteOp::AppendJournal { id, line_bytes } => {
                if !is_valid_thread_id(&id) {
                    continue;
                }
                let journal_path = folder.join(format!("{id}{JOURNAL_SUFFIX}"));
                let _ = append_line(&journal_path, &line_bytes);
            }
            WriteOp::SaveSnapshot {
                id,
                json_bytes,
                done,
            } => {
                let mut ok = false;
                if is_valid_thread_id(&id) {
                    let target = folder.join(format!("{id}.json"));
                    if atomic_write(&target, &json_bytes).is_ok() {
                        let _ = fs::remove_file(folder.join(format!("{id}{JOURNAL_SUFFIX}")));
                        if let Ok(value) = serde_json::from_slice::<Value>(&json_bytes)
                            && let Some(row) = extract_index_row(&value)
                            && row.id == id
                            && let Some((len, secs, nanos)) = file_stamp(&target)
                        {
                            let cache = index_cache.get_or_insert_with(|| read_index_file(&folder));
                            cache.insert(
                                id,
                                IndexEntry {
                                    row,
                                    file_len: len,
                                    file_mtime_secs: secs,
                                    file_mtime_nanos: nanos,
                                },
                            );
                            persist_index(&folder, cache);
                        }
                        ok = true;
                    }
                }
                if let Some(reply) = done {
                    let _ = reply.send(ok);
                }
            }
            WriteOp::RemoveThread { id } => {
                if !is_valid_thread_id(&id) {
                    continue;
                }
                let _ = fs::remove_file(folder.join(format!("{id}.json")));
                let _ = fs::remove_file(folder.join(format!("{id}{JOURNAL_SUFFIX}")));
                let cache = index_cache.get_or_insert_with(|| read_index_file(&folder));
                if cache.remove(&id).is_some() {
                    persist_index(&folder, cache);
                }
            }
            WriteOp::WriteIndex { entries } => {
                let mut map = HashMap::with_capacity(entries.len());
                for e in entries {
                    map.insert(e.row.id.clone(), e);
                }
                persist_index(&folder, &map);
                index_cache = Some(map);
            }
            WriteOp::Flush(reply) => {
                let _ = reply.send(());
            }
            WriteOp::Shutdown => break,
        }
    }
}

pub struct ThreadStore {
    folder: PathBuf,
    tx: Option<Sender<WriteOp>>,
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
        if tx.send(WriteOp::Flush(reply_tx)).is_ok() {
            let _ = reply_rx.recv();
        }
    }

    pub fn append_journal(&self, id: &str, record_json: &[u8]) -> bool {
        if self.folder.as_os_str().is_empty() || !is_valid_thread_id(id) || record_json.is_empty() {
            return false;
        }
        if let Some(tx) = &self.tx {
            return tx
                .send(WriteOp::AppendJournal {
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
                    .send(WriteOp::SaveSnapshot {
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
                .send(WriteOp::SaveSnapshot {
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
            let _ = tx.send(WriteOp::RemoveThread { id: id.to_owned() });
            return;
        }
        let _ = fs::remove_file(self.folder.join(format!("{id}.json")));
        let _ = fs::remove_file(self.folder.join(format!("{id}{JOURNAL_SUFFIX}")));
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
        let Ok(read_dir) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };

        let mut json_ids = HashSet::new();
        let mut journal_ids = HashSet::new();
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == INDEX_FILE || name == SPEND_FILE || name.starts_with('.') {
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

        let mut all_ids = json_ids.clone();
        all_ids.extend(journal_ids.iter().cloned());

        let index_path = self.folder.join(INDEX_FILE);
        let had_index = index_path.is_file();
        let cached = read_index_file(&self.folder);
        let mut dirty = !had_index && !all_ids.is_empty();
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
                let _ = tx.send(WriteOp::WriteIndex {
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
            let _ = tx.send(WriteOp::Shutdown);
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
        for bad in ["", "../escape", "a/b", "spend", "index", "t1.json"] {
            assert!(!is_valid_thread_id(bad));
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
}

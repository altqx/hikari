use crate::policy::{AgentMode, agent_mode_from_id, agent_mode_id, string_at};
use crate::providers::ModelRef;
use crate::tasks::{AgentTask, task_from_json, task_to_json};
use hikari_thread_store::{ThreadIndexRow, ThreadStore};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct AgentThread {
    pub id: String,
    pub title: String,
    pub renamed: bool,
    pub created: i64,
    pub updated: i64,
    pub mode: AgentMode,
    pub model: Option<ModelRef>,
    pub history: Vec<Value>,
    pub items: Vec<Value>,
    pub files: Vec<String>,
    pub cost: f64,
    pub cost_unknown: bool,
    pub context_tokens: i64,
    pub cap: f64,
    pub allowed: BTreeSet<String>,
    pub project: String,
    pub task: Option<AgentTask>,
}

impl Default for AgentThread {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            renamed: false,
            created: 0,
            updated: 0,
            mode: AgentMode::Auto,
            model: None,
            history: Vec::new(),
            items: Vec::new(),
            files: Vec::new(),
            cost: 0.0,
            cost_unknown: false,
            context_tokens: 0,
            cap: 0.0,
            allowed: BTreeSet::new(),
            project: String::new(),
            task: None,
        }
    }
}

impl AgentThread {
    pub fn to_json(&self) -> Value {
        let allowed: Vec<&str> = self.allowed.iter().map(String::as_str).collect();
        let mut out = json!({
            "version": 1,
            "id": self.id,
            "title": self.title,
            "renamed": self.renamed,
            "created": self.created,
            "updated": self.updated,
            "mode": agent_mode_id(self.mode),
            "history": self.history,
            "items": self.items,
            "files": self.files,
            "cost": self.cost,
            "costUnknown": self.cost_unknown,
            "contextTokens": self.context_tokens,
            "cap": self.cap,
            "allowed": allowed,
        });
        let obj = out.as_object_mut().expect("object");
        if let Some(model) = &self.model {
            obj.insert(
                "model".to_owned(),
                json!({"providerId": model.provider_id, "model": model.model_id}),
            );
        }
        if !self.project.is_empty() {
            obj.insert("project".to_owned(), Value::String(self.project.clone()));
        }
        if let Some(task) = &self.task {
            obj.insert("task".to_owned(), task_to_json(task));
        }
        out
    }

    pub fn from_json(json: &Value) -> Option<Self> {
        if !json.is_object() {
            return None;
        }
        let id = string_at(json, "id");
        if id.is_empty() {
            return None;
        }
        let number = |key: &str| json.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let flag = |key: &str| json.get(key).and_then(Value::as_bool).unwrap_or(false);

        let model = json.get("model").filter(|m| m.is_object()).and_then(|m| {
            let provider = string_at(m, "providerId");
            (!provider.is_empty()).then(|| ModelRef::new(provider, string_at(m, "model")))
        });

        let history = json
            .get("history")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut items = json
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item in &mut items {
            let kind = string_at(item, "kind");
            let status = string_at(item, "status");
            if (kind == "script" || kind == "install")
                && (status == "open" || status == "running")
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("status".to_owned(), Value::String("withdrawn".to_owned()));
            }
        }

        let files = json
            .get("files")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let allowed = json
            .get("allowed")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let task = json.get("task").and_then(task_from_json);

        Some(Self {
            id: id.to_owned(),
            title: string_at(json, "title").to_owned(),
            renamed: flag("renamed"),
            created: number("created") as i64,
            updated: number("updated") as i64,
            mode: agent_mode_from_id(string_at(json, "mode")).unwrap_or(AgentMode::Auto),
            model,
            history,
            items,
            files,
            cost: number("cost"),
            cost_unknown: flag("costUnknown"),
            context_tokens: number("contextTokens") as i64,
            cap: number("cap"),
            allowed,
            project: string_at(json, "project").to_owned(),
            task,
        })
    }
}

pub struct ThreadRepository {
    folder: PathBuf,
    store: ThreadStore,
    spend: BTreeMap<String, f64>,
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// The UTC calendar day of `ms` since the Unix epoch, as `YYYY-MM-DD`.
pub fn iso_day_of_ms(ms: i64) -> String {
    let (y, m, d) = civil_from_days(ms.div_euclid(86_400_000));
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

fn iso_day_minus(iso_day: &str, days: i64) -> Option<String> {
    let mut parts = iso_day.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let shifted = days_from_civil(year, month, day) - days;
    let (y, m, d) = civil_from_days(shifted);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

impl ThreadRepository {
    pub fn open(folder: impl AsRef<Path>) -> Self {
        let folder = folder.as_ref().to_path_buf();
        let store = ThreadStore::open(&folder.to_string_lossy());
        let mut spend = BTreeMap::new();
        if let Ok(raw) = fs::read(folder.join("spend.json"))
            && let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&raw)
        {
            for (k, v) in map {
                if let Some(n) = v.as_f64() {
                    spend.insert(k, n);
                }
            }
        }
        Self {
            folder,
            store,
            spend,
        }
    }

    pub fn load_index(&self) -> Vec<ThreadIndexRow> {
        self.store.load_index()
    }

    pub fn load_thread(&self, id: &str) -> Option<AgentThread> {
        let loaded = self.store.load_thread(id);
        if !loaded.found {
            return None;
        }
        let parsed: Value = serde_json::from_slice(&loaded.json_bytes).ok()?;
        let thread = AgentThread::from_json(&parsed)?;
        (thread.id == id).then_some(thread)
    }

    pub fn load_all(&self) -> Vec<AgentThread> {
        self.load_index()
            .into_iter()
            .filter_map(|row| self.load_thread(&row.id))
            .collect()
    }

    pub fn save(&self, thread: &AgentThread) -> bool {
        let Ok(bytes) = serde_json::to_vec(&thread.to_json()) else {
            return false;
        };
        self.store.save_snapshot(&thread.id, &bytes, true)
    }

    pub fn append_journal(&self, id: &str, record: &Value) -> bool {
        let Ok(bytes) = serde_json::to_vec(record) else {
            return false;
        };
        self.store.append_journal(id, &bytes)
    }

    pub fn remove(&self, id: &str) {
        self.store.remove_thread(id);
        self.store.flush();
    }

    pub fn spent_on(&self, iso_day: &str) -> f64 {
        self.spend.get(iso_day).copied().unwrap_or(0.0)
    }

    pub fn spend(&mut self, iso_day: &str, dollars: f64) {
        *self.spend.entry(iso_day.to_owned()).or_insert(0.0) += dollars;
        if let Some(latest) = self.spend.keys().next_back().cloned()
            && let Some(oldest) = iso_day_minus(&latest, 31)
        {
            self.spend.retain(|k, _| k.as_str() >= oldest.as_str());
        }
        if self.folder.as_os_str().is_empty() || fs::create_dir_all(&self.folder).is_err() {
            return;
        }
        let mut obj = Map::new();
        for (k, &v) in &self.spend {
            obj.insert(k.clone(), json!(v));
        }
        if let Ok(bytes) = serde_json::to_vec(&Value::Object(obj)) {
            let target = self.folder.join("spend.json");
            let tmp = self
                .folder
                .join(format!(".spend.json.tmp.{}", std::process::id()));
            if fs::write(&tmp, &bytes).is_ok() {
                let _ = fs::rename(&tmp, &target);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "hikari-ai-thread-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn agent_thread_store_thread_and_days_spending_survive_restart() {
        let dir = TempDir::new("restart");
        let folder = dir.0.join("threads");

        let thread = AgentThread {
            id: "t1".to_owned(),
            title: "Fix the timing".to_owned(),
            mode: AgentMode::Manual,
            model: Some(ModelRef::new("or", "m")),
            history: vec![json!({"author": "user", "parts": []})],
            items: vec![json!({"kind": "user", "text": "Fix"})],
            cost: 0.25,
            cap: 2.0,
            allowed: BTreeSet::from(["commands.run:GLOBAL_UNDO".to_owned()]),
            project: "/work/Frieren S2".to_owned(),
            ..AgentThread::default()
        };

        {
            let mut store = ThreadRepository::open(&folder);
            assert!(store.save(&thread));
            store.spend("2026-05-01", 1.00);
            store.spend("2026-06-15", 0.25);
            store.spend("2026-06-15", 0.50);
        }

        let reopened = ThreadRepository::open(&folder);
        let loaded = reopened.load_all();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "t1");
        assert_eq!(loaded[0].title, "Fix the timing");
        assert_eq!(loaded[0].mode, AgentMode::Manual);
        assert_eq!(loaded[0].model, Some(ModelRef::new("or", "m")));
        assert!((loaded[0].cost - 0.25).abs() < 1e-12);
        assert!((loaded[0].cap - 2.0).abs() < 1e-12);
        assert!(loaded[0].allowed.contains("commands.run:GLOBAL_UNDO"));
        assert_eq!(loaded[0].project, "/work/Frieren S2");
        assert!((reopened.spent_on("2026-06-15") - 0.75).abs() < 1e-12);
        assert!((reopened.spent_on("2026-05-01") - 0.0).abs() < 1e-12);
    }
}

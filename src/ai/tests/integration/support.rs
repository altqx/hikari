use hikari_ai::features::AiSettingsStore;
use hikari_ai::providers::{Config, ConfigStore, KeyError, KeyStore};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::updater::SidecarInstall;
use hikari_ai::{AiApiHost, ApiCaller, ApiError};
use hikari_settings::{MemoryStorage, SettingValue};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct MemConfig(pub Config);

impl ConfigStore for MemConfig {
    fn load(&self) -> Config {
        self.0.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0 = config.clone();
        true
    }
}

#[derive(Default)]
pub struct MemKeys(pub HashMap<String, String>);

impl KeyStore for MemKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.0.get(id).cloned().ok_or(KeyError::NotFound)
    }
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0.insert(id.to_owned(), key.to_owned());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.remove(id);
        Ok(())
    }
}

pub fn new_settings() -> Arc<Mutex<AiSettingsStore>> {
    Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())))
}

pub fn set(settings: &Mutex<AiSettingsStore>, id: &str, value: impl Into<SettingValue>) {
    settings.lock().unwrap().set(id, value).unwrap();
}

struct NoopApi;

impl AiApiHost for NoopApi {
    fn call(&self, _caller: &ApiCaller, _method: &str, _params: Value) -> Result<Value, ApiError> {
        Ok(json!({ "ok": true }))
    }
}

pub fn spawn_fake_host(dir: &Path) -> AiSidecarHost {
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        arguments: vec!["--build-id".to_owned(), "test".to_owned()],
        working_directory: Some(dir.join("work")),
        build_id: "test".to_owned(),
        hikari_api_version: 1,
        shutdown_ms: 500,
        ..SidecarOptions::default()
    };
    AiSidecarHost::new(
        opts,
        Some(Arc::new(NoopApi)),
        ApiCaller::new("ai", "AI", false),
    )
}

pub fn local_sidecar() -> SidecarInstall {
    SidecarInstall {
        version: "1.0.0-local".to_owned(),
        runtime: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        bundle: PathBuf::new(),
        packages: BTreeMap::new(),
    }
}

pub fn string_at<'a>(object: &'a Value, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or("")
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

pub fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("hikari-ai-{label}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).expect("temp dir");
    p
}

pub fn wait_for(mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    pred()
}

use crate::providers::{
    Capabilities, Config, ConfigStore, Model, ModelRef, Price, Provider, preset_from_id, preset_id,
    role_from_id, role_id, wire_from_id, wire_id,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn capabilities_to_json(c: Capabilities) -> Value {
    json!({
        "tools": c.tools,
        "vision": c.vision,
        "video": c.video,
        "audio": c.audio,
        "reasoning": c.reasoning,
        "fast": c.fast,
    })
}

fn capabilities_from_json(v: &Value) -> Capabilities {
    Capabilities {
        tools: v.get("tools").and_then(Value::as_bool).unwrap_or(false),
        vision: v.get("vision").and_then(Value::as_bool).unwrap_or(false),
        video: v.get("video").and_then(Value::as_bool).unwrap_or(false),
        audio: v.get("audio").and_then(Value::as_bool).unwrap_or(false),
        reasoning: v.get("reasoning").and_then(Value::as_bool).unwrap_or(false),
        fast: v.get("fast").and_then(Value::as_bool).unwrap_or(false),
    }
}

/// JSON file store for AI provider configuration (never writes API keys).
pub struct JsonConfigStore {
    path: PathBuf,
}

impl JsonConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ConfigStore for JsonConfigStore {
    fn load(&self) -> Config {
        let Ok(bytes) = fs::read(&self.path) else {
            return Config::default();
        };
        let Ok(root) = serde_json::from_slice::<Value>(&bytes) else {
            return Config::default();
        };
        let mut config = Config::default();
        if let Some(arr) = root.get("providers").and_then(Value::as_array) {
            for item in arr {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let preset = obj
                    .get("preset")
                    .and_then(Value::as_str)
                    .and_then(preset_from_id);
                let wire = obj
                    .get("wire")
                    .and_then(Value::as_str)
                    .and_then(wire_from_id);
                let id = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let (Some(preset), Some(wire)) = (preset, wire) else {
                    continue;
                };
                if id.is_empty() {
                    continue;
                }
                let mut models = Vec::new();
                if let Some(marr) = obj.get("models").and_then(Value::as_array) {
                    for mv in marr {
                        let Some(m) = mv.as_object() else {
                            continue;
                        };
                        let capabilities = m.get("capabilities").map(capabilities_from_json);
                        let price = m.get("price").and_then(Value::as_object).map(|p| Price {
                            input: p.get("input").and_then(Value::as_f64).unwrap_or(0.0),
                            output: p.get("output").and_then(Value::as_f64).unwrap_or(0.0),
                            cached_input: p.get("cachedInput").and_then(Value::as_f64),
                            cache_write: p.get("cacheWrite").and_then(Value::as_f64),
                            cache_write_hour: p.get("cacheWriteHour").and_then(Value::as_f64),
                        });
                        models.push(Model {
                            id: m.get("id").and_then(Value::as_str).unwrap_or("").to_owned(),
                            name: m
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            capabilities,
                            price,
                            context_tokens: m.get("contextTokens").and_then(Value::as_i64),
                        });
                    }
                }
                let mut capability_overrides = BTreeMap::new();
                if let Some(ov) = obj.get("capabilityOverrides").and_then(Value::as_object) {
                    for (k, v) in ov {
                        capability_overrides.insert(k.clone(), capabilities_from_json(v));
                    }
                }
                config.providers.push(Provider {
                    id,
                    name: obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    preset,
                    wire,
                    base_url: obj
                        .get("baseUrl")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    needs_key: obj.get("needsKey").and_then(Value::as_bool).unwrap_or(true),
                    signed_in: obj
                        .get("signedIn")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    defaults: obj
                        .get("defaults")
                        .map(capabilities_from_json)
                        .unwrap_or_default(),
                    models,
                    capability_overrides,
                });
            }
        }
        if let Some(roles) = root.get("roles").and_then(Value::as_object) {
            for (k, v) in roles {
                if let Some(role) = role_from_id(k) {
                    let provider_id = v
                        .get("provider")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let model_id = v
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    config
                        .roles
                        .insert(role, ModelRef::new(provider_id, model_id));
                }
            }
        }
        config
    }

    fn save(&mut self, config: &Config) -> bool {
        if config.providers.is_empty() {
            if self.path.exists() {
                let _ = fs::remove_file(&self.path);
            }
            return true;
        }
        let mut providers = Vec::with_capacity(config.providers.len());
        for p in &config.providers {
            let mut models = Vec::with_capacity(p.models.len());
            for m in &p.models {
                let mut mobj = Map::new();
                mobj.insert("id".to_owned(), json!(m.id));
                mobj.insert("name".to_owned(), json!(m.name));
                if let Some(c) = m.capabilities {
                    mobj.insert("capabilities".to_owned(), capabilities_to_json(c));
                }
                if let Some(pr) = m.price {
                    let mut pobj = Map::new();
                    pobj.insert("input".to_owned(), json!(pr.input));
                    pobj.insert("output".to_owned(), json!(pr.output));
                    if let Some(v) = pr.cached_input {
                        pobj.insert("cachedInput".to_owned(), json!(v));
                    }
                    if let Some(v) = pr.cache_write {
                        pobj.insert("cacheWrite".to_owned(), json!(v));
                    }
                    if let Some(v) = pr.cache_write_hour {
                        pobj.insert("cacheWriteHour".to_owned(), json!(v));
                    }
                    mobj.insert("price".to_owned(), Value::Object(pobj));
                }
                if let Some(ctx) = m.context_tokens {
                    mobj.insert("contextTokens".to_owned(), json!(ctx));
                }
                models.push(Value::Object(mobj));
            }
            let mut overrides = Map::new();
            for (k, &v) in &p.capability_overrides {
                overrides.insert(k.clone(), capabilities_to_json(v));
            }
            providers.push(json!({
                "id": p.id,
                "name": p.name,
                "preset": preset_id(p.preset),
                "wire": wire_id(p.wire),
                "baseUrl": p.base_url,
                "needsKey": p.needs_key,
                "signedIn": p.signed_in,
                "defaults": capabilities_to_json(p.defaults),
                "models": models,
                "capabilityOverrides": Value::Object(overrides),
            }));
        }
        let mut roles = Map::new();
        for (&role, mref) in &config.roles {
            roles.insert(
                role_id(role).to_owned(),
                json!({ "provider": mref.provider_id, "model": mref.model_id }),
            );
        }
        let root = json!({
            "version": 1,
            "providers": providers,
            "roles": Value::Object(roles),
        });
        let Ok(payload) = serde_json::to_vec_pretty(&root) else {
            return false;
        };
        if let Some(parent) = self.path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return false;
        }
        let tmp = self.path.with_extension("json.tmp");
        let write_ok = fs::File::create(&tmp)
            .and_then(|mut f| {
                f.write_all(&payload)?;
                f.flush()
            })
            .is_ok();
        if !write_ok {
            let _ = fs::remove_file(&tmp);
            return false;
        }
        if fs::rename(&tmp, &self.path).is_err() {
            let _ = fs::remove_file(&self.path);
            if fs::rename(&tmp, &self.path).is_err() {
                let _ = fs::remove_file(&tmp);
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{KeyError, KeyStore, Preset, Providers, Role, preset_provider};
    use std::collections::HashMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Default)]
    struct MemKeys(HashMap<String, String>);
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

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "hikari-cfg-{}-{}-{}",
                tag,
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ))
            .join("ai.json")
    }

    #[test]
    fn ai_config_store_keeps_everything_but_key() {
        let path = temp_path("roundtrip");
        let secret = "sk-never-in-config-file";
        let mut providers = Providers::new(JsonConfigStore::new(&path), MemKeys::default());
        let mut p = preset_provider(Preset::OpenAI, "oa", "OpenAI");
        p.signed_in = true;
        p.models = vec![Model {
            id: "gpt-5".to_owned(),
            name: "GPT 5".to_owned(),
            capabilities: Some(Capabilities {
                tools: true,
                vision: true,
                video: false,
                ..Capabilities::default()
            }),
            price: Some(Price {
                input: 1.5,
                output: 6.0,
                cached_input: Some(0.4),
                cache_write: Some(2.0),
                cache_write_hour: Some(3.0),
            }),
            context_tokens: Some(200_000),
        }];
        providers.add(p, secret).unwrap();
        providers.set_capabilities(
            "oa",
            "gpt-5",
            Capabilities {
                tools: false,
                vision: true,
                video: true,
                ..Capabilities::default()
            },
        );
        providers.assign(Role::Translator, ModelRef::new("oa", "gpt-5"));

        let raw = fs::read_to_string(&path).expect("config written");
        assert!(!raw.contains(secret));

        let reloaded = JsonConfigStore::new(&path).load();
        assert_eq!(&reloaded, providers.config());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn ai_config_store_without_provider_writes_no_file() {
        let path = temp_path("empty");
        let mut store = JsonConfigStore::new(&path);
        assert!(store.save(&Config::default()));
        assert!(!path.exists());
        assert!(store.load().providers.is_empty());
    }
}

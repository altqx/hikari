use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hikari_plugin_protocol::manifest::Manifest;
use hikari_seams::CredentialStore;
use serde_json::{Map, Value};

pub const CREDENTIAL_SERVICE: &str = "hikarisub";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretChange {
    pub plugin_id: String,
    pub setting: String,
}

/// Per-plugin secret manager backed by `hikari_seams::CredentialStore`.
pub struct PluginSecrets {
    store: Arc<dyn CredentialStore>,
    loaded: HashSet<(String, String)>,
    values: HashMap<(String, String), Option<String>>,
    changes: Vec<SecretChange>,
    write_failures: Vec<(String, String, String)>,
}

impl PluginSecrets {
    pub fn new(store: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            loaded: HashSet::new(),
            values: HashMap::new(),
            changes: Vec::new(),
            write_failures: Vec::new(),
        }
    }

    pub fn keychain_name(plugin_id: &str, setting: &str) -> String {
        format!("plugin/{plugin_id}/{setting}")
    }

    pub fn keychain_name_with_prefix(prefix: &str, setting: &str) -> String {
        format!("{prefix}{setting}")
    }

    pub fn has_keychain(&self) -> bool {
        !self.store.is_noop()
    }

    pub fn take_changes(&mut self) -> Vec<SecretChange> {
        std::mem::take(&mut self.changes)
    }

    pub fn take_write_failures(&mut self) -> Vec<(String, String, String)> {
        std::mem::take(&mut self.write_failures)
    }

    /// Reads each secret setting declared in `manifest` at most once from the credential store.
    pub fn load(&mut self, manifest: &Manifest) {
        self.load_with_prefix(manifest, &format!("plugin/{}/", manifest.id));
    }

    pub fn load_with_prefix(&mut self, manifest: &Manifest, prefix: &str) {
        for setting in &manifest.settings {
            if !setting.secret() {
                continue;
            }
            let key = (manifest.id.clone(), setting.id.clone());
            if !self.loaded.insert(key.clone()) {
                continue;
            }
            let account = Self::keychain_name_with_prefix(prefix, &setting.id);
            let value = self.store.read(CREDENTIAL_SERVICE, &account).ok().flatten();
            if value.is_some() {
                self.changes.push(SecretChange {
                    plugin_id: manifest.id.clone(),
                    setting: setting.id.clone(),
                });
            }
            self.values.insert(key, value);
        }
    }

    /// Returns a copy of `settings` with every declared secret filled from cache (or `null`).
    pub fn fill(
        &self,
        manifest: &Manifest,
        mut settings: Map<String, Value>,
    ) -> Map<String, Value> {
        for setting in &manifest.settings {
            if !setting.secret() {
                continue;
            }
            let val = self
                .text(&manifest.id, &setting.id)
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null);
            settings.insert(setting.id.clone(), val);
        }
        settings
    }

    pub fn text(&self, plugin_id: &str, setting: &str) -> Option<&str> {
        self.values
            .get(&(plugin_id.to_owned(), setting.to_owned()))
            .and_then(|v| v.as_deref())
    }

    /// Stores a string secret, or removes it when `value` is `null` or `""`.
    pub fn set(&mut self, plugin_id: &str, setting: &str, value: &Value) -> Result<(), String> {
        self.set_with_prefix(plugin_id, &format!("plugin/{plugin_id}/"), setting, value)
    }

    pub fn set_with_prefix(
        &mut self,
        plugin_id: &str,
        prefix: &str,
        setting: &str,
        value: &Value,
    ) -> Result<(), String> {
        if self.store.is_noop() {
            return Err("no system keychain is available".to_owned());
        }
        let next: Option<String> = match value {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::String(s) => Some(s.clone()),
            _ => return Err("secret settings must be text or null".to_owned()),
        };

        let key = (plugin_id.to_owned(), setting.to_owned());
        let account = Self::keychain_name_with_prefix(prefix, setting);
        let previous = self.values.get(&key).cloned().flatten();

        let write_result = match &next {
            Some(secret) => self.store.write(CREDENTIAL_SERVICE, &account, secret),
            None => self.store.remove(CREDENTIAL_SERVICE, &account).map(|_| ()),
        };
        if let Err(err) = write_result {
            self.values.insert(key, previous);
            let msg = err.to_string();
            self.write_failures
                .push((plugin_id.to_owned(), setting.to_owned(), msg.clone()));
            return Err(msg);
        }
        self.loaded.insert(key.clone());
        self.values.insert(key, next);
        self.changes.push(SecretChange {
            plugin_id: plugin_id.to_owned(),
            setting: setting.to_owned(),
        });
        Ok(())
    }

    /// Removes every declared secret for `manifest` from both keychain and memory cache.
    pub fn forget(&mut self, manifest: &Manifest) {
        self.forget_with_prefix(manifest, &format!("plugin/{}/", manifest.id));
    }

    pub fn forget_with_prefix(&mut self, manifest: &Manifest, prefix: &str) {
        for setting in &manifest.settings {
            if !setting.secret() {
                continue;
            }
            let account = Self::keychain_name_with_prefix(prefix, &setting.id);
            let _ = self.store.remove(CREDENTIAL_SERVICE, &account);
            let key = (manifest.id.clone(), setting.id.clone());
            self.loaded.remove(&key);
            self.values.remove(&key);
        }
    }
}

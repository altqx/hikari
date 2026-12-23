use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, PoisonError, RwLock};

use hikari_plugin_protocol::manifest::Manifest;
use hikari_seams::CredentialStore;
use serde_json::{Map, Value};

pub const CREDENTIAL_SERVICE: &str = "hikarisub";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretChange {
    pub plugin_id: String,
    pub setting: String,
}

/// Hides plugin secrets in text for the Log. A secret stays hidden until the app closes.
#[derive(Clone, Default)]
pub struct SecretMask(Arc<RwLock<Vec<String>>>);

impl SecretMask {
    /// Shorter secrets are left alone: hiding them would garble ordinary text.
    const SHORTEST: usize = 6;
    const SHOWN: &str = "•••";

    pub(crate) fn hide(&self, secret: &str) {
        let mut hidden = self.0.write().unwrap_or_else(PoisonError::into_inner);
        for part in std::iter::once(secret).chain(secret.lines()) {
            let part = part.trim();
            let long_enough = part.chars().count() >= Self::SHORTEST;
            if long_enough && !hidden.iter().any(|known| known == part) {
                hidden.push(part.to_owned());
            }
        }
    }

    pub fn masked(&self, text: &str) -> String {
        let hidden = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let found = hidden.iter().flat_map(|secret| text.match_indices(secret));
        let mut found: Vec<Range<usize>> = found.map(|(at, s)| at..at + s.len()).collect();
        found.sort_by_key(|range| range.start);
        let (mut out, mut told) = (String::new(), 0);
        for range in found {
            if range.start >= told {
                out.push_str(&text[told..range.start]);
                out.push_str(Self::SHOWN);
            }
            told = told.max(range.end);
        }
        out.push_str(&text[told..]);
        out
    }

    /// How many bytes at the end of `text` are a secret, or as much of one as there is yet.
    pub(crate) fn begun_at_end(&self, text: &[u8]) -> usize {
        let hidden = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let begun = |secret: &String| {
            let starts = (1..=secret.len()).rev();
            starts
                .map(|len| &secret.as_bytes()[..len])
                .find(|start| text.ends_with(start))
                .map_or(0, <[u8]>::len)
        };
        hidden.iter().map(begun).max().unwrap_or(0)
    }
}

/// Per-plugin secret manager backed by `hikari_seams::CredentialStore`.
pub struct PluginSecrets {
    store: Arc<dyn CredentialStore>,
    loaded: HashSet<(String, String)>,
    values: HashMap<(String, String), Option<String>>,
    changes: Vec<SecretChange>,
    write_failures: Vec<(String, String, String)>,
    mask: SecretMask,
}

impl PluginSecrets {
    pub fn new(store: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            loaded: HashSet::new(),
            values: HashMap::new(),
            changes: Vec::new(),
            write_failures: Vec::new(),
            mask: SecretMask::default(),
        }
    }

    pub fn mask(&self) -> SecretMask {
        self.mask.clone()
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
            if let Some(secret) = &value {
                self.mask.hide(secret);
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

        if let Some(secret) = &next {
            self.mask.hide(secret);
        }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_secrets_of_six_characters_or_more_are_hidden_wherever_they_stand() {
        let mask = SecretMask::default();
        for secret in [
            "",
            "12345",
            "123456",
            "key-abc",
            "abc-key-abcdef",
            "first line\nab\nlast line\n",
        ] {
            mask.hide(secret);
        }
        let cases = [
            ("12345 stays", "12345 stays"),
            ("pin=1234567", "pin=•••7"),
            ("key-abc, key-abc-key-abcdef!", "•••, •••!"),
            ("ab first line", "ab •••"),
            ("日本語 last line日", "日本語 •••日"),
        ];
        for (text, expected) in cases {
            assert_eq!(mask.masked(text), expected);
        }
        assert_eq!(mask.begun_at_end(b"a long line abc-key-a"), 9);
        assert_eq!(mask.begun_at_end(b"a long line key-abc"), 7);
        assert_eq!(mask.begun_at_end(b"nothing"), 0);
    }
}

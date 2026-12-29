use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use hikari_plugin_protocol::manifest::Manifest;
use hikari_seams::CredentialStore;
use serde_json::{Map, Value};

pub const CREDENTIAL_SERVICE: &str = "hikarisub";
const FIRST_RETRY_WAIT: Duration = Duration::from_secs(60);

struct Retry {
    due: Instant,
    wait: Duration,
}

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

/// Whose secrets: a dev plugin has its own, apart from the installed plugin with the same id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretOwner {
    pub plugin: String,
    pub is_dev: bool,
}

impl SecretOwner {
    pub fn new(plugin: impl Into<String>, is_dev: bool) -> Self {
        Self {
            plugin: plugin.into(),
            is_dev,
        }
    }

    fn account(&self, setting: &str) -> String {
        let kind = if self.is_dev { "plugin-dev" } else { "plugin" };
        format!("{kind}/{}/{setting}", self.plugin)
    }
}

/// Per-plugin secret manager backed by `hikari_seams::CredentialStore`.
pub struct PluginSecrets {
    store: Arc<dyn CredentialStore>,
    /// What the keychain holds, by its account name.
    values: HashMap<String, Option<String>>,
    failed_reads: HashMap<String, Retry>,
    changes: Vec<SecretChange>,
    write_failures: Vec<(String, String, String)>,
    mask: SecretMask,
}

impl PluginSecrets {
    pub fn new(store: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            values: HashMap::new(),
            failed_reads: HashMap::new(),
            changes: Vec::new(),
            write_failures: Vec::new(),
            mask: SecretMask::default(),
        }
    }

    pub fn mask(&self) -> SecretMask {
        self.mask.clone()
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

    /// Reads each secret setting declared in `manifest` once from the credential store. A later call
    /// repeats a read that failed, after a wait that doubles with each failure.
    pub fn load(&mut self, owner: &SecretOwner, manifest: &Manifest) {
        self.load_at(owner, manifest, Instant::now());
    }

    fn load_at(&mut self, owner: &SecretOwner, manifest: &Manifest, now: Instant) {
        for setting in manifest.settings.iter().filter(|s| s.secret()) {
            let account = owner.account(&setting.id);
            let failed = self.failed_reads.get(&account);
            if self.values.contains_key(&account) || failed.is_some_and(|retry| now < retry.due) {
                continue;
            }
            let Ok(value) = self.store.read(CREDENTIAL_SERVICE, &account) else {
                let wait = failed.map_or(FIRST_RETRY_WAIT, |retry| retry.wait * 2);
                let due = now + wait;
                self.failed_reads.insert(account, Retry { due, wait });
                continue;
            };
            self.failed_reads.remove(&account);
            if let Some(secret) = &value {
                self.mask.hide(secret);
                self.changes.push(SecretChange {
                    plugin_id: owner.plugin.clone(),
                    setting: setting.id.clone(),
                });
            }
            self.values.insert(account, value);
        }
    }

    /// Returns a copy of `settings` with every declared secret filled from cache (or `null`).
    pub fn fill(
        &self,
        owner: &SecretOwner,
        manifest: &Manifest,
        mut settings: Map<String, Value>,
    ) -> Map<String, Value> {
        for setting in &manifest.settings {
            if !setting.secret() {
                continue;
            }
            let val = self
                .text(owner, &setting.id)
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null);
            settings.insert(setting.id.clone(), val);
        }
        settings
    }

    pub fn text(&self, owner: &SecretOwner, setting: &str) -> Option<&str> {
        self.values.get(&owner.account(setting))?.as_deref()
    }

    /// Stores a string secret, or removes it when `value` is `null` or `""`.
    pub fn set(&mut self, owner: &SecretOwner, setting: &str, value: &Value) -> Result<(), String> {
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

        let account = owner.account(setting);
        let write_result = match &next {
            Some(secret) => self.store.write(CREDENTIAL_SERVICE, &account, secret),
            None => self.store.remove(CREDENTIAL_SERVICE, &account).map(|_| ()),
        };
        if let Err(err) = write_result {
            let msg = err.to_string();
            self.write_failures
                .push((owner.plugin.clone(), setting.to_owned(), msg.clone()));
            return Err(msg);
        }
        self.values.insert(account, next);
        self.changes.push(SecretChange {
            plugin_id: owner.plugin.clone(),
            setting: setting.to_owned(),
        });
        Ok(())
    }

    /// Removes every declared secret for `manifest` from both keychain and memory cache.
    pub fn forget(&mut self, owner: &SecretOwner, manifest: &Manifest) {
        for setting in manifest.settings.iter().filter(|s| s.secret()) {
            let account = owner.account(&setting.id);
            let _ = self.store.remove(CREDENTIAL_SERVICE, &account);
            self.values.remove(&account);
            self.failed_reads.remove(&account);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use hikari_plugin_protocol::manifest::{Setting, SettingType};
    use hikari_seams::ServiceError;
    use serde_json::json;

    use super::*;

    #[derive(Default)]
    struct LockedKeychain {
        is_open: Mutex<bool>,
        reads: Mutex<usize>,
    }

    impl CredentialStore for LockedKeychain {
        fn read(&self, _service: &str, _account: &str) -> Result<Option<String>, ServiceError> {
            *self.reads.lock().unwrap() += 1;
            if *self.is_open.lock().unwrap() {
                Ok(Some("s3cret".to_owned()))
            } else {
                Err(ServiceError::new("locked"))
            }
        }

        fn write(&self, _service: &str, _account: &str, _secret: &str) -> Result<(), ServiceError> {
            Ok(())
        }

        fn remove(&self, _service: &str, _account: &str) -> Result<bool, ServiceError> {
            Ok(false)
        }
    }

    #[test]
    fn a_secret_the_keychain_refused_is_read_later_but_not_on_every_call() {
        let store = Arc::new(LockedKeychain::default());
        let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let owner = SecretOwner::new("com.example.kf", false);
        let manifest = Manifest {
            settings: vec![Setting {
                id: "token".to_owned(),
                title: "Token".to_owned(),
                setting_type: SettingType::Secret,
                definition: json!({"type": "secret"}),
            }],
            ..Manifest::default()
        };
        let start = Instant::now();
        let mut load_after = |wait: Duration| {
            secrets.load_at(&owner, &manifest, start + wait);
            let text = secrets.text(&owner, "token").map(str::to_owned);
            (*store.reads.lock().unwrap(), text)
        };
        assert_eq!(load_after(Duration::ZERO), (1, None));
        assert_eq!(load_after(FIRST_RETRY_WAIT / 2), (1, None));
        assert_eq!(load_after(FIRST_RETRY_WAIT), (2, None));
        *store.is_open.lock().unwrap() = true;
        assert_eq!(load_after(FIRST_RETRY_WAIT * 2), (2, None));
        let read = Some("s3cret".to_owned());
        assert_eq!(load_after(FIRST_RETRY_WAIT * 3), (3, read.clone()));
        assert_eq!(load_after(FIRST_RETRY_WAIT * 30), (3, read));
    }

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

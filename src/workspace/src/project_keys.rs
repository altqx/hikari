use std::collections::BTreeMap;

/// Where a Project's `[ai.keys]` says a provider's key is: an environment variable, an entry of
/// `.hikari/credentials.toml`, or both, the environment first. It never holds the key itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyName {
    pub env: String,
    pub entry: String,
}

impl KeyName {
    pub fn is_empty(&self) -> bool {
        self.env.is_empty() && self.entry.is_empty()
    }
}

/// A Project's `[ai.keys]` by provider id, `project.local.toml` entries over `project.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectKeyNames {
    pub by_provider: BTreeMap<String, KeyName>,
    /// Providers whose `[ai.keys]` entry holds a value instead of a name, and `project.toml`'s
    /// `[keys]` table as `"keys"`; the values are ignored.
    pub values_found: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Environment,
    CredentialsFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectKey {
    pub source: KeySource,
    /// The variable or credentials entry the key came from.
    pub from: String,
    pub key: String,
}

/// Resolves the key `name` points at: the environment variable first, else the credentials entry.
/// Empty values do not count.
pub fn resolve_project_key(
    name: &KeyName,
    environment: impl Fn(&str) -> Option<String>,
    credentials: &BTreeMap<String, String>,
) -> Option<ProjectKey> {
    if !name.env.is_empty()
        && let Some(value) = environment(&name.env)
        && !value.is_empty()
    {
        return Some(ProjectKey {
            source: KeySource::Environment,
            from: name.env.clone(),
            key: value,
        });
    }
    if !name.entry.is_empty()
        && let Some(value) = credentials.get(&name.entry)
        && !value.is_empty()
    {
        return Some(ProjectKey {
            source: KeySource::CredentialsFile,
            from: name.entry.clone(),
            key: value.clone(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_comes_before_the_credentials_file_and_empty_values_dont_count() {
        let credentials = BTreeMap::from([
            ("openai".to_owned(), "from-file".to_owned()),
            ("blank".to_owned(), String::new()),
        ]);
        let resolve = |env: &str, entry: &str, value: Option<&str>| {
            let name = KeyName {
                env: env.to_owned(),
                entry: entry.to_owned(),
            };
            resolve_project_key(&name, |_| value.map(str::to_owned), &credentials)
                .map(|found| (found.source, found.from, found.key))
        };
        let from_env = (
            KeySource::Environment,
            "OPENAI_API_KEY".to_owned(),
            "from-env".to_owned(),
        );
        let from_file = (
            KeySource::CredentialsFile,
            "openai".to_owned(),
            "from-file".to_owned(),
        );

        assert_eq!(
            resolve("OPENAI_API_KEY", "openai", Some("from-env")),
            Some(from_env)
        );
        assert_eq!(resolve("OPENAI_API_KEY", "openai", None), Some(from_file));
        assert_eq!(resolve("EMPTY", "blank", Some("")), None);
        assert_eq!(resolve("", "missing", None), None);
        assert_eq!(resolve("", "", Some("x")), None);
        assert_eq!(resolve("OPENAI_API_KEY", "", None), None);
    }
}

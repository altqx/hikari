use std::collections::BTreeMap;

/// Where a project's `[ai.keys]` says a provider's key lives: an environment variable, an entry
/// of `.hikari/credentials.toml`, or both (environment first). Never holds the key itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyName {
    pub env: String,
    pub entry: String,
}

impl KeyName {
    pub fn new(env: impl Into<String>, entry: impl Into<String>) -> Self {
        Self {
            env: env.into(),
            entry: entry.into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.env.is_empty() && self.entry.is_empty()
    }
}

/// A project's `[ai.keys]` by provider id, with `project.local.toml` entries over `project.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectKeyNames {
    pub by_provider: BTreeMap<String, KeyName>,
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
    pub from: String,
    pub key: String,
}

/// Resolves the key `name` points at: the environment variable first, else the credentials entry.
/// Empty values do not count.
pub fn resolve_project_key<F>(
    name: &KeyName,
    environment: F,
    credentials: &BTreeMap<String, String>,
) -> Option<ProjectKey>
where
    F: Fn(&str) -> Option<String>,
{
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

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name: &str| map.get(name).cloned()
    }

    fn credentials() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("openai".to_owned(), "from-file".to_owned()),
            ("blank".to_owned(), String::new()),
        ])
    }

    #[test]
    fn project_keys_environment_comes_before_file() {
        let key = resolve_project_key(
            &KeyName::new("OPENAI_API_KEY", "openai"),
            env_of(&[("OPENAI_API_KEY", "from-env")]),
            &credentials(),
        )
        .expect("resolved");
        assert_eq!(key.source, KeySource::Environment);
        assert_eq!(key.from, "OPENAI_API_KEY");
        assert_eq!(key.key, "from-env");
    }

    #[test]
    fn project_keys_file_answers_when_variable_is_unset() {
        let key = resolve_project_key(
            &KeyName::new("OPENAI_API_KEY", "openai"),
            env_of(&[]),
            &credentials(),
        )
        .expect("resolved");
        assert_eq!(key.source, KeySource::CredentialsFile);
        assert_eq!(key.from, "openai");
        assert_eq!(key.key, "from-file");
    }

    #[test]
    fn project_keys_empty_values_dont_count() {
        assert!(
            resolve_project_key(
                &KeyName::new("EMPTY", "blank"),
                env_of(&[("EMPTY", "")]),
                &credentials(),
            )
            .is_none()
        );
        assert!(
            resolve_project_key(&KeyName::new("", "missing"), env_of(&[]), &credentials())
                .is_none()
        );
        assert!(
            resolve_project_key(&KeyName::default(), env_of(&[("", "x")]), &credentials())
                .is_none()
        );
    }

    #[test]
    fn project_keys_variable_only_name_ignores_file() {
        assert!(
            resolve_project_key(
                &KeyName::new("OPENAI_API_KEY", ""),
                env_of(&[]),
                &credentials(),
            )
            .is_none()
        );
    }
}

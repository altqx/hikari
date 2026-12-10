use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    entries: HashMap<String, String>,
}

impl Catalog {
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(raw)?;
        let mut entries = HashMap::new();
        if let Some(obj) = value.as_object() {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    entries.insert(k.clone(), s.to_owned());
                }
            }
        }
        Ok(Self { entries })
    }

    pub fn load_plugin_locale(plugin_dir: &Path, locale: &str) -> Self {
        let mut catalog = Self::default();
        let i18n_dir = plugin_dir.join("i18n");
        for candidate in ["en", locale] {
            if candidate.is_empty() {
                continue;
            }
            let path = i18n_dir.join(format!("{candidate}.json"));
            if let Ok(raw) = std::fs::read_to_string(path)
                && let Ok(parsed) = Self::from_json(&raw)
            {
                catalog.entries.extend(parsed.entries);
            }
        }
        catalog
    }

    pub fn format(&self, key: &str, args: &[String]) -> String {
        let Some(template) = self.entries.get(key) else {
            return key.to_owned();
        };
        if args.is_empty() {
            return template.clone();
        }
        let mut out = String::with_capacity(template.len());
        let bytes = template.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if let Ok(n) = template[i + 1..j].parse::<usize>()
                    && n >= 1
                    && n <= args.len()
                {
                    out.push_str(&args[n - 1]);
                    i = j;
                    continue;
                }
            }
            let ch = template[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_positional_args_and_falls_back_to_key() {
        let cat = Catalog::from_json(r#"{"use":"Use \"%1\" instead of \"%2\"."}"#).unwrap();
        assert_eq!(
            cat.format("use", &["Sora".into(), "sora".into()]),
            "Use \"Sora\" instead of \"sora\"."
        );
        assert_eq!(cat.format("missing", &[]), "missing");
    }
}

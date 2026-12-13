use hikari_plugin_protocol::text::{Catalog as RawCatalog, catalog_in_dir};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct PluginCatalog {
    entries: RawCatalog,
}

impl PluginCatalog {
    pub fn load_for_locale(plugin_dir: &Path, locale: &str) -> Result<Self, String> {
        let entries = catalog_in_dir(plugin_dir, locale)?;
        Ok(Self { entries })
    }

    pub fn from_map(entries: RawCatalog) -> Self {
        Self { entries }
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
                let mut num = 0usize;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    num = num * 10 + (bytes[j] - b'0') as usize;
                    j += 1;
                }
                if num >= 1 && num <= args.len() {
                    out.push_str(&args[num - 1]);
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
    use std::fs;

    // parity: PluginStateTest.TranslationsFallBackFromRegionToLanguageToEnglish
    #[test]
    fn translations_fall_back_from_region_to_language_to_english() {
        let root = std::env::temp_dir().join(format!("hikari-i18n-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("i18n")).unwrap();
        fs::write(
            root.join("i18n/en.json"),
            r#"{"a": "English %1", "b": "Only English", "c": "Base"}"#,
        )
        .unwrap();
        fs::write(root.join("i18n/pt.json"), r#"{"a": "Lang %1", "c": "PT"}"#).unwrap();
        fs::write(root.join("i18n/pt_BR.json"), r#"{"a": "Brazil %1"}"#).unwrap();

        let cat = PluginCatalog::load_for_locale(&root, "pt_BR").unwrap();
        assert_eq!(cat.format("a", &["2".into()]), "Brazil 2");
        assert_eq!(cat.format("c", &[]), "PT");
        assert_eq!(cat.format("b", &[]), "Only English");
        assert_eq!(cat.format("missing", &[]), "missing");

        let _ = fs::remove_dir_all(&root);
    }
}

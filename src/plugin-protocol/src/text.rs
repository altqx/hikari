use crate::manifest::Manifest;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const MAX_CATALOG_BYTES: usize = 512 * 1024;

pub type Catalog = HashMap<String, String>;

pub fn catalog_files(locale: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(3);
    out.push("i18n/en.json".into());
    if let Some((lang, _)) = locale.split_once('_')
        && !lang.is_empty()
        && lang != "en"
    {
        out.push(format!("i18n/{lang}.json"));
    }
    if !locale.is_empty() && locale != "en" {
        let full = format!("i18n/{locale}.json");
        if out.last().map(String::as_str) != Some(full.as_str()) {
            out.push(full);
        }
    }
    out
}

pub fn merge_catalog(catalog: &mut Catalog, text: &str, shown: &str) -> Result<(), String> {
    let found: Catalog = serde_json::from_str(text)
        .map_err(|_| format!("{shown} must be a JSON object of strings"))?;
    catalog.extend(found);
    Ok(())
}

pub fn text_key(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'%' || bytes[bytes.len() - 1] != b'%' {
        return None;
    }
    let inner = &text[1..text.len() - 1];
    if inner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        Some(inner)
    } else {
        None
    }
}

pub fn localized<'a>(text: &'a str, catalog: &'a Catalog) -> &'a str {
    if let Some(key) = text_key(text)
        && let Some(found) = catalog.get(key)
    {
        return found.as_str();
    }
    text
}

fn read_at_most(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

fn merge_from<F>(catalog: &mut Catalog, mut read: F, locale: &str) -> Result<(), String>
where
    F: FnMut(&str) -> Option<String>,
{
    for shown in catalog_files(locale) {
        if let Some(raw) = read(&shown) {
            merge_catalog(catalog, &raw, &shown)?;
        }
    }
    Ok(())
}

pub fn catalog_in_dir(folder: &Path, locale: &str) -> Result<Catalog, String> {
    let mut catalog = Catalog::new();
    let i18n = folder.join("i18n");
    if !i18n.is_dir() {
        return Ok(catalog);
    }
    merge_from(
        &mut catalog,
        |shown| {
            let rel = shown.strip_prefix("i18n/").unwrap_or(shown);
            String::from_utf8(read_at_most(&i18n.join(rel), MAX_CATALOG_BYTES)?).ok()
        },
        locale,
    )?;
    Ok(catalog)
}

pub fn catalog_in_files(files: &[(String, Vec<u8>)], locale: &str) -> Result<Catalog, String> {
    let mut catalog = Catalog::new();
    merge_from(
        &mut catalog,
        |shown| {
            files.iter().find_map(|(p, data)| {
                (p == shown && data.len() <= MAX_CATALOG_BYTES)
                    .then(|| std::str::from_utf8(data).ok().map(str::to_owned))
                    .flatten()
            })
        },
        locale,
    )?;
    Ok(catalog)
}

#[inline]
fn replace_field<'a>(slot: &mut String, lookup: &mut impl FnMut(&str) -> Option<&'a str>) {
    if let Some(val) = text_key(slot).and_then(lookup) {
        slot.clear();
        slot.push_str(val);
    }
}

#[inline]
fn replace_opt<'a>(slot: &mut Option<String>, lookup: &mut impl FnMut(&str) -> Option<&'a str>) {
    if let Some(s) = slot.as_mut() {
        replace_field(s, lookup);
    }
}

fn replace_json_str<'a>(
    obj: &mut Map<String, Value>,
    key: &str,
    lookup: &mut impl FnMut(&str) -> Option<&'a str>,
) {
    if let Some(Value::String(s)) = obj.get_mut(key) {
        replace_field(s, lookup);
    }
}

pub fn localize(m: &mut Manifest, catalog: &Catalog, english: &Catalog) {
    let mut lookup_locale = |key: &str| catalog.get(key).map(String::as_str);
    let mut lookup_english = |key: &str| english.get(key).map(String::as_str);
    m.english_name = match text_key(&m.name).and_then(&mut lookup_english) {
        Some(en) => en.to_owned(),
        None => m.name.clone(),
    };
    replace_field(&mut m.name, &mut lookup_locale);
    replace_field(&mut m.description, &mut lookup_locale);
    replace_field(&mut m.summary, &mut lookup_locale);
    for shot in &mut m.screenshots {
        replace_field(&mut shot.caption, &mut lookup_locale);
    }
    replace_opt(&mut m.permissions.all_documents, &mut lookup_locale);
    replace_field(&mut m.permissions.network_reason, &mut lookup_locale);
    replace_opt(&mut m.permissions.vcs_read, &mut lookup_locale);
    replace_opt(&mut m.permissions.vcs_write, &mut lookup_locale);
    replace_opt(&mut m.permissions.hosts, &mut lookup_locale);
    replace_opt(&mut m.permissions.background, &mut lookup_locale);
    replace_opt(&mut m.permissions.programs, &mut lookup_locale);
    replace_opt(&mut m.permissions.presence, &mut lookup_locale);
    for file in &mut m.permissions.files {
        replace_field(&mut file.title, &mut lookup_locale);
        replace_field(&mut file.reason, &mut lookup_locale);
    }
    for cmd in &mut m.commands {
        replace_field(&mut cmd.title, &mut lookup_locale);
        replace_field(&mut cmd.description, &mut lookup_locale);
    }
    for panel in &mut m.panels {
        replace_field(&mut panel.title, &mut lookup_locale);
    }
    for item in &mut m.status_items {
        replace_field(&mut item.title, &mut lookup_locale);
        replace_field(&mut item.text, &mut lookup_locale);
        replace_field(&mut item.tooltip, &mut lookup_locale);
    }
    for setting in &mut m.settings {
        replace_field(&mut setting.title, &mut lookup_locale);
        if let Some(obj) = setting.definition.as_object_mut() {
            replace_json_str(obj, "title", &mut lookup_locale);
            replace_json_str(obj, "description", &mut lookup_locale);
            replace_json_str(obj, "group", &mut lookup_locale);
            replace_json_str(obj, "deprecated", &mut lookup_locale);
            if let Some(words) = obj.get_mut("keywords").and_then(Value::as_array_mut) {
                for word in words {
                    if let Value::String(word) = word {
                        replace_field(word, &mut lookup_locale);
                    }
                }
            }
            if let Some(opts) = obj.get_mut("options").and_then(Value::as_array_mut) {
                for opt in opts {
                    if let Some(opt_obj) = opt.as_object_mut() {
                        replace_json_str(opt_obj, "title", &mut lookup_locale);
                    }
                }
            }
        }
    }
    for node in &mut m.nodes {
        replace_field(&mut node.title, &mut lookup_locale);
        replace_field(&mut node.summary, &mut lookup_locale);
    }
    for fmt in &mut m.formats {
        replace_field(&mut fmt.title, &mut lookup_locale);
    }
    for prog in &mut m.programs {
        replace_field(&mut prog.title, &mut lookup_locale);
    }
    for item in &mut m.styles {
        replace_field(&mut item.title, &mut lookup_locale);
    }
    for item in &mut m.graphs {
        replace_field(&mut item.title, &mut lookup_locale);
    }
    for item in &mut m.layouts {
        replace_field(&mut item.title, &mut lookup_locale);
    }
    for dict in &mut m.dictionaries {
        replace_field(&mut dict.title, &mut lookup_locale);
    }
    for snippet in &mut m.snippets {
        replace_field(&mut snippet.title, &mut lookup_locale);
        replace_field(&mut snippet.description, &mut lookup_locale);
    }
    for server in &mut m.mcp_servers {
        replace_field(&mut server.title, &mut lookup_locale);
        replace_field(&mut server.description, &mut lookup_locale);
    }
    for tool in &mut m.ai_tools {
        replace_field(&mut tool.description, &mut lookup_english);
    }
    for server in &mut m.language_servers {
        replace_field(&mut server.title, &mut lookup_locale);
    }
    for theme in &mut m.themes {
        replace_field(&mut theme.title, &mut lookup_locale);
    }
    for theme in &mut m.icon_themes {
        replace_field(&mut theme.title, &mut lookup_locale);
    }
}

pub fn localize_in(manifest: &mut Manifest, folder: &Path, locale: &str) {
    let mut english = Catalog::new();
    let mut catalog = Catalog::new();
    for (i, shown) in catalog_files(locale).iter().enumerate() {
        if let Some(bytes) = read_at_most(&folder.join(shown), MAX_CATALOG_BYTES) {
            let Ok(text) = String::from_utf8(bytes) else {
                return;
            };
            if merge_catalog(&mut catalog, &text, shown).is_err() {
                return;
            }
        }
        if i == 0 {
            english = catalog.clone();
        }
    }
    localize(manifest, &catalog, &english);
}

fn find_missing(
    found: &mut Option<(String, String)>,
    text: &str,
    at: impl FnOnce() -> String,
    english: &Catalog,
) {
    if found.is_none()
        && let Some(key) = text_key(text)
        && !english.contains_key(key)
    {
        *found = Some((at(), key.to_owned()));
    }
}

pub fn missing_text(manifest: &Manifest, english: &Catalog) -> Option<(String, String)> {
    let mut missing = None;
    let mut check = |text: &str, at: String| find_missing(&mut missing, text, || at, english);
    check(&manifest.name, "/name".into());
    check(&manifest.description, "/description".into());
    check(&manifest.summary, "/summary".into());
    for (i, shot) in manifest.screenshots.iter().enumerate() {
        check(&shot.caption, format!("/screenshots/{i}/caption"));
    }
    for (opt, path) in [
        (
            &manifest.permissions.all_documents,
            "/permissions/documents.all",
        ),
        (&manifest.permissions.vcs_read, "/permissions/vcs.read"),
        (&manifest.permissions.vcs_write, "/permissions/vcs.write"),
        (&manifest.permissions.hosts, "/permissions/hosts"),
        (&manifest.permissions.background, "/permissions/background"),
        (&manifest.permissions.programs, "/permissions/programs"),
        (&manifest.permissions.presence, "/permissions/presence"),
    ] {
        if let Some(s) = opt {
            check(s, path.into());
        }
    }
    check(
        &manifest.permissions.network_reason,
        "/permissions/network/reason".into(),
    );
    for (i, f) in manifest.permissions.files.iter().enumerate() {
        check(&f.title, format!("/permissions/files/{i}/title"));
        check(&f.reason, format!("/permissions/files/{i}/reason"));
    }
    for (i, c) in manifest.commands.iter().enumerate() {
        let at = format!("/contributes/commands/{i}");
        check(&c.title, format!("{at}/title"));
        check(&c.description, format!("{at}/description"));
    }
    for (i, p) in manifest.panels.iter().enumerate() {
        check(&p.title, format!("/contributes/panels/{i}/title"));
    }
    for (i, s) in manifest.status_items.iter().enumerate() {
        let at = format!("/contributes/statusItems/{i}");
        check(&s.title, format!("{at}/title"));
        check(&s.text, format!("{at}/text"));
        check(&s.tooltip, format!("{at}/tooltip"));
    }
    for (i, s) in manifest.settings.iter().enumerate() {
        let at = format!("/contributes/settings/{i}");
        check(&s.title, format!("{at}/title"));
        if let Some(obj) = s.definition.as_object() {
            for field in ["description", "group", "deprecated"] {
                if let Some(text) = obj.get(field).and_then(Value::as_str) {
                    check(text, format!("{at}/{field}"));
                }
            }
            if let Some(words) = obj.get("keywords").and_then(Value::as_array) {
                for (j, word) in words.iter().enumerate() {
                    if let Some(word) = word.as_str() {
                        check(word, format!("{at}/keywords/{j}"));
                    }
                }
            }
            if let Some(opts) = obj.get("options").and_then(Value::as_array) {
                for (j, opt) in opts.iter().enumerate() {
                    if let Some(t) = opt.get("title").and_then(Value::as_str) {
                        check(t, format!("{at}/options/{j}/title"));
                    }
                }
            }
        }
    }
    for (i, t) in manifest.ai_tools.iter().enumerate() {
        check(
            &t.description,
            format!("/contributes/aiTools/{i}/description"),
        );
    }
    missing.or_else(|| missing_content_text(manifest, english))
}

fn missing_in_list<T, const N: usize>(
    items: &[T],
    list: &str,
    fields: impl Fn(&T) -> [(&'static str, &str); N],
    english: &Catalog,
) -> Option<(String, String)> {
    let mut missing = None;
    for (i, item) in items.iter().enumerate() {
        for (field, text) in fields(item) {
            find_missing(
                &mut missing,
                text,
                || format!("/contributes/{list}/{i}/{field}"),
                english,
            );
        }
    }
    missing
}

fn missing_content_text(m: &Manifest, english: &Catalog) -> Option<(String, String)> {
    missing_in_list(
        &m.nodes,
        "nodes",
        |x| [("title", &x.title), ("summary", &x.summary)],
        english,
    )
    .or_else(|| missing_in_list(&m.formats, "formats", |x| [("title", &x.title)], english))
    .or_else(|| missing_in_list(&m.programs, "programs", |x| [("title", &x.title)], english))
    .or_else(|| missing_in_list(&m.styles, "styles", |x| [("title", &x.title)], english))
    .or_else(|| missing_in_list(&m.graphs, "graphs", |x| [("title", &x.title)], english))
    .or_else(|| missing_in_list(&m.layouts, "layouts", |x| [("title", &x.title)], english))
    .or_else(|| {
        missing_in_list(
            &m.dictionaries,
            "dictionaries",
            |x| [("title", &x.title)],
            english,
        )
    })
    .or_else(|| {
        missing_in_list(
            &m.snippets,
            "snippets",
            |x| [("title", &x.title), ("description", &x.description)],
            english,
        )
    })
    .or_else(|| {
        missing_in_list(
            &m.mcp_servers,
            "mcpServers",
            |x| [("title", &x.title), ("description", &x.description)],
            english,
        )
    })
    .or_else(|| {
        missing_in_list(
            &m.language_servers,
            "languageServers",
            |x| [("title", &x.title)],
            english,
        )
    })
    .or_else(|| missing_in_list(&m.themes, "themes", |x| [("title", &x.title)], english))
    .or_else(|| {
        missing_in_list(
            &m.icon_themes,
            "iconThemes",
            |x| [("title", &x.title)],
            english,
        )
    })
}

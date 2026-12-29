use crate::manifest::Manifest;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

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

struct StrictString<'de>(Cow<'de, str>);

impl<'de> de::Deserialize<'de> for StrictString<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StrVisitor;
        impl<'de> Visitor<'de> for StrVisitor {
            type Value = StrictString<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON string")
            }

            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(StrictString(Cow::Borrowed(v)))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrictString(Cow::Owned(v.to_owned())))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(StrictString(Cow::Owned(v)))
            }
        }
        deserializer.deserialize_str(StrVisitor)
    }
}

struct CatalogVisitor<'a, F>(&'a mut F);

impl<'de, F> Visitor<'de> for CatalogVisitor<'_, F>
where
    F: FnMut(Cow<'de, str>, Cow<'de, str>),
{
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object of strings")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some((k, v)) = map.next_entry::<StrictString<'de>, StrictString<'de>>()? {
            (self.0)(k.0, v.0);
        }
        Ok(())
    }
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn scan_plain_json_str(bytes: &[u8], i: usize) -> Option<(&str, usize)> {
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    let start = i + 1;
    let mut j = start;
    while j < bytes.len() {
        let b = bytes[j];
        if b == b'"' {
            let s = std::str::from_utf8(&bytes[start..j]).ok()?;
            return Some((s, j + 1));
        }
        if b == b'\\' || b < 0x20 {
            return None;
        }
        j += 1;
    }
    None
}

fn try_parse_plain_string_map<'de>(
    bytes: &'de [u8],
    on_entry: &mut impl FnMut(Cow<'de, str>, Cow<'de, str>),
) -> Option<()> {
    let mut i = skip_ws(bytes, 0);
    if i >= bytes.len() || bytes[i] != b'{' {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    if i < bytes.len() && bytes[i] == b'}' {
        return (skip_ws(bytes, i + 1) == bytes.len()).then_some(());
    }
    loop {
        let (key, next) = scan_plain_json_str(bytes, i)?;
        i = skip_ws(bytes, next);
        if i >= bytes.len() || bytes[i] != b':' {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        let (val, next) = scan_plain_json_str(bytes, i)?;
        on_entry(Cow::Borrowed(key), Cow::Borrowed(val));
        i = skip_ws(bytes, next);
        if i >= bytes.len() {
            return None;
        }
        match bytes[i] {
            b',' => i = skip_ws(bytes, i + 1),
            b'}' => return (skip_ws(bytes, i + 1) == bytes.len()).then_some(()),
            _ => return None,
        }
    }
}

fn parse_string_map<'de>(
    bytes: &'de [u8],
    mut on_entry: impl FnMut(Cow<'de, str>, Cow<'de, str>),
) -> Result<(), ()> {
    if !bytes.contains(&b'\\') {
        return try_parse_plain_string_map(bytes, &mut on_entry).ok_or(());
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    de.deserialize_map(CatalogVisitor(&mut on_entry))
        .map_err(|_| ())?;
    de.end().map_err(|_| ())
}

pub fn merge_catalog(catalog: &mut Catalog, text: &str, shown: &str) -> Result<(), String> {
    let mut staging: Vec<(String, String)> = Vec::new();
    parse_string_map(text.as_bytes(), |k, v| {
        staging.push((k.into_owned(), v.into_owned()));
    })
    .map_err(|()| format!("{shown} must be a JSON object of strings"))?;
    for (k, v) in staging {
        catalog.insert(k, v);
    }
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

fn read_into(
    path: &Path,
    limit: usize,
    chunk: &mut [u8],
    dst: &mut Vec<u8>,
) -> Option<std::ops::Range<usize>> {
    let mut file = File::open(path).ok()?;
    let start = dst.len();
    let mut total = 0usize;
    loop {
        let n = file.read(chunk).ok()?;
        if n == 0 {
            return Some(start..dst.len());
        }
        total += n;
        if total > limit {
            dst.truncate(start);
            return None;
        }
        dst.extend_from_slice(&chunk[..n]);
        if n < chunk.len() {
            return Some(start..dst.len());
        }
    }
}

fn read_at_most(path: &Path, limit: usize) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    read_into(path, limit, &mut chunk, &mut buf)?;
    String::from_utf8(buf).ok()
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
            read_at_most(&i18n.join(rel), MAX_CATALOG_BYTES)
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

fn localize_with<'a>(
    m: &mut Manifest,
    mut lookup_locale: impl FnMut(&str) -> Option<&'a str>,
    mut lookup_english: impl FnMut(&str) -> Option<&'a str>,
) {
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

pub fn localize(manifest: &mut Manifest, catalog: &Catalog, english: &Catalog) {
    localize_with(
        manifest,
        |k| catalog.get(k).map(String::as_str),
        |k| english.get(k).map(String::as_str),
    );
}

fn push_json_name<'a>(stem: &str, buf: &'a mut [u8; 64]) -> Cow<'a, str> {
    let needed = stem.len() + 5;
    if needed <= buf.len() {
        buf[..stem.len()].copy_from_slice(stem.as_bytes());
        buf[stem.len()..needed].copy_from_slice(b".json");
        if let Ok(s) = std::str::from_utf8(&buf[..needed]) {
            return Cow::Borrowed(s);
        }
    }
    Cow::Owned(format!("{stem}.json"))
}

struct LocalizeScratch {
    path: PathBuf,
    raw: Vec<u8>,
    chunk: [u8; 512],
}

thread_local! {
    static LOCALIZE_SCRATCH: RefCell<LocalizeScratch> = RefCell::new(LocalizeScratch {
        path: PathBuf::with_capacity(128),
        raw: Vec::with_capacity(512),
        chunk: [0u8; 512],
    });
}

pub fn localize_in(manifest: &mut Manifest, folder: &Path, locale: &str) {
    LOCALIZE_SCRATCH.with(|cell| {
        let Ok(mut scratch) = cell.try_borrow_mut() else {
            return;
        };
        let LocalizeScratch { path, raw, chunk } = &mut *scratch;
        path.clear();
        path.push(folder);
        path.push("i18n");
        raw.clear();

        let mut ranges: [std::ops::Range<usize>; 3] = [0..0, 0..0, 0..0];
        let mut slot_count = 0usize;

        path.push("en.json");
        if let Some(range) = read_into(path, MAX_CATALOG_BYTES, chunk, raw) {
            ranges[0] = range;
            slot_count = 1;
        }
        path.pop();

        let english_slot = slot_count;

        if !locale.is_empty() && locale != "en" {
            let mut name_buf = [0u8; 64];
            let mut lang_part: Option<&str> = None;
            if let Some((lang, _)) = locale.split_once('_')
                && !lang.is_empty()
                && lang != "en"
            {
                let name = push_json_name(lang, &mut name_buf);
                path.push(name.as_ref());
                if let Some(range) = read_into(path, MAX_CATALOG_BYTES, chunk, raw) {
                    ranges[slot_count] = range;
                    slot_count += 1;
                }
                path.pop();
                lang_part = Some(lang);
            }
            if lang_part != Some(locale) {
                let name = push_json_name(locale, &mut name_buf);
                path.push(name.as_ref());
                if let Some(range) = read_into(path, MAX_CATALOG_BYTES, chunk, raw) {
                    ranges[slot_count] = range;
                    slot_count += 1;
                }
                path.pop();
            }
        }

        if slot_count == 0 {
            manifest.english_name = manifest.name.clone();
            return;
        }

        if !raw.contains(&b'\\') {
            let mut stack_entries: [(&str, &str); 32] = [("", ""); 32];
            let mut len = 0usize;
            let mut english_end = 0usize;
            let mut overflowed = false;
            for (idx, range) in ranges.iter().take(slot_count).enumerate() {
                let res = try_parse_plain_string_map(&raw[range.clone()], &mut |k, v| {
                    if let (Cow::Borrowed(ks), Cow::Borrowed(vs)) = (k, v) {
                        if len < stack_entries.len() {
                            stack_entries[len] = (ks, vs);
                            len += 1;
                        } else {
                            overflowed = true;
                        }
                    }
                });
                if res.is_none() {
                    return;
                }
                if overflowed {
                    break;
                }
                if idx < english_slot {
                    english_end = len;
                }
            }
            if !overflowed {
                let all = &stack_entries[..len];
                let en = &stack_entries[..english_end];
                localize_with(
                    manifest,
                    |k| {
                        all.iter()
                            .rev()
                            .find_map(|&(ek, ev)| (ek == k).then_some(ev))
                    },
                    |k| {
                        en.iter()
                            .rev()
                            .find_map(|&(ek, ev)| (ek == k).then_some(ev))
                    },
                );
                return;
            }
        }

        let mut entries: Vec<(Cow<'_, str>, Cow<'_, str>)> = Vec::with_capacity(16);
        let mut english_end = 0usize;
        for (idx, range) in ranges.iter().take(slot_count).enumerate() {
            if parse_string_map(&raw[range.clone()], |k, v| entries.push((k, v))).is_err() {
                return;
            }
            if idx < english_slot {
                english_end = entries.len();
            }
        }

        let mut en_map: HashMap<&str, &str> = HashMap::with_capacity(english_end);
        for (k, v) in &entries[..english_end] {
            en_map.insert(k.as_ref(), v.as_ref());
        }
        let mut loc_map: HashMap<&str, &str> = HashMap::with_capacity(entries.len());
        for (k, v) in &entries {
            loc_map.insert(k.as_ref(), v.as_ref());
        }
        localize_with(
            manifest,
            |k| loc_map.get(k).copied(),
            |k| en_map.get(k).copied(),
        );
    });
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
    find_missing(&mut missing, &manifest.name, || "/name".into(), english);
    find_missing(
        &mut missing,
        &manifest.description,
        || "/description".into(),
        english,
    );
    find_missing(
        &mut missing,
        &manifest.summary,
        || "/summary".into(),
        english,
    );
    for (i, shot) in manifest.screenshots.iter().enumerate() {
        find_missing(
            &mut missing,
            &shot.caption,
            || format!("/screenshots/{i}/caption"),
            english,
        );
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
            find_missing(&mut missing, s, || path.into(), english);
        }
    }
    find_missing(
        &mut missing,
        &manifest.permissions.network_reason,
        || "/permissions/network/reason".into(),
        english,
    );
    for (i, f) in manifest.permissions.files.iter().enumerate() {
        find_missing(
            &mut missing,
            &f.title,
            || format!("/permissions/files/{i}/title"),
            english,
        );
        find_missing(
            &mut missing,
            &f.reason,
            || format!("/permissions/files/{i}/reason"),
            english,
        );
    }
    for (i, c) in manifest.commands.iter().enumerate() {
        find_missing(
            &mut missing,
            &c.title,
            || format!("/contributes/commands/{i}/title"),
            english,
        );
        find_missing(
            &mut missing,
            &c.description,
            || format!("/contributes/commands/{i}/description"),
            english,
        );
    }
    for (i, p) in manifest.panels.iter().enumerate() {
        find_missing(
            &mut missing,
            &p.title,
            || format!("/contributes/panels/{i}/title"),
            english,
        );
    }
    for (i, s) in manifest.status_items.iter().enumerate() {
        find_missing(
            &mut missing,
            &s.title,
            || format!("/contributes/statusItems/{i}/title"),
            english,
        );
        find_missing(
            &mut missing,
            &s.text,
            || format!("/contributes/statusItems/{i}/text"),
            english,
        );
        find_missing(
            &mut missing,
            &s.tooltip,
            || format!("/contributes/statusItems/{i}/tooltip"),
            english,
        );
    }
    for (i, s) in manifest.settings.iter().enumerate() {
        find_missing(
            &mut missing,
            &s.title,
            || format!("/contributes/settings/{i}/title"),
            english,
        );
        if let Some(obj) = s.definition.as_object() {
            for field in ["description", "group", "deprecated"] {
                if let Some(text) = obj.get(field).and_then(Value::as_str) {
                    find_missing(
                        &mut missing,
                        text,
                        || format!("/contributes/settings/{i}/{field}"),
                        english,
                    );
                }
            }
            if let Some(words) = obj.get("keywords").and_then(Value::as_array) {
                for (j, word) in words.iter().enumerate() {
                    if let Some(word) = word.as_str() {
                        find_missing(
                            &mut missing,
                            word,
                            || format!("/contributes/settings/{i}/keywords/{j}"),
                            english,
                        );
                    }
                }
            }
            if let Some(opts) = obj.get("options").and_then(Value::as_array) {
                for (j, opt) in opts.iter().enumerate() {
                    if let Some(t) = opt.get("title").and_then(Value::as_str) {
                        find_missing(
                            &mut missing,
                            t,
                            || format!("/contributes/settings/{i}/options/{j}/title"),
                            english,
                        );
                    }
                }
            }
        }
    }
    for (i, t) in manifest.ai_tools.iter().enumerate() {
        find_missing(
            &mut missing,
            &t.description,
            || format!("/contributes/aiTools/{i}/description"),
            english,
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

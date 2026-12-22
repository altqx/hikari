use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use hikari_api::{
    API_VERSION, OrderedJson, api_reference, lua_annotations, reference_markdown, typescript_types,
};
use hikari_hotkeys::{
    default_hotkeys, hotkey_actions, hotkey_name, hotkey_window_name, hotkey_window_of,
    is_retired_hotkey, qt_keys_of_accel,
};
use hikari_i18n::{FluentArgs, I18n, native_name};
use hikari_settings::{
    Defaults, Hub, OptionsBinding, OptionsControl, SETTING_DEFINITIONS, SettingDefinition,
    SettingType, SettingValue, WindowId, catalogue_description, catalogue_label, catalogue_pages,
    catalogue_section_of, catalogue_section_title, catalogue_settings, find_options_binding,
    find_setting, options_binding_shown, options_bindings, options_conversion_fps,
    write_file_atomically,
};
use hikari_shell::{
    GUIDE_HOME_PATH, GUIDE_SITE_URL, MenuItem, default_menu_bar, guide_links, guide_surface_name,
};
use hikari_theme::{BuiltinTheme, builtin_file};
use serde_json::{Map, Value, json};

pub const DOCS_SCHEMA: u32 = 1;
const HIKARI_COMMIT: &str = env!("HIKARI_COMMIT");

const EXPORTED_DATA_FILES: [&str; 7] = [
    "commands.json",
    "settings.json",
    "guide-links.json",
    "api.json",
    "api.md",
    "hikari.lua",
    "hikari.d.ts",
];

fn is_symlink_path(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
}

fn write_checked(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let dest = dir.join(name);
    if is_symlink_path(&dest) {
        return Err(format!(
            "refusing to write symlink target {}",
            dest.display()
        ));
    }
    write_file_atomically(&dest, bytes, None)
        .map_err(|err| format!("cannot write {}: {err}", dest.display()))
}

fn write_json_checked(dir: &Path, name: &str, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|err| format!("cannot encode {name}: {err}"))?;
    text.push('\n');
    write_checked(dir, name, text.as_bytes())
}

pub fn pretty_ordered_json(value: &OrderedJson) -> String {
    let mut out = String::new();
    write_ordered_pretty(value, 0, &mut out);
    out
}

fn write_ordered_pretty(value: &OrderedJson, indent: usize, out: &mut String) {
    match value {
        OrderedJson::Null => out.push_str("null"),
        OrderedJson::Bool(true) => out.push_str("true"),
        OrderedJson::Bool(false) => out.push_str("false"),
        OrderedJson::Int(n) => {
            let _ = write!(out, "{n}");
        }
        OrderedJson::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                let _ = write!(out, "{f:.1}");
            } else {
                let _ = write!(out, "{f}");
            }
        }
        OrderedJson::String(s) => {
            if let Ok(encoded) = serde_json::to_string(s) {
                out.push_str(&encoded);
            }
        }
        OrderedJson::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            let next = indent + 2;
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..next {
                    out.push(' ');
                }
                write_ordered_pretty(item, next, out);
            }
            out.push('\n');
            for _ in 0..indent {
                out.push(' ');
            }
            out.push(']');
        }
        OrderedJson::Object(members) => {
            if members.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let next = indent + 2;
            for (idx, (k, v)) in members.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..next {
                    out.push(' ');
                }
                if let Ok(encoded) = serde_json::to_string(k) {
                    out.push_str(&encoded);
                }
                out.push_str(": ");
                write_ordered_pretty(v, next, out);
            }
            out.push('\n');
            for _ in 0..indent {
                out.push(' ');
            }
            out.push('}');
        }
    }
}

fn clean_menu_text(raw: &str) -> String {
    let base = raw.split('\t').next().unwrap_or(raw);
    let mut out = String::with_capacity(base.len());
    let mut chars = base.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn push_menu_place(menus: &mut BTreeMap<String, Vec<String>>, symbol: &str, place: String) {
    let list = menus.entry(symbol.to_owned()).or_default();
    if !list.contains(&place) {
        list.push(place);
    }
}

fn walk_menu_items(
    items: &[MenuItem],
    path: &mut Vec<String>,
    i18n: &I18n,
    menus: &mut BTreeMap<String, Vec<String>>,
) {
    for item in items {
        match item {
            MenuItem::Command {
                command_id,
                label_ftl,
            } => {
                let text = clean_menu_text(&i18n.get(label_ftl));
                if !text.is_empty() {
                    let mut full = path.clone();
                    full.push(text);
                    push_menu_place(menus, command_id, full.join(" > "));
                }
            }
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                let text = clean_menu_text(&i18n.get(label_ftl));
                path.push(text);
                walk_menu_items(items, path, i18n, menus);
                path.pop();
            }
            MenuItem::Literal(_)
            | MenuItem::LabelOnly { .. }
            | MenuItem::Heading { .. }
            | MenuItem::Separator
            | MenuItem::View(_) => {}
        }
    }
}

fn collect_command_menus(i18n: &I18n) -> BTreeMap<String, Vec<String>> {
    let mut menus: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let bar = default_menu_bar();
    for top in &bar.menus {
        let mut path = vec![clean_menu_text(&i18n.get(&top.label_ftl))];
        walk_menu_items(&top.items, &mut path, i18n, &mut menus);
    }

    let grid_menu_entries: &[(&str, &[&str])] = &[
        ("GRID_INSERT_BEFORE", &["Grid menu", "Insert", "Before"]),
        ("GRID_INSERT_AFTER", &["Grid menu", "Insert", "After"]),
        (
            "GRID_INSERT_BEFORE_VIDEO",
            &["Grid menu", "Insert", "Before with video time"],
        ),
        (
            "GRID_INSERT_AFTER_VIDEO",
            &["Grid menu", "Insert", "After with video time"],
        ),
        ("GRID_DUPLICATE_LINES", &["Grid menu", "Duplicate lines"]),
        ("GRID_DELETE_LINES", &["Grid menu", "Delete lines"]),
        ("GRID_FILTER", &["Grid options", "Filtering", "Filter"]),
        (
            "GRID_FILTER_IGNORE_IN_ACTIONS",
            &["Grid options", "Ignore filtering in some actions"],
        ),
        ("GRID_HIDE_LAYER", &["Grid header menu", "Layer"]),
        ("GRID_HIDE_START", &["Grid header menu", "Start"]),
        ("GRID_HIDE_END", &["Grid header menu", "End"]),
        ("GRID_HIDE_STYLE", &["Grid header menu", "Style"]),
        ("GRID_HIDE_ACTOR", &["Grid header menu", "Actor"]),
        ("GRID_HIDE_EFFECT", &["Grid header menu", "Effect"]),
        ("GRID_HIDE_CPS", &["Grid header menu", "CPS"]),
    ];
    for &(symbol, parts) in grid_menu_entries {
        push_menu_place(&mut menus, symbol, parts.join(" > "));
    }

    menus
}

fn build_commands_json(i18n: &I18n) -> Value {
    let menus = collect_command_menus(i18n);
    let mut defaults: BTreeMap<i32, Vec<Value>> = BTreeMap::new();
    for (key, hotkey) in default_hotkeys() {
        if !hotkey.accel.is_empty() {
            defaults.entry(key.id).or_default().push(json!({
                "context": hotkey_window_name(key.window),
                "keys": qt_keys_of_accel(&hotkey.accel),
            }));
        }
    }

    let mut by_id: BTreeMap<i32, Value> = BTreeMap::new();
    for action in hotkey_actions() {
        let Some(name) = hotkey_name(action.id) else {
            continue;
        };
        if name.is_empty() || is_retired_hotkey(action.id) {
            continue;
        }
        let default_keys = defaults.get(&action.id).cloned().unwrap_or_default();
        let command_menus = menus.get(action.symbol).cloned().unwrap_or_default();
        by_id.insert(
            action.id,
            json!({
                "id": action.id,
                "symbol": action.symbol,
                "name": name,
                "context": hotkey_window_name(hotkey_window_of(action.id)),
                "defaultKeys": default_keys,
                "menus": command_menus,
            }),
        );
    }

    let list: Vec<Value> = by_id.into_values().collect();
    json!({ "commands": list })
}

fn setting_type_name(ty: SettingType) -> &'static str {
    match ty {
        SettingType::Bool => "bool",
        SettingType::Int => "int",
        SettingType::String => "string",
        SettingType::StringList => "stringList",
    }
}

fn setting_value_to_json(val: &SettingValue) -> Value {
    match val {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(n) => Value::Number((*n).into()),
        SettingValue::Text(s) => Value::String(s.clone()),
        SettingValue::List(items) => {
            Value::Array(items.iter().cloned().map(Value::String).collect())
        }
    }
}

fn control_of(definition: &SettingDefinition, binding: Option<&OptionsBinding>) -> &'static str {
    if let Some(binding) = binding {
        return match binding.control {
            OptionsControl::Check => "check",
            OptionsControl::Number => "number",
            OptionsControl::Text | OptionsControl::ZoomText => "text",
            OptionsControl::Font => "font",
            _ => "choice",
        };
    }
    match definition.setting_type {
        SettingType::Bool => "check",
        SettingType::Int => "number",
        SettingType::String | SettingType::StringList => "text",
    }
}

fn extra_setting_metadata(key: &str, i18n: &I18n) -> Map<String, Value> {
    let mut extra = Map::new();
    match key {
        "program.tabTextMaxChars" => {
            extra.insert("control".to_owned(), Value::String("number".to_owned()));
            extra.insert("min".to_owned(), Value::Number(20.into()));
            extra.insert("max".to_owned(), Value::Number(150.into()));
            extra.insert("default".to_owned(), Value::Number(40.into()));
        }
        "appearance.theme" => {
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.theme", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
        }
        "appearance.followSystem" => {
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.theme", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert("control".to_owned(), Value::String("check".to_owned()));
        }
        "appearance.lightTheme" => {
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.theme", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
            extra.insert(
                "values".to_owned(),
                json!([{ "value": "light", "label": i18n.get("options-light").into_owned() }]),
            );
        }
        "appearance.darkTheme" => {
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.theme", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
            extra.insert(
                "values".to_owned(),
                json!([{ "value": "dark", "label": i18n.get("options-dark").into_owned() }]),
            );
        }
        "appearance.accents" => {
            let accents: Vec<Value> = builtin_file(BuiltinTheme::Dark)
                .accents
                .into_iter()
                .map(|a| json!({ "value": a.id, "label": a.title }))
                .collect();
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.accentColour", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert(
                "label".to_owned(),
                Value::String(i18n.get("options-accent").into_owned()),
            );
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
            extra.insert("values".to_owned(), Value::Array(accents));
        }
        "appearance.colours" => {
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.uiColours", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert(
                "label".to_owned(),
                Value::String(i18n.get("options-ui-colours").into_owned()),
            );
        }
        "appearance.titleBar" => {
            extra.insert(
                "section".to_owned(),
                Value::String(catalogue_section_title("appearance.window", &|id| {
                    i18n.get(id)
                })),
            );
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
        }
        "video.subtitleProvider" => {
            let mut args = FluentArgs::new();
            args.set("arg1", "vsfiltermod_textsub");
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
            extra.insert(
                "values".to_owned(),
                json!([
                    { "value": "libass", "label": "libass" },
                    {
                        "value": "vsfiltermod_textsub",
                        "label": i18n.format("options-renderer-slow-only-for-vsfiltermod", &args)
                    }
                ]),
            );
        }
        "audio.outputHostApi" => {
            extra.insert("platform".to_owned(), Value::String("windows".to_owned()));
            extra.insert("control".to_owned(), Value::String("choice".to_owned()));
            extra.insert(
                "values".to_owned(),
                json!([
                    { "value": 0, "label": "WASAPI" },
                    { "value": 1, "label": "DirectSound" },
                    { "value": 2, "label": "MME" }
                ]),
            );
        }
        _ => {}
    }
    extra
}

fn choice_values(binding: Option<&OptionsBinding>, i18n: &I18n) -> Vec<Value> {
    let Some(binding) = binding else {
        return Vec::new();
    };
    match binding.control {
        OptionsControl::Language => {
            let mut tags: Vec<&str> = i18n
                .available_languages()
                .iter()
                .map(String::as_str)
                .collect();
            tags.sort_unstable();
            tags.dedup();
            if let Some(pos) = tags.iter().position(|&t| t == "en") {
                tags.remove(pos);
            }
            tags.insert(0, "en");
            tags.into_iter()
                .map(|tag| {
                    let name = native_name(tag).unwrap_or(tag);
                    json!({ "value": tag, "label": name })
                })
                .collect()
        }
        OptionsControl::ComboText => options_conversion_fps()
            .iter()
            .map(|&fps| json!({ "value": fps, "label": fps }))
            .collect(),
        OptionsControl::IndexChoice => (0..binding.entries)
            .map(|idx| json!({ "value": idx, "label": idx.to_string() }))
            .collect(),
        _ => Vec::new(),
    }
}

fn fallback_section_for(key: &str) -> &'static str {
    let section = catalogue_section_of(key);
    if !section.is_empty() {
        return section;
    }
    if key.starts_with("appearance.") {
        match key {
            "appearance.accents" => "appearance.accentColour",
            "appearance.colours" => "appearance.uiColours",
            "appearance.titleBar" => "appearance.window",
            "appearance.iconTheme" => "appearance.icons",
            _ => "appearance.theme",
        }
    } else if key == "program.font" || key == "program.fontSize" {
        "appearance.font"
    } else {
        "general.general"
    }
}

fn add_setting_row(
    key: &str,
    section_override: Option<&str>,
    control_override: Option<&str>,
    hub: &Hub,
    i18n: &I18n,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<Value>,
) {
    let Some(definition) = find_setting(key) else {
        return;
    };
    if !seen.insert(key.to_owned()) {
        return;
    }
    let binding = find_options_binding(definition.id);
    let section_key = section_override
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_section_for(key));
    let page = section_key.split_once('.').map_or(section_key, |(p, _)| p);
    let section_title = catalogue_section_title(section_key, &|id| i18n.get(id));
    let mut label_text = catalogue_label(key, &|id| i18n.get(id));
    let hint_text = catalogue_description(key, &|id| i18n.get(id));
    let extra = extra_setting_metadata(key, i18n);
    let control = control_override
        .or_else(|| extra.get("control").and_then(Value::as_str))
        .unwrap_or_else(|| control_of(definition, binding));
    if label_text.is_empty() {
        label_text = extra
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| key.to_owned());
    }
    let default_val = setting_value_to_json(&hub.value(definition, WindowId(0)));

    let mut obj = Map::new();
    obj.insert("key".to_owned(), Value::String(key.to_owned()));
    obj.insert("page".to_owned(), Value::String(page.to_owned()));
    obj.insert(
        "section".to_owned(),
        Value::String(if section_title.is_empty() {
            page.to_owned()
        } else {
            section_title
        }),
    );
    obj.insert("label".to_owned(), Value::String(label_text));
    obj.insert("hint".to_owned(), Value::String(hint_text));
    obj.insert("control".to_owned(), Value::String(control.to_owned()));
    obj.insert(
        "type".to_owned(),
        Value::String(setting_type_name(definition.setting_type).to_owned()),
    );
    obj.insert("default".to_owned(), default_val);
    obj.insert(
        "userOnly".to_owned(),
        Value::Bool(definition.guard().is_some()),
    );

    if control == "number" {
        let bound = binding.is_some_and(|b| b.control == OptionsControl::Number);
        let min = if bound {
            binding.map_or(0, |b| b.min)
        } else {
            0
        };
        let max = if bound {
            binding.map_or(0, |b| b.max)
        } else {
            0
        };
        obj.insert("min".to_owned(), Value::Number(min.into()));
        obj.insert("max".to_owned(), Value::Number(max.into()));
    }
    if control == "choice" {
        obj.insert(
            "values".to_owned(),
            Value::Array(choice_values(binding, i18n)),
        );
    }
    let is_font = control == "font";
    for (k, v) in extra {
        if !v.as_str().is_some_and(str::is_empty) {
            obj.insert(k, v);
        }
    }
    out.push(Value::Object(obj));

    if is_font
        && let Some(binding) = binding
        && !binding.size_setting.is_empty()
    {
        add_setting_row(
            binding.size_setting,
            Some(section_key),
            Some("number"),
            hub,
            i18n,
            seen,
            out,
        );
    }
}

fn build_settings_json(i18n: &I18n) -> Value {
    let hub = Hub::new(Defaults::default());
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();

    for key in catalogue_settings() {
        if options_binding_shown(key) {
            add_setting_row(key, None, None, &hub, i18n, &mut seen, &mut rows);
        }
    }
    for binding in options_bindings() {
        if options_binding_shown(binding.setting) {
            add_setting_row(
                binding.setting,
                None,
                None,
                &hub,
                i18n,
                &mut seen,
                &mut rows,
            );
        }
    }
    for def in SETTING_DEFINITIONS {
        if def.id.starts_with("appearance.")
            || def.id == "program.font"
            || def.id == "program.fontSize"
        {
            add_setting_row(def.id, None, None, &hub, i18n, &mut seen, &mut rows);
        }
    }

    let pages: Vec<Value> = catalogue_pages(&|id| i18n.get(id))
        .into_iter()
        .map(|p| json!({ "id": p.id, "name": p.name }))
        .collect();

    json!({
        "pages": pages,
        "settings": rows,
    })
}

fn build_guide_links_json() -> Value {
    let links: Vec<Value> = guide_links()
        .iter()
        .map(|link| {
            json!({
                "kind": guide_surface_name(link.kind),
                "id": link.id,
                "path": link.path,
            })
        })
        .collect();
    json!({
        "site": GUIDE_SITE_URL,
        "home": GUIDE_HOME_PATH,
        "links": links,
    })
}

fn build_meta_json(app_version: &str) -> Value {
    json!({
        "schema": DOCS_SCHEMA,
        "application": "HikariSub",
        "version": app_version,
        "commit": HIKARI_COMMIT,
        "site": GUIDE_SITE_URL,
        "api": API_VERSION,
        "files": EXPORTED_DATA_FILES,
    })
}

/// Exports deterministic HikariSub documentation artifacts (`meta.json`, `commands.json`,
/// `settings.json`, `guide-links.json`, `api.json`, `api.md`, `hikari.lua`, `hikari.d.ts`)
/// into `dir` using atomic writes and refusing symlink targets.
pub fn export_docs(dir: &Path, app_version: &str) -> Result<(), String> {
    if is_symlink_path(dir) {
        return Err(format!(
            "refusing to export into symlink directory {}",
            dir.display()
        ));
    }
    fs::create_dir_all(dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    if is_symlink_path(dir) {
        return Err(format!(
            "refusing to export into symlink directory {}",
            dir.display()
        ));
    }

    let i18n = I18n::bundled();
    let api_ref = api_reference();
    let mut api_json = pretty_ordered_json(&api_ref);
    api_json.push('\n');

    write_json_checked(dir, "commands.json", &build_commands_json(&i18n))?;
    write_json_checked(dir, "settings.json", &build_settings_json(&i18n))?;
    write_json_checked(dir, "guide-links.json", &build_guide_links_json())?;
    write_checked(dir, "api.json", api_json.as_bytes())?;
    write_checked(dir, "api.md", reference_markdown(&api_ref).as_bytes())?;
    write_checked(dir, "hikari.lua", lua_annotations(&api_ref).as_bytes())?;
    write_checked(dir, "hikari.d.ts", typescript_types(&api_ref).as_bytes())?;
    write_json_checked(dir, "meta.json", &build_meta_json(app_version))?;
    Ok(())
}

/// Removes stale temporary directories in `root` whose names start with `prefix` and whose
/// modification time is older than `max_age`. Refuses symlink `root` and skips symlink children.
#[allow(dead_code)]
pub fn remove_stale_temp_dirs(root: &Path, prefix: &str, max_age: Duration) -> usize {
    remove_stale_temp_dirs_at(root, prefix, max_age, SystemTime::now())
}

fn remove_stale_temp_dirs_at(
    root: &Path,
    prefix: &str,
    max_age: Duration,
    now: SystemTime,
) -> usize {
    let Ok(root_meta) = fs::symlink_metadata(root) else {
        return 0;
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(prefix) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age >= max_age && fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_root(label: &str) -> std::path::PathBuf {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-docs-export-unit-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp root");
        dir
    }

    #[cfg(unix)]
    fn set_dir_modified(path: &Path, time: SystemTime) {
        fs::File::open(path)
            .expect("open dir for set_modified")
            .set_modified(time)
            .expect("set dir modified");
    }

    #[cfg(windows)]
    fn set_dir_modified(path: &Path, time: SystemTime) {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .expect("open dir for set_modified")
            .set_modified(time)
            .expect("set dir modified");
    }

    #[test]
    fn a_killed_runs_folders_go_at_the_next_start() {
        let root = temp_root("stale");
        let stale = root.join("hikari-run-stale0");
        let fresh = root.join("hikari-run-fresh0");
        let unrelated = root.join("other-dir");
        fs::create_dir_all(stale.join("home")).expect("create stale");
        fs::create_dir_all(&unrelated).expect("create unrelated");
        fs::create_dir_all(&fresh).expect("create fresh");

        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 - 600);
        let recent = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 - 5);
        set_dir_modified(&stale, old);
        set_dir_modified(&unrelated, old);
        set_dir_modified(&fresh, recent);

        let removed = remove_stale_temp_dirs_at(&root, "hikari-run-", Duration::from_secs(60), now);
        assert_eq!(removed, 1);
        assert!(!stale.exists());
        assert!(fresh.exists());
        assert!(unrelated.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn docs_export_and_cleanup_refuse_symlinks() {
        let root = temp_root("symlink");
        let real_dir = root.join("real");
        fs::create_dir_all(&real_dir).expect("real dir");
        let link_dir = root.join("link-out");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("dir symlink");
        assert!(export_docs(&link_dir, "0.1.0-test").is_err());

        let out_dir = root.join("out");
        fs::create_dir_all(&out_dir).expect("out dir");
        let target_file = root.join("target.txt");
        fs::write(&target_file, "keep").expect("target file");
        std::os::unix::fs::symlink(&target_file, out_dir.join("meta.json")).expect("meta symlink");
        assert!(export_docs(&out_dir, "0.1.0-test").is_err());
        assert_eq!(fs::read_to_string(&target_file).expect("read"), "keep");

        let outside = temp_root("outside-keep");
        let linked_stale = root.join("hikari-run-linked");
        std::os::unix::fs::symlink(&outside, &linked_stale).expect("stale symlink");
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 - 600);
        set_dir_modified(&outside, old);
        assert_eq!(
            remove_stale_temp_dirs_at(&root, "hikari-run-", Duration::from_secs(60), now),
            0
        );
        assert!(outside.exists());

        let _ = fs::remove_dir_all(&outside);
        let _ = fs::remove_dir_all(&root);
    }
}

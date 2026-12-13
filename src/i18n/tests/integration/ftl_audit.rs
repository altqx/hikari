#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use fluent_syntax::ast::{Expression, Pattern, PatternElement};
use hikari_i18n::LOCALES;
use hikari_i18n::ftl::PluralRule;
use hikari_i18n::id::{context_file_stem, context_slug};
use hikari_i18n::verify::{list_ftl_files, parse_ftl_file};
use unic_langid::LanguageIdentifier;

const NON_EN_LOCALES: &[&str] = &["pl", "ko-KR", "ta", "th-TH"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("src/i18n sits two levels under repo root")
        .to_path_buf()
}

fn read_context_registry(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    let mut saw_header = false;
    for (idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !saw_header {
            if line != "context\tsurface" {
                return Err(format!(
                    "line {}: expected header `context\\tsurface`",
                    idx + 1
                ));
            }
            saw_header = true;
            continue;
        }
        let mut parts = line.split('\t');
        let Some(ctx) = parts.next() else {
            return Err(format!("line {}: missing context", idx + 1));
        };
        let Some(surface) = parts.next() else {
            return Err(format!("line {}: missing surface", idx + 1));
        };
        if parts.next().is_some() || ctx.trim().is_empty() || surface.trim().is_empty() {
            return Err(format!(
                "line {}: expected exactly two non-empty columns",
                idx + 1
            ));
        }
        if map.insert(ctx.to_string(), surface.to_string()).is_some() {
            return Err(format!("line {}: duplicate context `{ctx}`", idx + 1));
        }
    }
    if !saw_header || map.is_empty() {
        return Err("context registry has no entries".to_string());
    }
    Ok(map)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StyleAllowRow {
    context: String,
    source: String,
    rule: String,
}

fn read_style_allowlist(text: &str) -> Result<Vec<StyleAllowRow>, String> {
    let mut rows = Vec::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') || line == "context\tsource\trule\treason" {
            continue;
        }
        let cells: Vec<&str> = line.split('\t').collect();
        if cells.len() != 4 || cells[3].trim().is_empty() {
            return Err(format!(
                "line {} needs context, source, rule and a reason",
                idx + 1
            ));
        }
        rows.push(StyleAllowRow {
            context: cells[0].to_string(),
            source: cells[1].to_string(),
            rule: cells[2].to_string(),
        });
    }
    Ok(rows)
}

fn without_mnemonics(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            match chars.peek().copied() {
                Some(next) if !next.is_whitespace() => {
                    out.push(next);
                    chars.next();
                }
                _ => out.push('&'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_proper_name(word: &str) -> bool {
    matches!(
        word,
        "HikariSub"
            | "Aegisub"
            | "Kainote"
            | "ASS"
            | "SSA"
            | "SRT"
            | "VTT"
            | "MicroDVD"
            | "MPL2"
            | "TMPlayer"
            | "TTML"
            | "Lua"
            | "MoonScript"
            | "Windows"
            | "Linux"
            | "macOS"
            | "Matroska"
            | "MKV"
            | "FFmpeg"
            | "DirectShow"
            | "Harper"
            | "Hunspell"
            | "Discord"
            | "PostHog"
            | "Unicode"
            | "VSFilter"
            | "VSFilterMod"
            | "libass"
            | "Qt"
            | "Git"
            | "GitHub"
            | "Automattic"
            | "AUR"
            | "AppImage"
            | "Ctrl"
            | "Shift"
            | "Alt"
            | "Enter"
            | "Esc"
            | "Tab"
            | "Del"
            | "Backspace"
            | "OK"
            | "CPS"
            | "FPS"
            | "ID"
            | "URL"
            | "JSON"
            | "TOML"
            | "XML"
            | "GUI"
            | "UI"
            | "RGB"
            | "TV"
            | "PC"
            | "AI"
            | "DPI"
            | "DependencyControl"
            | "English"
            | "Japanese"
            | "Korean"
            | "Polish"
            | "Tamil"
            | "Thai"
            | "Romaji"
            | "Kanji"
            | "MeCab"
            | "Wayland"
            | "X11"
            | "GNU"
            | "GPL"
            | "Apache"
            | "Script"
            | "Info"
            | "Events"
            | "Fonts"
            | "Graphics"
            | "Grid"
            | "Line"
            | "Log"
            | "Home"
            | "Automation"
            | "Settings"
            | "Reference"
            | "Spellchecker"
            | "Style"
            | "Timing"
            | "Translation"
            | "Template"
            | "Original"
            | "Translated"
            | "Unconfirmed"
            | "Audio"
            | "Video"
    )
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn contains_american_spelling(text: &str) -> bool {
    let cleaned = text
        .replace("General Public License", "")
        .replace("Apache License", "");
    let lower = cleaned.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let w = &lower[start..i];
        let exact = matches!(
            w,
            "color"
                | "colors"
                | "colored"
                | "coloring"
                | "center"
                | "centered"
                | "centers"
                | "gray"
                | "canceled"
                | "canceling"
                | "labeled"
                | "labeling"
                | "catalog"
                | "catalogs"
                | "toward"
                | "afterward"
                | "analog"
        );
        let prefix = w.starts_with("behavior")
            || w.starts_with("favorite")
            || w.starts_with("analyz")
            || w.starts_with("artifact")
            || [
                "initializ",
                "organiz",
                "capitaliz",
                "normaliz",
                "synchroniz",
                "recogniz",
                "optimiz",
                "customiz",
                "minimiz",
                "maximiz",
                "prioritiz",
                "serializ",
                "visualiz",
                "authoriz",
                "utiliz",
                "specializ",
                "summariz",
            ]
            .iter()
            .any(|p| w.starts_with(p));
        if exact || prefix {
            return true;
        }
    }
    false
}

fn has_ascii_apostrophe_in_word(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '\'' {
            let prev = i > 0 && is_word_char(chars[i - 1]);
            let next = i + 1 < chars.len() && is_word_char(chars[i + 1]);
            if prev || next {
                return true;
            }
        }
    }
    false
}

fn contains_word_case_insensitive(text: &str, needle: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let nchars: Vec<char> = needle.chars().collect();
    let mut i = 0;
    while i + nchars.len() <= chars.len() {
        if chars[i..i + nchars.len()] == nchars[..] {
            let left_ok = i == 0 || !is_word_char(chars[i - 1]);
            let right_ok =
                i + nchars.len() == chars.len() || !is_word_char(chars[i + nchars.len()]);
            if left_ok && right_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_label(text: &str) -> bool {
    let trimmed = text.trim_end();
    let ends_sentence = trimmed.ends_with('.') || trimmed.ends_with('?') || trimmed.ends_with('!');
    !ends_sentence && text.split(' ').filter(|s| !s.is_empty()).count() <= 8
}

fn starts_anew(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches([' ', '\t']);
    if trimmed.ends_with('\n') {
        return true;
    }
    let Some(last) = trimmed.chars().next_back() else {
        return true;
    };
    matches!(
        last,
        ':' | '.' | '?' | '!' | '“' | '"' | '(' | '›' | '>' | '/' | '-' | '·'
    )
}

fn text_style_problems(source: &str) -> Vec<&'static str> {
    let text = without_mnemonics(source);
    let mut rules = Vec::new();
    if text.contains("...") {
        rules.push("ellipsis");
    }
    if text.contains('"') || has_ascii_apostrophe_in_word(&text) {
        rules.push("quotes");
    }
    if contains_american_spelling(&text) {
        rules.push("spelling");
    }
    if text.starts_with("The ") && is_label(&text) {
        rules.push("leading-the");
    }
    if text.chars().count() < 60 && text.trim().ends_with(':') {
        rules.push("colon");
    }
    if text != text.trim() || text.contains("  ") {
        rules.push("whitespace");
    }
    if text.contains('\t') {
        rules.push("hard-coded-key");
    }
    if contains_word_case_insensitive(&text, "please") {
        rules.push("please");
    }

    // Extract words matching `[A-Za-z][\w’'+.-]*`
    let mut words: Vec<(usize, &str)> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < text.len() {
                let ch = text[i..].chars().next().expect("utf-8");
                if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '’' | '\'' | '+' | '.' | '-')
                {
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
            words.push((start, &text[start..i]));
        } else {
            let ch = text[i..].chars().next().expect("utf-8");
            i += ch.len_utf8();
        }
    }

    if text.chars().count() < 60 && (2..=8).contains(&words.len()) {
        for &(start, w) in &words[1..] {
            let mut bare = w.trim_end_matches('.');
            if let Some(stripped) = bare.strip_suffix("’s").or_else(|| bare.strip_suffix("'s")) {
                bare = stripped;
            }
            let mut chars = w.chars();
            let first = chars.next().expect("non-empty word");
            let identifier = chars.any(char::is_uppercase);
            let key = bare.split('+').next().unwrap_or(bare);
            let all_upper = w == w.to_uppercase();
            if first.is_uppercase()
                && !all_upper
                && !identifier
                && !is_proper_name(key)
                && !starts_anew(&text[..start])
            {
                rules.push("title-case");
                break;
            }
        }
    }

    rules
}

fn escape_tsv(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn eval_pattern_as_qt_source(bundle: &FluentBundle<FluentResource>, pat: &Pattern<&str>) -> String {
    let mut args = FluentArgs::new();
    for i in 1..=9 {
        args.set(format!("arg{i}"), format!("%{i}"));
    }
    args.set("count", "%n");
    args.set("variables", "%1");
    let mut errs = Vec::new();
    bundle
        .format_pattern(pat, Some(&args), &mut errs)
        .into_owned()
}

fn eval_en_forms_as_qt_sources(
    bundle: &FluentBundle<FluentResource>,
    pat: &Pattern<&str>,
) -> Vec<String> {
    if let [
        PatternElement::Placeable {
            expression: Expression::Select { variants, .. },
        },
    ] = pat.elements.as_slice()
    {
        return variants
            .iter()
            .map(|v| eval_pattern_as_qt_source(bundle, &v.value))
            .collect();
    }
    vec![eval_pattern_as_qt_source(bundle, pat)]
}

fn load_single_file_bundle(locale: &str, source: &str) -> FluentBundle<FluentResource> {
    let lang: LanguageIdentifier = locale.parse().expect("valid locale");
    let mut bundle = FluentBundle::new(vec![lang]);
    bundle.set_use_isolating(false);
    let res = FluentResource::try_new(source.to_string()).expect("valid ftl");
    bundle.add_resource(res).expect("no duplicate ids");
    bundle
}

// parity: ContextRegistry.ReadsContextsAndRefusesBrokenFiles
#[test]
fn context_registry_reads_and_refuses_broken_files() {
    let valid =
        read_context_registry("# comment\ncontext\tsurface\nHikariSub.Editor\tThe line editor\n")
            .expect("valid registry");
    assert_eq!(
        valid.get("HikariSub.Editor").map(String::as_str),
        Some("The line editor")
    );
    assert!(read_context_registry("HikariSub.Editor\tx\n").is_err());
    assert!(read_context_registry("context\tsurface\nHikariSub.Editor\n").is_err());
    assert!(read_context_registry("context\tsurface\nA\tx\nA\ty\n").is_err());
    assert!(read_context_registry("context\tsurface\n").is_err());
}

// parity: CheckedIn.CatalogsUseTheRegisteredContexts
#[test]
fn checked_in_catalogs_use_registered_contexts() {
    let root = repo_root();
    let contexts = read_context_registry(
        &fs::read_to_string(root.join("i18n/contexts.tsv")).expect("read contexts.tsv"),
    )
    .expect("valid contexts.tsv");
    assert!(!contexts.contains_key(hikari_i18n::GETTEXT_CONTEXT));
    for ctx in contexts.keys() {
        assert!(
            ctx.starts_with("HikariSub.") || ctx == "QGuiApplication",
            "unexpected context `{ctx}`"
        );
    }

    let registered_stems: BTreeSet<String> =
        contexts.keys().map(|ctx| context_file_stem(ctx)).collect();
    let locales_dir = root.join("i18n/locales");

    for &locale in LOCALES {
        for path in list_ftl_files(&locales_dir.join(locale)).expect("list ftl") {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("utf-8 stem");
            if stem == hikari_i18n::GETTEXT_DOMAIN {
                continue;
            }
            assert!(
                registered_stems.contains(stem),
                "{locale}/{stem}.ftl is not registered in i18n/contexts.tsv"
            );
            let parsed = parse_ftl_file(&path).expect("parse ftl");
            let prefix = format!("{stem}-");
            for id in &parsed.message_ids {
                assert!(
                    id.starts_with(&prefix),
                    "{locale}/{stem}.ftl: message `{id}` lacks context prefix `{prefix}`"
                );
            }
        }
    }
}

// parity: CheckedIn.CatalogsHoldTheGridHeadings
#[test]
fn checked_in_catalogs_hold_grid_headings() {
    let root = repo_root();
    let locales_dir = root.join("i18n/locales");
    let headings = [
        "L.",
        "Start",
        "End",
        "Style",
        "Actor",
        "Left",
        "Right",
        "Vert.",
        "Effect",
        "CPS",
        "Wraps",
        "Text",
        "Original text",
        "Translation",
    ];

    let en_grid = parse_ftl_file(&locales_dir.join("en/grid.ftl")).expect("parse en/grid.ftl");
    let en_bundle = load_single_file_bundle("en", &en_grid.source);
    let mut heading_ids: BTreeMap<String, String> = BTreeMap::new();
    for id in &en_grid.message_ids {
        let pat = en_bundle
            .get_message(id)
            .and_then(|m| m.value())
            .expect("value");
        let text = eval_pattern_as_qt_source(&en_bundle, pat);
        assert_ne!(text, "#", "en/grid.ftl must not contain `#` heading");
        if headings.contains(&text.as_str()) && en_grid.variables[id].is_empty() {
            heading_ids.entry(text).or_insert_with(|| id.clone());
        }
    }
    for heading in headings {
        assert!(
            heading_ids.contains_key(heading),
            "en/grid.ftl missing heading `{heading}`"
        );
    }

    for &locale in NON_EN_LOCALES {
        let grid = parse_ftl_file(&locales_dir.join(locale).join("grid.ftl")).expect("parse grid");
        let bundle = load_single_file_bundle(locale, &grid.source);
        for heading in headings {
            let id = &heading_ids[heading];
            let pat = bundle
                .get_message(id)
                .and_then(|m| m.value())
                .unwrap_or_else(|| panic!("{locale}/grid.ftl missing `{id}` (`{heading}`)"));
            let text = eval_pattern_as_qt_source(&bundle, pat);
            assert!(
                !text.is_empty(),
                "{locale}/grid.ftl has empty translation for `{id}` (`{heading}`)"
            );
        }
    }
}

// parity: CheckedIn.InterfaceCopyIsSentenceCase
#[test]
fn checked_in_interface_copy_is_sentence_case() {
    let root = repo_root();
    let locales_dir = root.join("i18n/locales");

    let en_gettext =
        parse_ftl_file(&locales_dir.join("en/automation-gettext.ftl")).expect("en gettext");
    let en_gt_bundle = load_single_file_bundle("en", &en_gettext.source);
    let mut legacy: BTreeSet<String> = BTreeSet::new();
    for id in &en_gettext.message_ids {
        if let Some(pat) = en_gt_bundle.get_message(id).and_then(|m| m.value()) {
            legacy.insert(eval_pattern_as_qt_source(&en_gt_bundle, pat));
        }
    }

    let targets = ["Line", "Lines", "Document", "Documents", "Untitled"];
    let mut checked = 0usize;
    let mut failures = Vec::new();

    for path in list_ftl_files(&locales_dir.join("en")).expect("list en ftl") {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if stem == hikari_i18n::GETTEXT_DOMAIN {
            continue;
        }
        let parsed = parse_ftl_file(&path).expect("parse en ftl");
        let bundle = load_single_file_bundle("en", &parsed.source);
        for id in &parsed.message_ids {
            let pat = bundle
                .get_message(id)
                .and_then(|m| m.value())
                .expect("value");
            for source in eval_en_forms_as_qt_sources(&bundle, pat) {
                if legacy.contains(&source) {
                    continue;
                }
                checked += 1;
                let chars: Vec<(usize, char)> = source.char_indices().collect();
                for target in targets {
                    let mut search_from = 0;
                    while let Some(rel) = source[search_from..].find(target) {
                        let start = search_from + rel;
                        let end = start + target.len();
                        search_from = end;
                        let left_word = source[..start]
                            .chars()
                            .next_back()
                            .is_some_and(is_word_char);
                        let right_word = source[end..].chars().next().is_some_and(is_word_char);
                        if left_word || right_word {
                            continue;
                        }
                        let before = source[..start].trim_end_matches(' ');
                        let sentence_start = before.is_empty()
                            || before
                                .chars()
                                .next_back()
                                .is_some_and(|c| matches!(c, '.' | '!' | '?' | ':' | '\n'));
                        if !sentence_start {
                            failures.push(format!(
                                "{stem}/{id}: \"{source}\" (mid-sentence `{target}`)"
                            ));
                        }
                        let _ = &chars;
                    }
                }
            }
        }
    }

    assert!(checked > 300, "checked only {checked} messages");
    assert!(
        failures.is_empty(),
        "sentence-case violations:\n{}",
        failures.join("\n")
    );
}

// parity: CheckedIn.TranslationsKeepTheSourcesPlaceholders
#[test]
fn checked_in_translations_keep_source_placeholders() {
    let locales_dir = repo_root().join("i18n/locales");
    let mut en_vars: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in list_ftl_files(&locales_dir.join("en")).expect("list en ftl") {
        if path.file_stem().and_then(|s| s.to_str()) == Some(hikari_i18n::GETTEXT_DOMAIN) {
            continue;
        }
        let parsed = parse_ftl_file(&path).expect("parse en");
        en_vars.extend(parsed.variables);
    }

    for &locale in NON_EN_LOCALES {
        let single_form = PluralRule::for_locale(locale) == PluralRule::Single;
        let mut checked = 0usize;
        let mut failures = Vec::new();
        for path in list_ftl_files(&locales_dir.join(locale)).expect("list locale ftl") {
            if path.file_stem().and_then(|s| s.to_str()) == Some(hikari_i18n::GETTEXT_DOMAIN) {
                continue;
            }
            let parsed = parse_ftl_file(&path).expect("parse locale");
            for (id, vars) in &parsed.variables {
                let Some(expected) = en_vars.get(id) else {
                    failures.push(format!("{locale}: `{id}` missing from `en`"));
                    continue;
                };
                let mismatch =
                    if single_form && expected.contains("count") && !vars.contains("count") {
                        let mut without_count = expected.clone();
                        without_count.remove("count");
                        vars != &without_count
                    } else {
                        vars != expected
                    };
                if mismatch {
                    failures.push(format!(
                        "{locale}: `{id}` placeholders {vars:?} != en {expected:?}"
                    ));
                }
                checked += 1;
            }
        }
        assert!(checked > 700, "{locale}: checked only {checked} messages");
        assert!(
            failures.is_empty(),
            "{locale} placeholder mismatches:\n{}",
            failures.join("\n")
        );
    }
}

// parity: TextStyle.FindsEachRule
#[test]
fn text_style_finds_each_rule() {
    let has = |source: &str, rule: &str| text_style_problems(source).contains(&rule);
    assert!(has("Shift times...", "ellipsis"));
    assert!(!has("Shift times…", "ellipsis"));
    assert!(has("Don't send", "quotes"));
    assert!(has("the conversion style \"%1\".", "quotes"));
    assert!(!has("Don’t send “%1”", "quotes"));
    assert!(has("Border color", "spelling"));
    assert!(has("Top-center", "spelling"));
    assert!(has("Failed to initialize the renderer.", "spelling"));
    assert!(has("Add to catalog", "spelling"));
    assert!(!has("Border colour", "spelling"));
    assert!(!has("Resize the window", "spelling"));
    assert!(!has(
        "HikariSub is free software under the GNU General Public License, version 3.",
        "spelling"
    ));
    assert!(has("The starting time", "leading-the"));
    assert!(!has("The list keeps at least one tag.", "leading-the"));
    assert!(!has("the file could not be read", "leading-the"));
    assert!(has("Filtering mode:", "colon"));
    assert!(!has("Line %1: no end time", "colon"));
    assert!(has("Video: ", "whitespace"));
    assert!(has("Copy\tCtrl+C", "hard-coded-key"));
    assert!(has("Please choose a file", "please"));
    assert!(has("Apply to All", "title-case"));
    assert!(has("Insert &Tag at text beginning", "title-case"));
    assert!(!has("Open in Style manager", "title-case"));
    assert!(!has("Use the Grid’s selection", "title-case"));
    assert!(has("Open the Style Manager’s list", "title-case"));
    assert!(!has("Saves %1 · Discards %2", "title-case"));
    assert!(!has("Show VSFilterMod tags", "title-case"));
    assert!(!has("Shift &times…", "title-case"));
    assert!(!has("Styles used:\n%1\nStyles deleted:\n%2", "title-case"));
    assert!(!has("Cannot change YCbCr matrix", "title-case"));
    assert!(!has("Scale on X and Y axes", "title-case"));
    assert!(!has(
        "Shift+wheel and Ctrl+wheel on the waveform zoom too",
        "title-case"
    ));
    assert!(has("Completed Successfully, %1 %2.", "title-case"));
}

// parity: TextStyle.AllowListRowsNeedAReason
#[test]
fn text_style_allowlist_rows_need_a_reason() {
    let ok = read_style_allowlist(
        "context\tsource\trule\treason\nHikariSub.Grid\tStyles\tspelling\tpending\n",
    )
    .expect("valid row");
    assert_eq!(ok.len(), 1);
    assert!(
        read_style_allowlist("context\tsource\trule\treason\nHikariSub.Grid\tStyles\tspelling\t\n")
            .is_err()
    );
}

// parity: CheckedIn.InterfaceTextFollowsTheStyleGuide
#[test]
fn checked_in_interface_text_follows_style_guide() {
    let root = repo_root();
    let contexts = read_context_registry(
        &fs::read_to_string(root.join("i18n/contexts.tsv")).expect("read contexts.tsv"),
    )
    .expect("valid contexts.tsv");
    let stem_to_context: BTreeMap<String, String> = contexts
        .keys()
        .map(|ctx| (context_slug(ctx), ctx.clone()))
        .collect();
    let allowed = read_style_allowlist(
        &fs::read_to_string(root.join("i18n/text-style-allow.tsv"))
            .expect("read text-style-allow.tsv"),
    )
    .expect("valid text-style-allow.tsv");

    let locales_dir = root.join("i18n/locales");
    let mut unlisted = Vec::new();
    for path in list_ftl_files(&locales_dir.join("en")).expect("list en ftl") {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if stem == hikari_i18n::GETTEXT_DOMAIN {
            continue;
        }
        let context = &stem_to_context[stem];
        let parsed = parse_ftl_file(&path).expect("parse en");
        let bundle = load_single_file_bundle("en", &parsed.source);
        for id in &parsed.message_ids {
            let pat = bundle
                .get_message(id)
                .and_then(|m| m.value())
                .expect("value");
            let forms = eval_en_forms_as_qt_sources(&bundle, pat);
            for form in &forms {
                let escaped_form = escape_tsv(form);
                for rule in text_style_problems(form) {
                    let is_allowed = allowed.iter().any(|row| {
                        row.context == *context
                            && row.rule == rule
                            && (row.source == escaped_form
                                || forms.iter().any(|f| escape_tsv(f) == row.source)
                                || (row.source.contains("(s)")
                                    && row.source.replace("(s)", "s") == escaped_form)
                                || (row.source.contains("(s)")
                                    && row.source.replace("(s)", "") == escaped_form))
                    });
                    if !is_allowed {
                        unlisted.push(format!("{context}\t{escaped_form}\t{rule}\t({id})"));
                    }
                }
            }
        }
    }
    assert!(
        unlisted.is_empty(),
        "Fix these strings (docs/ux/text-style.md) or add them to i18n/text-style-allow.tsv with a reason:\n{}",
        unlisted.join("\n")
    );
}

fn sample_context_registry() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("HikariSub.Editor".to_owned(), "The line editor".to_owned()),
        ("HikariSub.Grid".to_owned(), "The grid".to_owned()),
    ])
}

// parity: ContextLint.FailsOnAnExtractedMessageWithoutASemanticContext
#[test]
fn context_lint_fails_on_an_extracted_message_without_a_semantic_context() {
    use hikari_i18n::context_lint::{ExtractedContext, ExtractedMessage, lint_contexts};

    let registry = sample_context_registry();
    let extracted = vec![
        ExtractedContext {
            name: "HikariSub.Editor".to_owned(),
            messages: vec![ExtractedMessage {
                source: "Comment".to_owned(),
                locations: vec![],
            }],
        },
        ExtractedContext {
            name: "LineInspector".to_owned(),
            messages: vec![ExtractedMessage {
                source: "Layer".to_owned(),
                locations: vec![("src/ui/LineInspector.qml".to_owned(), 12)],
            }],
        },
        ExtractedContext {
            name: "hikari::ui::LineGrid".to_owned(),
            messages: vec![ExtractedMessage {
                source: "changed".to_owned(),
                locations: vec![("src/ui/line_grid.cpp".to_owned(), 226)],
            }],
        },
    ];
    let problems = lint_contexts(&registry, &extracted, &[]);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems
            .iter()
            .any(|p| p.contains("src/ui/LineInspector.qml:12: LineInspector \"Layer\""))
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("src/ui/line_grid.cpp:226: hikari::ui::LineGrid \"changed\""))
    );
    assert!(
        lint_contexts(
            &registry,
            &[ExtractedContext {
                name: "HikariSub.Grid".to_owned(),
                messages: vec![ExtractedMessage {
                    source: "x".to_owned(),
                    locations: vec![],
                }],
            }],
            &[],
        )
        .is_empty()
    );
}

// parity: ContextLint.ChecksTheContextsSourcesName
// parity: ContextLint.AComputedTextNeedsItsContextMarkedInTheFile
#[test]
fn context_lint_checks_source_contexts_and_computed_text() {
    use hikari_i18n::context_lint::{SourceSnippet, lint_contexts};

    let registry = sample_context_registry();
    let clean_sources = vec![
        SourceSnippet {
            path: "src/ui/A.qml".to_owned(),
            content: concat!(
                "// tr(\"comment\")\n",
                "pragma Translator: \"HikariSub.Editor\"\n",
                "import QtQuick\n",
                "Text { text: qsTr(\"a\") + qsTranslate(\"HikariSub.Grid\", \"b\") }\n",
            )
            .to_owned(),
        },
        SourceSnippet {
            path: "src/ui/a.cpp".to_owned(),
            content: concat!(
                "// made with tr() before O6\n",
                "/* QT_TR_NOOP(\"x\") */\n",
                "const char *n = QT_TRANSLATE_NOOP(\"HikariSub.Grid\", \"Start\");\n",
                "QString s = QCoreApplication::translate(\"HikariSub.Grid\", n) + attr(1) + QStringLiteral(\"tr(\");\n",
                "int n = 1'000'000; char c = u8'0';\n",
                "const char *r = R\"x(tr(\"y\") )\" )x\"; QString t = QObject::translate(\"HikariSub.Editor\", \"t\");\n",
            )
            .to_owned(),
        },
        SourceSnippet {
            path: "src/ui/table.cpp".to_owned(),
            content: concat!(
                "static const char *const names[] = {QT_TRANSLATE_NOOP(\"HikariSub.Grid\", \"L.\")};\n",
                "QString a = QCoreApplication::translate(\"HikariSub.Grid\", names[0]);\n",
                "QString b = QCoreApplication::translate(\"HikariSub.Editor\",\n    \"a\" \"b\");\n",
                "QString c = QCoreApplication::translate(\"HikariSub.Editor\", \"%n\", nullptr, 2);\n",
                "// QCoreApplication::translate(\"HikariSub.Editor\", text) in a comment\n",
                "QString d = QStringLiteral(\"translate(\\\"HikariSub.Editor\\\", text)\");\n",
            )
            .to_owned(),
        },
        SourceSnippet {
            path: "src/ui/T.qml".to_owned(),
            content: concat!(
                "import QtQuick\n",
                "Text {\n",
                "    readonly property var names: [qsTranslateNoOp(\"HikariSub.Grid\", \"End\")]\n",
                "    // qsTranslate(\"HikariSub.Editor\", names[0])\n",
                "    text: qsTranslate(\"HikariSub.Grid\", names[0]) + qsTranslate(\"HikariSub.Editor\", \"x\")\n",
                "}\n",
            )
            .to_owned(),
        },
    ];
    let clean_problems = lint_contexts(&registry, &[], &clean_sources);
    assert!(clean_problems.is_empty(), "{clean_problems:?}");

    let bad_sources = vec![
        SourceSnippet {
            path: "src/ui/B.qml".to_owned(),
            content: "pragma Translator: \"Editor\"\nimport QtQuick\nText { text: qsTranslate(\"Main\", \"b\") }\n"
                .to_owned(),
        },
        SourceSnippet {
            path: "src/ui/b.cpp".to_owned(),
            content: concat!(
                "QString a = tr(\"x\");\n",
                "QString b = QObject::tr(\"y\");\n",
                "const char *c = QT_TR_NOOP(\"z\");\n",
                "QString d = QCoreApplication::translate(\"DirectShowPlayer\", text);\n",
            )
            .to_owned(),
        },
        SourceSnippet {
            path: "src/app/player.cpp".to_owned(),
            content: concat!(
                "static const char *const kMessages[] = {QT_TRANSLATE_NOOP(\"HikariSub.Editor\", \"Cannot open\")};\n",
                "void failed(const std::string &message)\n{\n",
                "    log(QCoreApplication::translate(\"HikariSub.Grid\", message.c_str()));\n}\n",
            )
            .to_owned(),
        },
        SourceSnippet {
            path: "src/ui/U.qml".to_owned(),
            content: "import QtQuick\nText { text: qsTranslate(\"HikariSub.Grid\", model.name) }\n"
                .to_owned(),
        },
    ];
    let problems = lint_contexts(&registry, &[], &bad_sources);
    assert_eq!(problems.len(), 9, "{problems:?}");
    assert!(problems.iter().any(|p| {
        p.contains("src/ui/B.qml:1: pragma Translator names the unregistered context \"Editor\"")
    }));
    assert!(problems.iter().any(|p| {
        p.contains("src/ui/B.qml:3: qsTranslate names the unregistered context \"Main\"")
    }));
    assert!(problems.iter().any(|p| p.contains("src/ui/b.cpp:1: tr()")));
    assert!(problems.iter().any(|p| p.contains("src/ui/b.cpp:2: tr()")));
    assert!(
        problems
            .iter()
            .any(|p| p.contains("src/ui/b.cpp:3: QT_TR_NOOP()"))
    );
    assert!(problems.iter().any(|p| p.contains(
        "src/ui/b.cpp:4: translate names the unregistered context \"DirectShowPlayer\""
    )));
    assert!(problems.iter().any(|p| {
        p.contains("src/ui/b.cpp:4: translate looks up a computed text in \"DirectShowPlayer\"")
    }));
    assert!(problems.iter().any(|p| p.contains(
        "src/app/player.cpp:4: translate looks up a computed text in \"HikariSub.Grid\""
    )));
    assert!(problems.iter().any(|p| {
        p.contains("src/ui/U.qml:2: qsTranslate looks up a computed text in \"HikariSub.Grid\"")
    }));
}

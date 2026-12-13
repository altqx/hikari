use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::AssetSource;
use hikari_icon_cache::{Rgb, rasterize_svg};
use hikari_settings::find_setting;
use hikari_theme::{
    BuiltinTheme, HikariAssets, IconColours, IconManifest, ThemePicks, builtin_file,
    builtin_resolved, bundled_icon_svg, picks_from_settings, resolve,
};
use serde_json::Value;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-icon-audit-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn extract_numbers(text: &str) -> Vec<f64> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        if bytes[i] == b'+' || bytes[i] == b'-' {
            i += 1;
        }
        let digit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let has_int = i > digit_start;
        let mut has_frac = false;
        if i < bytes.len() && bytes[i] == b'.' {
            let dot = i;
            i += 1;
            let frac_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            has_frac = i > frac_start;
            if !has_int && !has_frac {
                i = dot + 1;
                continue;
            }
        }
        if !has_int && !has_frac {
            i = start + 1;
            continue;
        }
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            let exp_start = i;
            i += 1;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            let exp_digits = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i == exp_digits {
                i = exp_start;
            }
        }
        let val: f64 = text[start..i]
            .parse()
            .unwrap_or_else(|e| panic!("invalid number {:?}: {e}", &text[start..i]));
        out.push(val);
    }
    out
}

fn on_grid(v: f64) -> bool {
    (v * 4.0 - (v * 4.0).round()).abs() < 1e-9
}

enum XmlToken<'a> {
    Start {
        name: &'a str,
        attrs: Vec<(&'a str, &'a str)>,
        self_closing: bool,
    },
    End(&'a str),
}

fn parse_xml_tokens(input: &str) -> Result<Vec<XmlToken<'_>>, String> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if input[i..].starts_with("<!--") {
            let Some(end) = input[i + 4..].find("-->") else {
                return Err("unterminated comment".to_owned());
            };
            i = i + 4 + end + 3;
            continue;
        }
        if input[i..].starts_with("<?") {
            let Some(end) = input[i + 2..].find("?>") else {
                return Err("unterminated processing instruction".to_owned());
            };
            i = i + 2 + end + 2;
            continue;
        }
        i += 1;
        if i < bytes.len() && bytes[i] == b'/' {
            i += 1;
            let name_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            let name = &input[name_start..i];
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] != b'>' {
                return Err(format!("unclosed end tag </{name}"));
            }
            i += 1;
            tokens.push(XmlToken::End(name));
            continue;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &input[name_start..i];
        if name.is_empty() {
            return Err("empty tag name".to_owned());
        }
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                return Err(format!("unclosed start tag <{name}"));
            }
            if bytes[i] == b'>' {
                i += 1;
                break;
            }
            if bytes[i] == b'/' {
                if i + 1 >= bytes.len() || bytes[i + 1] != b'>' {
                    return Err(format!("malformed self-closing tag <{name}"));
                }
                self_closing = true;
                i += 2;
                break;
            }
            let key_start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && bytes[i] != b'='
                && bytes[i] != b'>'
            {
                i += 1;
            }
            let key = &input[key_start..i];
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] != b'=' {
                return Err(format!("missing '=' after attribute {key} on <{name}>"));
            }
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
                return Err(format!("unquoted attribute {key} on <{name}>"));
            }
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            if i >= bytes.len() {
                return Err(format!("unterminated attribute {key} on <{name}>"));
            }
            let value = &input[val_start..i];
            i += 1;
            attrs.push((key, value));
        }
        tokens.push(XmlToken::Start {
            name,
            attrs,
            self_closing,
        });
    }
    Ok(tokens)
}

fn attr_value<'a>(attrs: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn find_python3() -> Option<&'static str> {
    for candidate in ["python3", "python"] {
        let ok = Command::new(candidate)
            .args(["-c", "import sys; sys.exit(sys.version_info[0] != 3)"])
            .output()
            .is_ok_and(|out| out.status.success());
        if ok {
            return Some(candidate);
        }
    }
    None
}

// parity: IconTests::svgsAreMonochromeOnTheGrid
#[test]
fn svgs_are_monochrome_on_the_grid() {
    let manifest = IconManifest::global();
    assert!(!manifest.roles().is_empty());

    let elements = ["svg", "path", "rect", "circle", "g"];
    let geometry = ["d", "x", "y", "width", "height", "rx", "cx", "cy", "r"];
    let allowed = [
        "xmlns",
        "viewBox",
        "fill",
        "stroke",
        "stroke-width",
        "stroke-linecap",
        "stroke-linejoin",
        "fill-rule",
        "id",
    ];

    for role in manifest.roles() {
        let svg_bytes = bundled_icon_svg(role).unwrap_or_else(|| panic!("missing svg for {role}"));
        assert!(!svg_bytes.is_empty(), "{role}");
        let svg = std::str::from_utf8(svg_bytes).unwrap_or_else(|e| panic!("{role}: {e}"));
        assert!(!svg.contains("data:"), "{role}");

        let tokens = parse_xml_tokens(svg).unwrap_or_else(|e| panic!("{role}: {e}"));
        let mut stack: Vec<&str> = Vec::new();
        let mut depth: i32 = 0;
        let mut accent_groups = 0usize;
        let mut accent_depth: i32 = -1;
        let mut saw_root = false;

        for token in tokens {
            match token {
                XmlToken::End(name) => {
                    assert_eq!(stack.pop(), Some(name), "{role}: mismatched </{name}>");
                    depth -= 1;
                    if depth == accent_depth {
                        accent_depth = -1;
                    }
                }
                XmlToken::Start {
                    name,
                    attrs,
                    self_closing,
                } => {
                    assert!(elements.contains(&name), "{role}: forbidden element {name}");
                    if !saw_root {
                        assert_eq!(name, "svg", "{role}");
                        assert_eq!(attr_value(&attrs, "viewBox"), Some("0 0 16 16"), "{role}");
                        assert_eq!(attr_value(&attrs, "width"), Some("16"), "{role}");
                        assert_eq!(attr_value(&attrs, "height"), Some("16"), "{role}");
                        assert_eq!(attr_value(&attrs, "fill"), Some("none"), "{role}");
                        assert_eq!(attr_value(&attrs, "stroke"), Some("currentColor"), "{role}");
                        assert_eq!(attr_value(&attrs, "stroke-width"), Some("1"), "{role}");
                        assert_eq!(
                            attr_value(&attrs, "stroke-linecap"),
                            Some("round"),
                            "{role}"
                        );
                        assert_eq!(
                            attr_value(&attrs, "stroke-linejoin"),
                            Some("round"),
                            "{role}"
                        );
                        saw_root = true;
                        if !self_closing {
                            stack.push(name);
                            depth += 1;
                        }
                        continue;
                    }

                    if name == "g" {
                        assert_eq!(attr_value(&attrs, "id"), Some("accent"), "{role}");
                        assert_eq!(attrs.len(), 1, "{role}");
                        assert_eq!(accent_depth, -1, "{role}: nested accent group");
                        if !self_closing {
                            accent_depth = depth;
                        }
                        accent_groups += 1;
                    } else {
                        assert!(attr_value(&attrs, "id").is_none(), "{role}: id on {name}");
                    }

                    for &(key, value) in &attrs {
                        assert!(
                            geometry.contains(&key) || (allowed.contains(&key) && key != "viewBox"),
                            "{role}: {name} {key}"
                        );
                        if key == "fill" || key == "stroke" {
                            assert!(
                                value == "currentColor" || value == "none",
                                "{role}: {key}={value}"
                            );
                        }
                        if key == "fill-rule" {
                            assert_eq!(value, "evenodd", "{role}");
                        }
                        if geometry.contains(&key) {
                            for v in extract_numbers(value) {
                                assert!(on_grid(v), "{role}: {key}={value} ({v})");
                            }
                        }
                    }

                    if name == "rect" {
                        let x: f64 = attr_value(&attrs, "x").unwrap_or("0").parse().unwrap();
                        let y: f64 = attr_value(&attrs, "y").unwrap_or("0").parse().unwrap();
                        let w: f64 = attr_value(&attrs, "width").unwrap_or("0").parse().unwrap();
                        let h: f64 = attr_value(&attrs, "height").unwrap_or("0").parse().unwrap();
                        assert!(
                            x >= 0.0 && y >= 0.0 && x + w <= 16.0 && y + h <= 16.0,
                            "{role}: rect out of bounds"
                        );
                    }
                    if name == "circle" {
                        let cx: f64 = attr_value(&attrs, "cx").unwrap_or("0").parse().unwrap();
                        let cy: f64 = attr_value(&attrs, "cy").unwrap_or("0").parse().unwrap();
                        let r: f64 = attr_value(&attrs, "r").unwrap_or("0").parse().unwrap();
                        assert!(
                            cx - r >= 0.0 && cy - r >= 0.0 && cx + r <= 16.0 && cy + r <= 16.0,
                            "{role}: circle out of bounds"
                        );
                    }

                    if !self_closing {
                        stack.push(name);
                        depth += 1;
                    }
                }
            }
        }

        assert!(saw_root, "{role}");
        assert!(stack.is_empty(), "{role}: unclosed tags {stack:?}");
        assert!(accent_groups <= 1, "{role}: {accent_groups} accent groups");
        assert_eq!(
            manifest.get(role).unwrap().accent,
            accent_groups == 1,
            "{role}"
        );

        let rendered = rasterize_svg(
            svg_bytes,
            Rgb::from_u32(0xFFFFFF),
            Rgb::from_u32(0x9CDBC9),
            32,
            32,
            false,
        )
        .unwrap_or_else(|e| panic!("{role}: rasterize failed: {e:?}"));
        assert_eq!(rendered.len(), 32 * 32 * 4, "{role}");

        let padded_svg = svg
            .replacen("viewBox=\"0 0 16 16\"", "viewBox=\"-4 -4 24 24\"", 1)
            .replacen(
                "width=\"16\" height=\"16\"",
                "width=\"96\" height=\"96\"",
                1,
            );
        let room = rasterize_svg(
            padded_svg.as_bytes(),
            Rgb::from_u32(0xFFFFFF),
            Rgb::from_u32(0xFFFFFF),
            96,
            96,
            false,
        )
        .unwrap_or_else(|e| panic!("{role}: padded rasterize failed: {e:?}"));
        for y in 0..96usize {
            for x in 0..96usize {
                if !(16..80).contains(&x) || !(16..80).contains(&y) {
                    let alpha = room[(y * 96 + x) * 4 + 3];
                    assert!(alpha <= 8, "{role}: ink at {x},{y} (alpha={alpha})");
                }
            }
        }
    }
}

// parity: IconTests::contactSheetToolTakesTheThemeColours
#[test]
fn contact_sheet_tool_takes_the_theme_colours() {
    let python = find_python3().expect("Python 3 interpreter required");
    let dir = TempDir::new();
    let page = dir.join("index.html");
    let script = repo_root()
        .join("tools")
        .join("icons")
        .join("contact_sheet.py");

    let output = Command::new(python)
        .arg(&script)
        .arg(&page)
        .output()
        .expect("failed to launch contact_sheet.py");
    assert!(
        output.status.success(),
        "contact_sheet.py failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let html = fs::read_to_string(&page).expect("read generated contact sheet");
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let r = resolved.roles;
        let id = builtin.id();
        let css = format!(
            ".{id}{{background:{};color:{}}}.{id} .accent{{color:{}}}.{id} .off,.{id} .off .accent{{color:{}}}",
            r.background().to_rgb_hex(),
            r.text().to_rgb_hex(),
            r.accent().to_rgb_hex(),
            r.disabled().to_rgb_hex(),
        );
        assert!(html.contains(&css), "{id}: expected {css}");
    }
    assert!(!html.contains(".hover"));
}

// parity: IconTests::themeIconColoursMeetContrast
#[test]
fn theme_icon_colours_meet_contrast() {
    for builtin in BuiltinTheme::ALL {
        let file = builtin_file(builtin);
        let variants: Vec<Vec<String>> = if builtin.theme_type().is_high_contrast() {
            vec![Vec::new()]
        } else {
            file.accents
                .iter()
                .map(|a| vec![format!("{}={}", builtin.id(), a.id)])
                .collect()
        };
        for accents in variants {
            let picks = picks_from_settings(builtin.id(), &accents, &[]);
            let resolved = resolve(&file, &picks);
            let colours = IconColours::from_theme(&resolved);
            let r = resolved.roles;
            assert_eq!(colours.normal, r.text());
            assert_eq!(colours.accent, r.accent());
            assert_eq!(colours.disabled, r.disabled());
            let what = format!("{} {:?}", builtin.id(), accents);
            for colour in [colours.normal, colours.accent, colours.disabled] {
                for surface in [r.background(), r.panel(), r.raised(), r.field()] {
                    assert!(
                        colour.contrast_ratio(surface) >= 3.0,
                        "{what} {} on {}",
                        colour.to_hex(),
                        surface.to_hex()
                    );
                }
            }
            assert!(r.disabled().contrast_ratio(r.text()) >= 2.0, "{what}");
        }
    }
    for id in [
        "icons.light.normal",
        "icons.dark.accent",
        "icons.highContrast.disabled",
    ] {
        assert!(find_setting(id).is_none(), "{id}");
    }
}

// parity: IconTests::mirrorFlagsFollowTheRule
#[test]
fn mirror_flags_follow_the_rule() {
    let expected: BTreeSet<&str> = [
        "undo",
        "redo",
        "undo-to-last-save",
        "sort",
        "sort-selected",
        "select-lines",
        "pick-lines",
        "edit-paste",
        "editor",
        "script-properties",
        "spellchecker",
        "last-session",
        "find-replace",
        "log",
        "make-tree",
        "tree-add-lines",
        "tree-select",
        "insert-before",
        "insert-after",
        "swap-lines",
        "join-lines",
        "join-keep-first",
        "join-keep-last",
        "split-words",
        "split-wraps",
        "select-visible",
        "translation-shift",
        "layout-restore",
        "restore-default",
        "translation-mode",
        "comment-original",
        "moving-tags",
        "style-apply",
        "chevron-left",
        "chevron-right",
        "settings-grid",
        "notices",
        "select-all",
        "dialog-memory",
        "getting-started",
        "ai-send",
        "review-keep",
        "tab-close-right",
        "convert-folds",
        "explorer",
        "group-by-name",
        "gradient-by-line",
        "graph-typewriter",
        "graph-fade-by-letter",
        "split-tag-blocks",
        "line-break-insert",
        "line-break-left",
        "line-break-right",
        "line-break-remove",
        "case-title",
        "case-sentence",
        "dialogue-swap",
        "phantom",
        "phantom-keep-start",
        "phantom-keep-end",
        "cycle-values",
        "interpolate-lines",
        "citations",
        "command-palette",
    ]
    .into_iter()
    .collect();

    let raw = HikariAssets
        .load("hikari/icons/manifest.json")
        .unwrap()
        .expect("bundled manifest.json");
    let manifest_json: Value = serde_json::from_slice(&raw).unwrap();
    let manifest = IconManifest::global();

    let mut mirrored = BTreeSet::new();
    for icon in manifest_json["icons"].as_array().unwrap() {
        let role = icon["role"].as_str().unwrap();
        let mirror = icon["mirror"].as_bool().unwrap_or(false);
        assert_eq!(manifest.mirrors(role), mirror, "{role}");
        if mirror {
            mirrored.insert(role);
        }
        if let Some(surfaces) = icon.get("surfaces").and_then(Value::as_array) {
            for surface in surfaces.iter().filter_map(Value::as_str) {
                if matches!(
                    surface,
                    "video-transport" | "video-fullscreen" | "audio-box"
                ) {
                    assert!(!mirror, "{role} on {surface}");
                }
            }
        }
        for symbol in ["media-", "frame", "time", "play"] {
            if role.contains(symbol) {
                assert!(!mirror, "{role}");
            }
        }
    }
    assert_eq!(mirrored, expected);
}

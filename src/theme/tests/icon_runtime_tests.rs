use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use hikari_icon_cache::{Rgb, rasterize_svg, tint_svg};
use hikari_theme::{
    BuiltinTheme, Colour, IconBridge, IconButtonVisualState, IconColours, IconManifest,
    PluginIconTheme, ThemePicks, ThemeRole, builtin_file, builtin_resolved, bundled_icon_svg,
    contact_sheet_pages, contact_sheet_rows, detect_glyph_standin_buttons,
    read_bounded_source_file, resolve,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn collect_rs_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            let name = entry.file_name();
            if name == "tests" || name == "benches" || name == "target" {
                continue;
            }
            collect_rs_sources(&path, out);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn extract_quoted_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let pos = line.find(marker)?;
    let rest = line[pos + marker.len()..].trim_start();
    let after_open = rest.strip_prefix('"')?;
    let end = after_open.find('"')?;
    Some(&after_open[..end])
}

// parity: IconTests::everyRoleTheQmlReferencesResolves
#[test]
fn every_role_the_qml_references_resolves() {
    let manifest = IconManifest::global();
    let src_dir = repo_root().join("src");
    let mut files = Vec::new();
    collect_rs_sources(&src_dir, &mut files);
    assert!(files.len() > 50);

    let mut checked = 0usize;
    let mut missing = Vec::new();
    for path in files {
        if path.ends_with(Path::new("visual-tools/src/tools.rs")) {
            continue;
        }
        let Some(text) = read_bounded_source_file(&path) else {
            continue;
        };
        for line in text.lines() {
            for marker in ["icon_role:", "icon_element("] {
                if let Some(role) = extract_quoted_after(line, marker)
                    && !role.is_empty()
                    && role
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    checked += 1;
                    if !manifest.exists(role) || bundled_icon_svg(role).is_none() {
                        missing.push(format!("{}: {role}", path.display()));
                    }
                }
            }
        }
    }
    assert!(
        checked > 0,
        "expected at least one icon_role reference in src/"
    );
    assert!(missing.is_empty(), "unresolved icon roles: {missing:?}");
}

// parity: IconTests::noGlyphStandsInForAnIcon
#[test]
fn no_glyph_stands_in_for_an_icon() {
    let caught = "\
Item {
  Button { text: \"+\" }
  ToolButton { text: qsTr(\"-\"); onClicked: {} }
  IconTextButton { text: \"↑ \" + qsTr(\"Add to storage\") }
  Button { text: qsTr(\"↓ Add to ASS\") }
  ShellMenuItem { text: qsTr(\"…\") + menu.keys(\"X\") }
  RowLayout { Button { id: b; text: \"×\" } }
}
";
    assert_eq!(detect_glyph_standin_buttons(caught).len(), 6);

    let passed = "\
Item {
  Label { text: \"×\" }
  Button { text: qsTr(\"Add to storage\") }
  Button { text: qsTr(\"Open...\") }
  TextField { text: \"-00000.00\" }
}
";
    assert!(detect_glyph_standin_buttons(passed).is_empty());

    let src_dir = repo_root().join("src");
    let mut files = Vec::new();
    collect_rs_sources(&src_dir, &mut files);
    assert!(files.len() > 50);
    for path in files {
        let Some(text) = read_bounded_source_file(&path) else {
            continue;
        };
        let hits = detect_glyph_standin_buttons(&text);
        assert!(hits.is_empty(), "{}: {hits:?}", path.display());
    }
}

// parity: IconTests::iconsFollowTheThemeLive
#[test]
fn icons_follow_the_theme_live() {
    let manifest = IconManifest::global();
    assert!(manifest.mirrors("undo"));
    assert!(!manifest.mirrors("media-play"));

    let light = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    let light_icons = IconColours::from_theme(&light);
    assert_eq!(light_icons.normal, Colour::from_rgb(0x1E, 0x23, 0x29));
    assert_eq!(light_icons.accent, Colour::from_rgb(0x14, 0x5C, 0x4C));
    assert_eq!(light_icons.disabled, Colour::from_rgb(0x7A, 0x83, 0x8D));

    let light_blue_picks = ThemePicks {
        accent: "blue".to_owned(),
        ..ThemePicks::default()
    };
    let light_file = builtin_file(BuiltinTheme::Light);
    let light_blue = resolve(&light_file, &light_blue_picks);
    let blue_choice = light_file
        .accents
        .iter()
        .find(|choice| choice.id == "blue")
        .expect("blue accent");
    assert_eq!(
        IconColours::from_theme(&light_blue).accent,
        blue_choice.accent
    );

    let dark = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
    let dark_icons = IconColours::from_theme(&dark);
    assert_eq!(dark_icons.normal, Colour::from_rgb(0xE4, 0xE7, 0xEB));
    assert_eq!(dark_icons.accent, Colour::from_rgb(0x9C, 0xDB, 0xC9));
    assert_eq!(dark_icons.disabled, Colour::from_rgb(0x73, 0x7B, 0x85));

    let hc = builtin_resolved(BuiltinTheme::HighContrastBlack, &ThemePicks::default());
    let hc_icons = IconColours::from_theme(&hc);
    assert_eq!(hc_icons.normal, Colour::from_rgb(0xFF, 0xFF, 0xFF));
    assert_eq!(hc_icons.accent, Colour::from_rgb(0xFF, 0xFF, 0x00));
    assert_eq!(hc_icons.disabled, Colour::from_rgb(0x8C, 0x8C, 0x8C));

    let mut custom = ThemePicks::default();
    custom
        .colours
        .insert(ThemeRole::Text, Colour::from_rgb(0xFF, 0xD0, 0x00));
    custom
        .colours
        .insert(ThemeRole::Accent, Colour::from_rgb(0xFF, 0x00, 0xFF));
    let hc_custom = resolve(&builtin_file(BuiltinTheme::HighContrastBlack), &custom);
    let custom_icons = IconColours::from_theme(&hc_custom);
    assert_eq!(custom_icons.normal, Colour::from_rgb(0xFF, 0xD0, 0x00));
    assert_eq!(custom_icons.accent, Colour::from_rgb(0xFF, 0x00, 0xFF));

    let svg = bundled_icon_svg("save-as").expect("save-as svg");
    let rgba = rasterize_svg(
        svg,
        custom_icons.normal.to_icon_rgb(),
        custom_icons.accent.to_icon_rgb(),
        16,
        16,
        false,
    )
    .expect("rasterize save-as");
    let has_magenta_accent = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[3] > 0 && px[0] > 160 && px[2] > 160 && px[1] < 100);
    assert!(has_magenta_accent, "custom magenta accent did not paint");
}

// parity: IconTests::iconsUseCachedSceneGraphNodesNotPaintedItems
#[test]
fn icons_use_cached_scene_graph_nodes_not_painted_items() {
    let bridge = IconBridge::with_default_budget();
    bridge.clear_cache();
    let start = bridge.stats();
    assert_eq!(start.entries, 0);
    assert_eq!(start.bytes, 0);

    let light = IconColours::from_theme(&builtin_resolved(
        BuiltinTheme::Light,
        &ThemePicks::default(),
    ));
    let dark = IconColours::from_theme(&builtin_resolved(
        BuiltinTheme::Dark,
        &ThemePicks::default(),
    ));

    for _ in 0..12 {
        let img = bridge
            .render_image(
                "save-as",
                16.0,
                16.0,
                1.0,
                light.normal,
                light.accent,
                false,
            )
            .expect("render light save-as");
        assert!(img.size(0).width.0 > 0);
    }
    let after_light = bridge.stats();
    assert_eq!(after_light.renders - start.renders, 1);
    assert_eq!(after_light.hits - start.hits, 11);

    let _ = bridge
        .render_image("save-as", 16.0, 16.0, 1.0, dark.normal, dark.accent, false)
        .expect("render dark save-as");
    assert_eq!(bridge.stats().renders - start.renders, 2);

    let _ = bridge
        .render_image(
            "save-as",
            16.0,
            16.0,
            1.0,
            light.normal,
            light.accent,
            false,
        )
        .expect("cache hit light save-as");
    assert_eq!(bridge.stats().renders - start.renders, 2);

    let custom_id = "plugin:com.example.cache/dot";
    let mut icons = HashMap::new();
    icons.insert(
        "save-as".to_owned(),
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5" fill="currentColor"/></svg>"#.to_vec(),
    );
    let gen_before = bridge.generation();
    bridge.install_plugin_theme(PluginIconTheme {
        id: custom_id.to_owned(),
        title: "Dot".to_owned(),
        plugin: "com.example.cache".to_owned(),
        icons,
    });
    assert!(bridge.generation() > gen_before);
    assert_eq!(bridge.stats().entries, 0);

    bridge.uninstall_plugin_theme(custom_id);
    assert_eq!(bridge.stats().entries, 0);
}

fn reference_tint(svg: &[u8], colour: Rgb, accent: Rgb) -> Vec<u8> {
    let base = format!("#{:02x}{:02x}{:02x}", colour.r, colour.g, colour.b);
    let layer = format!("#{:02x}{:02x}{:02x}", accent.r, accent.g, accent.b);
    let mut text = String::from_utf8_lossy(svg).into_owned();
    let open = "<g id=\"accent\">";
    if let Some(start) = text.find(open)
        && let Some(rel_end) = text[start + open.len()..].find("</g>")
    {
        let end = start + open.len() + rel_end;
        let group = text[start + open.len()..end].replace("currentColor", &layer);
        let replacement = format!("<g id=\"accent\" stroke=\"{layer}\">{group}");
        text.replace_range(start..end, &replacement);
    }
    text.replace("currentColor", &base).into_bytes()
}

// parity: IconTests::resvgMatchesQtSvgOracleAcrossAllIcons
#[test]
fn resvg_matches_qt_svg_oracle_across_all_icons() {
    let manifest = IconManifest::global();
    let roles = manifest.roles();
    assert!(!roles.is_empty());

    let fg = Rgb {
        r: 0x1E,
        g: 0x23,
        b: 0x29,
    };
    let acc = Rgb {
        r: 0x14,
        g: 0x5C,
        b: 0x4C,
    };
    for role in roles {
        let svg = bundled_icon_svg(role).expect("bundled svg");
        assert_eq!(
            tint_svg(svg, fg, acc),
            reference_tint(svg, fg, acc),
            "{role}"
        );
    }

    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let ic = IconColours::from_theme(&resolved);
        for side in [16u16, 32u16] {
            for role in roles.iter().take(24) {
                let svg = bundled_icon_svg(role).expect("bundled svg");
                let rgba = rasterize_svg(
                    svg,
                    ic.normal.to_icon_rgb(),
                    ic.accent.to_icon_rgb(),
                    side,
                    side,
                    false,
                )
                .expect("rasterize");
                assert_eq!(rgba.len(), usize::from(side) * usize::from(side) * 4);
                assert!(
                    rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
                    "{role} at {side}px in {:?} drew no pixels",
                    builtin
                );
            }
        }
    }
}

// parity: IconTests::hoverAndPressShadeThePanelOnly
#[test]
fn hover_and_press_shade_the_panel_only() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let state = IconButtonVisualState::for_theme(&resolved);
        assert_ne!(state.panel_hovered, state.panel_rest, "{builtin:?}");
        assert_ne!(state.panel_pressed, state.panel_rest, "{builtin:?}");
        assert_ne!(state.panel_pressed, state.panel_hovered, "{builtin:?}");
        assert_eq!(state.icon_hovered, state.icon_rest, "{builtin:?}");
        assert_eq!(state.icon_pressed, state.icon_rest, "{builtin:?}");
    }
}

// parity: IconTests::imageSourcedControlsDrawTheSet
#[test]
fn image_sourced_controls_draw_the_set() {
    let manifest = IconManifest::global();
    let bridge = IconBridge::with_default_budget();
    let light = IconColours::from_theme(&builtin_resolved(
        BuiltinTheme::Light,
        &ThemePicks::default(),
    ));

    let controls: &[(&str, bool, bool)] = &[
        ("undo", true, false),
        ("save", false, false),
        ("undo", true, true),
        ("media-play", true, true),
        ("recent-subtitles", true, false),
        ("search", true, false),
        ("settings", true, false),
        ("history", true, false),
    ];

    for &(role, enabled, rtl) in controls {
        assert!(manifest.exists(role), "missing manifest role {role}");
        let fg = if enabled {
            light.normal
        } else {
            light.disabled
        };
        let acc = if enabled {
            light.accent
        } else {
            light.disabled
        };
        let mirrored = rtl && manifest.mirrors(role);
        if role == "undo" && rtl {
            assert!(mirrored);
        }
        if role == "media-play" && rtl {
            assert!(!mirrored);
        }
        let img = bridge
            .render_image(role, 16.0, 16.0, 1.0, fg, acc, mirrored)
            .expect("control icon renders");
        assert_eq!(img.size(0).width.0, 16);
        assert_eq!(img.size(0).height.0, 16);
    }
}

// parity: IconTests::contactSheetsFitTheScreen
#[test]
fn contact_sheets_fit_the_screen() {
    assert_eq!(contact_sheet_rows(true, 728, 44), 14);
    assert_eq!(contact_sheet_rows(true, 1040, 44), 21);
    assert_eq!(contact_sheet_rows(true, 100, 44), 1);
    assert_eq!(contact_sheet_rows(true, 0, 44), 1);
    let all = IconManifest::global().roles().len().div_ceil(8) as i32;
    assert!(all > 14);
    assert!(contact_sheet_rows(false, 728, 44) >= all);
}

// parity: IconTests::contactSheets
#[test]
fn contact_sheets() {
    let roles = IconManifest::global().roles();
    assert!(!roles.is_empty());

    let columns = 8usize;
    let rows_per_page = contact_sheet_rows(true, 728, 44) as usize;
    let pages = contact_sheet_pages(roles.len(), columns, rows_per_page);
    assert!(pages >= 2);

    let sample_roles = &roles[..roles.len().min(columns * 2)];
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let ic = IconColours::from_theme(&resolved);
        assert!(
            resolved
                .roles
                .text()
                .contrast_ratio(resolved.roles.background())
                >= 4.5
        );
        for role in sample_roles {
            let svg = bundled_icon_svg(role).expect("bundled svg");
            for side in [16u16, 32u16] {
                let rgba = rasterize_svg(
                    svg,
                    ic.normal.to_icon_rgb(),
                    ic.accent.to_icon_rgb(),
                    side,
                    side,
                    false,
                )
                .expect("contact sheet icon rasterizes");
                assert!(rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
            }
        }
    }
}

use hikari_theme::{
    BuiltinTheme, Colour, ROLE_COUNT, ROLE_NAMES, ResolvedTheme, ThemeFile, ThemePicks, ThemeRole,
    ThemeType, builtin_file, builtin_resolved, check_contrast, complete, default_accent, load,
    parse, picks_from_settings, resolve, write,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

// parity: BuiltinThemes.PassTheSchemaAndTheContrastCheck, ThemeTests::rolesMeetContrast, ThemeTests::accentPresetsMeetContrast
#[test]
fn all_four_builtin_themes_load_and_pass_contrast() {
    for builtin in BuiltinTheme::ALL {
        let file = builtin_file(builtin);
        assert_eq!(file.theme_type, builtin.theme_type());
        assert_eq!(check_contrast(&file), None, "builtin {}", builtin.id());
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        assert_ne!(resolved.roles.background().0, 0);
        assert_ne!(resolved.roles.text().0, 0);
        assert_ne!(resolved.roles.accent().0, 0);
        assert_ne!(resolved.roles.focus().0, 0);
        assert!(resolved.content.syntax[0].is_some());
        assert!(resolved.content.grid.comparison_selection.is_some());
        assert!(resolved.content.audio.selection_background.is_some());
        assert!(resolved.content.audio.waveform_selected.is_some());
    }
    assert_eq!(ROLE_NAMES.len(), ROLE_COUNT);
    assert_eq!(ThemeRole::ALL.len(), ROLE_COUNT);
    for role in ThemeRole::ALL {
        assert_eq!(ThemeRole::from_name(role.name()), Some(role));
    }
}

// parity: ThemeVectors.LoadReportsEachVectorsFirstProblem, Theme.LightAndDarkNeedControl, Theme.ContrastCheckNamesThePairAndTheRatio, Theme.HighContrastNeedsSevenToOne, Theme.EachAccentChoiceIsChecked
#[test]
fn contrast_vectors_match_qt_final_expectations() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/themes/contrast-vectors.json");
    let raw = fs::read_to_string(&path).unwrap();
    let root: Value = serde_json::from_str(&raw).unwrap();
    let vectors = root["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 15);

    for vec in vectors {
        let name = vec["name"].as_str().unwrap();
        let theme_json = serde_json::to_string(&vec["theme"]).unwrap();
        let expected = &vec["problem"];
        if expected.is_null() {
            assert!(load(&theme_json).is_ok(), "vector '{name}' should pass");
            continue;
        }
        let stage = expected["stage"].as_str().unwrap();
        match stage {
            "schema" => {
                assert!(
                    parse(&theme_json).is_err(),
                    "vector '{name}' should fail schema"
                );
            }
            "contrast" => {
                let file = parse(&theme_json).expect(name);
                let problem = check_contrast(&file).expect(name);
                assert_eq!(problem.path, expected["path"].as_str().unwrap(), "{name}");
                assert_eq!(
                    problem.message,
                    expected["message"].as_str().unwrap(),
                    "{name}"
                );
            }
            other => panic!("unexpected stage {other}"),
        }
    }
}

// parity: Theme.UserColoursApplyOnlyToListedRoles, ThemeTests::tintFillsAreTheRoleAtTheirAlphaExceptInHighContrast, ThemeTests::eachModeKeepsItsAccent, ThemeTests::highContrastPickersSetThreeRoles
#[test]
fn accent_and_user_colour_picks_resolve_correctly() {
    let dark = builtin_file(BuiltinTheme::Dark);
    assert_eq!(default_accent(&dark).unwrap().id, "green");

    let blue_picks = picks_from_settings("dark", &[String::from("dark=blue")], &[]);
    let resolved_blue = resolve(&dark, &blue_picks);
    assert_eq!(
        resolved_blue.roles.accent(),
        Colour::from_rgb(0xA6, 0xC8, 0xF2)
    );
    assert_eq!(
        resolved_blue.roles.on_accent(),
        Colour::from_rgb(0x10, 0x1D, 0x2C)
    );
    assert_eq!(
        resolved_blue.roles.select(),
        Colour::from_rgb(0x30, 0x3D, 0x4C)
    );

    let hc = builtin_file(BuiltinTheme::HighContrastBlack);
    let hc_picks = picks_from_settings(
        "highContrastBlack",
        &[],
        &[
            String::from("highContrastBlack/accent=#00FF00"),
            String::from("highContrastBlack/background=#123456"),
        ],
    );
    let resolved_hc = resolve(&hc, &hc_picks);
    assert_eq!(
        resolved_hc.roles.accent(),
        Colour::from_rgb(0x00, 0xFF, 0x00)
    );
    assert_eq!(resolved_hc.roles.on_accent(), Colour::BLACK);
    assert_eq!(resolved_hc.roles.background(), Colour::BLACK);
    assert_eq!(resolved_hc.danger_fill(), resolved_hc.roles.panel());
    assert_eq!(resolved_hc.theme_type, ThemeType::HighContrastDark);

    let non_hc_picks = ThemePicks {
        colours: BTreeMap::from([(ThemeRole::Accent, Colour::from_rgb(0xFF, 0x00, 0x00))]),
        ..Default::default()
    };
    let resolved_dark = resolve(&dark, &non_hc_picks);
    assert_eq!(
        resolved_dark.roles.accent(),
        Colour::from_rgb(0x9C, 0xDB, 0xC9)
    );
    assert_ne!(resolved_dark.danger_fill(), resolved_dark.roles.panel());
}

fn minimal(theme_type: &str, extra_roles: &str, extra_top: &str) -> String {
    format!(
        r##"{{"type": "{theme_type}", "roles": {{
        "background": "#181B20", "panel": "#1E2127", "raised": "#2A2E35", "field": "#15171B",
        "text": "#E4E7EB", "muted": "#A0A8B2", "line": "#2C3037", "disabled": "#737B85",
        "accent": "#9CDBC9", "select": "#304C47", "danger": "#FFADAD", "warning": "#E0A030", "success": "#4DBA4D"{extra_roles}}}, {extra_top}"content": {{"spellcheck": "#FF6B6B", "grammar": "#6EA8FE",
        "grid": {{"alternate": "#242A31", "warning": "#7A2E2E", "comment": "#253A57",
                 "comparison": ["#2700FF", "#272B32", "#3A3E45", "#003176", "#3662A1"],
                 "labels": {{"normal": "#2F3136", "modified": "#322F4E", "saved": "#202225", "doubtful": "#925B1F"}}}},
        "syntax": {{"curlyBraces": "#8791FD", "operators": "#00C3FF", "names": "#00C3FF", "values": "#0076FF",
                   "splitAndDrawings": "#ADABAB", "templateVariables": "#BDB76B", "templateCodeMarks": "#FB4544",
                   "templateFunctions": "#00C3FF", "templateKeywords": "#8D80D3", "templateStrings": "#11A243",
                   "drawingX": "#4EC9B0", "drawingY": "#E5A0D9"}},
        "ports": {{"units": "#C9A0FF", "tags": "#7FD6A8", "number": "#8EC5FF", "text": "#F2C46D",
                  "colour": "#FF9EB5", "point": "#FFB37A", "bool": "#B0B8C0", "drawing": "#66D9E8"}},
        "audio": {{"background": "#36393E", "lineStart": "#940000", "lineEnd": "#940000", "inactiveBoundary": "#00D77D",
                  "cursor": "#8791FD", "secondBoundaries": "#F4F4F437", "keyframe": "#F4F4F4",
                  "inactiveBackground": "#00000055", "waveform": "#202225", "waveformInactive": "#2F3136",
                  "waveformModified": "#FF6968", "timescaleBackground": "#202225", "timescaleText": "#AEAFB2",
                  "spectrumBackground": "#000000", "spectrumEcho": "#674FD7", "spectrumInner": "#F4F4F4",
                  "lineBoundaryMark": "#FFFFFF", "syllableBoundaries": "#202225", "syllableText": "#8791FD"}},
        "visualTools": {{"handle": "#121150AA", "handleSelected": "#FCE6B1AA", "handleBorder": "#BB0000"}}}}}}"##
    )
}

fn looks(resolved: &ResolvedTheme) -> String {
    let mut roles = [None; ROLE_COUNT];
    for role in ThemeRole::ALL {
        roles[role.index()] = Some(resolved.roles.get(role));
    }
    write(&ThemeFile {
        theme_type: resolved.theme_type,
        roles,
        accents: Vec::new(),
        user_colours: Vec::new(),
        content: resolved.content,
    })
}

// parity: BuiltinThemes.CarryQuietsTokens
#[test]
fn builtin_themes_carry_quiets_tokens() {
    let dark = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
    assert_eq!(dark.roles.background(), Colour(0xFF18_1B20));
    assert_eq!(dark.roles.field(), Colour(0xFF15_171B));
    assert_eq!(dark.roles.hover(), Colour(0x0FE4_E7EB));
    assert_eq!(dark.roles.pressed(), Colour(0x1EE4_E7EB));

    let light = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    assert_eq!(light.roles.panel(), Colour(0xFFFF_FFFF));
    assert_eq!(light.roles.line(), Colour(0xFFDC_E0E5));
    assert_eq!(light.roles.hover(), Colour(0x0D1E_2329));
}

// parity: BuiltinThemes.LightAndDarkCarryTheSevenAccentsWithGreenTheDefault
#[test]
fn light_and_dark_carry_the_seven_accents_with_green_the_default() {
    for builtin in [BuiltinTheme::Light, BuiltinTheme::Dark] {
        let file = builtin_file(builtin);
        assert_eq!(file.accents.len(), 7, "{}", builtin.id());
        assert_eq!(
            default_accent(&file).map(|a| a.id.as_str()),
            Some("green"),
            "{}",
            builtin.id()
        );
        assert!(file.user_colours.is_empty(), "{}", builtin.id());
    }
    let blue = builtin_resolved(
        BuiltinTheme::Light,
        &ThemePicks {
            accent: "blue".to_owned(),
            colours: BTreeMap::new(),
        },
    );
    assert_eq!(blue.roles.accent(), Colour(0xFF1D_5BA8));
    assert_eq!(blue.roles.select(), Colour(0xFFD6_DFEB));
}

// parity: BuiltinThemes.HighContrastListsAccentTextAndLineAndNoAccents
#[test]
fn high_contrast_lists_accent_text_and_line_and_no_accents() {
    for builtin in [
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        let file = builtin_file(builtin);
        assert!(file.accents.is_empty(), "{}", builtin.id());
        assert_eq!(
            file.user_colours,
            vec![ThemeRole::Accent, ThemeRole::Text, ThemeRole::Line],
            "{}",
            builtin.id()
        );
    }
}

// parity: Theme.LeftOutKeysAreWorkedOut
#[test]
fn left_out_keys_are_worked_out() {
    let file = parse(&minimal("dark", r##", "control": "#757E89""##, "")).expect("dark theme");
    let r = resolve(&file, &ThemePicks::default());
    assert_eq!(r.roles.focus(), r.roles.text());
    assert_eq!(r.roles.hover(), r.roles.text().with_alpha(15));
    assert_eq!(r.roles.pressed(), r.roles.text().with_alpha(30));
    assert_eq!(r.roles.on_accent(), Colour(0xFF00_0000));
    assert_eq!(r.content.syntax[0], Some(r.roles.text()));
    assert_eq!(
        r.content.grid.comparison_selection,
        Some(r.roles.accent().with_alpha(75))
    );
    assert_eq!(
        r.content.audio.selection_background,
        Some(r.roles.accent().with_alpha(0x37))
    );
    assert_eq!(
        r.content.audio.selection_modified,
        r.content.audio.selection_background
    );
    assert_eq!(r.content.audio.waveform_selected, Some(r.roles.accent()));
}

// parity: Theme.HighContrastControlIsTheLineAndHoverIsStronger
#[test]
fn high_contrast_control_is_the_line_and_hover_is_stronger() {
    let file = parse(&minimal("highContrastDark", "", "")).expect("hc dark");
    let r = resolve(&file, &ThemePicks::default());
    assert_eq!(r.roles.control(), r.roles.line());
    assert_eq!(r.roles.hover().a(), 31);
}

// parity: Theme.UnknownKeysAndBadColoursAreRefused
#[test]
fn unknown_keys_and_bad_colours_are_refused() {
    assert!(
        parse(&minimal(
            "dark",
            r##", "control": "#757E89", "glow": "#FFFFFF""##,
            ""
        ))
        .is_err()
    );
    assert!(parse(&minimal("dark", r##", "control": "#757E8""##, "")).is_err());
    assert!(parse(&minimal("sepia", r##", "control": "#757E89""##, "")).is_err());
}

// parity: Theme.OneAccentChoiceMustBeTheRoles
#[test]
fn one_accent_choice_must_be_the_roles() {
    let other = r##""accents": [{"id": "a", "title": "A", "accent": "#F4A9A3", "select": "#4C3230"},
                                {"id": "b", "title": "B", "accent": "#A6C8F2", "select": "#303D4C"}], "##;
    let refused =
        parse(&minimal("dark", r##", "control": "#757E89""##, other)).expect_err("refused accents");
    assert_eq!(refused.path, "/accents");

    let with = r##""accents": [{"id": "a", "title": "A", "accent": "#F4A9A3", "select": "#4C3230"},
                               {"id": "g", "title": "G", "accent": "#9CDBC9", "select": "#304C47"}], "##;
    let file = parse(&minimal("dark", r##", "control": "#757E89""##, with)).expect("valid accents");
    assert_eq!(default_accent(&file).map(|a| a.id.as_str()), Some("g"));
    assert_eq!(
        resolve(
            &file,
            &ThemePicks {
                accent: "a".to_owned(),
                colours: BTreeMap::new()
            }
        )
        .roles
        .accent(),
        Colour(0xFFF4_A9A3)
    );
    assert_eq!(
        resolve(
            &file,
            &ThemePicks {
                accent: "gone".to_owned(),
                colours: BTreeMap::new()
            }
        )
        .roles
        .accent(),
        Colour(0xFF9C_DBC9)
    );
}

// parity: ThemeWriter.WhatItWritesParsesBackTheSame
#[test]
fn theme_writer_what_it_writes_parses_back_the_same() {
    for builtin in BuiltinTheme::ALL {
        let file = builtin_file(builtin);
        let written = write(&file);
        let back = load(&written).unwrap_or_else(|e| {
            panic!("{}: {} {}", builtin.id(), e.path, e.message);
        });
        assert_eq!(write(&back), written, "{}", builtin.id());
    }
    let sparse = parse(&minimal("dark", r##", "control": "#757E89""##, "")).expect("sparse");
    let sparse_written = write(&sparse);
    assert_eq!(
        write(&parse(&sparse_written).expect("reparse sparse")),
        sparse_written
    );
    assert!(!sparse_written.contains("\"focus\""));
    let full = complete(&sparse);
    assert!(full.content.grid.comparison_selection.is_some());
    assert!(full.content.audio.waveform_selected.is_some());
    assert!(full.roles[ThemeRole::Focus.index()].is_some());
    assert_eq!(
        looks(&resolve(&full, &ThemePicks::default())),
        looks(&resolve(&sparse, &ThemePicks::default()))
    );
}

// parity: ThemeWriter.CompleteSetsEveryKeyThatFollowsNoChoiceAndLooksTheSame
#[test]
fn theme_writer_complete_sets_every_key_that_follows_no_choice_and_looks_the_same() {
    for builtin in [BuiltinTheme::Light, BuiltinTheme::Dark] {
        let file = builtin_file(builtin);
        let full = complete(&file);
        for role in ThemeRole::ALL {
            assert!(
                full.roles[role.index()].is_some(),
                "{} {}",
                builtin.id(),
                role.name()
            );
        }
        for choice in &full.accents {
            assert!(choice.on_accent.is_some(), "{} {}", builtin.id(), choice.id);
            let picks = ThemePicks {
                accent: choice.id.clone(),
                colours: BTreeMap::new(),
            };
            assert_eq!(
                looks(&resolve(&full, &picks)),
                looks(&resolve(&file, &picks)),
                "{}",
                choice.id
            );
        }
        assert!(full.content.syntax[0].is_some(), "{}", builtin.id());
        assert!(
            full.content.audio.waveform_selected.is_none(),
            "{}",
            builtin.id()
        );
        assert_eq!(
            looks(&resolve(&full, &ThemePicks::default())),
            looks(&resolve(&file, &ThemePicks::default())),
            "{}",
            builtin.id()
        );
        assert!(load(&write(&full)).is_ok(), "{}", builtin.id());
    }
}

// parity: ThemeWriter.CompleteLeavesOutWhatFollowsAUserColour
#[test]
fn theme_writer_complete_leaves_out_what_follows_a_user_colour() {
    let picks = ThemePicks {
        accent: String::new(),
        colours: BTreeMap::from([
            (ThemeRole::Accent, Colour(0xFF00_FFFF)),
            (ThemeRole::Text, Colour(0xFFFF_FF00)),
            (ThemeRole::Line, Colour(0xFF80_8080)),
        ]),
    };
    for builtin in [
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        let file = builtin_file(builtin);
        let full = complete(&file);
        assert_eq!(
            looks(&resolve(&full, &picks)),
            looks(&resolve(&file, &picks)),
            "{}",
            builtin.id()
        );
        assert_eq!(
            looks(&resolve(&full, &ThemePicks::default())),
            looks(&resolve(&file, &ThemePicks::default())),
            "{}",
            builtin.id()
        );
        assert!(
            full.roles[ThemeRole::Background.index()].is_some(),
            "{}",
            builtin.id()
        );
        assert!(
            full.roles[ThemeRole::Hover.index()].is_none(),
            "{}",
            builtin.id()
        );
    }
}

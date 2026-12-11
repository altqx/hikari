use hikari_theme::{
    BuiltinTheme, Colour, ROLE_COUNT, ROLE_NAMES, ThemePicks, ThemeRole, ThemeType, builtin_file,
    builtin_resolved, check_contrast, default_accent, load, parse, picks_from_settings, resolve,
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

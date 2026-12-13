use std::collections::BTreeMap;

use hikari_theme::{
    ACCENTS_SETTING, ActionControlMetrics, BuiltinTheme, Colour, ComboBoxAccessibility,
    ControlKind, ControlOutlineSpec, ControlRowMetrics, FOLLOW_SYSTEM_SETTING, FocusRingSpec,
    FocusableControl, JoinedPrimaryPair, THEME_SETTING, ThemeManager, ThemeMetrics, ThemePicks,
    ThemeRole, ThemeSettingValue, build_accent_swatch_report, builtin_file, builtin_resolved,
    capped_label_truncated, high_contrast_picks, picks_from_settings, resolve,
    settings_label_line_count, to_gpui_component_colors,
};

// parity: ThemeTests::themeSingletonExposesTheRoles
#[test]
fn theme_singleton_exposes_the_roles() {
    let mgr = ThemeManager::new();
    let initial = mgr.current();
    assert_eq!(initial.id, BuiltinTheme::Dark.id());
    assert_eq!(
        initial.resolved.roles.accent(),
        Colour::from_rgb(0x9C, 0xDB, 0xC9)
    );
    assert!(initial.resolved.theme_type.is_dark());
    assert!(!initial.resolved.theme_type.is_high_contrast());
    assert_eq!(
        initial.resolved.success_fill(),
        Colour::from_rgba(0x4D, 0xBA, 0x4D, 0x24)
    );
    assert_eq!(
        initial.resolved.danger_fill(),
        Colour::from_rgba(0xFF, 0xAD, 0xAD, 0x2E)
    );

    let themes = mgr.theme_list();
    assert_eq!(themes.len(), 4);
    assert_eq!(themes[2].id, BuiltinTheme::HighContrastWhite.id());

    let light_file = builtin_file(BuiltinTheme::Light);
    assert_eq!(light_file.accents.len(), 7);
    let light_green = &light_file.accents[3];
    assert_eq!(light_green.accent, Colour::from_rgb(0x14, 0x5C, 0x4C));
    let light_base = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    assert!(light_green.accent.contrast_ratio(light_base.roles.panel()) > 6.4);

    let picks = high_contrast_picks(BuiltinTheme::HighContrastWhite);
    assert_eq!(picks.len(), 3);
    assert_eq!(picks[0].role, ThemeRole::Accent);
    assert_eq!(picks[0].default_colour, Colour::from_rgb(0x00, 0x37, 0xB3));
    assert_eq!(picks[1].role, ThemeRole::Text);

    let purple_choice = light_file
        .accents
        .iter()
        .find(|choice| choice.id == "purple")
        .expect("purple accent");
    let light_picks =
        picks_from_settings(BuiltinTheme::Light.id(), &["light=purple".to_owned()], &[]);
    let light_purple = resolve(&light_file, &light_picks);
    assert_eq!(light_purple.roles.accent(), purple_choice.accent);

    let mut preview = BTreeMap::new();
    preview.insert(
        THEME_SETTING.to_owned(),
        ThemeSettingValue::Text(BuiltinTheme::HighContrastBlack.id().to_owned()),
    );
    preview.insert(
        FOLLOW_SYSTEM_SETTING.to_owned(),
        ThemeSettingValue::Bool(false),
    );
    mgr.preview(preview);
    let hc = mgr.current();
    assert_eq!(
        hc.resolved.roles.accent(),
        Colour::from_rgb(0xFF, 0xFF, 0x00)
    );
    assert_eq!(
        hc.resolved.roles.panel(),
        Colour::from_rgb(0x08, 0x08, 0x08)
    );
    assert_eq!(
        hc.resolved.success_fill(),
        Colour::from_rgb(0x08, 0x08, 0x08)
    );
    assert_eq!(
        hc.resolved.danger_fill(),
        Colour::from_rgb(0x08, 0x08, 0x08)
    );
    assert!(hc.resolved.theme_type.is_high_contrast());

    mgr.end_preview();
    assert_eq!(mgr.current().id, BuiltinTheme::Dark.id());
    let _ = ACCENTS_SETTING;
}

// parity: ThemeTests::controlsOutlineInTheBoundaryColour
#[test]
fn controls_outline_in_the_boundary_colour() {
    let mgr = ThemeManager::new();
    mgr.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(false));

    for builtin in BuiltinTheme::ALL {
        mgr.set_setting(
            THEME_SETTING,
            ThemeSettingValue::Text(builtin.id().to_owned()),
        );
        let state = mgr.current();
        let roles = &state.resolved.roles;
        let gpui_colors = to_gpui_component_colors(&state.resolved);
        assert_eq!(gpui_colors.input, roles.control().to_hsla());

        for kind in ControlKind::ALL {
            let spec = ControlOutlineSpec::for_theme(kind, &state.resolved);
            let expected = match kind {
                ControlKind::DisabledButton | ControlKind::DisabledField => roles.disabled(),
                _ => roles.control(),
            };
            assert_eq!(spec.outline, expected, "{:?} in {:?}", kind, builtin);
            if !matches!(
                kind,
                ControlKind::DisabledButton | ControlKind::DisabledField
            ) {
                assert!(
                    spec.outline.contrast_ratio(spec.surface) >= 3.0,
                    "{:?} in {:?} outline contrast too low",
                    kind,
                    builtin
                );
            }
        }
    }
}

// parity: ThemeTests::actionButtonsAndChipsMatchTheButton
#[test]
fn action_buttons_and_chips_match_the_button() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let m = ActionControlMetrics::for_theme(&resolved);
        assert_eq!(m.primary_height, m.button_height);
        assert_eq!(m.danger_height, m.button_height);
        assert_eq!(m.chip_height, m.button_height);
        assert_eq!(m.segments_height, m.button_height);
        assert_eq!(m.primary_radius, m.button_radius);
        assert_eq!(m.danger_radius, m.button_radius);
        assert_eq!(m.segments_radius, m.button_radius);
        assert_eq!(m.chip_rest_border, resolved.roles.control());
        assert_eq!(m.chip_active_border, resolved.roles.accent());
    }
}

// parity: ThemeTests::checksAndRadiosTakeTheControlHeight
#[test]
fn checks_and_radios_take_the_control_height() {
    let default_m = ControlRowMetrics::compute(13.0);
    let bare_m = ControlRowMetrics::compute(0.0);
    let tall_m = ControlRowMetrics::compute(16.0);

    for m in [default_m, bare_m, tall_m] {
        assert_eq!(m.height, ThemeMetrics::CONTROL_HEIGHT);
        assert_eq!(m.indicator_center_offset, 0.0);
        assert_eq!(m.label_center_offset, 0.0);
    }

    let huge_m = ControlRowMetrics::compute(40.0);
    assert!(huge_m.height >= huge_m.content_height);
    assert!(huge_m.height > ThemeMetrics::CONTROL_HEIGHT);
}

// parity: ThemeTests::aJoinedPrimaryButtonPairHasNoNotchAtTheSeam
#[test]
fn a_joined_primary_button_pair_has_no_notch_at_the_seam() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let pair = JoinedPrimaryPair::for_theme(64.0, 24.0, &resolved);
        assert!(pair.has_divider);
        assert_eq!(pair.right_x, pair.left_x + pair.left_width);
        assert_eq!(pair.left_inner_radius, 0.0);
        assert_eq!(pair.right_inner_radius, 0.0);
        assert_eq!(pair.left_outer_radius, ThemeMetrics::RADIUS);
        assert_eq!(pair.right_outer_radius, ThemeMetrics::RADIUS);
        let fill_share = JoinedPrimaryPair::accent_share(
            pair.fill,
            resolved.roles.background(),
            resolved.roles.accent(),
        );
        assert!((fill_share - 1.0).abs() < 1e-6);
        let divider_share = JoinedPrimaryPair::accent_share(
            pair.divider,
            resolved.roles.background(),
            resolved.roles.accent(),
        );
        assert!(divider_share > 0.65, "seam divider notch in {:?}", builtin);
    }
}

// parity: ThemeTests::comboBoxFieldCarriesTheBoxName
#[test]
fn combo_box_field_carries_the_box_name() {
    let mut choice = ComboBoxAccessibility::new("Which lines", false);
    assert_eq!(choice.combo_role(), "ComboBox");
    assert_eq!(choice.field_role(), "EditableText");
    assert_eq!(choice.combo_name(), "Which lines");
    assert_eq!(choice.field_name(), "Which lines");
    assert!(!choice.is_editable());

    let editable = ComboBoxAccessibility::new("Search text:", true);
    assert_eq!(editable.combo_role(), "ComboBox");
    assert_eq!(editable.field_role(), "EditableText");
    assert_eq!(editable.combo_name(), "Search text:");
    assert_eq!(editable.field_name(), "Search text:");
    assert!(editable.is_editable());

    choice.set_name("Lines");
    assert_eq!(choice.combo_name(), "Lines");
    assert_eq!(choice.field_name(), "Lines");
}

// parity: ThemeTests::keyboardFocusRingInTheTextColour
#[test]
fn keyboard_focus_ring_in_the_text_colour() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let gpui_colors = to_gpui_component_colors(&resolved);
        assert_eq!(gpui_colors.ring, resolved.roles.text().to_hsla());

        for control in FocusableControl::ALL {
            let idle = FocusRingSpec::compute(control, false, &resolved);
            assert!(!idle.visible);

            let focused = FocusRingSpec::compute(control, true, &resolved);
            assert!(focused.visible);
            assert_eq!(focused.colour, resolved.roles.text());
            assert_eq!(focused.colour, resolved.roles.focus());
            assert!(
                focused.colour.contrast_ratio(focused.surface) >= 3.0,
                "{:?} in {:?}",
                control,
                builtin
            );
        }
    }
}

// parity: ThemeTests::swatchSheet
#[test]
fn swatch_sheet() {
    let entries = build_accent_swatch_report();
    assert_eq!(entries.len(), 2 * 4 * 7);
    for entry in &entries {
        assert!(
            entry.accent_on_surface >= 3.0,
            "accent {} on {} (dark={}): {:.2}",
            entry.accent_id,
            entry.surface_name,
            entry.dark,
            entry.accent_on_surface
        );
        assert!(
            entry.on_accent_contrast >= 4.5,
            "onAccent for {} (dark={}): {:.2}",
            entry.accent_id,
            entry.dark,
            entry.on_accent_contrast
        );
        assert!(
            entry.text_on_select >= 4.5,
            "text on select for {} (dark={}): {:.2}",
            entry.accent_id,
            entry.dark,
            entry.text_on_select
        );
    }
}

// parity: ThemeTests::settingLabelsThatFitStayOnOneLine
#[test]
fn setting_labels_that_fit_stay_on_one_line() {
    let labels = [
        "Translate to",
        "Lines of context",
        "Program font",
        "Preview text",
        "Search service",
        "Thread cap",
        "Daily cap",
        "Mode",
        "Time per character",
        "Resolution width",
        "Frame rate",
        "Trace level",
        "Kf threshold",
        "Idle minutes",
        "Link label",
        "Cache files limit",
        "Style catalogue",
        "New end times",
    ];
    assert_eq!(labels.len(), 18);
    for label in labels {
        assert_eq!(
            settings_label_line_count(label, 600.0),
            1,
            "\"{label}\" wrapped unexpectedly"
        );
    }
}

// parity: ThemeTests::labelsCappedAtTheirOwnWidthKeepTheirLastLetter
#[test]
fn labels_capped_at_their_own_width_keep_their_last_letter() {
    let labels = [
        "Enter applies · Esc reverts",
        "Also to review",
        "Copy to catalogue",
        "Copy to this file",
        "0:00:01.00 – 0:00:04.50",
        "Default preset",
        "Karaoke templater",
        "video.mkv",
        "Translation matching",
        "Typesetting signs",
    ];
    assert_eq!(labels.len(), 10);
    for label in labels {
        assert!(
            !capped_label_truncated(label, 13.0),
            "\"{label}\" truncated at its own ceiling width"
        );
    }
}

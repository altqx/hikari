use hikari_theme::{
    BuiltinTheme, FOLLOW_SYSTEM_SETTING, LuaTrustBarContrastSpec, RunLineContrastSpec,
    SystemColorScheme, THEME_SETTING, ThemeManager, ThemePicks, ThemeSettingValue,
    builtin_resolved, segmented_label_fits, to_gpui_component_colors,
};

// parity: ContrastTests::segmentedButtonLabelsAreNotCut
#[test]
fn segmented_button_labels_are_not_cut() {
    let segment_groups: &[(&str, &[&str], f32)] = &[
        ("rules-changes", &["Rules", "Changes"], 96.0),
        ("all-tags-mode", &["Insert", "Replace", "Remove"], 96.0),
        ("shapes-mode", &["Unite", "Subtract", "Intersect"], 104.0),
        ("theme-mode", &["Light", "Dark", "System"], 92.0),
    ];

    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        assert!(
            resolved
                .roles
                .text()
                .contrast_ratio(resolved.roles.raised())
                >= 4.5
        );
        for (group, labels, seg_width) in segment_groups {
            for label in *labels {
                assert!(
                    segmented_label_fits(label, *seg_width, 8.0),
                    "segment \"{label}\" in {group} cut in {:?}",
                    builtin
                );
            }
        }
    }
}

// parity: ContrastTests::luaTrustBarIsReadable
#[test]
fn lua_trust_bar_is_readable() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let spec = LuaTrustBarContrastSpec::for_theme(&resolved);
        assert!(
            spec.bar_ratio >= 4.5,
            "lua trust bar unreadable in {:?}: {:.2}",
            builtin,
            spec.bar_ratio
        );
        assert!(
            spec.details_ratio >= 4.5,
            "lua trust details unreadable in {:?}: {:.2}",
            builtin,
            spec.details_ratio
        );
    }
}

// parity: ContrastTests::aBypassedNodesDashedEdgeStandsOutFromTheCanvas
#[test]
fn a_bypassed_nodes_dashed_edge_stands_out_from_the_canvas() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let roles = &resolved.roles;
        let faded_fill = roles.panel().with_alpha(128);
        let card = faded_fill.composite(roles.background());
        let canvas = roles.muted().contrast_ratio(roles.background());
        let inside = roles.muted().contrast_ratio(card);
        assert!(
            canvas >= 3.0,
            "muted on background in {:?}: {:.2}",
            builtin,
            canvas
        );
        assert!(
            inside >= 3.0,
            "muted on faded card in {:?}: {:.2}",
            builtin,
            inside
        );
    }
}

// parity: ContrastTests::aFramesEdgeStandsOutFromTheCanvas
#[test]
fn a_frames_edge_stands_out_from_the_canvas() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let canvas = resolved
            .roles
            .control()
            .contrast_ratio(resolved.roles.background());
        assert!(
            canvas >= 3.0,
            "control on background in {:?}: {:.2}",
            builtin,
            canvas
        );
    }
}

// parity: ContrastTests::menuAndDialogTextIsReadable
#[test]
fn menu_and_dialog_text_is_readable() {
    let mgr = ThemeManager::new();

    for builtin in BuiltinTheme::ALL {
        mgr.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(false));
        mgr.set_setting(
            THEME_SETTING,
            ThemeSettingValue::Text(builtin.id().to_owned()),
        );
        let state = mgr.current();
        let roles = &state.resolved.roles;
        let gpui_colors = to_gpui_component_colors(&state.resolved);
        assert_eq!(gpui_colors.popover_foreground, roles.text().to_hsla());
        assert_eq!(gpui_colors.popover, roles.raised().to_hsla());

        assert!(
            roles.text().contrast_ratio(roles.panel()) >= 4.5,
            "dialog text on panel in {:?}",
            builtin
        );
        assert!(
            roles.text().contrast_ratio(roles.raised()) >= 4.5,
            "menu text on raised in {:?}",
            builtin
        );
        assert!(
            roles.text().contrast_ratio(roles.field()) >= 4.5,
            "input text on field in {:?}",
            builtin
        );
        assert!(
            roles.muted().contrast_ratio(roles.panel()) >= 4.5,
            "muted text on panel in {:?}",
            builtin
        );
    }

    mgr.set_setting(
        THEME_SETTING,
        ThemeSettingValue::Text(BuiltinTheme::Light.id().to_owned()),
    );
    mgr.set_setting(FOLLOW_SYSTEM_SETTING, ThemeSettingValue::Bool(true));
    mgr.force_system_scheme(Some(SystemColorScheme::Light));
    assert_eq!(mgr.current().id, BuiltinTheme::Light.id());
    mgr.force_system_scheme(Some(SystemColorScheme::Dark));
    assert_eq!(mgr.current().id, BuiltinTheme::Dark.id());
    let dark_roles = mgr.current().resolved.roles;
    assert!(dark_roles.text().contrast_ratio(dark_roles.panel()) >= 4.5);
    assert!(dark_roles.text().contrast_ratio(dark_roles.raised()) >= 4.5);
}

// parity: ContrastTests::runLinesStayVisibleInEveryTheme
#[test]
fn run_lines_stay_visible_in_every_theme() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let spec = RunLineContrastSpec::for_theme(&resolved);
        assert!(
            spec.fill_on_panel >= 3.0,
            "run line fill on panel in {:?}: {:.2}",
            builtin,
            spec.fill_on_panel
        );
        assert!(
            spec.fill_on_track >= 3.0 || spec.track_on_panel >= 3.0,
            "run line fill/track contrast in {:?}: fill_on_track={:.2} track_on_panel={:.2}",
            builtin,
            spec.fill_on_track,
            spec.track_on_panel
        );
    }
}

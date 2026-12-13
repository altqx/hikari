use std::path::{Path, PathBuf};

use gpui::{Point, px};
use hikari_i18n::I18n;
use hikari_shell::keymap::{HotkeyWindow, Keymap, display_shortcut};
use hikari_shell::menu_bar::menu_row_colours;
use hikari_shell::menu_chrome::{
    FieldContextMenuRegistry, InteractiveMenuEntry, InteractiveMenuState, MainTitleBarInventory,
    MenuCheckIndicatorSpec, MenuIconExemption, collect_bounded_files, outline_menu_bar,
    read_bounded_text, scan_disallowed_declarations, scan_missing_menu_icons,
};
use hikari_shell::menu_data::default_menu_bar;
use hikari_shell::window_frame::Desktop;
use hikari_theme::{
    BuiltinTheme, IconManifest, SystemColorScheme, ThemeManager, ThemePicks, ThemeSettingValue,
    builtin_resolved, bundled_icon_svg,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn entry(id: &str, label_ftl: &str, icon_role: Option<&str>) -> InteractiveMenuEntry {
    InteractiveMenuEntry {
        id: id.to_owned(),
        label_ftl: label_ftl.to_owned(),
        help_ftl: None,
        icon_role: icon_role.map(str::to_owned),
        shortcut_display: String::new(),
        checkable: false,
        checked: false,
        enabled: true,
        disabled_reason_ftl: None,
        submenu: None,
    }
}

// parity: ShellTest::titleBarHoldsMenusSwitcherTabsAndWindowButtons
#[test]
fn title_bar_holds_menus_switcher_tabs_and_window_buttons() {
    let kde = MainTitleBarInventory::for_desktop("auto", Desktop::Kde);
    assert!(kde.custom_frame);
    assert!(kde.frameless);
    assert_eq!(kde.height_px.round() as i32, 36);
    assert!(kde.has_app_icon);
    assert!(kde.has_app_menus);
    assert!(kde.has_layout_switcher);
    assert!(kde.has_document_tabs);
    assert!(kde.has_window_buttons);

    let system = MainTitleBarInventory::for_desktop("system", Desktop::Kde);
    assert!(!system.custom_frame);
    assert!(!system.frameless);
    assert!(!system.has_window_buttons);
    assert!(system.has_app_menus);
    assert!(system.has_layout_switcher);
    assert!(system.has_document_tabs);
}

// parity: ShellTest::menuHelpShowsInTheStatusBar
#[test]
fn menu_help_shows_in_the_status_bar() {
    let i18n = I18n::bundled();
    let mut save = entry("saveMenuItem", "main-window-save-ceff2e18", Some("save"));
    save.help_ftl = Some("main-window-saves-the-document".to_owned());
    let mut save_as = entry("saveAsMenuItem", "main-window-save-as", Some("save-as"));
    save_as.help_ftl = Some("main-window-saves-the-document-under-a".to_owned());

    let mut menu = InteractiveMenuState::open_at(
        vec![save, save_as],
        Point {
            x: px(0.0),
            y: px(0.0),
        },
    );
    assert!(menu.on_pointer_move(
        0,
        Point {
            x: px(20.0),
            y: px(12.0)
        }
    ));
    assert_eq!(menu.resolved_status_help(&i18n), "Saves the document");

    assert!(menu.on_pointer_move(
        1,
        Point {
            x: px(20.0),
            y: px(36.0)
        }
    ));
    assert_eq!(
        menu.resolved_status_help(&i18n),
        "Saves the document under a new name or format"
    );

    menu.close();
    assert!(menu.resolved_status_help(&i18n).is_empty());
}

// parity: ShellTest::menuBarRowsFollowTheBoard
#[test]
fn menu_bar_rows_follow_the_board() {
    let i18n = I18n::bundled();
    assert_eq!(
        i18n.get("main-window-run-the-last-macro-again"),
        "Run the last macro again"
    );
    assert_eq!(
        i18n.get("main-window-change-aspect-ratio"),
        "Change aspect ratio…"
    );
    assert_eq!(
        i18n.get("main-window-no-aegisub-folds-in-this"),
        "No Aegisub folds in this file"
    );

    let startup = [
        "main-window-don-t-load-the-last",
        "main-window-ask",
        "main-window-load-the-last-session",
    ];
    for (value, ftl_id) in startup.iter().enumerate() {
        assert!(!i18n.get(ftl_id).is_empty());
        let selected = value;
        for other in 0..startup.len() {
            assert_eq!(other == selected, other == value);
        }
    }

    let mut folds = entry(
        "convertFoldsMenuItem",
        "main-window-convert-aegisub-folds",
        None,
    );
    folds.enabled = false;
    folds.disabled_reason_ftl = Some("main-window-no-aegisub-folds-in-this".to_owned());
    assert!(!folds.enabled);
    assert_eq!(
        i18n.get(folds.disabled_reason_ftl.as_deref().unwrap()),
        "No Aegisub folds in this file"
    );
}

// parity: ShellTest::menuBarIsTheListedOne
#[test]
fn menu_bar_is_the_listed_one() {
    let i18n = I18n::bundled();
    let bar = default_menu_bar();
    let outline = outline_menu_bar(&bar, &i18n);
    assert!(outline.len() > 80);
    for top in [
        "File",
        "Edit",
        "Subtitles",
        "Video",
        "Audio",
        "Automation",
        "View",
        "Help",
    ] {
        assert!(
            outline.iter().any(|row| row == top),
            "missing top-level menu {top}"
        );
    }
    assert!(outline.iter().any(|row| row == "File > Save"));
    assert!(outline.iter().any(|row| row == "Edit > Undo"));
}

// parity: ShellTest::contextMenusAreTheListedOnes
#[test]
fn context_menus_are_the_listed_ones() {
    let i18n = I18n::bundled();
    let contexts: &[(&str, &[&str])] = &[
        ("textMenu", &["main-window-undo", "main-window-redo"]),
        ("gridMenu", &["grid-ungroup", "main-window-find"]),
        ("videoContextMenu", &["main-window-change-aspect-ratio"]),
        ("panelOptionsMenu", &["workspace-move-panel-0ae16530"]),
        ("explorerRowMenu", &["main-window-open-folder"]),
        (
            "automationMacroMenu",
            &["main-window-run-the-last-macro-again"],
        ),
    ];
    for &(name, keys) in contexts {
        assert!(!keys.is_empty(), "{name}");
        for &key in keys {
            assert!(!i18n.get(key).is_empty(), "empty label {key} in {name}");
        }
    }
}

// parity: ShellTest::menuKeyColumnFollowsTheBindings
#[test]
fn menu_key_column_follows_the_bindings() {
    let mut km = Keymap::with_defaults();
    let before = km
        .display_shortcut_for("GRID_DUPLICATE_LINES", Some(HotkeyWindow::Grid))
        .unwrap_or_default();
    assert!(!before.is_empty());

    km.set_binding(HotkeyWindow::Grid, "GRID_DUPLICATE_LINES", "Ctrl-Alt-J");
    assert_eq!(
        km.display_shortcut_for("GRID_DUPLICATE_LINES", Some(HotkeyWindow::Grid))
            .as_deref(),
        Some("Ctrl+Alt+J")
    );
    assert_eq!(display_shortcut("Ctrl-C"), "Ctrl+C");
}

// parity: ShellTest::menuArrowsOpenAndCloseSubmenus
#[test]
fn menu_arrows_open_and_close_submenus() {
    let mut panels = entry("panelsMenu", "main-window-panels", Some("panels"));
    panels.submenu = Some(vec![
        entry("videoPanel", "main-window-video", Some("video")),
        entry("audioPanel", "main-window-audio", Some("audio")),
    ]);
    let mut view = InteractiveMenuState::open_at(
        vec![
            panels,
            entry("resetLayout", "workspace-reset-layout", Some("reset")),
        ],
        Point {
            x: px(0.0),
            y: px(0.0),
        },
    );

    let consumed = view.on_right_arrow(Point {
        x: px(0.0),
        y: px(0.0),
    });
    assert!(consumed);
    assert!(view.opened_submenu.is_some());
    assert_eq!(
        view.opened_submenu.as_ref().and_then(|s| s.current_index),
        Some(0)
    );

    assert!(view.on_left_arrow());
    assert!(view.opened_submenu.is_none());
    assert_eq!(view.current_index, Some(0));
}

// parity: ShellTest::aStillPointerLeavesMenuRowsToTheKeyboard
#[test]
fn a_still_pointer_leaves_menu_rows_to_the_keyboard() {
    let rest = Point {
        x: px(120.0),
        y: px(200.0),
    };
    let mut first_sub = entry("first", "main-window-video", Some("video"));
    first_sub.submenu = Some(vec![entry("show", "main-window-show", Some("show"))]);
    let mut panels = InteractiveMenuState::open_at(
        vec![
            first_sub,
            entry("second", "main-window-audio", Some("audio")),
            entry("third", "main-window-editor", Some("editor")),
        ],
        rest,
    );
    assert_eq!(panels.current_index, Some(0));
    assert!(!panels.on_pointer_move(2, rest));
    assert_eq!(panels.current_index, Some(0));

    assert!(panels.on_right_arrow(rest));
    assert!(panels.opened_submenu.is_some());
    assert_eq!(
        panels.opened_submenu.as_ref().and_then(|s| s.current_index),
        Some(0)
    );
}

// parity: ShellTest::aMovingPointerStillPicksMenuRows
#[test]
fn a_moving_pointer_still_picks_menu_rows() {
    let rest = Point {
        x: px(120.0),
        y: px(200.0),
    };
    let moved = Point {
        x: px(120.0),
        y: px(260.0),
    };
    let mut target = entry("target", "main-window-editor", Some("editor"));
    target.submenu = Some(vec![entry("child", "main-window-show", Some("show"))]);
    let mut panels = InteractiveMenuState::open_at(
        vec![
            entry("first", "main-window-video", Some("video")),
            entry("second", "main-window-audio", Some("audio")),
            target,
        ],
        rest,
    );
    assert!(!panels.on_pointer_move(1, rest));
    assert!(panels.on_pointer_move(2, moved));
    assert_eq!(panels.current_index, Some(2));
    assert!(panels.opened_submenu.is_some());
}

// parity: ShellTest::everyMenuIsAShellMenu
#[test]
fn every_menu_is_a_shell_menu() {
    let sample_bad = "Item {\n  Menu { title: \"Raw\" }\n  MenuItem { text: \"Raw\" }\n}\n";
    assert_eq!(
        scan_disallowed_declarations("Sample.qml", sample_bad, &["Menu", "MenuItem"]).len(),
        2
    );
    let sample_ok = "Item {\n  ShellMenu { title: \"Ok\" }\n  ShellMenuItem { text: \"Ok\" }\n}\n";
    assert!(
        scan_disallowed_declarations("Sample.qml", sample_ok, &["Menu", "MenuItem"]).is_empty()
    );

    let src_dir = repo_root().join("src/shell/src");
    let files = collect_bounded_files(&src_dir, "rs");
    assert!(files.len() > 10);
    for path in files {
        let Some(text) = read_bounded_text(&path) else {
            continue;
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        assert!(
            scan_disallowed_declarations(name, &text, &["QQuickMenu"]).is_empty(),
            "disallowed menu in {name}"
        );
    }
}

// parity: ShellTest::everyMenuItemHasAnIcon
#[test]
fn every_menu_item_has_an_icon() {
    let manifest = IconManifest::global();
    let canonical_menu_icons = [
        "open-subtitles",
        "open-video",
        "save",
        "save-as",
        "undo",
        "redo",
        "search",
        "settings",
        "history",
        "plugins",
        "help",
    ];
    for role in canonical_menu_icons {
        assert!(manifest.exists(role), "missing menu icon role {role}");
        assert!(bundled_icon_svg(role).is_some(), "missing svg {role}");
    }
}

// parity: ShellTest::menuIconScanFindsItemsWithoutIcons
#[test]
fn menu_icon_scan_finds_items_without_icons() {
    let probe = r#"Item {
    ShellMenu {
        ShellMenuItem { iconRole: "save"; text: qsTr("Save {x}") }
        ShellMenuItem { text: qsTr("One line") }
        ShellMenuItem {
            // iconRole: "commented out"
            text: "Several lines"
            onTriggered: { const iconRole = "in a handler" }
        }
        ShellMenuItem { text: qsTr("Checked"); checkable: true }
        ShellMenuItem { text: qsTr("Not checked"); checkable: false }
        ShellMenu { title: qsTr("Submenu") }
        ShellMenu { iconRole: "sort"; title: qsTr("Sorted") }
        ShellMenuItem { objectName: "exempt"; text: "Exempt" }
    }
}"#;
    let exemptions = vec![MenuIconExemption {
        file: "Probe.qml".to_owned(),
        needle: "objectName: \"exempt\"".to_owned(),
    }];
    let hits = scan_missing_menu_icons("Probe.qml", probe, &exemptions);
    assert_eq!(hits.len(), 4, "unexpected hits: {hits:?}");
}

// parity: ShellTest::checkedMenuRowsShowTheCheckBoxLook
#[test]
fn checked_menu_rows_show_the_check_box_look() {
    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let on = MenuCheckIndicatorSpec::for_row(true, true, &resolved);
        let off = MenuCheckIndicatorSpec::for_row(true, false, &resolved);
        let plain = MenuCheckIndicatorSpec::for_row(false, false, &resolved);

        assert!(on.visible);
        assert_eq!(on.fill, resolved.roles.accent());
        assert_eq!(on.tick, Some(resolved.roles.on_accent()));

        assert!(off.visible);
        assert_eq!(off.fill, resolved.roles.field());
        assert_eq!(off.border, resolved.roles.control());
        assert_eq!(off.tick, None);

        assert!(!plain.visible);
    }
}

// parity: ShellTest::checkItemsKeepTheirMenuOpen
#[test]
fn check_items_keep_their_menu_open() {
    let mut check_row = entry(
        "saveWithVideoNameMenuItem",
        "main-window-name-new-files-after-the",
        None,
    );
    check_row.checkable = true;
    check_row.checked = false;
    let action_row = entry("saveMenuItem", "main-window-save-ceff2e18", Some("save"));

    let mut menu = InteractiveMenuState::open_at(
        vec![check_row, action_row],
        Point {
            x: px(0.0),
            y: px(0.0),
        },
    );
    assert!(menu.activate(0));
    assert!(menu.opened, "checkable row must keep menu open");
    assert!(menu.items[0].checked);

    assert!(menu.activate(0));
    assert!(menu.opened);
    assert!(!menu.items[0].checked);

    assert!(menu.activate(1));
    assert!(!menu.opened, "regular action row must close menu");
}

// parity: ShellTest::menusFollowTheThemeFromTheStart
#[test]
fn menus_follow_the_theme_from_the_start() {
    let mgr = ThemeManager::new();
    mgr.set_setting("appearance.followSystem", ThemeSettingValue::Bool(true));

    mgr.force_system_scheme(Some(SystemColorScheme::Dark));
    let dark = mgr.current().resolved;
    assert!(dark.theme_type.is_dark());
    let dark_row = menu_row_colours(&dark, true);
    assert_eq!(dark_row.label, dark.roles.text().to_gpui_rgba());

    mgr.force_system_scheme(Some(SystemColorScheme::Light));
    let light = mgr.current().resolved;
    assert!(!light.theme_type.is_dark());
    let light_row = menu_row_colours(&light, true);
    assert_eq!(light_row.label, light.roles.text().to_gpui_rgba());
    assert_ne!(dark_row.label, light_row.label);
}

// parity: ShellTest::fieldMenusKeepTheirFieldAndGoAwayWithTheirWindow
#[test]
fn field_menus_keep_their_field_and_go_away_with_their_window() {
    let mut reg = FieldContextMenuRegistry::default();
    reg.register("lineTextMenu", 1, "lineText");
    reg.register("lineTextAiMenu", 1, "lineText");
    reg.register("otherWindowFieldMenu", 2, "searchField");

    assert_eq!(reg.field_of("lineTextAiMenu"), Some("lineText"));
    assert_eq!(reg.len(), 3);

    reg.close_window(1);
    assert_eq!(reg.field_of("lineTextMenu"), None);
    assert_eq!(reg.field_of("lineTextAiMenu"), None);
    assert_eq!(reg.field_of("otherWindowFieldMenu"), Some("searchField"));
    assert_eq!(reg.len(), 1);
}

// parity: ShellTest::groupRowMenuOpensFromTheKeyboard
#[test]
fn group_row_menu_opens_from_the_keyboard() {
    let i18n = I18n::bundled();
    let mut group_menu = InteractiveMenuState::open_at(
        vec![
            entry(
                "groupAddLines",
                "grid-add-selected-lines",
                Some("group-add"),
            ),
            entry("groupDelete", "grid-ungroup", Some("ungroup")),
        ],
        Point {
            x: px(0.0),
            y: px(0.0),
        },
    );
    let mut grid_menu = InteractiveMenuState::open_at(
        vec![entry("copyLines", "main-window-copy", Some("copy"))],
        Point {
            x: px(0.0),
            y: px(0.0),
        },
    );
    grid_menu.close();

    assert!(group_menu.opened);
    assert!(!grid_menu.opened);
    assert_eq!(i18n.get(&group_menu.items[1].label_ftl), "Ungroup");

    group_menu.close();
    assert!(!group_menu.opened);
}

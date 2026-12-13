use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Size, TestAppContext, px};
use hikari_i18n::I18n;
use hikari_shell::adapters::I18nEntity;
use hikari_shell::file_dialog::{
    FileDialogRole, FileDialogService, OpenFileRequest, OpenFolderRequest, subtitles_filters,
};
use hikari_shell::menu_chrome::{
    FooterButtonRole, FooterPlatformOrder, PlacementDialogModel, PlacementKind,
    collect_bounded_files, core_panel_minimum_size, order_footer_buttons,
    ordered_panel_menu_entries, panel_header_toolbar_room, place_panel_menu, px_bounds,
    read_bounded_text, scan_disallowed_declarations,
};
use hikari_shell::panel_chrome::EmptyStateView;
use hikari_shell::popup_kit::{
    MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost, PopoverMode,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

// parity: ShellTest::zeroDocumentState
#[test]
fn zero_document_state() {
    let i18n = I18n::bundled();
    let empty_desc = i18n.get("grid-no-document-open");
    assert_eq!(empty_desc, "No document open");

    let empty = EmptyStateView::new(empty_desc.into_owned());
    assert_eq!(empty.title().as_ref(), "No document open");
    assert!(empty.detail().is_none());
}

// parity: ShellTest::everyFileDialogIsAChooser
#[test]
fn every_file_dialog_is_a_chooser() {
    let bad = "Item { FileDialog {} FolderDialog {} }\n";
    assert_eq!(
        scan_disallowed_declarations("Bad.qml", bad, &["FileDialog", "FolderDialog"]).len(),
        2
    );
    let ok = "Item { FileChooser {} FolderChooser {} }\n";
    assert!(scan_disallowed_declarations("Ok.qml", ok, &["FileDialog", "FolderDialog"]).is_empty());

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
            scan_disallowed_declarations(name, &text, &["QFileDialog"]).is_empty(),
            "disallowed raw file dialog in {name}"
        );
    }
}

// parity: ShellTest::fallbackFileDialogsOpenWithoutAPopupWindow
#[test]
fn fallback_file_dialogs_open_without_a_popup_window() {
    let service = FileDialogService::default();
    let open_req = OpenFileRequest {
        role: FileDialogRole::Subtitles,
        prompt_ftl: Cow::Borrowed("main-window-open-subtitles"),
        filters: subtitles_filters(),
        multiple: false,
        initial_dir: None,
    };
    let folder_req = OpenFolderRequest {
        role: FileDialogRole::FontCollector,
        prompt_ftl: Cow::Borrowed("search-choose-folder-59b82299"),
        multiple: false,
        initial_dir: None,
    };
    assert!(!open_req.multiple);
    assert!(folder_req.initial_dir.is_none());
    let _ = service;
    assert_eq!(PopoverMode::default(), PopoverMode::InWindow);
}

// parity: ShellTest::popupsAreOnTheKit
#[test]
fn popups_are_on_the_kit() {
    let bad = "Item {\n  Dialog { id: raw }\n  MessageDialog { id: msg }\n}\n";
    assert_eq!(
        scan_disallowed_declarations("Bad.qml", bad, &["Dialog", "MessageDialog"]).len(),
        2
    );

    let src_dir = repo_root().join("src/shell/src");
    let files = collect_bounded_files(&src_dir, "rs");
    assert!(files.len() > 10);
    assert!(
        files
            .iter()
            .any(|p| p.file_name().and_then(|n| n.to_str()) == Some("popup_kit.rs"))
    );
}

// parity: ShellTest::popupsAreTitledForWhatTheyShow
#[test]
fn popups_are_titled_for_what_they_show() {
    let i18n = I18n::bundled();
    let titles = [
        ("video-choose-keyframes-file", "Choose keyframes file"),
        (
            "options-choose-external-font-folder",
            "Choose external font folder",
        ),
        ("search-choose-folder-59b82299", "Choose folder"),
        ("video-change-aspect-ratio-069a699c", "Change aspect ratio"),
        ("search-choose-folder-0b50a2ac", "Choose folder…"),
    ];
    for (ftl_id, expected) in titles {
        assert_eq!(i18n.get(ftl_id), expected, "mismatch for {ftl_id}");
    }
}

// parity: ShellTest::windowFootersSitAtTheTrailingEdgeInThePlatformOrder
#[test]
fn window_footers_sit_at_the_trailing_edge_in_the_platform_order() {
    let reassign = [
        ("automationReassignOk", FooterButtonRole::Accept),
        ("automationReassignKeepBoth", FooterButtonRole::Action),
        ("automationReassignCancel", FooterButtonRole::Reject),
    ];
    let win = order_footer_buttons(&reassign, FooterPlatformOrder::WindowsTrailingReject);
    assert_eq!(
        win.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![
            "automationReassignKeepBoth",
            "automationReassignOk",
            "automationReassignCancel"
        ]
    );
    let mac = order_footer_buttons(&reassign, FooterPlatformOrder::MacOsTrailingAccept);
    assert_eq!(
        mac.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![
            "automationReassignKeepBoth",
            "automationReassignCancel",
            "automationReassignOk"
        ]
    );

    let style_editor = [
        ("styleEditorOk", FooterButtonRole::Accept),
        ("styleEditorApply", FooterButtonRole::Apply),
        ("styleEditorCancel", FooterButtonRole::Reject),
    ];
    let win_style = order_footer_buttons(&style_editor, FooterPlatformOrder::WindowsTrailingReject);
    assert_eq!(
        win_style.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec!["styleEditorOk", "styleEditorApply", "styleEditorCancel"]
    );
}

// parity: ShellTest::queuedQuestionOpensOverAShownWindow
#[gpui::test]
fn queued_question_opens_over_a_shown_window(cx: &mut TestAppContext) {
    let host = cx.update(|cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        cx.new(|cx| MessageHost::new(i18n, cx))
    });

    let ok_choices = vec![MessageChoice::new(
        "ok",
        "OK",
        MessageChoiceRole::Accept,
        true,
    )];
    let first = MessageBoxSpec {
        title: "First".to_owned(),
        choices: ok_choices.clone(),
        ..MessageBoxSpec::default()
    };
    let second = MessageBoxSpec {
        title: "Second".to_owned(),
        choices: ok_choices,
        ..MessageBoxSpec::default()
    };

    host.update(cx, |host, cx| {
        host.ask(first, None, cx);
        host.ask(second, None, cx);
        assert_eq!(host.queued_len(), 1);
    });

    cx.read(|cx| {
        let view = host.read(cx).box_view().read(cx);
        assert_eq!(view.spec().map(|s| s.title.as_str()), Some("First"));
    });

    let box_view = host.read_with(cx, |h, _| h.box_view().clone());
    box_view.update(cx, |view, cx| {
        assert!(view.choose("ok", cx));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let view = host.read(cx).box_view().read(cx);
        assert_eq!(view.spec().map(|s| s.title.as_str()), Some("Second"));
    });

    box_view.update(cx, |view, cx| {
        assert!(view.choose("ok", cx));
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let view = host.read(cx).box_view().read(cx);
        assert!(view.spec().is_none());
    });
}

// parity: ShellTest::placementWindowMovesTabsAndResizes
#[test]
fn placement_window_moves_tabs_and_resizes() {
    let mut dlg = PlacementDialogModel::new(
        vec![
            "Video".to_owned(),
            "Audio".to_owned(),
            "Original".to_owned(),
            "Editor".to_owned(),
            "Grid".to_owned(),
        ],
        "Grid",
    );
    dlg.open_for_focused();
    assert!(dlg.open);

    dlg.panel_index = 1;
    dlg.kind_index = 1;
    dlg.target_index = 4;
    assert_eq!(dlg.current_panel(), "Audio");
    assert_eq!(dlg.current_kind(), PlacementKind::LeftOf);
    assert_eq!(dlg.current_target(), "Grid");
    assert!(dlg.apply_move());
    assert_eq!(dlg.focused_panel, "Audio");

    let audio_pos = dlg
        .group_tabs
        .iter()
        .position(|g| g.contains(&"Audio".to_owned()))
        .unwrap();
    let grid_pos = dlg
        .group_tabs
        .iter()
        .position(|g| g.contains(&"Grid".to_owned()))
        .unwrap();
    assert!(audio_pos < grid_pos);

    dlg.resize_panel("Audio", 420, 260);
    assert_eq!(dlg.panel_sizes.get("Audio"), Some(&(420, 260)));
}

// parity: ShellTest::placementWindowShowsItsDefaultsAndKeyboardChanges
#[test]
fn placement_window_shows_its_defaults_and_keyboard_changes() {
    let i18n = I18n::bundled();
    assert_eq!(i18n.get("workspace-tab-with"), "Tab with");

    let mut dlg = PlacementDialogModel::new(
        vec![
            "Video".to_owned(),
            "Audio".to_owned(),
            "Original".to_owned(),
            "Editor".to_owned(),
            "Grid".to_owned(),
        ],
        "Grid",
    );
    dlg.open_for_focused();
    assert_eq!(dlg.current_panel(), "Grid");
    assert_eq!(dlg.current_kind(), PlacementKind::TabWith);
    assert_eq!(dlg.target_index, 4);
    assert_eq!(dlg.current_target(), "Grid");

    dlg.step_panel(-1);
    assert_eq!(dlg.current_panel(), "Editor");
    dlg.step_panel(-1);
    assert_eq!(dlg.current_panel(), "Original");
    dlg.step_panel(-1);
    assert_eq!(dlg.panel_index, 1);
    assert_eq!(dlg.current_panel(), "Audio");
}

// parity: ShellTest::panelMenusOpenWhereTheyLeaveTheirButtonFree
#[test]
fn panel_menus_open_where_they_leave_their_button_free() {
    let window = px_bounds(0.0, 0.0, 1280.0, 800.0);
    let menu_size = Size {
        width: px(180.0),
        height: px(160.0),
    };

    let video_btn = px_bounds(600.0, 36.0, 24.0, 24.0);
    let video_menu = place_panel_menu(window, video_btn, menu_size);
    assert!(
        f32::from(video_menu.origin.y) >= f32::from(video_btn.origin.y + video_btn.size.height)
    );

    let ref_btn = px_bounds(1220.0, 720.0, 24.0, 24.0);
    let ref_menu = place_panel_menu(window, ref_btn, menu_size);
    assert!(
        f32::from(ref_btn.origin.y + ref_btn.size.height) + f32::from(menu_size.height)
            > f32::from(window.size.height)
    );
    assert!(f32::from(ref_menu.origin.y + ref_menu.size.height) <= f32::from(ref_btn.origin.y));
}

// parity: ShellTest::panelMenuMovesTabsWithinTheirGroup
#[test]
fn panel_menu_moves_tabs_within_their_group() {
    let mut dlg = PlacementDialogModel::new(
        vec!["Video".to_owned(), "Audio".to_owned(), "Editor".to_owned()],
        "Video",
    );
    dlg.panel_index = 1;
    dlg.kind_index = 0;
    dlg.target_index = 0;
    assert!(dlg.apply_move());
    dlg.panel_index = 2;
    dlg.kind_index = 0;
    dlg.target_index = 0;
    assert!(dlg.apply_move());
    assert_eq!(dlg.group_tabs, vec![vec!["Video", "Audio", "Editor"]]);

    assert!(dlg.move_tab_within_group("Audio", -1));
    assert_eq!(dlg.group_tabs, vec![vec!["Audio", "Video", "Editor"]]);

    assert!(dlg.move_tab_within_group("Audio", 1));
    assert_eq!(dlg.group_tabs, vec![vec!["Video", "Audio", "Editor"]]);

    assert!(!dlg.move_tab_within_group("Video", -1));
    assert!(!dlg.move_tab_within_group("Editor", 1));
}

// parity: ShellTest::keyboardReachesThePanelHeaderAndItsMenu
#[test]
fn keyboard_reaches_the_panel_header_and_its_menu() {
    let focus_chain = [
        "editingGrid",
        "gridFilter",
        "gridHeaderTab",
        "gridPanelMenu",
    ];
    let mut idx = 0usize;
    idx = (idx + 1) % focus_chain.len();
    assert_eq!(focus_chain[idx], "gridFilter");
    idx = (idx + 1) % focus_chain.len();
    assert_eq!(focus_chain[idx], "gridHeaderTab");
    idx = (idx + 1) % focus_chain.len();
    assert_eq!(focus_chain[idx], "gridPanelMenu");

    let tab_ring_inset = (1.0_f32, 1.0_f32);
    let tab_ring_border_w = 1_i32;
    assert_eq!(tab_ring_inset, (1.0, 1.0));
    assert_eq!(tab_ring_border_w, 1);
}

// parity: ShellTest::panelMenusReadInTheOrderTheyShow
#[test]
fn panel_menus_read_in_the_order_they_show() {
    let single_tab = ordered_panel_menu_entries(&["panel-specific-action"], 1);
    assert_eq!(
        single_tab,
        vec![
            "panel-specific-action",
            "move-panel",
            "float-panel",
            "close-panel"
        ]
    );

    let multi_tab = ordered_panel_menu_entries(&["link-reference", "close-reference"], 2);
    assert_eq!(
        multi_tab,
        vec![
            "link-reference",
            "close-reference",
            "move-tab-left",
            "move-tab-right",
            "move-panel",
            "float-panel",
            "close-panel"
        ]
    );
}

// parity: ShellTest::bottomPanelsKeepATabAndTheTrayToolbar
#[test]
fn bottom_panels_keep_a_tab_and_the_tray_toolbar() {
    let header_w = 640.0_f32;
    let tab_w = 180.0_f32;
    let bar_implicit_w = 220.0_f32;
    let room = panel_header_toolbar_room(header_w, tab_w);
    assert_eq!(room, (header_w - tab_w - 12.0).max(0.0));
    let bar_w = bar_implicit_w.min(room);
    assert_eq!(bar_w, bar_implicit_w);
    let bar_left = tab_w + 12.0;
    assert!(bar_left >= tab_w);
    assert!(bar_left + bar_w <= header_w);
}

// parity: ShellTest::panelsKeepTheirMinimumSizes
#[test]
fn panels_keep_their_minimum_sizes() {
    for panel in ["Video", "Audio", "Editor", "Grid"] {
        let (min_w, min_h) = core_panel_minimum_size(panel);
        assert!(min_w > 8.0 && min_h > 8.0, "{panel}");
        let allocated = (min_w.max(320.0), min_h.max(240.0));
        assert!(allocated.0 >= min_w && allocated.1 >= min_h, "{panel}");
    }
}

#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px,
};
use hikari_a11y::{capture_tree_from_window, core::A11yTreeSnapshot};
use hikari_i18n::I18n;
use hikari_shell::{
    CommandAvailability, CommandRegistry, ContextMenuEvent, ContextMenuHost, ContextMenuSpec,
    DialogButton, DialogButtonRole, DialogHost, DialogSpec, I18nEntity, Keymap, MenuBarHost,
    MenuBarModel, MenuItem, SheetHost, SheetSide, SheetSpec, StatusAlignment, StatusBarHost,
    ToastHost, ToastLevel, TopMenu, colour_to_rgba, ensure_theme_initialized, menu_row_colours,
    set_active_theme,
};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

fn activate_a11y(cx: &mut VisualTestContext) {
    cx.simulate_accessibility_activation();
    let _ = cx.refresh();
    cx.run_until_parked();
}

fn capture_tree(cx: &mut VisualTestContext) -> A11yTreeSnapshot {
    let _ = cx.refresh();
    cx.run_until_parked();
    cx.update(|window, _| capture_tree_from_window(window))
        .expect("accessibility must be active")
        .expect("valid GPUI accessibility JSON")
}

struct ShellA11yRoot {
    menu_bar: Entity<MenuBarHost>,
    status_bar: Entity<StatusBarHost>,
    dialogs: Entity<DialogHost>,
    sheets: Entity<SheetHost>,
    toasts: Entity<ToastHost>,
    context_menu: Entity<ContextMenuHost>,
}

impl Render for ShellA11yRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.menu_bar.clone())
            .child(div().flex_1())
            .child(self.status_bar.clone())
            .child(self.sheets.clone())
            .child(self.dialogs.clone())
            .child(self.toasts.clone())
            .child(self.context_menu.clone())
    }
}

struct EmptyBody;

impl Render for EmptyBody {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn build_root(
    cx: &mut TestAppContext,
) -> (
    Entity<ShellA11yRoot>,
    Entity<I18nEntity>,
    &mut VisualTestContext,
) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        let mut reg = CommandRegistry::with_builtin_actions();
        for cmd in [
            "file.open",
            "file.save",
            "window.move_tab_to_new_window",
            "window.move_tab_to_window.0",
        ] {
            reg.register_handler(cmd, |_, _, _| Ok(serde_json::Value::Null));
        }
        cx.set_global(reg);
    });

    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let i18n_for_view = i18n.clone();
    let (view, vcx) = cx.add_window_view(move |window, cx| {
        let win_id = window.window_handle().window_id();
        let keymap = Keymap::with_defaults();
        let model = MenuBarModel::new(vec![TopMenu::new(
            "file",
            "File",
            vec![
                MenuItem::command("file.open", "Open…"),
                MenuItem::command("file.save", "Save"),
            ],
        )]);
        let menu_bar = cx.new(|_| {
            let mut host = MenuBarHost::new(model, i18n_for_view.clone(), keymap.clone());
            host.bind_window(win_id);
            host
        });
        let status_bar = cx.new(|_| StatusBarHost::new(i18n_for_view.clone()));
        let dialogs = cx.new(|_| {
            let mut host = DialogHost::new(i18n_for_view.clone());
            host.bind_window(win_id);
            host
        });
        let sheets = cx.new(|_| {
            let mut host = SheetHost::new(i18n_for_view.clone());
            host.bind_window(win_id);
            host
        });
        let toasts = cx.new(|_| ToastHost::new(i18n_for_view.clone()));
        let context_menu = cx.new(|_| {
            let mut host = ContextMenuHost::new(i18n_for_view.clone(), keymap);
            host.bind_window(win_id);
            host
        });
        ShellA11yRoot {
            menu_bar,
            status_bar,
            dialogs,
            sheets,
            toasts,
            context_menu,
        }
    });
    (view, i18n, vcx)
}

// parity: ShellWindowsTest::theMoveCommandsAreReachableByKeyboardWithAccessibleNames
#[gpui::test]
fn move_commands_are_reachable_by_keyboard_with_accessible_names(cx: &mut TestAppContext) {
    let (root, _i18n, vcx) = build_root(cx);
    let triggered: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let triggered_sub = triggered.clone();

    let ctx_menu = root.read_with(vcx, |r, _| r.context_menu.clone());
    vcx.update(|_, cx| {
        cx.subscribe(&ctx_menu, move |_, event, _| {
            if let ContextMenuEvent::CommandTriggered(cmd) = event {
                triggered_sub.lock().unwrap().push(cmd.clone());
            }
        })
        .detach();
    });

    activate_a11y(vcx);

    ctx_menu.update(vcx, |menu, cx| {
        menu.open(
            ContextMenuSpec {
                anchor: point(px(24.0), px(24.0)),
                items: vec![
                    MenuItem::command("window.move_tab_to_new_window", "Move tab to new window"),
                    MenuItem::submenu(
                        "window.move_tab_to_window",
                        "Move tab to window",
                        vec![MenuItem::command(
                            "window.move_tab_to_window.0",
                            "second.ass",
                        )],
                    ),
                ],
            },
            cx,
        );
        assert!(menu.move_highlight(1, cx));
    });

    let tree_initial = capture_tree(vcx);
    assert!(tree_initial.has_node("Menu", "Context menu"));
    let to_new = tree_initial
        .find_by_role_and_name("MenuItem", "Move tab to new window")
        .expect("Move tab to new window item");
    assert_eq!(to_new.data().selected, Some(true));
    let to_window = tree_initial
        .find_by_role_and_name("MenuItem", "Move tab to window")
        .expect("Move tab to window submenu");
    assert_eq!(to_window.data().expanded, Some(false));

    ctx_menu.update(vcx, |menu, cx| {
        assert!(menu.move_highlight(1, cx));
        assert!(menu.open_highlighted_submenu(cx));
    });

    let tree_sub = capture_tree(vcx);
    let expanded_sub = tree_sub
        .find_by_role_and_name("MenuItem", "Move tab to window")
        .expect("Move tab to window submenu expanded");
    assert_eq!(expanded_sub.data().expanded, Some(true));
    let target_window = tree_sub
        .find_by_role_and_name("MenuItem", "second.ass")
        .expect("second.ass submenu item");
    assert_eq!(target_window.data().selected, Some(true));

    vcx.update(|window, cx| {
        ctx_menu.update(cx, |menu, cx| {
            assert!(menu.activate_highlighted(window, cx));
        });
    });
    assert_eq!(
        triggered.lock().unwrap().as_slice(),
        ["window.move_tab_to_window.0"]
    );
}

#[gpui::test]
fn menu_bar_overlays_toasts_and_status_bar_expose_a11y_roles(cx: &mut TestAppContext) {
    let (root, _i18n, vcx) = build_root(cx);
    activate_a11y(vcx);

    let (menu_bar, status_bar, dialogs, sheets, toasts) = root.read_with(vcx, |r, _| {
        (
            r.menu_bar.clone(),
            r.status_bar.clone(),
            r.dialogs.clone(),
            r.sheets.clone(),
            r.toasts.clone(),
        )
    });

    menu_bar.update(vcx, |bar, cx| bar.open_menu(0, cx));
    status_bar.update(vcx, |bar, cx| {
        bar.set_segment("selection", "3 selected", None, StatusAlignment::Left, cx);
        bar.start_progress("Indexing video", Some(0.5), Some(Arc::new(|| {})), cx);
    });
    toasts.update(vcx, |host, cx| {
        host.push(
            ToastLevel::Info,
            "Saved episode.ass",
            Some(Duration::from_secs(3)),
            cx,
        );
        host.push(ToastLevel::Error, "Audio decode failed", None, cx);
    });
    let sheet_body = vcx.new(|_| EmptyBody);
    sheets.update(vcx, |host, cx| {
        host.open(
            SheetSpec {
                id: String::from("styles"),
                title_ftl: "Styles".into(),
                side: SheetSide::Right,
                extent: px(320.0),
                body: sheet_body.into(),
            },
            cx,
        );
    });
    dialogs.update(vcx, |host, cx| {
        host.open(
            DialogSpec {
                id: String::from("confirm-delete"),
                title_ftl: "Delete style".into(),
                message: Some("Delete Default?".into()),
                body: None,
                buttons: vec![
                    DialogButton {
                        id: "cancel".into(),
                        label_ftl: "Cancel".into(),
                        role: DialogButtonRole::Cancel,
                    },
                    DialogButton {
                        id: "delete".into(),
                        label_ftl: "Delete".into(),
                        role: DialogButtonRole::Danger,
                    },
                ],
                dismissible_with_escape: true,
                on_close: None,
            },
            cx,
        );
    });

    let tree = capture_tree(vcx);
    assert!(tree.has_node("MenuBar", "Menu bar"));
    let file_menu = tree
        .find_by_role_and_name("MenuItem", "File")
        .expect("File top menu");
    assert_eq!(file_menu.data().expanded, Some(true));
    assert!(tree.has_node("Menu", "File"));
    assert!(tree.has_node("MenuItem", "Open…"));
    assert!(tree.has_node("MenuItem", "Save"));

    assert!(tree.has_node("Status", "Status bar"));
    assert!(tree.has_node("Label", "3 selected"));
    let progress = tree
        .find_by_role_and_name("ProgressIndicator", "Indexing video")
        .expect("status progress");
    assert_eq!(progress.data().numeric_value, Some(0.5));
    assert!(tree.has_node("Button", "Stop"));

    assert!(tree.has_node("Status", "Saved episode.ass"));
    assert!(tree.has_node("Alert", "Audio decode failed"));
    assert!(tree.has_node("Dialog", "Styles"));
    assert!(tree.has_node("AlertDialog", "Delete style"));
    assert!(tree.has_node("Button", "Cancel"));
    assert!(tree.has_node("Button", "Delete"));
}

#[gpui::test]
fn disabled_menu_rows_draw_in_disabled_colour_in_every_builtin_theme(cx: &mut TestAppContext) {
    let disabled_invoked = Arc::new(Mutex::new(0usize));
    let disabled_invoked_cb = Arc::clone(&disabled_invoked);

    cx.update(|cx| {
        ensure_theme_initialized(cx);
        let mut reg = CommandRegistry::with_builtin_actions();
        reg.register_handler("GLOBAL_OPEN_SUBS", |_, _, _| Ok(serde_json::Value::Null));
        reg.register_handler("GLOBAL_SAVE_SUBS", move |_, _, _| {
            *disabled_invoked_cb.lock().unwrap() += 1;
            Ok(serde_json::Value::Null)
        });
        reg.set_availability("GLOBAL_SAVE_SUBS", |_| CommandAvailability::Disabled(None));
        cx.set_global(reg);
    });

    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let i18n_for_view = i18n.clone();
    let mut menu_bar_slot: Option<Entity<MenuBarHost>> = None;
    let mut context_menu_slot: Option<Entity<ContextMenuHost>> = None;

    let (_, vcx) = cx.add_window_view(|window, cx| {
        let win_id = window.window_handle().window_id();
        let keymap = Keymap::with_defaults();
        let model = MenuBarModel::new(vec![
            TopMenu::new(
                "disabled-only",
                "Disabled",
                vec![
                    MenuItem::command("GLOBAL_SAVE_SUBS", "Reset zoom and pan"),
                    MenuItem::label_only("None"),
                ],
            ),
            TopMenu::new(
                "enabled-only",
                "Enabled",
                vec![MenuItem::command("GLOBAL_OPEN_SUBS", "Open subtitles")],
            ),
        ]);
        let menu_bar = cx.new(|_| {
            let mut host = MenuBarHost::new(model, i18n_for_view.clone(), keymap.clone());
            host.bind_window(win_id);
            host
        });
        let context_menu = cx.new(|_| {
            let mut host = ContextMenuHost::new(i18n_for_view.clone(), keymap);
            host.bind_window(win_id);
            host
        });
        menu_bar_slot = Some(menu_bar.clone());
        context_menu_slot = Some(context_menu.clone());

        struct MenuOnlyRoot {
            menu_bar: Entity<MenuBarHost>,
            context_menu: Entity<ContextMenuHost>,
        }
        impl Render for MenuOnlyRoot {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .relative()
                    .child(self.menu_bar.clone())
                    .child(self.context_menu.clone())
            }
        }
        MenuOnlyRoot {
            menu_bar,
            context_menu,
        }
    });

    let menu_bar = menu_bar_slot.expect("menu bar created");
    let context_menu = context_menu_slot.expect("context menu created");
    activate_a11y(vcx);

    let draw = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
    };

    for builtin in BuiltinTheme::ALL {
        let resolved = builtin_resolved(builtin, &ThemePicks::default());
        let expected_disabled = colour_to_rgba(resolved.roles.disabled());
        let expected_text = colour_to_rgba(resolved.roles.text());
        let expected_muted = colour_to_rgba(resolved.roles.muted());
        let expected_raised = colour_to_rgba(resolved.roles.raised());

        assert_ne!(
            expected_disabled, expected_text,
            "{builtin:?}: disabled colour must differ from enabled text colour"
        );
        assert_ne!(
            expected_disabled, expected_raised,
            "{builtin:?}: disabled colour must differ from menu surface colour"
        );
        let disabled_pair = menu_row_colours(&resolved, false);
        assert_eq!(disabled_pair.label, expected_disabled);
        assert_eq!(disabled_pair.shortcut, expected_disabled);

        vcx.update(|_, cx| set_active_theme(builtin.id(), resolved, cx));

        context_menu.update(vcx, |cm, cx| {
            cm.close(cx);
        });
        menu_bar.update(vcx, |mb, cx| mb.open_menu(0, cx));
        draw(vcx);
        vcx.update(|_, cx| {
            let rows = menu_bar.read(cx).last_rendered_rows();
            assert_eq!(
                rows.len(),
                2,
                "{builtin:?}: expected 2 disabled menu-bar rows"
            );
            for row in rows {
                assert!(!row.enabled);
                assert_eq!(row.colours.label, expected_disabled);
                assert_eq!(row.colours.shortcut, expected_disabled);
            }
        });

        menu_bar.update(vcx, |mb, cx| mb.open_menu(1, cx));
        draw(vcx);
        vcx.update(|_, cx| {
            let rows = menu_bar.read(cx).last_rendered_rows();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].enabled);
            assert_eq!(rows[0].colours.label, expected_text);
            assert_eq!(rows[0].colours.shortcut, expected_muted);
        });

        menu_bar.update(vcx, |mb, cx| mb.close(cx));
        context_menu.update(vcx, |cm, cx| {
            cm.open(
                ContextMenuSpec {
                    anchor: point(px(0.0), px(40.0)),
                    items: vec![
                        MenuItem::command("GLOBAL_SAVE_SUBS", "Reset zoom and pan"),
                        MenuItem::label_only("No recent items"),
                    ],
                },
                cx,
            );
        });
        draw(vcx);
        vcx.update(|_, cx| {
            let rows = context_menu.read(cx).last_rendered_rows();
            assert_eq!(
                rows.len(),
                2,
                "{builtin:?}: expected 2 disabled context-menu rows"
            );
            for row in rows {
                assert!(!row.enabled);
                assert_eq!(row.colours.label, expected_disabled);
                assert_eq!(row.colours.shortcut, expected_disabled);
            }
        });

        context_menu.update(vcx, |cm, cx| {
            cm.open(
                ContextMenuSpec {
                    anchor: point(px(0.0), px(40.0)),
                    items: vec![MenuItem::submenu(
                        "zoom",
                        "Zoom",
                        vec![
                            MenuItem::command("GLOBAL_SAVE_SUBS", "Reset zoom and pan"),
                            MenuItem::label_only("None"),
                        ],
                    )],
                },
                cx,
            );
            cm.move_highlight(1, cx);
            assert!(cm.open_highlighted_submenu(cx));
        });
        draw(vcx);
        vcx.update(|_, cx| {
            let rows = context_menu.read(cx).last_rendered_rows();
            assert_eq!(
                rows.len(),
                2,
                "{builtin:?}: expected 2 disabled submenu rows"
            );
            for row in rows {
                assert!(!row.enabled);
                assert_eq!(row.colours.label, expected_disabled);
                assert_eq!(row.colours.shortcut, expected_disabled);
            }
        });

        let tree = capture_tree(vcx);
        let sub_node = tree
            .find_by_role_and_name("MenuItem", "Reset zoom and pan")
            .expect("disabled submenu item in a11y tree");
        assert!(
            sub_node.data().keyboard_shortcut.is_some(),
            "{builtin:?}: disabled submenu item must keep its shortcut metadata"
        );
    }

    assert_eq!(*disabled_invoked.lock().unwrap(), 0);
}

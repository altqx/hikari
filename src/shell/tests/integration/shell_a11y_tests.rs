#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px,
};
use hikari_a11y::{capture_tree_from_window, core::A11yTreeSnapshot};
use hikari_i18n::I18n;
use hikari_shell::controls::{ComboBox, Slider, SpinBox};
use hikari_shell::{
    CommandAvailability, CommandRegistry, ContextMenuHost, ContextMenuSpec, DialogButton,
    DialogButtonRole, DialogHost, DialogSpec, I18nEntity, Keymap, MenuBarHost, MenuBarModel,
    MenuItem, SheetHost, SheetSide, SheetSpec, StatusAlignment, StatusBarHost, ToastHost,
    ToastLevel, TopMenu, colour_to_rgba, ensure_theme_initialized, menu_row_colours,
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
            DialogSpec::new("confirm-delete", "Delete style")
                .message("Delete Default?")
                .buttons(vec![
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
                ]),
            cx,
        );
    });

    let tree = capture_tree(vcx);
    assert!(tree.has_node("MenuBar", "Application menu"));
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
    assert!(!tree.has_node("AlertDialog", "Delete style"));

    let dialog_window = dialogs
        .read_with(vcx, |host, _| host.dialog_windows())
        .first()
        .copied()
        .expect("the dialog opens in its own window");
    let mut dialog_cx = VisualTestContext::from_window(dialog_window, vcx);
    activate_a11y(&mut dialog_cx);
    let tree = capture_tree(&mut dialog_cx);
    assert!(tree.has_node("AlertDialog", "Delete style"));
    assert!(tree.has_node("Button", "Cancel"));
    assert!(tree.has_node("Button", "Delete"));
}

fn reported_focus(vcx: &mut VisualTestContext) -> Option<String> {
    let _ = vcx.refresh();
    vcx.run_until_parked();
    let json = vcx.update(|window, _| window.debug_a11y_tree_json())?;
    let tree: serde_json::Value = serde_json::from_str(&json).ok()?;
    let id = tree["active_descendant_focus"].as_str()?;
    Some(tree["nodes"][id]["aria"]["label"].as_str()?.to_owned())
}

#[gpui::test]
fn screen_readers_follow_the_keyboard_through_menus(cx: &mut TestAppContext) {
    let (root, _i18n, vcx) = build_root(cx);
    activate_a11y(vcx);
    let (menu_bar, context_menu) =
        root.read_with(vcx, |r, _| (r.menu_bar.clone(), r.context_menu.clone()));
    context_menu.update(vcx, |menu, cx| {
        menu.open(
            ContextMenuSpec::new(
                point(px(20.0), px(20.0)),
                vec![
                    MenuItem::command("file.open", "Open…"),
                    MenuItem::submenu(
                        "move",
                        "Move to",
                        vec![MenuItem::command("file.save", "Save")],
                    ),
                ],
            ),
            cx,
        );
    });
    let mut heard = vec![reported_focus(vcx).unwrap_or_default()];
    for keys in ["down", "down", "right", "left", "escape"] {
        vcx.simulate_keystrokes(keys);
        heard.push(reported_focus(vcx).unwrap_or_default());
    }
    assert_eq!(
        heard,
        ["Context menu", "Open…", "Move to", "Save", "Move to", ""]
    );

    menu_bar.update(vcx, |bar, cx| bar.toggle_keyboard_focus(cx));
    assert_eq!(reported_focus(vcx).as_deref(), Some("File"));
    vcx.simulate_keystrokes("down down");
    assert_eq!(reported_focus(vcx).as_deref(), Some("Open…"));
}

#[gpui::test]
fn disabled_menu_rows_keep_text_colours_in_every_builtin_theme(cx: &mut TestAppContext) {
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
        let row_pair = menu_row_colours(&resolved);
        assert_eq!(row_pair.label, expected_text);
        assert_eq!(row_pair.shortcut, expected_muted);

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
                assert_eq!(row.colours.label, expected_text);
                assert_eq!(row.colours.shortcut, expected_muted);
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
                ContextMenuSpec::new(
                    point(px(0.0), px(40.0)),
                    vec![
                        MenuItem::command("GLOBAL_SAVE_SUBS", "Reset zoom and pan"),
                        MenuItem::label_only("No recent items"),
                    ],
                ),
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
                assert_eq!(row.colours.label, expected_text);
                assert_eq!(row.colours.shortcut, expected_muted);
            }
        });

        context_menu.update(vcx, |cm, cx| {
            cm.open(
                ContextMenuSpec::new(
                    point(px(0.0), px(40.0)),
                    vec![MenuItem::submenu(
                        "zoom",
                        "Zoom",
                        vec![
                            MenuItem::command("GLOBAL_SAVE_SUBS", "Reset zoom and pan"),
                            MenuItem::label_only("None"),
                        ],
                    )],
                ),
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
                assert_eq!(row.colours.label, expected_text);
                assert_eq!(row.colours.shortcut, expected_muted);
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

struct ValueControls {
    spin: Entity<SpinBox>,
}

impl Render for ValueControls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.spin.clone())
            .child(
                ComboBox::new("combo", vec!["One".into(), "Two".into()], Some(0))
                    .aria_label("Kind"),
            )
            .child(
                Slider::new("slider", 3.0, 0.0, 10.0)
                    .aria_label("Level")
                    .step(1.0)
                    .on_change(|_, _, _| {}),
            )
    }
}

#[gpui::test]
fn screen_readers_can_change_spin_boxes_combo_boxes_and_sliders(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        gpui_component::init(cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| ValueControls {
        spin: cx.new(|cx| {
            let mut spin = SpinBox::new(250, 0, 1000, window, cx);
            spin.set_decimals(2, window, cx);
            spin.set_aria_label("Length", cx);
            spin
        }),
    });
    activate_a11y(cx);
    let tree = capture_tree(cx);

    let spin = tree
        .find_by_role_and_name("SpinButton", "Length")
        .expect("spin box");
    assert_eq!(
        (
            spin.data().numeric_value,
            spin.data().max_numeric_value,
            spin.data().numeric_value_step,
        ),
        (Some(2.5), Some(10.0), Some(0.01))
    );
    for (role, name, actions) in [
        (
            "SpinButton",
            "Length",
            ["Increment", "Decrement", "SetValue"],
        ),
        ("Slider", "Level", ["Increment", "Decrement", "SetValue"]),
        ("ComboBox", "Kind", ["Expand", "Collapse", "Click"]),
    ] {
        let node = tree.find_by_role_and_name(role, name).expect(role);
        for action in actions {
            assert!(node.supports_action(action), "{role}: {action}");
        }
    }
}

#[gpui::test]
fn the_answer_to_a_dialog_can_open_the_next_one(cx: &mut TestAppContext) {
    cx.update(ensure_theme_initialized);
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let dialogs = cx.new(|_| DialogHost::new(i18n));
    let host = dialogs.clone();
    let first = DialogSpec::new("first", "First").on_close(move |answer, cx| {
        assert_eq!(answer, Some("next"));
        let second = DialogSpec::new("second", "Second");
        host.update(cx, |host, cx| host.open(second, cx));
    });
    dialogs.update(cx, |host, cx| host.open(first, cx));
    dialogs.update(cx, |host, cx| assert!(host.choose(Some("next"), cx)));
    dialogs.read_with(cx, |host, _| assert_eq!(host.depth(), 1));
}

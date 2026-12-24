use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyBinding, KeyDownEvent, Keystroke, Modifiers, MouseButton, ParentElement,
    Render, Styled, Subscription, TestAppContext, VisualTestContext, Window, actions, div, point,
    px, size,
};
use gpui_component::input::InputState;
use hikari_dock::{
    DockWorkspace, FloatingWindowConfig, PanelCatalog, SideBarFrameState, WorkspaceEnvelope,
};
use hikari_hotkeys::HotkeyAnswer;
use hikari_i18n::{I18n, Pseudo};
use hikari_settings::Tier;
use hikari_shell::controls::{TextField, TierTransfer, tier_transfer_menu};
use hikari_shell::{
    AppDialog, CommandRegistry, ContextMenuHost, ContextMenuSpec, DialogContent, DialogHost,
    DialogWindowSpec, GRID_KEY_CONTEXT, HotkeyCaptureHandle, HotkeyCaptureMode,
    HotkeyCaptureRequest, HotkeyWindow, I18nEntity, Keymap, KeymapHandle, LiteralMenuItem,
    MenuBarHost, MenuBarModel, MenuItem, MessageBoxSpec, MessageBoxView, RECORDS_KEYS_CONTEXT,
    TEXT_INPUT_KEY_CONTEXT, ToastHost, ToastLevel, TopMenu, dialog_window_handle,
    ensure_theme_initialized, escape_is_free, focus_stays, hotkey_id_of, install_shell_globals,
    keep_shell_keys_reachable, open_dialog_window, register_submenu_closed,
    register_submenu_provider, route_shell_keys, show_dialog_window, update_context_menu,
};

actions!(menu_keys_tests, [PanelDown]);

struct Note;

impl Render for Note {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().h(px(20.0))
    }
}

struct Root {
    bar: Entity<MenuBarHost>,
    menu: Entity<ContextMenuHost>,
    focus: FocusHandle,
    panel_keys: Arc<AtomicUsize>,
    recording: bool,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let panel_keys = self.panel_keys.clone();
        let panel_actions = self.panel_keys.clone();
        let mut context = GRID_KEY_CONTEXT.to_owned();
        if self.recording {
            context = format!("{context} {RECORDS_KEYS_CONTEXT}");
        }
        route_shell_keys(div())
            .size_full()
            .child(self.bar.clone())
            .child(
                div()
                    .size_full()
                    .key_context(context.as_str())
                    .track_focus(&self.focus)
                    .on_key_down(move |_, _, _| {
                        panel_keys.fetch_add(1, Ordering::SeqCst);
                    })
                    .on_action(move |_: &PanelDown, _, _| {
                        panel_actions.fetch_add(1, Ordering::SeqCst);
                    }),
            )
            .child(self.menu.clone())
    }
}

#[gpui::test]
fn shortcuts_fire_once_and_open_menus_take_the_keyboard(cx: &mut TestAppContext) {
    let saves = Arc::new(AtomicUsize::new(0));
    let saves_cb = saves.clone();
    let tags_hidden = Arc::new(AtomicBool::new(false));
    let (hide_cb, hide_probe) = (tags_hidden.clone(), tags_hidden.clone());
    cx.update(|cx| {
        install_shell_globals(cx);
        let mut reg = CommandRegistry::with_builtin_actions();
        reg.register_handler("GLOBAL_SAVE_SUBS", move |_, _, _| {
            saves_cb.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::Value::Null)
        });
        reg.register_handler("GLOBAL_EDITOR_HIDE_TAGS", move |_, _, _| {
            hide_cb.fetch_xor(true, Ordering::SeqCst);
            Ok(serde_json::Value::Null)
        });
        reg.set_checked("GLOBAL_EDITOR_HIDE_TAGS", move |_| {
            hide_probe.load(Ordering::SeqCst)
        });
        cx.set_global(reg);
        cx.bind_keys([KeyBinding::new("down", PanelDown, Some(GRID_KEY_CONTEXT))]);
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let panel_keys = Arc::new(AtomicUsize::new(0));
    let mut handles = None;
    let (root, vcx) = cx.add_window_view(|window, cx| {
        let model = MenuBarModel::new(vec![
            TopMenu::new(
                "file",
                "&File",
                vec![MenuItem::command("GLOBAL_SAVE_SUBS", "&Save")],
            ),
            TopMenu::new(
                "edit",
                "&Edit",
                vec![MenuItem::command("GLOBAL_SAVE_SUBS", "Save &again")],
            ),
        ]);
        let bar = cx.new(|_| MenuBarHost::new(model, i18n.clone(), Keymap::with_defaults()));
        let menu = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        let focus = cx.focus_handle();
        cx.defer_in(window, |root: &mut Root, window, cx| {
            if window.focused(cx).is_none() {
                window.focus(&root.focus, cx);
            }
        });
        handles = Some((bar.clone(), menu.clone(), focus.clone()));
        Root {
            bar,
            menu,
            focus,
            panel_keys: panel_keys.clone(),
            recording: false,
        }
    });
    let (bar, menu, panel_focus) = handles.expect("hosts built");
    vcx.run_until_parked();

    vcx.simulate_keystrokes("ctrl-s");
    assert_eq!(saves.load(Ordering::SeqCst), 1, "Ctrl+S dispatches once");
    assert_eq!(
        panel_keys.load(Ordering::SeqCst),
        1,
        "the panel saw it first"
    );

    let dock = vcx.update(|window, cx| {
        cx.new(|cx| {
            DockWorkspace::new(
                "menu-keys-dock",
                PanelCatalog::new(),
                |area, _, cx| WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx)),
                SideBarFrameState::with_defaults(&[], &[], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        })
    });
    let record = |on: bool, vcx: &mut VisualTestContext| {
        root.update(vcx, |root, cx| {
            root.recording = on;
            cx.notify();
        });
        vcx.run_until_parked();
    };
    record(true, vcx);
    vcx.simulate_keystrokes("ctrl-s f10 alt-f f6 shift-f6");
    assert_eq!(saves.load(Ordering::SeqCst), 1);
    assert_eq!(
        panel_keys.load(Ordering::SeqCst),
        6,
        "a view that records keys gets every one of them"
    );
    assert!(
        !bar.read_with(vcx, |b, _| b.is_open() || b.is_keyboard_active()),
        "shortcuts and the menu bar stand aside while a view records keys"
    );
    record(false, vcx);
    vcx.simulate_keystrokes("f6");
    assert_eq!(
        panel_keys.load(Ordering::SeqCst),
        6,
        "F6 is the dock's again"
    );
    drop(dock);
    panel_keys.store(1, Ordering::SeqCst);

    vcx.update(|window, cx| {
        hikari_shell::show_context_menu(
            window,
            cx,
            ContextMenuSpec::new(
                point(px(10.0), px(40.0)),
                vec![MenuItem::command("GLOBAL_SAVE_SUBS", "Save")],
            ),
        );
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-s");
    assert_eq!(
        saves.load(Ordering::SeqCst),
        1,
        "an open menu swallows shortcuts"
    );
    assert_eq!(panel_keys.load(Ordering::SeqCst), 1);
    vcx.simulate_keystrokes("down enter");
    assert_eq!(
        saves.load(Ordering::SeqCst),
        2,
        "Enter runs the highlighted row"
    );
    assert_eq!(
        panel_keys.load(Ordering::SeqCst),
        1,
        "the panel's Down binding never saw the menu's keys"
    );
    assert!(!menu.read_with(vcx, |m, _| m.is_open()));

    vcx.update(|window, cx| {
        hikari_shell::show_context_menu(
            window,
            cx,
            ContextMenuSpec::new(
                point(px(10.0), px(40.0)),
                vec![
                    MenuItem::command("GLOBAL_EDITOR_HIDE_TAGS", "Hide tags"),
                    MenuItem::command("GLOBAL_SAVE_SUBS", "Save"),
                ],
            ),
        );
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down enter");
    assert!(tags_hidden.load(Ordering::SeqCst));
    assert!(
        menu.read_with(vcx, |m, _| m.is_open()),
        "a checkable row keeps its menu open, as qt-final's"
    );
    let note = vcx.update(|_, cx| cx.new(|_| Note));
    let replaced = vcx.update(|window, cx| {
        update_context_menu(
            window,
            cx,
            vec![
                MenuItem::view(note.clone()),
                MenuItem::command("GLOBAL_EDITOR_HIDE_TAGS", "Hide tags"),
                MenuItem::view(note.clone()),
                MenuItem::command("GLOBAL_SAVE_SUBS", "Save"),
            ],
        )
    });
    vcx.run_until_parked();
    assert!(replaced && menu.read_with(vcx, |m, _| m.is_open()));
    vcx.simulate_keystrokes("down enter");
    assert_eq!(
        saves.load(Ordering::SeqCst),
        3,
        "Down passes over view rows"
    );
    assert!(!menu.read_with(vcx, |m, _| m.is_open()));

    vcx.simulate_click(point(px(15.0), px(12.0)), Modifiers::default());
    assert_eq!(bar.read_with(vcx, |b, _| b.open_menu_index()), Some(0));
    vcx.simulate_keystrokes("escape");
    assert!(!bar.read_with(vcx, |b, _| b.is_open()));
    assert!(
        vcx.update(|window, _| panel_focus.is_focused(window)),
        "a menu opened by mouse leaves the keyboard focus in the panel"
    );

    vcx.simulate_keystrokes("alt-f");
    assert_eq!(bar.read_with(vcx, |b, _| b.open_menu_index()), Some(0));
    vcx.simulate_keystrokes("escape");
    assert!(!bar.read_with(vcx, |b, _| b.is_open()));
    assert!(
        !bar.read_with(vcx, |b, _| b.is_keyboard_active()),
        "Escape gives the keys back to the panel"
    );
    vcx.simulate_keystrokes("alt-f down up");
    assert!(
        !bar.read_with(vcx, |b, _| b.is_open() || b.is_keyboard_active()),
        "Up past the first row leaves the menu"
    );
    vcx.simulate_keystrokes("alt-f s");
    assert_eq!(
        saves.load(Ordering::SeqCst),
        4,
        "a row mnemonic activates it"
    );
    assert!(!bar.read_with(vcx, |b, _| b.is_open() || b.is_keyboard_active()));

    let release_alt_after = |vcx: &mut VisualTestContext, clicked: bool| {
        vcx.simulate_modifiers_change(Modifiers::alt());
        if clicked {
            vcx.simulate_click(point(px(300.0), px(300.0)), Modifiers::alt());
        }
        vcx.simulate_modifiers_change(Modifiers::default());
        bar.read_with(vcx, |b, _| b.is_keyboard_active())
    };
    assert!(
        !release_alt_after(vcx, true),
        "Alt held for a click or drag is not an Alt tap"
    );
    assert!(release_alt_after(vcx, false));
    vcx.simulate_keystrokes("escape");

    bar.update(vcx, |b, cx| b.set_trailing_stops(2, cx));
    vcx.simulate_keystrokes("f10 left");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.keyboard_trailing_stop()),
        Some(1),
        "Left from the first title wraps onto the last title-row stop"
    );
    vcx.simulate_keystrokes("home right right");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.keyboard_trailing_stop()),
        Some(0)
    );
    vcx.simulate_keystrokes("enter");
    assert!(!bar.read_with(vcx, |b, _| b.is_open() || b.is_keyboard_active()));

    bar.update(vcx, |b, cx| b.set_room(Some(px(0.0)), cx));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("f10 right");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.keyboard_trailing_stop()),
        Some(0),
        "More is the only stop before the title-row stops when every menu folds"
    );
    vcx.simulate_keystrokes("left down");
    assert!(bar.read_with(vcx, |b, _| b.is_more_open()));
    vcx.simulate_keystrokes("right down enter");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.open_menu_index()),
        Some(0),
        "Enter in More opens the folded menu"
    );
    vcx.simulate_keystrokes("right up");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.open_menu_index()),
        Some(0),
        "a menu opened at More stays open on Right and Up, as qt-final's"
    );
    vcx.simulate_keystrokes("escape alt-e");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.open_menu_index()),
        Some(1),
        "Alt+letter opens a folded menu"
    );
    vcx.simulate_keystrokes("escape");
    bar.update(vcx, |b, cx| {
        b.set_room(None, cx);
        b.set_trailing_stops(0, cx);
    });
    vcx.run_until_parked();

    i18n.update(vcx, |i18n, cx| i18n.set_pseudo(Pseudo::RightToLeft, cx));
    vcx.simulate_keystrokes("f10 down left");
    assert_eq!(
        bar.read_with(vcx, |b, _| b.open_menu_index()),
        Some(1),
        "in a right-to-left locale Left moves to the next menu"
    );
    vcx.simulate_keystrokes("right");
    assert_eq!(bar.read_with(vcx, |b, _| b.open_menu_index()), Some(0));
}

#[gpui::test]
fn a_press_elsewhere_or_leaving_the_window_gives_the_keys_back(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let panel_keys = Arc::new(AtomicUsize::new(0));
    let (root, vcx) = cx.add_window_view(|_, cx| {
        let file = TopMenu::new(
            "file",
            "&File",
            vec![MenuItem::command("GLOBAL_SAVE_SUBS", "&Save")],
        );
        let model = MenuBarModel::new(vec![file]);
        Root {
            bar: cx.new(|_| MenuBarHost::new(model, i18n.clone(), Keymap::with_defaults())),
            menu: cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults())),
            focus: cx.focus_handle(),
            panel_keys: panel_keys.clone(),
            recording: false,
        }
    });
    let (bar, panel) = root.read_with(vcx, |root, _| (root.bar.clone(), root.focus.clone()));
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();

    vcx.simulate_keystrokes("f10");
    assert!(bar.read_with(vcx, |bar, _| bar.is_keyboard_active()));
    vcx.simulate_click(point(px(300.0), px(300.0)), Modifiers::default());
    assert!(
        vcx.update(|window, _| panel.is_focused(window)),
        "the press still reaches the panel"
    );
    vcx.simulate_keystrokes("end space enter");
    assert_eq!(panel_keys.load(Ordering::SeqCst), 3);
    assert!(!bar.read_with(vcx, |bar, _| bar.is_open()));

    vcx.simulate_keystrokes("f10");
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("end");
    assert_eq!(panel_keys.load(Ordering::SeqCst), 4);
}

#[gpui::test]
fn dynamic_submenus_rebuild_on_open_and_empty_or_disabled_ones_are_skipped(
    cx: &mut TestAppContext,
) {
    let builds = Arc::new(AtomicUsize::new(0));
    let builds_cb = builds.clone();
    let closes = Arc::new(AtomicUsize::new(0));
    let closes_cb = closes.clone();
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
        register_submenu_provider(cx, "chapters", |_| Vec::new());
        register_submenu_closed(cx, "recent", move || {
            closes_cb.fetch_add(1, Ordering::SeqCst);
        });
        register_submenu_provider(cx, "recent", move |_| {
            let n = builds_cb.fetch_add(1, Ordering::SeqCst) + 1;
            vec![
                LiteralMenuItem::new("OPEN_RECENT", format!("file {n}"))
                    .args(serde_json::json!({ "n": n }))
                    .enabled(true)
                    .radio(true)
                    .detail("0:00:01.00")
                    .into(),
            ]
        });
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let panel_keys = Arc::new(AtomicUsize::new(0));
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let model = MenuBarModel::new(Vec::new());
        let bar = cx.new(|_| MenuBarHost::new(model, i18n.clone(), Keymap::with_defaults()));
        let menu = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Root {
            bar,
            menu,
            focus,
            panel_keys,
            recording: false,
        }
    });
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    for expected in 1..=2_u64 {
        let opened_cb = opened.clone();
        vcx.update(|window, cx| {
            let items = vec![
                MenuItem::submenu("chapters", "video-chapters", Vec::new()),
                MenuItem::submenu(
                    "off",
                    "video-chapters",
                    vec![MenuItem::command("OPEN_RECENT", "main-window-none")],
                )
                .submenu_enabled(false),
                MenuItem::submenu(
                    "recent",
                    "main-window-recently-opened-subtitles",
                    vec![MenuItem::label_only("main-window-none")],
                ),
            ];
            let spec = ContextMenuSpec::new(point(px(10.0), px(40.0)), items).on_activate(
                move |id, args, _, _| {
                    opened_cb
                        .lock()
                        .unwrap()
                        .push((id.to_owned(), args["n"].as_u64()));
                    true
                },
            );
            hikari_shell::show_context_menu(window, cx, spec);
        });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("down right");
        vcx.run_until_parked();
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        assert_eq!(builds.load(Ordering::SeqCst) as u64, expected);
        assert_eq!(closes.load(Ordering::SeqCst) as u64, expected - 1);
        vcx.simulate_keystrokes("enter");
        assert_eq!(closes.load(Ordering::SeqCst) as u64, expected);
        assert_eq!(
            opened.lock().unwrap().last(),
            Some(&("OPEN_RECENT".to_owned(), Some(expected)))
        );
    }
}

#[gpui::test]
fn keys_scroll_the_highlight_into_view_in_a_menu_taller_than_the_window(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let model = MenuBarModel::new(Vec::new());
        let bar = cx.new(|_| MenuBarHost::new(model, i18n.clone(), Keymap::with_defaults()));
        let menu = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Root {
            bar,
            menu,
            focus,
            panel_keys: Arc::default(),
            recording: false,
        }
    });
    vcx.simulate_resize(size(px(600.0), px(400.0)));

    let row = |n: usize| -> MenuItem {
        LiteralMenuItem::new(format!("ROW_{n}"), format!("Row {n}"))
            .enabled(true)
            .into()
    };
    let clicked = Arc::new(std::sync::Mutex::new(None));
    let open = |vcx: &mut VisualTestContext| {
        let clicked_cb = clicked.clone();
        let items = (0..=40).map(row).collect();
        vcx.update(|window, cx| {
            let spec = ContextMenuSpec::new(point(px(10.0), px(0.0)), items).on_activate(
                move |id, _, _, _| {
                    *clicked_cb.lock().unwrap() = Some(id.to_owned());
                    true
                },
            );
            hikari_shell::show_context_menu(window, cx, spec);
        });
        vcx.run_until_parked();
    };
    let row_at = |vcx: &mut VisualTestContext, keys: &str, y: f32| {
        open(vcx);
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.simulate_click(point(px(40.0), px(y)), Modifiers::default());
        vcx.run_until_parked();
        clicked.lock().unwrap().take()
    };

    let in_the_corner = clicked.clone();
    vcx.update(|window, cx| {
        let spec = ContextMenuSpec::new(point(px(580.0), px(380.0)), (0..=2).map(row).collect())
            .on_activate(move |id, _, _, _| {
                *in_the_corner.lock().unwrap() = Some(id.to_owned());
                true
            });
        hikari_shell::show_context_menu(window, cx, spec);
    });
    vcx.run_until_parked();
    vcx.simulate_click(point(px(590.0), px(390.0)), Modifiers::default());
    assert_eq!(
        clicked.lock().unwrap().take().as_deref(),
        Some("ROW_2"),
        "a menu that doesn't fit slides back into the window instead of flipping"
    );

    let (top, bottom) = (6.0, 394.0);
    assert_eq!(row_at(vcx, "down", top).as_deref(), Some("ROW_0"));
    let to_the_end = vec!["down"; 41].join(" ");
    assert_eq!(row_at(vcx, &to_the_end, bottom).as_deref(), Some("ROW_40"));
    for key in ["home", "end", "pageup", "pagedown"] {
        let keys = format!("down down {key} enter");
        assert_eq!(
            row_at(vcx, &keys, bottom).as_deref(),
            Some("ROW_1"),
            "{key} leaves the highlight where it is, as in qt-final"
        );
    }
    assert_eq!(row_at(vcx, "up", top).as_deref(), Some("ROW_0"));
    let to_the_end_and_back = format!("{to_the_end} {}", vec!["up"; 40].join(" "));
    assert_eq!(
        row_at(vcx, &to_the_end_and_back, top).as_deref(),
        Some("ROW_0")
    );
    assert_eq!(row_at(vcx, "down up", top).as_deref(), Some("ROW_0"));
    let thirty_downs = vec!["down"; 30].join(" ");
    assert_eq!(
        row_at(vcx, &thirty_downs, bottom).as_deref(),
        Some("ROW_29"),
        "Down scrolls only as far as the highlighted row"
    );

    let on_first_row = point(px(40.0), px(top));
    vcx.simulate_mouse_down(on_first_row, MouseButton::Left, Modifiers::default());
    open(vcx);
    vcx.simulate_mouse_up(on_first_row, MouseButton::Left, Modifiers::default());
    vcx.run_until_parked();
    assert_eq!(
        clicked.lock().unwrap().take(),
        None,
        "releasing the press that opened the menu runs nothing"
    );
    vcx.simulate_click(on_first_row, Modifiers::default());
    assert_eq!(clicked.lock().unwrap().take().as_deref(), Some("ROW_0"));

    i18n.update(vcx, |i18n, cx| i18n.set_pseudo(Pseudo::RightToLeft, cx));
    let button = Bounds::new(point(px(200.0), px(80.0)), size(px(30.0), px(20.0)));
    let at_button = || ContextMenuSpec::new(button.bottom_left(), vec![row(0)]);
    for (spec, x) in [
        (at_button(), 240.0),
        (at_button().below(button), 240.0),
        (at_button().below_right(button), 190.0),
    ] {
        let clicked_cb = clicked.clone();
        let spec = spec.on_activate(move |id, _, _, _| {
            *clicked_cb.lock().unwrap() = Some(id.to_owned());
            true
        });
        vcx.update(|window, cx| hikari_shell::show_context_menu(window, cx, spec));
        vcx.run_until_parked();
        vcx.simulate_click(point(px(x), px(110.0)), Modifiers::default());
        assert_eq!(
            clicked.lock().unwrap().take().as_deref(),
            Some("ROW_0"),
            "right-to-left menu covers x {x}"
        );
        vcx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn keys_continue_in_a_submenu_opened_by_a_click(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let model = MenuBarModel::new(Vec::new());
        let bar = cx.new(|_| MenuBarHost::new(model, i18n.clone(), Keymap::with_defaults()));
        let menu = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Root {
            bar,
            menu,
            focus,
            panel_keys: Arc::default(),
            recording: false,
        }
    });
    let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ran_cb = ran.clone();
    vcx.update(|window, cx| {
        let row = |id: &'static str, enabled| LiteralMenuItem::new(id, id).enabled(enabled).into();
        let items = vec![MenuItem::submenu(
            "join",
            "video-chapters",
            vec![row("OFF", false), row("FIRST", true), row("SECOND", true)],
        )];
        let spec = ContextMenuSpec::new(point(px(10.0), px(10.0)), items).on_activate(
            move |id, _, _, _| {
                ran_cb.lock().unwrap().push(id.to_owned());
                true
            },
        );
        hikari_shell::show_context_menu(window, cx, spec);
    });
    vcx.run_until_parked();

    let submenu_row = point(px(40.0), px(22.0));
    vcx.simulate_mouse_move(submenu_row, None, Modifiers::default());
    vcx.run_until_parked();
    vcx.simulate_click(submenu_row, Modifiers::default());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("right enter");
    assert_eq!(*ran.lock().unwrap(), ["FIRST"]);
}

impl DialogContent for Note {}

struct DialogOpener(Entity<DialogHost>);

impl Render for DialogOpener {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

#[gpui::test]
fn a_menu_in_a_dialog_window_runs_its_choice_and_escape_closes_only_the_menu(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let hosted = i18n.clone();
    let (_, vcx) = cx.add_window_view(|_, cx| DialogOpener(cx.new(|_| DialogHost::new(hosted))));
    let dialog = vcx
        .update(|window, cx| {
            let view = cx.new(|_| Note);
            open_dialog_window(
                window,
                cx,
                view,
                DialogWindowSpec::new("catalogues", "Fonts"),
            )
        })
        .expect("the window has a dialog host");
    vcx.run_until_parked();
    let window = vcx
        .update(|_, cx| dialog.window(cx))
        .expect("the dialog opened");
    let mut in_dialog = VisualTestContext::from_window(window, vcx);

    let chosen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let open_menu = |vcx: &mut VisualTestContext, movable: bool| {
        let (i18n, chosen) = (i18n.clone(), chosen.clone());
        let shown = vcx.update(|window, cx| {
            let at = point(px(10.0), px(10.0));
            let menu =
                tier_transfer_menu(Tier::Mine, movable, at, &i18n, cx, move |choice, _, _| {
                    chosen.lock().unwrap().push(choice)
                });
            hikari_shell::show_context_menu(window, cx, menu)
        });
        assert!(shown);
        vcx.run_until_parked();
    };

    open_menu(&mut in_dialog, true);
    in_dialog.simulate_keystrokes("down down enter");
    assert_eq!(*chosen.lock().unwrap(), [TierTransfer::Move]);

    open_menu(&mut in_dialog, false);
    in_dialog.simulate_keystrokes("down enter");
    assert_eq!(
        *chosen.lock().unwrap(),
        [TierTransfer::Move, TierTransfer::Copy]
    );

    open_menu(&mut in_dialog, true);
    in_dialog.simulate_keystrokes("escape");
    in_dialog.run_until_parked();
    assert!(in_dialog.update(|_, cx| dialog.is_open(cx)));
    in_dialog.simulate_keystrokes("escape");
    in_dialog.run_until_parked();
    assert_eq!(chosen.lock().unwrap().len(), 2);
    assert!(!vcx.update(|_, cx| dialog.is_open(cx)));
}

struct FocusedNote(FocusHandle);

impl Render for FocusedNote {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.0)
    }
}

impl Focusable for FocusedNote {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl DialogContent for FocusedNote {}
impl AppDialog for FocusedNote {}

#[gpui::test]
fn a_dialog_asked_for_twice_at_once_opens_once_and_closes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let (_, vcx) = cx.add_window_view(|_, cx| DialogOpener(cx.new(|_| DialogHost::new(i18n))));
    vcx.update(|_, cx| {
        for _ in 0..2 {
            show_dialog_window(
                DialogWindowSpec::new("settings", "Settings"),
                |_, cx| cx.new(|cx| FocusedNote(cx.focus_handle())),
                cx,
            );
        }
    });
    vcx.run_until_parked();
    assert_eq!(vcx.windows().len(), 2);
    let window = vcx
        .update(|_, cx| dialog_window_handle("settings", cx)?.window(cx))
        .expect("the dialog opened");
    let mut in_dialog = VisualTestContext::from_window(window, vcx);
    in_dialog.simulate_keystrokes("escape");
    in_dialog.run_until_parked();
    assert_eq!(vcx.windows().len(), 1);
}

struct AskingForm(Entity<MessageBoxView>);

impl Render for AskingForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.0.clone())
    }
}

impl DialogContent for AskingForm {}

#[gpui::test]
fn a_question_asked_before_its_dialog_has_a_window_opens_over_the_dialog(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let hosted = i18n.clone();
    let (_, vcx) = cx.add_window_view(|_, cx| DialogOpener(cx.new(|_| DialogHost::new(hosted))));
    let question = vcx.new(|cx| MessageBoxView::new(i18n, cx));
    vcx.update(|window, cx| {
        let form = cx.new(|_| AskingForm(question.clone()));
        let spec = DialogWindowSpec::new("settingsImport", "Import settings");
        open_dialog_window(window, cx, form, spec).expect("the window has a dialog host");
        question.update(cx, |question, cx| {
            question.ask(MessageBoxSpec::default(), None, cx)
        });
    });
    vcx.run_until_parked();
    assert_eq!(vcx.windows().len(), 3);
    question.update(vcx, |question, cx| question.press_escape(cx));
    vcx.run_until_parked();
    assert_eq!(vcx.windows().len(), 2);
}

struct ClosingForm(Option<FocusHandle>);

impl Render for ClosingForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0.as_ref().map(|button| div().track_focus(button)))
    }
}

impl DialogContent for ClosingForm {}

#[gpui::test]
fn escape_closes_a_dialog_window_whose_focused_control_went_away(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let (_, vcx) = cx.add_window_view(|_, cx| DialogOpener(cx.new(|_| DialogHost::new(i18n))));
    let form = vcx.new(|cx| ClosingForm(Some(cx.focus_handle())));
    let dialog = vcx
        .update(|window, cx| {
            let spec = DialogWindowSpec::new("settings", "Settings");
            open_dialog_window(window, cx, form.clone(), spec)
        })
        .expect("the window has a dialog host");
    vcx.run_until_parked();
    let window = vcx
        .update(|_, cx| dialog.window(cx))
        .expect("the dialog opened");
    let mut in_dialog = VisualTestContext::from_window(window, vcx);

    let button = form.read_with(&in_dialog, |form, _| form.0.clone().unwrap());
    in_dialog.update(|window, cx| window.focus(&button, cx));
    in_dialog.run_until_parked();
    form.update(&mut in_dialog, |form, cx| {
        form.0 = None;
        cx.notify();
    });
    in_dialog.run_until_parked();
    in_dialog.simulate_keystrokes("escape");
    in_dialog.run_until_parked();
    assert!(!vcx.update(|_, cx| dialog.is_open(cx)));
}

struct ClosingPanel {
    panel: Option<FocusHandle>,
    fallback: FocusHandle,
    _focus_lost: Subscription,
}

impl Render for ClosingPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        route_shell_keys(div().size_full())
            .child(div().track_focus(&self.fallback))
            .children(self.panel.as_ref().map(|panel| div().track_focus(panel)))
    }
}

#[gpui::test]
fn shortcuts_run_without_a_focused_panel(cx: &mut TestAppContext) {
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_cb = runs.clone();
    cx.update(|cx| {
        let mut reg = CommandRegistry::with_builtin_actions();
        reg.register_handler("GLOBAL_SAVE_SUBS", move |_, _, _| {
            runs_cb.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::Value::Null)
        });
        cx.set_global(reg);
        install_shell_globals(cx);
    });
    let (root, vcx) = cx.add_window_view(|window, cx| {
        let (panel, fallback) = (cx.focus_handle(), cx.focus_handle());
        ClosingPanel {
            _focus_lost: keep_shell_keys_reachable(&fallback, window, cx),
            panel: Some(panel),
            fallback,
        }
    });
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-s");
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let panel = root.update(vcx, |root, _| root.panel.clone().unwrap());
    vcx.update(|window, cx| window.focus(&panel, cx));
    vcx.run_until_parked();
    let closed = root.update(vcx, |root, cx| {
        cx.notify();
        root.panel.take().unwrap()
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-s");
    assert_eq!(runs.load(Ordering::SeqCst), 2);

    vcx.update(|window, cx| window.focus(&closed, cx));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-s");
    assert_eq!(runs.load(Ordering::SeqCst), 3);

    vcx.deactivate_window();
    vcx.run_until_parked();
    assert!(vcx.update(|window, cx| window.focused(cx).is_none()));
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-s");
    assert_eq!(runs.load(Ordering::SeqCst), 4);
}

struct TextAndPanel {
    text: FocusHandle,
    panel: FocusHandle,
    menu: Entity<ContextMenuHost>,
}

impl Render for TextAndPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        route_shell_keys(div().size_full())
            .child(
                div()
                    .id("text")
                    .size(px(50.0))
                    .key_context(TEXT_INPUT_KEY_CONTEXT)
                    .track_focus(&self.text),
            )
            .child(div().track_focus(&self.panel))
            .child(self.menu.clone())
    }
}

#[gpui::test]
fn the_pointer_takes_the_focus_only_from_a_text_field_nobody_uses(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let menu = cx.new(|_| ContextMenuHost::new(i18n, Keymap::with_defaults()));
    let (root, vcx) = cx.add_window_view(|_, cx| TextAndPanel {
        text: cx.focus_handle(),
        panel: cx.focus_handle(),
        menu,
    });
    vcx.update(|window, _| window.activate_window());
    let (text, panel) = root.read_with(vcx, |root, _| (root.text.clone(), root.panel.clone()));
    let stays_after_focus = |place: &FocusHandle, vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| window.focus(place, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| focus_stays(window, cx))
    };
    let stays = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, cx| focus_stays(window, cx))
    };

    assert!(!stays_after_focus(&panel, vcx));
    vcx.simulate_keystrokes("s");
    assert!(!stays(vcx));

    assert!(!stays_after_focus(&text, vcx));
    vcx.simulate_keystrokes("a");
    assert!(stays(vcx), "typed in");
    assert!(!stays_after_focus(&panel, vcx));
    assert!(
        !stays_after_focus(&text, vcx),
        "typing before counts no more"
    );

    assert!(!stays_after_focus(&panel, vcx));
    vcx.simulate_click(point(px(10.0), px(10.0)), Modifiers::default());
    assert!(stays(vcx), "clicked");

    vcx.deactivate_window();
    assert!(stays(vcx), "window in the background");
    vcx.update(|window, _| window.activate_window());
    assert!(stays(vcx), "back in the window");
}

#[gpui::test]
fn the_escape_that_closes_a_menu_closes_nothing_else(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let menu = cx.new(|_| ContextMenuHost::new(i18n, Keymap::with_defaults()));
    let shown = menu.clone();
    let (_, vcx) = cx.add_window_view(|_, cx| TextAndPanel {
        text: cx.focus_handle(),
        panel: cx.focus_handle(),
        menu,
    });
    let free = Arc::new(AtomicUsize::new(0));
    let heard = free.clone();
    let _keys = vcx.update(|_, cx| {
        cx.intercept_keystrokes(move |event, window, cx| {
            if escape_is_free(&event.context_stack, window, cx) {
                heard.fetch_add(1, Ordering::SeqCst);
            }
        })
    });
    vcx.update(|window, cx| {
        window.activate_window();
        let items = vec![MenuItem::command("GLOBAL_SAVE_SUBS", "Save")];
        let spec = ContextMenuSpec::new(point(px(10.0), px(40.0)), items);
        hikari_shell::show_context_menu(window, cx, spec);
    });
    vcx.run_until_parked();

    vcx.simulate_keystrokes("escape");
    assert!(!shown.read_with(vcx, |menu, _| menu.is_open()));
    assert_eq!(free.load(Ordering::SeqCst), 0);
    vcx.simulate_keystrokes("escape");
    assert_eq!(free.load(Ordering::SeqCst), 1);
}

struct NoticeRoot {
    panels: Vec<FocusHandle>,
    fallback: FocusHandle,
    notices: Entity<ToastHost>,
    _focus_lost: Subscription,
}

impl Render for NoticeRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        route_shell_keys(div().size_full())
            .child(div().track_focus(&self.fallback))
            .children(self.panels.iter().map(|panel| div().track_focus(panel)))
            .child(self.notices.clone())
    }
}

#[gpui::test]
fn tab_leaves_a_notice_and_closing_it_gives_back_only_a_focus_it_held(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        install_shell_globals(cx);
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let (root, vcx) = cx.add_window_view(|window, cx| {
        let fallback = cx.focus_handle();
        let panel = cx.focus_handle().tab_stop(true);
        window.focus(&panel, cx);
        NoticeRoot {
            panels: vec![panel, cx.focus_handle()],
            _focus_lost: keep_shell_keys_reachable(&fallback, window, cx),
            fallback,
            notices: cx.new(|_| ToastHost::new(i18n)),
        }
    });
    vcx.update(|window, _| window.activate_window());
    let (panel, other, fallback, notices) = root.read_with(vcx, |root, _| {
        let [panel, other] = &root.panels[..] else {
            unreachable!()
        };
        (
            panel.clone(),
            other.clone(),
            root.fallback.clone(),
            root.notices.clone(),
        )
    });
    let has_focus = |place: &FocusHandle, vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, _| place.is_focused(window))
    };
    let notify = |vcx: &mut VisualTestContext| {
        let id = notices.update(vcx, |notices, cx| {
            notices.push_notice(ToastLevel::Warning, "Default settings in use", "", cx)
        });
        vcx.run_until_parked();
        id
    };

    let notice = notify(vcx);
    for keys in ["tab", "shift-tab"] {
        vcx.simulate_keystrokes(keys);
        assert!(!has_focus(&panel, vcx), "{keys} reaches the notice");
        vcx.simulate_keystrokes(keys);
        assert!(has_focus(&panel, vcx), "{keys} leaves the notice");
    }
    vcx.simulate_keystrokes("tab");
    notices.update(vcx, |notices, cx| notices.dismiss(notice, cx));
    assert!(has_focus(&panel, vcx));

    let notice = notify(vcx);
    vcx.simulate_keystrokes("tab");
    vcx.update(|window, cx| {
        window.focus(&other, cx);
        notices.update(cx, |notices, cx| notices.dismiss(notice, cx));
    });
    assert!(has_focus(&other, vcx), "the user moved on");

    vcx.update(|window, cx| window.focus(&panel, cx));
    let notice = notify(vcx);
    vcx.simulate_keystrokes("tab");
    root.update(vcx, |root, cx| {
        root.panels.clear();
        cx.notify();
    });
    vcx.run_until_parked();
    notices.update(vcx, |notices, cx| notices.dismiss(notice, cx));
    assert!(has_focus(&fallback, vcx), "the old place is gone");
}

#[gpui::test]
fn a_recorded_key_press_is_stored_by_its_key_and_runs(cx: &mut TestAppContext) {
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_cb = runs.clone();
    cx.update(|cx| {
        ensure_theme_initialized(cx);
        let mut reg = CommandRegistry::with_builtin_actions();
        reg.register_handler("GLOBAL_SAVE_SUBS", move |_, _, _| {
            runs_cb.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::Value::Null)
        });
        cx.set_global(reg);
        install_shell_globals(cx);
    });
    let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
    let (root, vcx) = cx.add_window_view(|window, cx| {
        let model = MenuBarModel::new(Vec::new());
        let bar = cx.new(|_| MenuBarHost::new(model, i18n.clone(), Keymap::with_defaults()));
        let menu = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Root {
            bar,
            menu,
            focus,
            panel_keys: Arc::default(),
            recording: false,
        }
    });
    let save = hotkey_id_of("GLOBAL_SAVE_SUBS").expect("Save has a hotkey id");

    let press = |vcx: &mut VisualTestContext, keystroke: &'static str, numpad: bool| {
        vcx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(keystroke).unwrap(),
            is_held: false,
            prefer_character_input: false,
            numpad,
        });
    };

    for (layout, shift, numpad, reported, stored) in [
        ("US Shift+1", true, false, "ctrl-!", "Ctrl-Shift-1"),
        ("German Shift+7", true, false, "ctrl-/", "Ctrl-Shift-/"),
        ("French Shift+&", true, false, "ctrl-1", "Ctrl-Shift-1"),
        ("French !", false, false, "ctrl-!", "Ctrl-!"),
        ("letter", true, false, "ctrl-shift-q", "Ctrl-Shift-Q"),
        ("number pad *", false, true, "ctrl-numpad*", "Ctrl-Num *"),
        (
            "number pad Enter",
            false,
            true,
            "ctrl-enter",
            "Ctrl-Num Enter",
        ),
    ] {
        vcx.simulate_modifiers_change(Modifiers {
            control: true,
            shift,
            ..Default::default()
        });

        let recorded = Arc::new(std::sync::Mutex::new(String::new()));
        let recorded_cb = recorded.clone();
        vcx.update(|window, cx| {
            let capture = cx.global::<HotkeyCaptureHandle>().0.clone();
            capture.update(cx, |capture, cx| {
                capture.open(
                    HotkeyCaptureRequest {
                        action_name: String::new(),
                        default_window: HotkeyWindow::Global,
                        offer_windows: false,
                        command_id: Some(save),
                        mode: HotkeyCaptureMode::Window,
                        on_capture: Some(Box::new(move |accel, _, _, _| {
                            *recorded_cb.lock().unwrap() = accel;
                        })),
                        on_clear: None,
                    },
                    None,
                    cx,
                );
                window.focus(capture.keys_focus_handle(), cx);
            });
        });
        press(vcx, reported, numpad);
        assert_eq!(*recorded.lock().unwrap(), stored, "{layout}");

        vcx.update(|window, cx| {
            window.focus(&root.read(cx).focus.clone(), cx);
            let keymap = cx.global::<KeymapHandle>().0.clone();
            keymap.update(cx, |keymap, cx| {
                keymap.map_gesture(save, stored, HotkeyWindow::Global, HotkeyAnswer::Cancel, cx);
            });
        });
        let before = runs.load(Ordering::SeqCst);
        press(vcx, reported, numpad);
        assert_eq!(runs.load(Ordering::SeqCst), before + 1, "{layout}");
        if reported == "ctrl-enter" {
            press(vcx, reported, false);
            assert_eq!(runs.load(Ordering::SeqCst), before + 1, "main Enter");
        }
    }

    for (keystroke, window, on_numpad, expected) in [
        ("alt-up", HotkeyWindow::Grid, false, true),
        ("alt-up", HotkeyWindow::Grid, true, false),
        ("ctrl-up", HotkeyWindow::Grid, true, true),
    ] {
        press(vcx, keystroke, on_numpad);
        let found = vcx.update(|_, cx| {
            let keymap = cx.global::<KeymapHandle>().0.read(cx).keymap();
            let keystroke = Keystroke::parse(keystroke).unwrap();
            keymap
                .resolve_keystroke(window, &keystroke, false, false)
                .is_some()
        });
        assert_eq!(
            found, expected,
            "{keystroke} on the number pad: {on_numpad}"
        );
    }
}

struct FieldRoot {
    field: Entity<InputState>,
}

impl Render for FieldRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        route_shell_keys(div().size_full()).child(TextField::new("field", &self.field))
    }
}

#[gpui::test]
fn a_number_pad_key_with_a_shortcut_still_types_into_a_text_field(cx: &mut TestAppContext) {
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_cb = runs.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        ensure_theme_initialized(cx);
        let mut reg = CommandRegistry::with_builtin_actions();
        reg.register_handler("GLOBAL_SAVE_SUBS", move |_, _, _| {
            runs_cb.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::Value::Null)
        });
        cx.set_global(reg);
        install_shell_globals(cx);
        let save = hotkey_id_of("GLOBAL_SAVE_SUBS").expect("Save has a hotkey id");
        let keymap = cx.global::<KeymapHandle>().0.clone();
        keymap.update(cx, |keymap, cx| {
            keymap.map_gesture(
                save,
                "Num *",
                HotkeyWindow::Global,
                HotkeyAnswer::Cancel,
                cx,
            );
        });
    });
    let (root, vcx) = cx.add_window_view(|window, cx| {
        let field = cx.new(|cx| InputState::new(window, cx));
        field.update(cx, |field, cx| field.focus(window, cx));
        FieldRoot { field }
    });
    vcx.simulate_keystrokes("numpad*");
    let typed = root.read_with(vcx, |root, cx| root.field.read(cx).value().to_string());
    assert_eq!((typed.as_str(), runs.load(Ordering::SeqCst)), ("*", 0));
}

struct Panels {
    grid: FocusHandle,
    list: FocusHandle,
    field: FocusHandle,
}

impl Render for Panels {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let list = div()
            .track_focus(&self.list)
            .on_key_down(|_, _, cx| cx.stop_propagation());
        route_shell_keys(div())
            .child(div().key_context(GRID_KEY_CONTEXT).track_focus(&self.grid))
            .child(list)
            .child(
                div()
                    .key_context(TEXT_INPUT_KEY_CONTEXT)
                    .track_focus(&self.field),
            )
    }
}

#[gpui::test]
fn space_plays_the_video_from_a_panel_that_has_no_use_for_it(cx: &mut TestAppContext) {
    let plays = Arc::new(AtomicUsize::new(0));
    let played = plays.clone();
    cx.update(|cx| {
        install_shell_globals(cx);
        let mut reg = CommandRegistry::with_builtin_actions();
        reg.register_handler("VIDEO_PLAY_PAUSE", move |_, _, _| {
            played.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::Value::Null)
        });
        cx.set_global(reg);
    });
    let (root, vcx) = cx.add_window_view(|_, cx| Panels {
        grid: cx.focus_handle(),
        list: cx.focus_handle(),
        field: cx.focus_handle(),
    });
    let [grid, list, field] = root.read_with(vcx, |panels, _| {
        [&panels.grid, &panels.list, &panels.field].map(Clone::clone)
    });
    for (focus, expected) in [(grid, 1), (list, 0), (field, 0)] {
        plays.store(0, Ordering::SeqCst);
        vcx.update(|window, cx| window.focus(&focus, cx));
        vcx.simulate_keystrokes("space");
        assert_eq!(plays.load(Ordering::SeqCst), expected);
    }
}

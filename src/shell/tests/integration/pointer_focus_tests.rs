use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, Keystroke, Modifiers, MouseButton, ParentElement as _,
    Render, Styled as _, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use hikari_dock::{
    CenterOverlay, DockLayout, DockPanelEntry, DockPanelMeta, DockWorkspace, FloatingWindowConfig,
    PanelCatalog, SideBarFrameState, WorkspaceEnvelope, set_panel_initial_focus,
};
use hikari_settings::{SettingValue, ids};
use hikari_shell::{
    CommandRegistry, EDITOR_KEY_CONTEXT, GRID_KEY_CONTEXT, HotkeyWindow, SettingsEntity,
    SettingsHandle, TEXT_INPUT_KEY_CONTEXT,
    controls::{QuickPick, QuickPickOptions, focus_as_tab},
    install_pointer_focus, install_shell_globals, note_used_text_field, watch_pointer,
};

fn scope_of(panel: &str) -> Option<HotkeyWindow> {
    match panel {
        "grid" => Some(HotkeyWindow::Grid),
        "Editor" => Some(HotkeyWindow::Editor),
        _ => None,
    }
}

struct TestPanel {
    name: &'static str,
    focus: FocusHandle,
    field: Option<FocusHandle>,
}

impl EventEmitter<PanelEvent> for TestPanel {}

impl Focusable for TestPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for TestPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }
}

impl Panel for TestPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.name
    }
}

impl Render for TestPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let context = match scope_of(self.name) {
            Some(HotkeyWindow::Grid) => GRID_KEY_CONTEXT,
            _ => EDITOR_KEY_CONTEXT,
        };
        let panel = div()
            .size_full()
            .key_context(context)
            .track_focus(&self.focus);
        panel.children(self.field.as_ref().map(|field| {
            div()
                .size_full()
                .key_context(TEXT_INPUT_KEY_CONTEXT)
                .track_focus(field)
        }))
    }
}

fn entry(name: &'static str, has_field: bool, cx: &mut App) -> DockPanelEntry {
    let focus = cx.focus_handle();
    let field = has_field.then(|| cx.focus_handle());
    if let Some(field) = &field {
        set_panel_initial_focus(&focus, field, cx);
    }
    let panel = cx.new(|_| TestPanel { name, focus, field });
    DockPanelEntry::new(DockPanelMeta::new(name, name), panel)
}

struct TestWindow {
    dock: Entity<DockWorkspace>,
    pick: Entity<QuickPick>,
}

impl Render for TestWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let panels = div().size_full().child(self.dock.clone());
        div().size_full().child(panels).child(self.pick.clone())
    }
}

fn dock_of_two(cx: &mut TestAppContext) -> (Entity<DockWorkspace>, &mut VisualTestContext) {
    let (dock, _, vcx) = dock_and_quick_pick(cx);
    (dock, vcx)
}

fn dock_and_quick_pick(
    cx: &mut TestAppContext,
) -> (
    Entity<DockWorkspace>,
    Entity<QuickPick>,
    &mut VisualTestContext,
) {
    let (window, vcx) = cx.add_window_view(|window, cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Default::default()));
        cx.set_global(SettingsHandle(settings));
        let catalog = PanelCatalog::new();
        catalog.insert(entry("grid", false, cx));
        catalog.insert(entry("Editor", true, cx));
        let panels = catalog.clone();
        let dock = cx.new(|cx| {
            DockWorkspace::new(
                "pointer-dock",
                catalog,
                move |area, window, cx| {
                    let group = |name: &str, cx: &App| {
                        DockLayout::tabs().panel_view(panels.get(name).unwrap().panel_view(), cx)
                    };
                    let layout = DockLayout::h_split()
                        .child(group("grid", cx), Some(px(600.0)))
                        .child(group("Editor", cx), Some(px(600.0)));
                    area.update(cx, |area, cx| area.set_center(layout, window, cx));
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        let pick = cx.new(|cx| QuickPick::new(window, cx));
        TestWindow { dock, pick }
    });
    let (dock, pick) = vcx.read(|cx| {
        let window = window.read(cx);
        (window.dock.clone(), window.pick.clone())
    });
    vcx.simulate_resize(size(px(1200.0), px(800.0)));
    vcx.update(|window, cx| {
        window.activate_window();
        install_pointer_focus(scope_of, cx);
        watch_pointer(&dock, cx);
    });
    vcx.run_until_parked();
    (dock, pick, vcx)
}

#[gpui::test]
fn keys_typed_while_a_quick_pick_is_open_never_reach_the_panels(cx: &mut TestAppContext) {
    let (dock, pick, vcx) = dock_and_quick_pick(cx);
    let (grid, editor) = (point(px(300.0), px(600.0)), point(px(900.0), px(600.0)));
    let move_to = |at, vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_move(at, None, Modifiers::default());
        vcx.run_until_parked();
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let text = pick.read(cx).text().to_owned();
            (text, dock.read(cx).focused_panel(window, cx))
        })
    };
    let typed = |text: &str| (text.to_owned(), None);

    move_to(grid, vcx);
    assert_eq!(state(vcx).1.as_deref(), Some("grid"));
    pick.update_in(vcx, |pick, window, cx| {
        pick.show(QuickPickOptions::default(), "", window, cx);
    });
    vcx.run_until_parked();
    move_to(editor, vcx);
    vcx.simulate_keystrokes("a");
    assert_eq!(state(vcx), typed("a"), "the pointer went to another panel");

    let take_focus = |window: &mut Window, cx: &mut App| {
        dock.update(cx, |dock, cx| dock.focus_panel("Editor", window, cx));
    };
    vcx.update(|window, cx| {
        take_focus(window, cx);
        window.dispatch_keystroke(Keystroke::parse("b").unwrap(), cx);
    });
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        typed("ab"),
        "a panel took the focus just before"
    );
    vcx.update(take_focus);
    vcx.run_until_parked();
    assert_eq!(state(vcx), typed("ab"), "the field has the focus again");

    vcx.simulate_keystrokes("escape");
    assert_eq!(state(vcx).1.as_deref(), Some("grid"));
    move_to(grid, vcx);
    move_to(editor, vcx);
    assert_eq!(state(vcx).1.as_deref(), Some("Editor"), "closed");
}

#[gpui::test]
fn keys_follow_the_pointer_but_never_leave_a_field_in_use(cx: &mut TestAppContext) {
    let (dock, vcx) = dock_of_two(cx);

    let grid = point(px(300.0), px(400.0));
    let editor = point(px(900.0), px(400.0));
    let move_to = |at, button: Option<MouseButton>, vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_move(at, button, Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| dock.read(cx).focused_panel(window, cx))
    };
    let focused = |name: &str| Some(name.to_owned());

    assert_eq!(move_to(grid, None, vcx), focused("grid"));
    assert_eq!(move_to(editor, None, vcx), focused("Editor"));
    assert_eq!(move_to(grid, None, vcx), focused("grid"), "nothing typed");

    let button = Some(MouseButton::Left);
    assert_eq!(move_to(editor, button, vcx), focused("grid"), "button held");
    assert_eq!(move_to(grid, None, vcx), focused("grid"));

    let type_a_key = |vcx: &mut VisualTestContext| vcx.simulate_keystrokes("a");
    let type_with_input_method = |vcx: &mut VisualTestContext| vcx.update(note_used_text_field);
    let focus_panel = |name: &str, vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| dock.update(cx, |dock, cx| dock.focus_panel(name, window, cx)));
        vcx.run_until_parked();
    };
    let click_from_another_panel = |vcx: &mut VisualTestContext| {
        focus_panel("grid", vcx);
        vcx.simulate_click(editor, Modifiers::default());
    };
    for use_field in [
        &type_a_key as &dyn Fn(&mut VisualTestContext),
        &type_with_input_method,
        &click_from_another_panel,
    ] {
        assert_eq!(move_to(editor, None, vcx), focused("Editor"));
        use_field(vcx);
        assert_eq!(move_to(grid, None, vcx), focused("Editor"), "field in use");
        focus_panel("grid", vcx);
    }

    vcx.simulate_mouse_move(editor, None, Modifiers::default());
    focus_panel("Editor", vcx);
    assert_eq!(move_to(grid, None, vcx), focused("grid"), "not used");

    vcx.update(|window, cx| {
        let grid = dock.read(cx).catalog().get("grid").unwrap();
        focus_as_tab(&grid.focus_handle(cx), window, cx);
    });
    assert_eq!(
        move_to(editor, None, vcx),
        focused("grid"),
        "focused by Tab"
    );

    let cover = |on: bool, vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            window.blur(cx);
            let overlay = on.then(|| {
                let (name, focus) = ("home", cx.focus_handle());
                let view = cx.new(|_| TestPanel {
                    name,
                    focus: focus.clone(),
                    field: None,
                });
                let view = view.into();
                CenterOverlay {
                    view,
                    focus,
                    beside: None,
                }
            });
            dock.update(cx, |dock, cx| dock.set_center_overlay(overlay, window, cx));
        });
        vcx.run_until_parked();
    };
    cover(true, vcx);
    assert_eq!(move_to(grid, None, vcx), None, "covered by Home");
    cover(false, vcx);

    vcx.update(|window, cx| {
        window.blur(cx);
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |settings, cx| {
            let off = SettingValue::Bool(false);
            settings.set(ids::AUDIO_AUTO_FOCUS, off, cx).unwrap();
        });
    });
    assert_eq!(move_to(grid, None, vcx), None, "turned off");
}

#[gpui::test]
fn shortcuts_go_to_the_panel_under_the_pointer_before_the_focused_one(cx: &mut TestAppContext) {
    let ran = Arc::new(Mutex::new(Vec::new()));
    let commands = [
        "GRID_DUPLICATE_LINES",
        "GRID_MOVE_UP",
        "EDITBOX_FIND_NEXT_DOUBTFUL",
        "EDITBOX_INSERT_ITALIC",
        "GLOBAL_SHOW_SHIFT_TIMES",
        "VIDEO_PLAY_PAUSE",
    ];
    cx.update(|cx| {
        let mut registry = CommandRegistry::new();
        for command in commands {
            let ran = Arc::clone(&ran);
            registry.register_handler(command, move |_, _, _| {
                ran.lock().unwrap().push(command);
                Ok(serde_json::Value::Null)
            });
        }
        cx.set_global(registry);
    });
    let (dock, vcx) = dock_of_two(cx);
    let mut press = |pointer_x: f32, focused: &str, in_field: bool, keys: &str| {
        vcx.simulate_mouse_move(point(px(pointer_x), px(400.0)), None, Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let panel = dock.read(cx).catalog().get(focused).unwrap();
            if in_field {
                dock.update(cx, |dock, cx| dock.focus_panel(focused, window, cx));
            } else {
                window.focus(&panel.focus_handle(cx), cx);
            }
        });
        vcx.simulate_keystrokes(keys);
        std::mem::take(&mut *ran.lock().unwrap())
    };
    let (over_grid, over_editor) = (300.0, 900.0);

    assert!(press(over_grid, "Editor", true, "ctrl-d").is_empty());
    assert_eq!(
        press(over_editor, "grid", false, "ctrl-d"),
        ["EDITBOX_FIND_NEXT_DOUBTFUL"]
    );
    assert_eq!(
        press(over_grid, "Editor", false, "ctrl-d"),
        ["GRID_DUPLICATE_LINES"]
    );
    assert_eq!(
        press(over_grid, "Editor", false, "ctrl-i"),
        ["GLOBAL_SHOW_SHIFT_TIMES"]
    );
    assert_eq!(
        press(over_editor, "grid", false, "space"),
        ["VIDEO_PLAY_PAUSE"]
    );
    assert!(press(over_editor, "grid", false, "alt-up").is_empty());
}

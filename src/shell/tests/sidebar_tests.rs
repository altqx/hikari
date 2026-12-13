#![forbid(unsafe_code)]

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use hikari_dock::{
    BasePanel, DockLayout, DockPanelEntry, DockPanelMeta, DockPlacement, DockWorkspace,
    FloatingWindowConfig, Panel, PanelCatalog, PanelEvent, PanelState, SideBarEdge,
    SideBarFrameState, WorkspaceEnvelope, find_panel_placement, register_catalog_panels,
};
use hikari_settings::{Defaults, SettingValue, WindowId as SettingsWindowId, ids};
use hikari_shell::{CommandRegistry, SettingsEntity, install_shell_globals};
use hikari_theme::{BuiltinTheme, ThemePicks};

struct SidebarTestPanel {
    name: &'static str,
    title: SharedString,
    focus_handle: FocusHandle,
}

impl SidebarTestPanel {
    fn new(name: &'static str, title: impl Into<SharedString>, cx: &mut App) -> Entity<Self> {
        let title = title.into();
        cx.new(|cx| Self {
            name,
            title,
            focus_handle: cx.focus_handle(),
        })
    }
}

impl EventEmitter<PanelEvent> for SidebarTestPanel {}

impl Focusable for SidebarTestPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SidebarTestPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.title.clone())
    }
}

impl Panel for SidebarTestPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }
}

impl BasePanel for SidebarTestPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }
}

struct WorkspaceRoot(Entity<DockWorkspace>);

impl Render for WorkspaceRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.0.clone())
    }
}

const TOOL_COMMANDS: [(&str, &str, &str, bool); 6] = [
    ("GLOBAL_SEARCH", "Search", "Search", true),
    ("GLOBAL_SHOW_SHIFT_TIMES", "Timing", "Shift times", false),
    (
        "GLOBAL_SHOW_TIMING_POSTPROCESSOR",
        "Postprocessor",
        "Postprocessor",
        false,
    ),
    ("GLOBAL_HISTORY", "History", "History", true),
    ("GLOBAL_OPEN_STYLE_MANAGER", "Styles", "Styles", false),
    ("GLOBAL_SHOW_QC_NOTES", "QcNotes", "QC notes", false),
];

fn open_tools_sidebar_workspace(
    cx: &mut TestAppContext,
) -> (
    Entity<DockWorkspace>,
    Entity<SidebarTestPanel>,
    VisualTestContext,
) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        install_shell_globals(cx);
        hikari_theme::init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
    });

    let mut handles: Option<(Entity<DockWorkspace>, Entity<SidebarTestPanel>)> = None;
    let main_win = cx.open_window(size(px(1600.0), px(900.0)), |window, cx| {
        let catalog = PanelCatalog::new();
        let grid = SidebarTestPanel::new("Grid", "Grid", cx);
        let editor = SidebarTestPanel::new("Editor", "Line editor", cx);
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel("Grid", "Grid"),
            grid,
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel("Editor", "Line editor"),
            editor.clone(),
        ));
        for (_, panel_name, title, _) in TOOL_COMMANDS {
            let entity = SidebarTestPanel::new(panel_name, title, cx);
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new(panel_name, title),
                entity,
            ));
        }
        register_catalog_panels(&catalog, |_, _, _, _| None, cx);

        let tool_names: Vec<&str> = TOOL_COMMANDS.iter().map(|(_, p, _, _)| *p).collect();
        let sidebars = SideBarFrameState::with_defaults(&[], &tool_names, 1600.0);

        let catalog_init = catalog.clone();
        let ws = cx.new(|cx| {
            DockWorkspace::new(
                "hikari-shell-sidebars-test",
                catalog,
                1,
                move |dock_area, window, cx| {
                    let g = catalog_init.get("Grid").unwrap().panel_view();
                    let e = catalog_init.get("Editor").unwrap().panel_view();
                    dock_area.update(cx, |area, cx| {
                        area.set_center(DockLayout::tabs().panel_view(g, cx), window, cx);
                        area.set_dock(
                            DockPlacement::Bottom,
                            DockLayout::tabs().panel_view(e, cx),
                            window,
                            cx,
                        );
                    });
                    WorkspaceEnvelope::new("editing", dock_area.read(cx).dump(cx))
                },
                WorkspaceEnvelope::new(
                    "translation",
                    hikari_dock::DockAreaState {
                        version: Some(1),
                        center: PanelState::new("Grid"),
                        left_dock: None,
                        right_dock: None,
                        bottom_dock: None,
                    },
                ),
                sidebars,
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });

        handles = Some((ws.clone(), editor));
        WorkspaceRoot(ws)
    });

    let (ws, editor) = handles.expect("workspace initialized");
    let mut vcx = VisualTestContext::from_window(main_win.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    (ws, editor, vcx)
}

// parity: SideBarsShellTests::eachCommandOpensItsPanelInTheToolsSideBar
#[gpui::test]
fn each_command_opens_its_panel_in_the_tools_sidebar(cx: &mut TestAppContext) {
    let (ws, _, mut vcx) = open_tools_sidebar_workspace(cx);

    vcx.update(|window, cx| {
        window.activate_window();
        for (symbol, panel_name, _, _) in TOOL_COMMANDS {
            let ws_clone = ws.clone();
            cx.global_mut::<CommandRegistry>()
                .register_handler(symbol, move |_, window, cx| {
                    if let Some(window) = window {
                        let _ = ws_clone.update(cx, |w, cx| w.show_panel(panel_name, window, cx));
                    }
                    Ok(serde_json::Value::Null)
                });
        }

        for (symbol, panel_name, _, expects_focus) in TOOL_COMMANDS {
            ws.update(cx, |w, cx| {
                if w.sidebars().right.open {
                    w.sidebars_mut().toggle(SideBarEdge::Right, 1600.0);
                    cx.notify();
                }
            });
            assert!(!ws.read(cx).sidebars().right.open);

            CommandRegistry::dispatch_global(symbol, &serde_json::Value::Null, Some(window), cx)
                .unwrap();

            let ws_ref = ws.read(cx);
            assert!(
                ws_ref.sidebars().right.open,
                "{symbol} must open the tools side bar"
            );
            assert_eq!(
                ws_ref.sidebars().right.active.as_deref(),
                Some(panel_name),
                "{symbol} must select {panel_name} in the tools side bar"
            );
            let entry = ws_ref.catalog().get(panel_name).unwrap();
            assert!(
                find_panel_placement(ws_ref.dock_area().read(cx), entry.panel_id(cx)).is_none(),
                "{panel_name} must stay out of the middle dock area"
            );
            if expects_focus {
                assert!(
                    entry.focus_handle(cx).is_focused(window),
                    "{symbol} must focus {panel_name}"
                );
            }
        }
    });
}

// parity: SideBarsShellTests::aSecondFindHidesItsSideBar
#[gpui::test]
fn second_find_hides_its_sidebar(cx: &mut TestAppContext) {
    let (ws, editor, mut vcx) = open_tools_sidebar_workspace(cx);
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));

    vcx.update(|window, cx| {
        window.activate_window();
        ws.update(cx, |w, cx| {
            w.sidebars_mut().toggle(SideBarEdge::Right, 1600.0);
            cx.notify();
        });
        assert!(!ws.read(cx).sidebars().right.open);

        let ws_clone = ws.clone();
        let settings_clone = settings.clone();
        cx.global_mut::<CommandRegistry>().register_handler(
            "GLOBAL_SEARCH",
            move |_, window, cx| {
                if let Some(window) = window {
                    let _ = ws_clone.update(cx, |w, cx| {
                        w.open_or_hide_panel("Search", Some("Editor"), window, cx)
                    });
                    if let Ok(json) = ws_clone.read(cx).save_sidebars_json() {
                        settings_clone.update(cx, |s, cx| {
                            s.set(ids::WORKSPACE_SIDE_BARS, SettingValue::Text(json), cx)
                                .unwrap();
                        });
                    }
                }
                Ok(serde_json::Value::Null)
            },
        );

        CommandRegistry::dispatch_global(
            "GLOBAL_SEARCH",
            &serde_json::Value::Null,
            Some(window),
            cx,
        )
        .unwrap();
        let search_focus = ws
            .read(cx)
            .catalog()
            .get("Search")
            .unwrap()
            .focus_handle(cx);
        assert!(ws.read(cx).sidebars().right.open);
        assert!(search_focus.is_focused(window));

        CommandRegistry::dispatch_global(
            "GLOBAL_SEARCH",
            &serde_json::Value::Null,
            Some(window),
            cx,
        )
        .unwrap();
        assert!(!ws.read(cx).sidebars().right.open);
        assert!(editor.focus_handle(cx).is_focused(window));
        let saved_json = settings
            .read(cx)
            .text(ids::WORKSPACE_SIDE_BARS, SettingsWindowId(0));
        let saved = SideBarFrameState::from_json(&saved_json).unwrap();
        assert!(saved.right.panels.iter().any(|p| p == "Search"));
        assert!(!saved.right.open);

        CommandRegistry::dispatch_global(
            "GLOBAL_SEARCH",
            &serde_json::Value::Null,
            Some(window),
            cx,
        )
        .unwrap();
        assert!(ws.read(cx).sidebars().right.open);
        assert_eq!(
            ws.read(cx).sidebars().right.active.as_deref(),
            Some("Search")
        );
    });
}

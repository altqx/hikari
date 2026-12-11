#![forbid(unsafe_code)]

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestAppContext, VisualTestContext,
    Window, div,
};
use gpui_component::Root;
use hikari_a11y::{capture_tree_from_window, core::A11yTreeSnapshot};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, DockWorkspace, FloatingWindowConfig,
    Panel, PanelCatalog, PanelEvent, PanelInfo, PanelState, SideBarFrameState, WorkspaceEnvelope,
    register_catalog_panels,
};

struct StubPanel {
    name: &'static str,
    title: SharedString,
    focus: FocusHandle,
}

impl StubPanel {
    fn new(name: &'static str, title: &'static str, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            name,
            title: title.into(),
            focus: cx.focus_handle(),
        })
    }
}

impl EventEmitter<PanelEvent> for StubPanel {}

impl Focusable for StubPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for StubPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(self.name);
        state.info = PanelInfo::panel(serde_json::Value::Null);
        state
    }
}

impl Panel for StubPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }
}

impl Render for StubPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.title.clone())
    }
}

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

fn open_workspace(cx: &mut TestAppContext) -> (Entity<DockWorkspace>, VisualTestContext) {
    cx.update(gpui_component::init);
    let mut ws_slot = None;
    let window = cx.add_window(|window, cx| {
        let catalog = PanelCatalog::new();
        let grid = StubPanel::new("hikari.grid", "Grid", cx);
        let editor = StubPanel::new("hikari.editor", "Editor", cx);
        let video = StubPanel::new("hikari.video", "Video", cx);
        let audio = StubPanel::new("hikari.audio", "Audio", cx);
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel("hikari.grid", "Grid"),
            grid.clone(),
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel("hikari.editor", "Editor"),
            editor.clone(),
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::new("hikari.video", "Video"),
            video.clone(),
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::new("hikari.audio", "Audio"),
            audio.clone(),
        ));
        register_catalog_panels(&catalog, |_, _, _, _| None, cx);

        let sidebars = SideBarFrameState::with_defaults(&[], &["hikari.audio"], 1600.0);
        let ws = cx.new(|cx| {
            let video_entry = catalog.get("hikari.video").unwrap();
            let grid_entry = catalog.get("hikari.grid").unwrap();
            let editor_entry = catalog.get("hikari.editor").unwrap();
            let translation = WorkspaceEnvelope::new("translation", Default::default());
            DockWorkspace::new(
                "test-dock-a11y",
                catalog,
                1,
                move |dock_area, window, cx| {
                    dock_area.update(cx, |area, cx| {
                        area.add_panel_view(
                            grid_entry.panel_view(),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        );
                        area.add_panel_view(
                            editor_entry.panel_view(),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        );
                        area.add_panel_view(
                            video_entry.panel_view(),
                            DockPlacement::Left,
                            None,
                            window,
                            cx,
                        );
                    });
                    WorkspaceEnvelope::new("default", dock_area.read(cx).dump(cx))
                },
                translation,
                sidebars,
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        ws_slot = Some(ws.clone());
        Root::new(ws, window, cx)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    (ws_slot.expect("workspace created"), vcx)
}

// parity: DockingQualification::headersAreAccessible
#[gpui::test]
fn headers_are_accessible(cx: &mut TestAppContext) {
    let (ws, mut vcx) = open_workspace(cx);
    activate_a11y(&mut vcx);

    ws.update(&mut vcx, |ws, cx| {
        ws.set_panel_description("hikari.grid", "Editing: episode.ass", cx);
    });

    let tree = capture_tree(&mut vcx);

    let video_bar = tree
        .find_by_role_and_name("TitleBar", "Video")
        .expect("single-panel Video header should be TitleBar");
    let video_menu = video_bar
        .children()
        .find(|n| n.role() == "Button" && n.name() == Some("More options"))
        .expect("Video header should expose More options button");
    assert_eq!(video_menu.description(), Some("Video"));
    assert_eq!(video_menu.data().expanded, Some(false));
    assert!(video_menu.supports_action("Expand"));
    assert!(
        video_bar.children().all(|n| n.role() != "Tab"),
        "single-panel TitleBar should not expose Tab children"
    );

    ws.update(&mut vcx, |ws, cx| {
        ws.set_open_menu_panel(Some(String::from("hikari.video")), cx);
    });
    let opened_tree = capture_tree(&mut vcx);
    let opened_menu = opened_tree
        .find_by_role_and_name("TitleBar", "Video")
        .expect("Video TitleBar")
        .children()
        .find(|n| n.role() == "Button" && n.name() == Some("More options"))
        .expect("Video More options while open");
    assert_eq!(opened_menu.data().expanded, Some(true));
    assert!(opened_menu.supports_action("Collapse"));

    ws.update(&mut vcx, |ws, cx| {
        ws.set_open_menu_panel(None, cx);
    });
    let closed_tree = capture_tree(&mut vcx);
    let closed_menu = closed_tree
        .find_by_role_and_name("TitleBar", "Video")
        .expect("Video TitleBar")
        .children()
        .find(|n| n.role() == "Button" && n.name() == Some("More options"))
        .expect("Video More options after close");
    assert_eq!(closed_menu.data().expanded, Some(false));

    let tab_lists = closed_tree.nodes_with_role("TabList");
    let center_tabs = tab_lists
        .iter()
        .find(|list| {
            list.children()
                .any(|n| n.role() == "Tab" && n.name() == Some("Grid"))
        })
        .expect("multi-panel center group should expose TabList with Grid tab");
    let grid_tab = center_tabs
        .children()
        .find(|n| n.role() == "Tab" && n.name() == Some("Grid"))
        .expect("Grid tab");
    assert_eq!(grid_tab.data().selected, Some(false));
    let editor_tab = center_tabs
        .children()
        .find(|n| n.role() == "Tab" && n.name() == Some("Editor"))
        .expect("Editor tab");
    assert_eq!(editor_tab.data().selected, Some(true));

    let center_menu = center_tabs
        .children()
        .find(|n| n.role() == "Button" && n.name() == Some("More options"))
        .expect("center group More options button");
    assert_eq!(center_menu.description(), Some("Editor"));

    let audio_sidebar_tab = closed_tree
        .find_by_role_and_name("Tab", "Audio")
        .expect("sidebar tab should be accessible");
    assert_eq!(audio_sidebar_tab.data().selected, Some(true));
}

// parity: ShellWindowsTest::aTabMovesToANewWindowAfterAnotherWindowClosedWithAccessibilityOn
#[gpui::test]
async fn tab_moves_to_new_window_after_another_window_closed_with_a11y_on(cx: &mut TestAppContext) {
    let (ws, mut vcx) = open_workspace(cx);
    activate_a11y(&mut vcx);

    let first_floating =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&ws, "hikari.video", window, cx));
    vcx.run_until_parked();
    let video_window = first_floating.await.expect("video tear-out succeeded");

    let mut video_vcx = VisualTestContext::from_window(video_window, cx);
    activate_a11y(&mut video_vcx);
    let video_tree = capture_tree(&mut video_vcx);
    assert!(video_tree.has_node("TitleBar", "Video"));
    assert!(video_tree.has_node("Pane", "Video"));
    assert!(video_tree.has_node("Button", "Dock"));

    let main_tree = capture_tree(&mut vcx);
    assert!(main_tree.walk().len() > 1);

    let _ = vcx.update(|_, cx| {
        cx.update_window(video_window, |_, window, _| {
            window.remove_window();
        })
    });
    vcx.run_until_parked();

    let after_close = capture_tree(&mut vcx);
    assert!(after_close.walk().len() > 1);

    let second_floating =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&ws, "hikari.editor", window, cx));
    vcx.run_until_parked();
    let editor_window = second_floating.await.expect("editor tear-out succeeded");
    assert_ne!(editor_window, video_window);

    let mut editor_vcx = VisualTestContext::from_window(editor_window, cx);
    activate_a11y(&mut editor_vcx);
    for _ in 0..4 {
        assert!(capture_tree(&mut vcx).walk().len() > 1);
        let float_tree = capture_tree(&mut editor_vcx);
        assert!(float_tree.has_node("TitleBar", "Editor"));
        assert!(float_tree.has_node("Pane", "Editor"));
    }
}

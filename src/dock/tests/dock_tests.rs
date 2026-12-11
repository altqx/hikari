#![forbid(unsafe_code)]

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use gpui_component::Root;
use hikari_dock::{
    BasePanel, DEFAULT_MAX_PANELS, DockArea, DockError, DockLayout, DockPalette, DockPanelEntry,
    DockPanelMeta, DockPlacement, DockWorkspace, ENVELOPE_SCHEMA_VERSION, FloatingPanelState,
    FloatingWindowConfig, Panel, PanelCatalog, PanelEvent, PanelId, PanelInfo, PanelState,
    RestoreOutcome, SavedWindowBounds, SideBarEdge, SideBarFrameState, TabSwitchOutcome,
    WorkspaceEnvelope, clamp_window_to_available, dock_panel_right_of, find_panel_placement,
    register_catalog_panels,
};
use hikari_theme::{BuiltinTheme, ThemePicks};
use serde::{Deserialize, Serialize};

const PANEL_GRID: &str = "hikari.grid";
const PANEL_VIDEO: &str = "hikari.video";
const PANEL_AUDIO: &str = "hikari.audio";
const PANEL_EDITOR: &str = "hikari.editor";
const PANEL_STYLES: &str = "hikari.styles";
const PANEL_EXPLORER: &str = "hikari.explorer";
const PANEL_QC_NOTES: &str = "hikari.qc_notes";
const PANEL_TIMING: &str = "hikari.timing";
const PANEL_AGENT: &str = "hikari.agent";
const PANEL_REVIEW: &str = "hikari.review";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct TestPanelPayload {
    counter: u32,
    note: String,
}

struct Ping;

struct TestPanel {
    name: &'static str,
    title: SharedString,
    counter: u32,
    note: String,
    ping_windows: Vec<u64>,
    last_render_window: Option<u64>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl TestPanel {
    fn new(
        name: &'static str,
        title: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let entity = cx.entity();
            let sub =
                cx.subscribe_in::<_, Ping>(&entity, window, |this: &mut Self, _, _, window, cx| {
                    this.ping_windows
                        .push(window.window_handle().window_id().as_u64());
                    cx.notify();
                });
            Self {
                name,
                title: title.into(),
                counter: 0,
                note: String::new(),
                ping_windows: Vec::new(),
                last_render_window: None,
                focus_handle: cx.focus_handle(),
                _subscriptions: vec![sub],
            }
        })
    }
}

impl EventEmitter<PanelEvent> for TestPanel {}
impl EventEmitter<Ping> for TestPanel {}

impl Focusable for TestPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for TestPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(self.name);
        state.info = PanelInfo::panel(
            serde_json::to_value(TestPanelPayload {
                counter: self.counter,
                note: self.note.clone(),
            })
            .unwrap_or(serde_json::Value::Null),
        );
        state
    }
}

impl Panel for TestPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }
}

impl Render for TestPanel {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.last_render_window = Some(window.window_handle().window_id().as_u64());
        div().size_full().child(self.title.clone())
    }
}

struct TestFixture {
    ws: Entity<DockWorkspace>,
    grid: Entity<TestPanel>,
    styles: Entity<TestPanel>,
    qc: Entity<TestPanel>,
    timing: Entity<TestPanel>,
}

fn setup_workspace(
    cx: &mut TestAppContext,
    window_size: gpui::Size<gpui::Pixels>,
) -> (TestFixture, VisualTestContext) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        hikari_theme::init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
    });

    let mut fixture_slot: Option<TestFixture> = None;
    let window = cx.open_window(window_size, |window, cx| {
        let catalog = PanelCatalog::new();
        let grid = TestPanel::new(PANEL_GRID, "Grid", window, cx);
        let video = TestPanel::new(PANEL_VIDEO, "Video", window, cx);
        let audio = TestPanel::new(PANEL_AUDIO, "Audio", window, cx);
        let editor = TestPanel::new(PANEL_EDITOR, "Line editor", window, cx);
        let styles = TestPanel::new(PANEL_STYLES, "Styles", window, cx);
        let explorer = TestPanel::new(PANEL_EXPLORER, "Explorer", window, cx);
        let qc = TestPanel::new(PANEL_QC_NOTES, "QC notes", window, cx);
        let timing = TestPanel::new(PANEL_TIMING, "Timing", window, cx);
        let agent = TestPanel::new(PANEL_AGENT, "Agent", window, cx);
        let review = TestPanel::new(PANEL_REVIEW, "Review", window, cx);

        for (meta, entity) in [
            (DockPanelMeta::core_panel(PANEL_GRID, "Grid"), grid.clone()),
            (
                DockPanelMeta::core_panel(PANEL_VIDEO, "Video"),
                video.clone(),
            ),
            (
                DockPanelMeta::core_panel(PANEL_AUDIO, "Audio"),
                audio.clone(),
            ),
            (
                DockPanelMeta::core_panel(PANEL_EDITOR, "Line editor"),
                editor.clone(),
            ),
            (DockPanelMeta::new(PANEL_STYLES, "Styles"), styles.clone()),
            (
                DockPanelMeta::new(PANEL_EXPLORER, "Explorer"),
                explorer.clone(),
            ),
            (DockPanelMeta::new(PANEL_QC_NOTES, "QC notes"), qc.clone()),
            (DockPanelMeta::new(PANEL_TIMING, "Timing"), timing.clone()),
            (DockPanelMeta::new(PANEL_AGENT, "Agent"), agent.clone()),
            (DockPanelMeta::new(PANEL_REVIEW, "Review"), review.clone()),
        ] {
            catalog.insert(DockPanelEntry::new(meta, entity));
        }

        register_catalog_panels(&catalog, |_, _, _, _| None, cx);

        let build_translation = |dock_area: &Entity<DockArea>,
                                 window: &mut Window,
                                 cx: &mut App|
         -> WorkspaceEnvelope {
            let g = catalog.get(PANEL_GRID).unwrap().panel_view();
            let e = catalog.get(PANEL_EDITOR).unwrap().panel_view();
            let t = catalog.get(PANEL_TIMING).unwrap().panel_view();
            dock_area.update(cx, |area, cx| {
                area.remove_dock(DockPlacement::Left, window, cx);
                area.set_center(DockLayout::tabs().panel_view(g, cx), window, cx);
                area.set_dock(
                    DockPlacement::Right,
                    DockLayout::tabs().panel_view(t, cx),
                    window,
                    cx,
                );
                area.set_dock_size(DockPlacement::Right, px(260.0), window, cx);
                area.set_dock(
                    DockPlacement::Bottom,
                    DockLayout::tabs().panel_view(e, cx),
                    window,
                    cx,
                );
                area.set_dock_size(DockPlacement::Bottom, px(180.0), window, cx);
            });
            WorkspaceEnvelope::new("translation", dock_area.read(cx).dump(cx))
        };

        let (temp_area, _) = hikari_dock::create_dock_area("preset-builder", Some(1), window, cx);
        let translation_preset = build_translation(&temp_area, window, cx);

        let sidebars = SideBarFrameState::with_defaults(
            &[PANEL_AGENT, PANEL_REVIEW],
            &[PANEL_EXPLORER],
            f32::from(window.bounds().size.width),
        );

        let catalog_for_init = catalog.clone();
        let ws = cx.new(|cx| {
            DockWorkspace::new(
                "hikari-test-dock",
                catalog,
                1,
                move |dock_area, window, cx| {
                    let g = catalog_for_init.get(PANEL_GRID).unwrap().panel_view();
                    let v = catalog_for_init.get(PANEL_VIDEO).unwrap().panel_view();
                    let a = catalog_for_init.get(PANEL_AUDIO).unwrap().panel_view();
                    let e = catalog_for_init.get(PANEL_EDITOR).unwrap().panel_view();
                    let s = catalog_for_init.get(PANEL_STYLES).unwrap().panel_view();
                    let q = catalog_for_init.get(PANEL_QC_NOTES).unwrap().panel_view();
                    dock_area.update(cx, |area, cx| {
                        area.set_center(
                            DockLayout::v_split()
                                .child(
                                    DockLayout::h_split()
                                        .child(
                                            DockLayout::tabs().panel_view(v, cx),
                                            Some(px(400.0)),
                                        )
                                        .child(DockLayout::tabs().panel_view(a, cx), None),
                                    Some(px(260.0)),
                                )
                                .child(DockLayout::tabs().panel_view(g, cx), None),
                            window,
                            cx,
                        );
                        area.set_dock(
                            DockPlacement::Left,
                            DockLayout::tabs().panel_view(s, cx),
                            window,
                            cx,
                        );
                        area.set_dock_size(DockPlacement::Left, px(220.0), window, cx);
                        area.set_dock(
                            DockPlacement::Right,
                            DockLayout::tabs().panel_view(q, cx),
                            window,
                            cx,
                        );
                        area.set_dock_size(DockPlacement::Right, px(240.0), window, cx);
                        area.set_dock(
                            DockPlacement::Bottom,
                            DockLayout::tabs().panel_view(e, cx),
                            window,
                            cx,
                        );
                        area.set_dock_size(DockPlacement::Bottom, px(160.0), window, cx);
                    });
                    WorkspaceEnvelope::new("editing", dock_area.read(cx).dump(cx))
                },
                translation_preset,
                sidebars,
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });

        fixture_slot = Some(TestFixture {
            ws: ws.clone(),
            grid,
            styles,
            qc,
            timing,
        });
        Root::new(ws, window, cx)
    });

    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    (fixture_slot.expect("fixture initialized"), vcx)
}

#[gpui::test]
async fn default_arrangement_has_every_panel_open_and_docked(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|_, cx| {
        let area = f.ws.read(cx).dock_area().read(cx);
        assert!(area.has_dock(DockPlacement::Left));
        assert!(area.has_dock(DockPlacement::Right));
        assert!(area.has_dock(DockPlacement::Bottom));
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.grid.entity_id())),
            Some(DockPlacement::Center)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.styles.entity_id())),
            Some(DockPlacement::Left)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.qc.entity_id())),
            Some(DockPlacement::Right)
        );
    });
}

#[gpui::test]
async fn tabs_two_panels_and_docks_right_of_grid(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|window, cx| {
        let dock = f.ws.read(cx).dock_area().clone();
        let timing_entry = f.ws.read(cx).catalog().get(PANEL_TIMING).unwrap();
        let grid_id = PanelId::from(f.grid.entity_id());
        dock.update(cx, |area, cx| {
            dock_panel_right_of(
                area,
                Some(grid_id),
                &timing_entry,
                Some(px(260.0)),
                window,
                cx,
            );
        });
        assert_eq!(
            find_panel_placement(dock.read(cx), PanelId::from(f.timing.entity_id())),
            Some(DockPlacement::Center)
        );
    });
}

#[gpui::test]
async fn saved_layout_restores_and_corrupt_layout_keeps_live_one(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let saved = vcx.update(|_, cx| {
        f.qc.update(cx, |p, cx| {
            p.counter = 4;
            p.note = "saved-note".into();
            cx.notify();
        });
        DockWorkspace::save_layout_json(&f.ws, cx).unwrap()
    });

    vcx.update(|window, cx| {
        let dock = f.ws.read(cx).dock_area().clone();
        dock.update(cx, |area, cx| {
            area.remove_dock(DockPlacement::Left, window, cx);
        });
        assert!(!dock.read(cx).has_dock(DockPlacement::Left));
    });

    let bad_task = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json("{corrupt", false, None, window, cx)
        })
    });
    vcx.run_until_parked();
    let bad_outcome = bad_task.await.unwrap();
    assert!(matches!(bad_outcome, RestoreOutcome::Rejected { .. }));
    assert!(
        !vcx.update(|_, cx| f
            .ws
            .read(cx)
            .dock_area()
            .read(cx)
            .has_dock(DockPlacement::Left)),
        "corrupt layout with fallback_on_reject=false must leave the live layout intact"
    );

    let ok_task = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json(&saved, false, None, window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(matches!(
        ok_task.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));
    vcx.update(|_, cx| {
        assert!(
            f.ws.read(cx)
                .dock_area()
                .read(cx)
                .has_dock(DockPlacement::Left)
        );
        assert_eq!(f.qc.read(cx).counter, 4);
        assert_eq!(f.qc.read(cx).note, "saved-note");
    });
}

#[gpui::test]
async fn floats_and_redocks_preserving_live_entity_and_subscriptions(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let main_id = vcx.update(|window, _| window.window_handle().window_id().as_u64());
    let qc_id = f.qc.entity_id();

    vcx.update(|_, cx| {
        f.qc.update(cx, |p, cx| {
            p.counter = 7;
            cx.emit(Ping);
        });
    });
    vcx.run_until_parked();

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_QC_NOTES, window, cx));
    vcx.run_until_parked();
    let float_handle = tear_task.await.unwrap();
    let float_id = float_handle.window_id().as_u64();
    assert_ne!(float_id, main_id);

    let mut float_vcx = VisualTestContext::from_window(float_handle, cx);
    float_vcx.update(|window, cx| window.draw(cx).clear(cx));
    float_vcx.update(|_, cx| f.qc.update(cx, |_, cx| cx.emit(Ping)));
    float_vcx.run_until_parked();

    vcx.update(|window, cx| {
        assert_eq!(f.qc.read(cx).last_render_window, Some(float_id));
        assert_eq!(f.qc.read(cx).ping_windows, vec![main_id, float_id]);
        DockWorkspace::dock_back_panel(&f.ws, PANEL_QC_NOTES, window, cx).unwrap();
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));

    vcx.update(|_, cx| {
        let area = f.ws.read(cx).dock_area().read(cx);
        assert_eq!(
            find_panel_placement(area, PanelId::from(qc_id)),
            Some(DockPlacement::Right)
        );
        assert_eq!(f.qc.read(cx).counter, 7);
        f.qc.update(cx, |_, cx| cx.emit(Ping));
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(f.qc.read(cx).ping_windows, vec![main_id, float_id, main_id]);
    });
}

#[gpui::test]
async fn locked_layout_refuses_float_sidebar_moves_and_lock_while_floating(
    cx: &mut TestAppContext,
) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.set_locked(true, window, cx))
            .unwrap();
        assert!(f.ws.read(cx).is_locked(cx));

        let sb_err =
            f.ws.update(cx, |w, cx| {
                w.move_panel_to_sidebar(PANEL_STYLES, SideBarEdge::Left, window, cx)
            })
            .unwrap_err();
        assert!(matches!(sb_err, DockError::LayoutLocked));
    });

    let locked_tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_QC_NOTES, window, cx));
    assert!(matches!(locked_tear.await, Err(DockError::LayoutLocked)));

    vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.set_locked(false, window, cx))
            .unwrap();
    });
    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_QC_NOTES, window, cx));
    vcx.run_until_parked();
    let _ = tear_task.await.unwrap();

    vcx.update(|window, cx| {
        let lock_err =
            f.ws.update(cx, |w, cx| w.set_locked(true, window, cx))
                .unwrap_err();
        assert!(matches!(lock_err, DockError::FloatingPanelsOpen(1)));
    });
}

#[gpui::test]
async fn envelope_restore_reopens_floating_window_and_clamps_offscreen_bounds(
    cx: &mut TestAppContext,
) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_QC_NOTES, window, cx));
    vcx.run_until_parked();
    let _ = tear_task.await.unwrap();

    let mut env = vcx.update(|_, cx| DockWorkspace::capture_envelope(&f.ws, cx));
    assert_eq!(env.floating.len(), 1);
    env.floating[0].bounds = Some(SavedWindowBounds::Windowed {
        x: 4200.0,
        y: 2500.0,
        width: 480.0,
        height: 360.0,
    });
    let json = env.to_json().unwrap();

    vcx.update(|window, cx| {
        DockWorkspace::dock_back_panel(&f.ws, PANEL_QC_NOTES, window, cx).unwrap()
    });
    vcx.run_until_parked();

    let screen = Bounds {
        origin: point(px(0.0), px(0.0)),
        size: size(px(1280.0), px(800.0)),
    };
    let restore = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json(&json, false, Some(screen), window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(matches!(
        restore.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));

    vcx.update(|_, cx| {
        let host = f.ws.read(cx).floating_host().read(cx);
        assert!(host.is_floating(PANEL_QC_NOTES));
        let bounds = host.remembered_bounds(PANEL_QC_NOTES).unwrap().rect();
        assert!(bounds.0 >= 0.0 && bounds.0 + bounds.2 <= 1280.0);
        assert!(bounds.1 >= 0.0 && bounds.1 + bounds.3 <= 800.0);
    });
}

#[gpui::test]
async fn per_tab_layouts_swap_and_skip_identical_arrangement(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let initial_bounds = vcx.update(|window, _| window.window_bounds());

    let tab2 = vcx.update(|_, cx| {
        let live = DockWorkspace::capture_envelope(&f.ws, cx);
        f.ws.update(cx, |w, _| w.tabs_mut().open_tab(2, false, live))
    });
    let skip_task = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(tab2, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(
        skip_task.await.unwrap(),
        TabSwitchOutcome::SkippedIdenticalArrangement
    );

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_STYLES, window, cx));
    vcx.run_until_parked();
    let _ = tear_task.await.unwrap();

    let tab3 = vcx.update(|_, cx| {
        let live = DockWorkspace::capture_envelope(&f.ws, cx);
        f.ws.update(cx, |w, _| w.tabs_mut().open_tab(3, true, live))
    });
    let tl_task = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(tab3, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(tl_task.await.unwrap(), TabSwitchOutcome::SwappedLayout);

    vcx.update(|window, cx| {
        assert_eq!(window.window_bounds(), initial_bounds);
        assert!(
            !f.ws
                .read(cx)
                .dock_area()
                .read(cx)
                .has_dock(DockPlacement::Left)
        );
        assert_eq!(f.ws.read(cx).floating_host().read(cx).floating_count(), 0);
    });

    let back_task = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(tab2, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(back_task.await.unwrap(), TabSwitchOutcome::SwappedLayout);
    vcx.update(|_, cx| {
        assert!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_STYLES)
        );
    });
}

#[gpui::test]
async fn sidebars_narrow_swap_rtl_disallowed_core_and_live_entity_moves(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        assert!(!f.ws.read(cx).sidebars().left.open);
        assert!(f.ws.read(cx).sidebars().right.open);

        f.ws.update(cx, |w, _| {
            w.sidebars_mut().toggle(SideBarEdge::Left, 1400.0);
        });
        assert!(f.ws.read(cx).sidebars().left.open);
        assert!(!f.ws.read(cx).sidebars().right.open);

        let dock_before = f.ws.read(cx).dock_area().read(cx).dump(cx);
        f.ws.update(cx, |w, _| {
            w.sidebars_mut().swap();
            w.sidebars_mut().rtl = true;
        });
        assert_eq!(
            f.ws.read(cx).sidebars().visual_left_edge(),
            SideBarEdge::Right
        );
        assert_eq!(
            f.ws.read(cx).sidebars().visual_right_edge(),
            SideBarEdge::Left
        );
        assert_eq!(f.ws.read(cx).dock_area().read(cx).dump(cx), dock_before);

        let core_err =
            f.ws.update(cx, |w, cx| {
                w.move_panel_to_sidebar(PANEL_GRID, SideBarEdge::Left, window, cx)
            })
            .unwrap_err();
        assert!(matches!(core_err, DockError::SidebarDisallowed(_)));

        f.qc.update(cx, |p, _| p.counter = 11);
        f.ws.update(cx, |w, cx| {
            w.move_panel_to_sidebar(PANEL_QC_NOTES, SideBarEdge::Left, window, cx)
        })
        .unwrap();
        assert_eq!(
            find_panel_placement(
                f.ws.read(cx).dock_area().read(cx),
                PanelId::from(f.qc.entity_id())
            ),
            None
        );

        f.ws.update(cx, |w, cx| {
            w.move_panel_to_dock(PANEL_QC_NOTES, DockPlacement::Bottom, window, cx)
        })
        .unwrap();
        assert_eq!(
            find_panel_placement(
                f.ws.read(cx).dock_area().read(cx),
                PanelId::from(f.qc.entity_id())
            ),
            Some(DockPlacement::Bottom)
        );
        assert_eq!(f.qc.read(cx).counter, 11);
    });
}

#[gpui::test]
fn dock_palette_tracks_hikari_theme_variants(cx: &mut TestAppContext) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        hikari_theme::init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
        let dark = DockPalette::from_app(cx);

        hikari_theme::init(BuiltinTheme::Light, &ThemePicks::default(), cx);
        let light = DockPalette::from_app(cx);

        assert_ne!(dark.background, light.background);
        assert_eq!(dark.separator_thickness, px(1.0));
        assert_eq!(dark.sidebar_strip_height, px(35.0));
    });
}

#[test]
fn envelope_validation_and_file_form_helpers() {
    let mut env = WorkspaceEnvelope {
        version: ENVELOPE_SCHEMA_VERSION,
        preset: "editing".into(),
        saved_layout: Some("My Layout".into()),
        locked: true,
        dock: hikari_dock::DockAreaState {
            version: Some(1),
            center: PanelState::new(PANEL_GRID),
            left_dock: None,
            right_dock: None,
            bottom_dock: None,
        },
        floating: vec![FloatingPanelState {
            panel_name: PANEL_QC_NOTES.into(),
            last_placement: DockPlacement::Right,
            bounds: Some(SavedWindowBounds::Windowed {
                x: 500.0,
                y: 300.0,
                width: 480.0,
                height: 360.0,
            }),
            open: true,
            state: serde_json::Value::Null,
        }],
    };

    let json = env.to_compact_json().unwrap();
    let RestoreOutcome::Restored(restored) =
        WorkspaceEnvelope::parse_and_validate(&json, DEFAULT_MAX_PANELS)
    else {
        panic!("valid envelope should restore");
    };
    assert!(
        !restored.locked,
        "DK4: locked layout with open floating panel must normalize to unlocked"
    );

    let file_form = restored.for_file(point(px(100.0), px(50.0)));
    assert_eq!(
        file_form.floating[0].bounds.as_ref().unwrap().rect(),
        (400.0, 250.0, 480.0, 360.0)
    );
    let resolved = file_form.resolve_from_file(
        point(px(200.0), px(100.0)),
        Some(Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(800.0), px(600.0)),
        }),
    );
    let rect = resolved.floating[0].bounds.as_ref().unwrap().rect();
    assert_eq!(rect, (320.0, 240.0, 480.0, 360.0));

    env.floating.push(FloatingPanelState {
        panel_name: PANEL_GRID.into(),
        last_placement: DockPlacement::Center,
        bounds: None,
        open: true,
        state: serde_json::Value::Null,
    });
    assert!(env.validate(DEFAULT_MAX_PANELS).is_err());

    let clamped = clamp_window_to_available(
        Bounds {
            origin: point(px(-20.0), px(-19.0)),
            size: size(px(1280.0), px(800.0)),
        },
        Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1280.0), px(752.0)),
        },
    );
    assert_eq!(clamped.origin, point(px(0.0), px(0.0)));
    assert_eq!(clamped.size, size(px(1280.0), px(752.0)));
}

#[gpui::test]
async fn restores_multiple_floating_windows_independently(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear_qc =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_QC_NOTES, window, cx));
    vcx.run_until_parked();
    let _ = tear_qc.await.unwrap();

    let tear_styles =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_STYLES, window, cx));
    vcx.run_until_parked();
    let _ = tear_styles.await.unwrap();

    let saved = vcx.update(|_, cx| DockWorkspace::save_layout_json(&f.ws, cx).unwrap());

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| host.dock_all_in_window(window, cx))
            .unwrap();
        assert_eq!(host.read(cx).floating_count(), 0);
    });
    vcx.run_until_parked();

    let restore = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json(&saved, false, None, window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(matches!(
        restore.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        assert_eq!(host.read(cx).floating_count(), 2);
        assert!(host.read(cx).is_floating(PANEL_QC_NOTES));
        assert!(host.read(cx).is_floating(PANEL_STYLES));
        DockWorkspace::dock_back_panel(&f.ws, PANEL_QC_NOTES, window, cx).unwrap();
        assert_eq!(host.read(cx).floating_count(), 1);
        assert!(host.read(cx).is_floating(PANEL_STYLES));
    });
}

#[gpui::test]
async fn panel_catalog_remove_evicts_live_entry(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1200.0), px(800.0)));
    vcx.update(|_, cx| {
        let catalog = f.ws.read(cx).catalog().clone();
        assert!(catalog.contains(PANEL_QC_NOTES));
        let removed = catalog.remove(PANEL_QC_NOTES);
        assert!(removed.is_some());
        assert!(!catalog.contains(PANEL_QC_NOTES));
        assert!(catalog.remove(PANEL_QC_NOTES).is_none());
    });
}

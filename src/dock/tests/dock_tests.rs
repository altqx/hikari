#![forbid(unsafe_code)]

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use gpui_component::{Placement, Root};
use hikari_dock::{
    BasePanel, DEFAULT_MAX_PANELS, DockArea, DockError, DockLayout, DockPalette, DockPanelEntry,
    DockPanelMeta, DockPlacement, DockWorkspace, DropZone, ENVELOPE_SCHEMA_VERSION,
    FloatingPanelState, FloatingWindowConfig, InsertTarget, Panel, PanelCatalog, PanelEvent,
    PanelId, PanelInfo, PanelState, ResizeEdges, RestoreOutcome, SIDEBAR_MIN_WIDTH,
    SavedWindowBounds, ScreenRect, SideBarEdge, SideBarFrameState, TabSwitchOutcome,
    WorkspaceEnvelope, clamp_window_to_available, dock_panel_right_of, drop_keeps_its_group,
    find_panel_placement, groups_by_nearness, mostly_on_screens, register_catalog_panels,
    resized_from, whole_on_screen_at, whole_on_screens, window_catalog,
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
    video: Entity<TestPanel>,
    audio: Entity<TestPanel>,
    editor: Entity<TestPanel>,
    styles: Entity<TestPanel>,
    qc: Entity<TestPanel>,
    timing: Entity<TestPanel>,
    translation_json: String,
}

fn contains_panel_name(state: &PanelState, name: &str) -> bool {
    match state.info {
        PanelInfo::Panel(_) => state.panel_name == name,
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => state
            .children
            .iter()
            .any(|child| contains_panel_name(child, name)),
    }
}

fn has_horizontal_pair(state: &PanelState, left_panel: &str, right_panel: &str) -> bool {
    if matches!(state.info, PanelInfo::Stack { axis: 0, .. })
        && state.children.windows(2).any(|pair| {
            contains_panel_name(&pair[0], left_panel) && contains_panel_name(&pair[1], right_panel)
        })
    {
        return true;
    }
    state
        .children
        .iter()
        .any(|child| has_horizontal_pair(child, left_panel, right_panel))
}

fn find_tabs_group<'a>(
    state: &'a PanelState,
    panel_a: &str,
    panel_b: &str,
) -> Option<(usize, Vec<&'a str>)> {
    if let PanelInfo::Tabs { active_index } = state.info {
        let names: Vec<&str> = state
            .children
            .iter()
            .map(|c| c.panel_name.as_str())
            .collect();
        if names.contains(&panel_a) && names.contains(&panel_b) {
            return Some((active_index, names));
        }
    }
    state
        .children
        .iter()
        .find_map(|child| find_tabs_group(child, panel_a, panel_b))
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
        let translation_json = translation_preset.to_json().unwrap();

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
            video,
            audio,
            editor,
            styles,
            qc,
            timing,
            translation_json,
        });
        Root::new(ws, window, cx)
    });

    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    (fixture_slot.expect("fixture initialized"), vcx)
}

// parity: DockingQualification::defaultArrangementHasEveryPanelOpenAndDocked
#[gpui::test]
async fn default_arrangement_has_every_panel_open_and_docked(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|_, cx| {
        let area = f.ws.read(cx).dock_area().read(cx);
        assert!(area.has_dock(DockPlacement::Left));
        assert!(area.has_dock(DockPlacement::Right));
        assert!(area.has_dock(DockPlacement::Bottom));
        assert_eq!(f.ws.read(cx).floating_host().read(cx).floating_count(), 0);
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.grid.entity_id())),
            Some(DockPlacement::Center)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.video.entity_id())),
            Some(DockPlacement::Center)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.audio.entity_id())),
            Some(DockPlacement::Center)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.editor.entity_id())),
            Some(DockPlacement::Bottom)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.styles.entity_id())),
            Some(DockPlacement::Left)
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.qc.entity_id())),
            Some(DockPlacement::Right)
        );

        let json = DockWorkspace::save_layout_json(&f.ws, cx).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(parsed.is_object());
        for name in [
            PANEL_VIDEO,
            PANEL_AUDIO,
            PANEL_EDITOR,
            PANEL_GRID,
            PANEL_STYLES,
            PANEL_QC_NOTES,
        ] {
            assert!(json.contains(name), "layout JSON missing {name}");
        }
    });
}

// parity: TabLayoutsTest::aPanelWithoutAPlaceOpensRightOfTheGrid
#[gpui::test]
async fn opens_panel_without_place_right_of_grid(cx: &mut TestAppContext) {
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
        let center = dock.read(cx).dump(cx).center;
        assert!(
            has_horizontal_pair(&center, PANEL_GRID, PANEL_TIMING),
            "expected {PANEL_TIMING} split immediately right of {PANEL_GRID}"
        );

        let agent_entry = f.ws.read(cx).catalog().get(PANEL_AGENT).unwrap();
        dock.update(cx, |area, cx| {
            dock_panel_right_of(area, None, &agent_entry, Some(px(240.0)), window, cx);
        });
        assert_eq!(
            find_panel_placement(dock.read(cx), agent_entry.panel_id(cx)),
            Some(DockPlacement::Right)
        );
    });
}

// parity: DockingQualification::tabsTwoPanels
#[gpui::test]
async fn tabs_two_panels_and_switches_active_tab(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|window, cx| {
        let dock = f.ws.read(cx).dock_area().clone();
        let grid_id = PanelId::from(f.grid.entity_id());
        let video_id = PanelId::from(f.video.entity_id());
        let grid_node = dock
            .read(cx)
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(grid_id))
            .expect("grid node present");

        dock.update(cx, |area, cx| {
            area.move_panel(
                video_id,
                InsertTarget::Tabs {
                    node: grid_node,
                    ix: None,
                    activate: false,
                },
                window,
                cx,
            );
            area.select_panel(video_id, window, cx);
        });

        let area = dock.read(cx);
        let tree = area.layout(DockPlacement::Center).unwrap();
        assert_eq!(
            tree.find_panel_node(video_id),
            tree.find_panel_node(grid_id)
        );
        let center = area.dump(cx).center;
        let (active_ix, names) =
            find_tabs_group(&center, PANEL_GRID, PANEL_VIDEO).expect("Grid and Video tabbed");
        assert_eq!(names[active_ix], PANEL_VIDEO);
    });
}

// parity: DockingQualification::movesADockedPanel
#[gpui::test]
async fn moves_docked_panel_to_split_and_then_tabs_it(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|window, cx| {
        let dock = f.ws.read(cx).dock_area().clone();
        let grid_id = PanelId::from(f.grid.entity_id());
        let audio_id = PanelId::from(f.audio.entity_id());
        let grid_node = dock
            .read(cx)
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(grid_id))
            .expect("grid node present");

        dock.update(cx, |area, cx| {
            area.move_panel(
                audio_id,
                InsertTarget::Split {
                    node: grid_node,
                    placement: Placement::Left,
                    size: None,
                },
                window,
                cx,
            );
        });
        let split_center = dock.read(cx).dump(cx).center;
        assert!(
            has_horizontal_pair(&split_center, PANEL_AUDIO, PANEL_GRID),
            "expected Audio split to the left of Grid"
        );

        let updated_grid_node = dock
            .read(cx)
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(grid_id))
            .expect("grid node after split");
        dock.update(cx, |area, cx| {
            area.move_panel(
                audio_id,
                InsertTarget::Tabs {
                    node: updated_grid_node,
                    ix: None,
                    activate: true,
                },
                window,
                cx,
            );
        });
        let tabbed_center = dock.read(cx).dump(cx).center;
        assert!(find_tabs_group(&tabbed_center, PANEL_GRID, PANEL_AUDIO).is_some());
    });
}

// parity: DockingQualification::closesAndReopensWithoutLosingTheGuest
#[gpui::test]
async fn closes_and_reopens_panel_without_losing_live_state(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|window, cx| {
        f.editor.update(cx, |p, _| {
            p.counter = 42;
            p.note = "draft survives".into();
        });
        let dock = f.ws.read(cx).dock_area().clone();
        let editor_entry = f.ws.read(cx).catalog().get(PANEL_EDITOR).unwrap();
        let editor_id = PanelId::from(f.editor.entity_id());

        dock.update(cx, |area, cx| {
            editor_entry.remove_from_dock(area, window, cx);
        });
        assert_eq!(find_panel_placement(dock.read(cx), editor_id), None);

        dock.update(cx, |area, cx| {
            area.add_panel_view(
                editor_entry.panel_view(),
                DockPlacement::Bottom,
                None,
                window,
                cx,
            );
        });
        assert_eq!(
            find_panel_placement(dock.read(cx), editor_id),
            Some(DockPlacement::Bottom)
        );
        assert_eq!(f.editor.read(cx).counter, 42);
        assert_eq!(f.editor.read(cx).note, "draft survives");
    });
}

// parity: DockingQualification::savedLayoutRestores
// parity: DockingQualification::corruptLayoutIsRefusedAndTheLiveOneStays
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

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_QC_NOTES, window, cx));
    vcx.run_until_parked();
    let _ = tear_task.await.unwrap();

    vcx.update(|window, cx| {
        let dock = f.ws.read(cx).dock_area().clone();
        dock.update(cx, |area, cx| {
            area.remove_dock(DockPlacement::Left, window, cx);
        });
        assert!(!dock.read(cx).has_dock(DockPlacement::Left));
        assert!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_QC_NOTES)
        );
    });

    for bad in ["{corrupt", r#"{"version": 9999, "preset": "editing"}"#] {
        let bad_task = vcx.update(|window, cx| {
            f.ws.update(cx, |w, cx| {
                w.restore_layout_json(bad, false, None, window, cx)
            })
        });
        vcx.run_until_parked();
        let bad_outcome = bad_task.await.unwrap();
        assert!(matches!(bad_outcome, RestoreOutcome::Rejected { .. }));
        vcx.update(|_, cx| {
            assert!(
                !f.ws
                    .read(cx)
                    .dock_area()
                    .read(cx)
                    .has_dock(DockPlacement::Left),
                "corrupt layout with fallback_on_reject=false must leave the live layout intact"
            );
            assert!(
                f.ws.read(cx)
                    .floating_host()
                    .read(cx)
                    .is_floating(PANEL_QC_NOTES)
            );
        });
    }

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
        assert_eq!(f.ws.read(cx).floating_host().read(cx).floating_count(), 0);
        assert_eq!(f.qc.read(cx).counter, 4);
        assert_eq!(f.qc.read(cx).note, "saved-note");
    });
}

// parity: DockingQualification::floatsAndRedocks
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

// parity: SideBarsShellTests::lockLayoutKeepsPanelsInTheirSideBar
#[gpui::test]
async fn locked_layout_refuses_float_sidebar_moves_and_lock_while_floating(
    cx: &mut TestAppContext,
) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        let sidebars_before = f.ws.read(cx).sidebars().clone();
        f.ws.update(cx, |w, cx| w.set_locked(true, window, cx))
            .unwrap();
        assert!(f.ws.read(cx).is_locked(cx));

        let sb_err =
            f.ws.update(cx, |w, cx| {
                w.move_panel_to_sidebar(PANEL_STYLES, SideBarEdge::Left, window, cx)
            })
            .unwrap_err();
        assert!(matches!(sb_err, DockError::LayoutLocked));

        let out_err =
            f.ws.update(cx, |w, cx| {
                w.move_panel_to_dock(PANEL_EXPLORER, DockPlacement::Right, window, cx)
            })
            .unwrap_err();
        assert!(matches!(out_err, DockError::LayoutLocked));
        assert_eq!(f.ws.read(cx).sidebars(), &sidebars_before);

        f.ws.update(cx, |w, _| {
            w.sidebars_mut()
                .click_icon(SideBarEdge::Left, PANEL_REVIEW, 2200.0);
        });
        assert_eq!(
            f.ws.read(cx).sidebars().left.active.as_deref(),
            Some(PANEL_REVIEW)
        );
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

// parity: DockingQualification::floatingPanelComesBackWholeWhenItsScreenGoesAway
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

// parity: TabLayoutsTest::switchingTabsSwapsTheirArrangements
// parity: TabLayoutsTest::tabsThatLookTheSameLeaveThePanelsAlone
#[gpui::test]
async fn per_tab_layouts_swap_and_skip_identical_arrangement(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let initial_bounds = vcx.update(|window, _| window.window_bounds());

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_STYLES, window, cx));
    vcx.run_until_parked();
    let float_before = tear_task.await.unwrap().window_id();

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
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .floating_window(PANEL_STYLES)
                .map(|w| w.window_id()),
            Some(float_before)
        );
    });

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

// parity: TabLayoutsTest::aTranslationFileStartsWithTheTranslationPreset
#[gpui::test]
async fn translation_tab_starts_with_translation_preset(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_STYLES, window, cx));
    vcx.run_until_parked();
    let _ = tear_task.await.unwrap();

    let tl_tab = vcx.update(|_, cx| {
        let live = DockWorkspace::capture_envelope(&f.ws, cx);
        f.ws.update(cx, |w, _| w.tabs_mut().open_tab(2, true, live))
    });
    let switch_tl = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(tl_tab, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(switch_tl.await.unwrap(), TabSwitchOutcome::SwappedLayout);

    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "translation"
        );
        assert!(
            !f.ws
                .read(cx)
                .dock_area()
                .read(cx)
                .has_dock(DockPlacement::Left)
        );
        assert_eq!(f.ws.read(cx).floating_host().read(cx).floating_count(), 0);
    });

    let inherited_tab = vcx.update(|_, cx| {
        let live = DockWorkspace::capture_envelope(&f.ws, cx);
        f.ws.update(cx, |w, _| w.tabs_mut().open_tab(3, false, live))
    });
    let switch_inherited = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(inherited_tab, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(
        switch_inherited.await.unwrap(),
        TabSwitchOutcome::SkippedIdenticalArrangement
    );
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "translation"
        );
    });

    let back_tab0 =
        vcx.update(|window, cx| f.ws.update(cx, |w, cx| w.switch_tab(0, None, window, cx)));
    vcx.run_until_parked();
    assert_eq!(back_tab0.await.unwrap(), TabSwitchOutcome::SwappedLayout);
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "editing"
        );
        assert!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_STYLES)
        );
    });
}

// parity: TabLayoutsTest::aBackgroundTabCopiesTheArrangementItOpenedWith
#[gpui::test]
async fn background_tab_copies_arrangement_it_opened_with(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_STYLES, window, cx));
    vcx.run_until_parked();
    let _ = tear_task.await.unwrap();

    let bg_tab = vcx.update(|_, cx| {
        let live = DockWorkspace::capture_envelope(&f.ws, cx);
        let idx =
            f.ws.update(cx, |w, _| w.tabs_mut().open_tab(2, false, live));
        assert_eq!(f.ws.read(cx).tabs().active_index(), 0);
        idx
    });

    let apply_tl = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json(&f.translation_json, false, None, window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(matches!(
        apply_tl.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));
    vcx.update(|_, cx| {
        assert_eq!(f.ws.read(cx).floating_host().read(cx).floating_count(), 0);
    });

    let switch_bg = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(bg_tab, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(switch_bg.await.unwrap(), TabSwitchOutcome::SwappedLayout);
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "editing"
        );
        assert!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_STYLES)
        );
    });
}

// parity: TabLayoutsTest::presetsChangeTheCurrentTabOnly
#[gpui::test]
async fn presets_change_current_tab_only(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tab1 = vcx.update(|_, cx| {
        let live = DockWorkspace::capture_envelope(&f.ws, cx);
        f.ws.update(cx, |w, _| w.tabs_mut().open_tab(2, false, live))
    });
    let to_tab1 = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(tab1, None, window, cx))
    });
    vcx.run_until_parked();
    let _ = to_tab1.await.unwrap();

    let apply_tl = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json(&f.translation_json, false, None, window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(matches!(
        apply_tl.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "translation"
        );
        assert!(
            !f.ws
                .read(cx)
                .dock_area()
                .read(cx)
                .has_dock(DockPlacement::Left)
        );
    });

    let to_tab0 =
        vcx.update(|window, cx| f.ws.update(cx, |w, cx| w.switch_tab(0, None, window, cx)));
    vcx.run_until_parked();
    assert_eq!(to_tab0.await.unwrap(), TabSwitchOutcome::SwappedLayout);
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "editing"
        );
        assert!(
            f.ws.read(cx)
                .dock_area()
                .read(cx)
                .has_dock(DockPlacement::Left)
        );
    });

    let back_tab1 = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.switch_tab(tab1, None, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(back_tab1.await.unwrap(), TabSwitchOutcome::SwappedLayout);
    vcx.update(|_, cx| {
        assert_eq!(
            f.ws.read(cx).tabs().active_tab().arrangement.preset,
            "translation"
        );
        assert!(
            !f.ws
                .read(cx)
                .dock_area()
                .read(cx)
                .has_dock(DockPlacement::Left)
        );
    });
}

// parity: SideBarsShellTests::aPanelMovesOutOfTheSideBarAndBack
// parity: SideBarsShellTests::theMiddlePanelsNeverGoInASideBar
// parity: SideBarsShellTests::swapPutsTheAiSideBarOnTheOtherEdge
// parity: SideBarsShellTests::aScreenTooNarrowForBothShowsOneSideBarAtATime
#[gpui::test]
async fn sidebars_narrow_swap_rtl_disallowed_core_and_live_entity_moves(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        assert!(!f.ws.read(cx).sidebars().left.open);
        assert!(f.ws.read(cx).sidebars().right.open);

        f.ws.update(cx, |w, _| {
            w.sidebars_mut().toggle(SideBarEdge::Left, 1280.0);
        });
        assert!(f.ws.read(cx).sidebars().left.open);
        assert!(!f.ws.read(cx).sidebars().right.open);

        f.ws.update(cx, |w, _| {
            w.sidebars_mut()
                .click_icon(SideBarEdge::Right, PANEL_EXPLORER, 1280.0);
        });
        assert!(f.ws.read(cx).sidebars().right.open);
        assert!(!f.ws.read(cx).sidebars().left.open);

        let dock_before = f.ws.read(cx).dock_area().read(cx).dump(cx);
        f.ws.update(cx, |w, _| {
            w.sidebars_mut().swap();
        });
        assert!(!f.ws.read(cx).sidebars().ai_on_start);
        assert_eq!(
            f.ws.read(cx).sidebars().contains_panel(PANEL_AGENT),
            Some(SideBarEdge::Right)
        );
        assert_eq!(
            f.ws.read(cx).sidebars().contains_panel(PANEL_EXPLORER),
            Some(SideBarEdge::Left)
        );
        f.ws.update(cx, |w, _| {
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

// parity: SideBarsShellTests::theToolsSideBarStartsOnTheRightWithItsPanels
#[gpui::test]
async fn tools_sidebar_starts_on_right_with_its_panels(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    vcx.update(|_, cx| {
        let sb = f.ws.read(cx).sidebars();
        assert!(sb.right.open);
        assert!(!sb.left.open);
        assert_eq!(sb.right.panels, vec![PANEL_EXPLORER.to_string()]);
        assert_eq!(sb.right.active.as_deref(), Some(PANEL_EXPLORER));
        let explorer = f.ws.read(cx).catalog().get(PANEL_EXPLORER).unwrap();
        assert_eq!(
            find_panel_placement(f.ws.read(cx).dock_area().read(cx), explorer.panel_id(cx)),
            None
        );
    });

    let wide = SideBarFrameState::with_defaults(
        &[PANEL_AGENT, PANEL_REVIEW],
        &[PANEL_EXPLORER, PANEL_TIMING],
        2200.0,
    );
    assert!(wide.left.open && wide.right.open);
    assert_eq!(wide.right.panels, vec![PANEL_EXPLORER, PANEL_TIMING]);
}

// parity: SideBarsShellTests::anIconShowsItsPanelAndTheShownOneHidesTheSideBar
#[test]
fn sidebar_icon_shows_panel_and_second_click_hides_sidebar() {
    let mut sb =
        SideBarFrameState::with_defaults(&[PANEL_AGENT], &[PANEL_EXPLORER, PANEL_TIMING], 1400.0);
    assert!(sb.right.open);
    assert_eq!(sb.right.active.as_deref(), Some(PANEL_EXPLORER));

    sb.click_icon(SideBarEdge::Right, PANEL_TIMING, 1400.0);
    assert!(sb.right.open);
    assert_eq!(sb.right.active.as_deref(), Some(PANEL_TIMING));

    sb.click_icon(SideBarEdge::Right, PANEL_TIMING, 1400.0);
    assert!(!sb.right.open);

    sb.click_icon(SideBarEdge::Right, PANEL_TIMING, 1400.0);
    assert!(sb.right.open);
    assert_eq!(sb.right.active.as_deref(), Some(PANEL_TIMING));
}

// parity: SideBarsShellTests::theToggleCommandsHideAndShowEachSideBar
#[test]
fn toggle_commands_hide_and_show_each_sidebar() {
    let mut sb = SideBarFrameState::with_defaults(&[PANEL_AGENT], &[PANEL_EXPLORER], 2200.0);
    assert!(sb.left.open && sb.right.open);
    assert_eq!(sb.open_min_width(), SIDEBAR_MIN_WIDTH * 2.0);

    sb.toggle(SideBarEdge::Right, 2200.0);
    assert!(!sb.right.open && sb.left.open);
    assert_eq!(sb.open_min_width(), SIDEBAR_MIN_WIDTH);

    sb.toggle(SideBarEdge::Right, 2200.0);
    assert!(sb.right.open && sb.left.open);

    sb.toggle(SideBarEdge::Left, 2200.0);
    assert!(!sb.left.open && sb.right.open);
    sb.toggle(SideBarEdge::Left, 2200.0);
    assert!(sb.left.open && sb.right.open);
}

// parity: SideBarsShellTests::aDraggedEdgeBelowTheMinimumHidesTheSideBar
#[test]
fn dragged_sidebar_below_minimum_hides_and_keeps_last_width() {
    let mut sb = SideBarFrameState::with_defaults(&[PANEL_AGENT], &[PANEL_EXPLORER], 1400.0);
    sb.right.resize_or_collapse(400.0);
    assert!(sb.right.open);
    assert_eq!(sb.right.width, 400.0);

    sb.right.resize_or_collapse(100.0);
    assert!(!sb.right.open);
    assert_eq!(sb.right.width, 400.0);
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

// parity: DockingQualification::aResizeKeepsTheMinimumSize
#[test]
fn resize_keeps_the_minimum_size() {
    let from = ScreenRect::new(100, 100, 400, 300);

    assert_eq!(
        resized_from(
            from,
            ResizeEdges::RIGHT | ResizeEdges::BOTTOM,
            -1000,
            -1000,
            200,
            120
        ),
        ScreenRect::new(100, 100, 200, 120)
    );
    assert_eq!(
        resized_from(
            from,
            ResizeEdges::LEFT | ResizeEdges::TOP,
            1000,
            1000,
            200,
            120
        ),
        ScreenRect::new(300, 280, 200, 120)
    );
    assert_eq!(
        resized_from(from, ResizeEdges::LEFT, -50, 999, 200, 120),
        ScreenRect::new(50, 100, 450, 300)
    );
    assert_eq!(
        resized_from(from, ResizeEdges::TOP, 0, 40, 0, 0),
        ScreenRect::new(100, 140, 400, 260)
    );
}

// parity: DockingQualification::aDropBesideOrIntoTheGroupItEmptiesIsRefused
#[test]
fn drop_beside_or_into_the_group_it_empties_is_refused() {
    let alone = [PANEL_VIDEO];
    let pair = [PANEL_VIDEO, PANEL_AUDIO];
    let other = [PANEL_AUDIO];

    for zone in [
        DropZone::InnerLeft,
        DropZone::InnerRight,
        DropZone::InnerTop,
        DropZone::InnerBottom,
        DropZone::InnerCenter,
    ] {
        assert!(!drop_keeps_its_group(zone, &alone, &alone));
        assert!(!drop_keeps_its_group(zone, &pair, &pair));
        assert!(drop_keeps_its_group(zone, &alone, &pair));
        assert!(drop_keeps_its_group(zone, &other, &alone));
    }

    for zone in [
        DropZone::OuterLeft,
        DropZone::OuterRight,
        DropZone::OuterTop,
        DropZone::OuterBottom,
    ] {
        assert!(drop_keeps_its_group(zone, &alone, &alone));
    }
}

// parity: ShellWindowsTest::groupsByNearnessPutsTheLongestSharedEdgeFirstThenTheLargest
#[test]
fn groups_by_nearness_puts_longest_shared_edge_first_then_largest() {
    let row = ScreenRect::new(0, 600, 1000, 100);
    assert_eq!(
        groups_by_nearness(
            row,
            &[
                ScreenRect::new(601, 0, 399, 599),
                ScreenRect::new(0, 0, 600, 599),
            ],
        ),
        vec![1, 0]
    );
    assert_eq!(
        groups_by_nearness(
            row,
            &[
                ScreenRect::new(0, 0, 500, 599),
                ScreenRect::new(500, 0, 500, 599),
            ],
        ),
        vec![0, 1]
    );

    let col = ScreenRect::new(800, 0, 200, 600);
    assert_eq!(
        groups_by_nearness(
            col,
            &[
                ScreenRect::new(0, 0, 400, 600),
                ScreenRect::new(0, 0, 799, 600),
            ],
        ),
        vec![1, 0]
    );
    assert_eq!(
        groups_by_nearness(
            col,
            &[
                ScreenRect::new(0, 0, 100, 100),
                ScreenRect::new(0, 700, 300, 300),
                ScreenRect::new(0, 0, 799, 50),
            ],
        ),
        vec![2, 1, 0]
    );
    assert_eq!(
        groups_by_nearness(
            col,
            &[
                ScreenRect::new(0, 0, 100, 100),
                ScreenRect::new(0, 700, 100, 100),
            ],
        ),
        vec![0, 1]
    );
    assert!(groups_by_nearness(col, &[]).is_empty());
}

// parity: ShellWindowsTest::wholeOnScreensMovesAFrameWholeOntoTheScreenItMostlyOverlaps
#[test]
fn whole_on_screens_moves_frame_onto_most_overlapped_screen() {
    let left = ScreenRect::new(0, 0, 1600, 1000);
    let right = ScreenRect::new(1600, 0, 1600, 1000);
    let fallback = ScreenRect::new(0, 0, 1024, 768);

    assert_eq!(
        whole_on_screens(
            ScreenRect::new(100, 100, 800, 600),
            &[left, right],
            fallback
        ),
        ScreenRect::new(100, 100, 800, 600)
    );
    assert_eq!(
        whole_on_screens(ScreenRect::new(1473, 40, 1280, 800), &[left], fallback),
        ScreenRect::new(320, 40, 1280, 800)
    );
    assert_eq!(
        whole_on_screens(
            ScreenRect::new(1400, 40, 800, 600),
            &[left, right],
            fallback
        ),
        ScreenRect::new(1600, 40, 800, 600)
    );
    assert_eq!(
        whole_on_screens(ScreenRect::new(5000, 40, 1280, 800), &[left], fallback),
        ScreenRect::new(0, 0, 1024, 768)
    );
    assert_eq!(
        whole_on_screens(ScreenRect::new(-100, 900, 2000, 1200), &[left], fallback),
        ScreenRect::new(0, 0, 1600, 1000)
    );
}

// parity: ShellWindowsTest::wholeOnScreenAtMovesAFrameWholeOntoTheScreenHoldingThePoint
#[test]
fn whole_on_screen_at_moves_frame_onto_screen_holding_point() {
    let primary = ScreenRect::new(0, 0, 1024, 768);
    let second = ScreenRect::new(1024, 0, 1024, 768);
    let both = [primary, second];

    assert_eq!(
        whole_on_screen_at(
            ScreenRect::new(870, 580, 877, 720),
            (900, 600),
            &both,
            primary
        ),
        ScreenRect::new(147, 48, 877, 720)
    );
    assert_eq!(
        whole_on_screen_at(
            ScreenRect::new(100, 40, 800, 600),
            (130, 60),
            &both,
            primary
        ),
        ScreenRect::new(100, 40, 800, 600)
    );
    assert_eq!(
        whole_on_screen_at(
            ScreenRect::new(1000, 100, 800, 600),
            (1100, 150),
            &both,
            primary
        ),
        ScreenRect::new(1024, 100, 800, 600)
    );
    assert_eq!(
        whole_on_screen_at(
            ScreenRect::new(100, 100, 2000, 1000),
            (200, 200),
            &both,
            primary
        ),
        ScreenRect::new(0, 0, 1024, 768)
    );
    assert_eq!(
        whole_on_screen_at(
            ScreenRect::new(5000, 40, 800, 600),
            (5050, 50),
            &both,
            primary
        ),
        ScreenRect::new(224, 40, 800, 600)
    );
}

// parity: ShellWindowsTest::mostlyOnScreensKeepsAFrameHalfOnTheScreensAndMovesAMostlyGoneOne
#[test]
fn mostly_on_screens_keeps_half_on_frame_and_moves_mostly_gone_one() {
    let left = ScreenRect::new(0, 0, 1600, 1000);
    let fallback = ScreenRect::new(0, 0, 1024, 768);

    assert_eq!(
        mostly_on_screens(ScreenRect::new(30, 60, 1700, 650), &[left], fallback),
        ScreenRect::new(30, 60, 1700, 650)
    );
    assert_eq!(
        mostly_on_screens(ScreenRect::new(1000, 60, 1200, 650), &[left], fallback),
        ScreenRect::new(1000, 60, 1200, 650)
    );
    assert_eq!(
        mostly_on_screens(ScreenRect::new(1473, 40, 1280, 800), &[left], fallback),
        ScreenRect::new(320, 40, 1280, 800)
    );
    assert_eq!(
        mostly_on_screens(ScreenRect::new(5000, 40, 1280, 800), &[left], fallback),
        ScreenRect::new(0, 0, 1024, 768)
    );
}

// parity: ShellWindowsTest::eachWindowFloatsAndDocksItsOwnPanels
#[gpui::test]
async fn each_window_floats_and_docks_its_own_panels(cx: &mut TestAppContext) {
    let (f1, mut vcx1) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let (f2, mut vcx2) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let win1_id = vcx1.update(|window, _| window.window_handle().window_id());
    let win2_id = vcx2.update(|window, _| window.window_handle().window_id());
    assert_ne!(win1_id, win2_id);
    assert_ne!(f1.video.entity_id(), f2.video.entity_id());

    let tear2 =
        vcx2.update(|window, cx| DockWorkspace::tear_out_panel(&f2.ws, PANEL_VIDEO, window, cx));
    vcx2.run_until_parked();
    let float2 = tear2.await.unwrap();
    assert_ne!(float2.window_id(), win1_id);
    assert_ne!(float2.window_id(), win2_id);

    vcx1.update(|_, cx| {
        assert_eq!(f1.ws.read(cx).floating_host().read(cx).floating_count(), 0);
        assert_eq!(
            find_panel_placement(
                f1.ws.read(cx).dock_area().read(cx),
                PanelId::from(f1.video.entity_id())
            ),
            Some(DockPlacement::Center)
        );
    });
    vcx2.update(|_, cx| {
        assert!(
            f2.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_VIDEO)
        );
        assert_eq!(
            find_panel_placement(
                f2.ws.read(cx).dock_area().read(cx),
                PanelId::from(f2.video.entity_id())
            ),
            None
        );
    });

    let restore1 = vcx1.update(|window, cx| {
        f1.ws.update(cx, |w, cx| {
            w.restore_layout_json(&f1.translation_json, false, None, window, cx)
        })
    });
    vcx1.run_until_parked();
    assert!(matches!(
        restore1.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));
    vcx1.update(|_, cx| {
        assert_eq!(
            find_panel_placement(
                f1.ws.read(cx).dock_area().read(cx),
                PanelId::from(f1.grid.entity_id())
            ),
            Some(DockPlacement::Center),
            "window 1 restore must resolve window 1's own panel entities"
        );
    });

    vcx2.update(|window, cx| {
        DockWorkspace::dock_back_panel(&f2.ws, PANEL_VIDEO, window, cx).unwrap();
    });
    vcx2.run_until_parked();
    vcx2.update(|_, cx| {
        assert_eq!(f2.ws.read(cx).floating_host().read(cx).floating_count(), 0);
        assert_eq!(
            find_panel_placement(
                f2.ws.read(cx).dock_area().read(cx),
                PanelId::from(f2.video.entity_id())
            ),
            Some(DockPlacement::Center)
        );
    });
}

// parity: ShellWindowsTest::aClosedWindowLeavesNoneOfItsPanels
#[gpui::test]
async fn closed_window_leaves_none_of_its_panels(cx: &mut TestAppContext) {
    let (f1, mut vcx1) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let (f2, mut vcx2) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let win1_id = vcx1.update(|window, _| window.window_handle().window_id());
    let win2_id = vcx2.update(|window, _| window.window_handle().window_id());

    let tear2 =
        vcx2.update(|window, cx| DockWorkspace::tear_out_panel(&f2.ws, PANEL_QC_NOTES, window, cx));
    vcx2.run_until_parked();
    let float2 = tear2.await.unwrap();

    let (catalog2, weak_ws2, weak_qc2) = vcx2.update(|_, cx| {
        assert!(window_catalog(win2_id, cx).is_some());
        assert!(
            f2.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_QC_NOTES)
        );
        (
            f2.ws.read(cx).catalog().clone(),
            f2.ws.downgrade(),
            f2.qc.downgrade(),
        )
    });

    drop(f2);
    vcx2.update(|window, _| window.remove_window());
    drop(vcx2);
    vcx1.run_until_parked();

    vcx1.update(|_, cx| {
        assert!(
            weak_ws2.upgrade().is_none(),
            "closed window's DockWorkspace must be released"
        );
        assert!(
            weak_qc2.upgrade().is_none(),
            "closed window's floating panel must be released"
        );
        assert!(
            float2.update(cx, |_, _, _| ()).is_err(),
            "closed window's floating window must be closed"
        );
        assert!(
            catalog2.names().is_empty(),
            "closed window's catalog must be cleared"
        );
        assert!(
            window_catalog(win2_id, cx).is_none(),
            "closed window must unregister its window catalog"
        );
        assert!(
            window_catalog(win1_id, cx).is_some(),
            "remaining window must keep its window catalog"
        );
        assert_eq!(
            find_panel_placement(
                f1.ws.read(cx).dock_area().read(cx),
                PanelId::from(f1.grid.entity_id())
            ),
            Some(DockPlacement::Center)
        );
    });
}

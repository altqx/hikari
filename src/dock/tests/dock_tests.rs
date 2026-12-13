#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, CursorStyle, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use gpui_component::{Placement, Root};
use hikari_dock::{
    BasePanel, DEFAULT_MAX_PANELS, DOCK_HEADER_HEIGHT, DOCK_MENU_BUTTON_SIZE, DOCK_MENU_INSET,
    DOCK_SEPARATOR_HANDLE_EXTENT, DOCK_SEPARATOR_THICKNESS, DockArea, DockError, DockLayout,
    DockPalette, DockPanelEntry, DockPanelMeta, DockPlacement, DockWorkspace, DockWorkspaceEvent,
    DropZone, ENVELOPE_SCHEMA_VERSION, FLOATING_RESIZE_GRIPS, FloatingHeaderHit,
    FloatingPanelState, FloatingWindowConfig, FloatingWindowMenuAction, HeaderFocusDirection,
    HeaderFocusTarget, HeaderMode, InsertTarget, MenuTrigger, Panel, PanelCatalog, PanelEvent,
    PanelHeaderDescriptor, PanelId, PanelInfo, PanelState, ResizeEdges, RestoreOutcome,
    SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MIN_WIDTH, SavedWindowBounds, ScreenRect, SeparatorCursor,
    SeparatorHit, SeparatorOrientation, SeparatorSegment, SideBarEdge, SideBarFrameState,
    TabMeasurement, TabSwitchOutcome, ToolbarSpec, WorkspaceEnvelope, clamp_window_to_available,
    compute_group_header_layout, dock_panel_right_of, drag_separator_hit, drop_keeps_its_group,
    find_panel_placement, groups_by_nearness, hit_test_floating_header, hit_test_separators,
    mostly_on_screens, register_catalog_panels, resized_from, step_header_focus,
    whole_on_screen_at, whole_on_screens, window_catalog,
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
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .child(self.title.clone())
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

fn has_vertical_pair(state: &PanelState, top_panel: &str, bottom_panel: &str) -> bool {
    if matches!(state.info, PanelInfo::Stack { axis: 1, .. })
        && state.children.windows(2).any(|pair| {
            contains_panel_name(&pair[0], top_panel) && contains_panel_name(&pair[1], bottom_panel)
        })
    {
        return true;
    }
    state
        .children
        .iter()
        .any(|child| has_vertical_pair(child, top_panel, bottom_panel))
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

// parity: DockingQualification::oneHeaderRowPerGroup
#[gpui::test]
async fn one_header_row_per_group(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.set_panel_header(
                PANEL_GRID,
                PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("gridToolbar", 96.0)),
                cx,
            );
        });

        let video_hdr =
            f.ws.read(cx)
                .group_header_layout(PANEL_VIDEO, 400.0, cx)
                .expect("video group layout");
        assert_eq!(video_hdr.mode, HeaderMode::Title);
        assert_eq!(video_hdr.header_height, DOCK_HEADER_HEIGHT);
        assert_eq!(video_hdr.body_y, DOCK_HEADER_HEIGHT);
        assert_eq!(video_hdr.menu_button_width, DOCK_MENU_BUTTON_SIZE);
        assert_eq!(video_hdr.menu_button_height, DOCK_MENU_BUTTON_SIZE);
        assert_eq!(
            video_hdr.menu_button_x + video_hdr.menu_button_width,
            400.0 - DOCK_MENU_INSET
        );
        assert!(!video_hdr.toolbar_visible);

        let grid_hdr =
            f.ws.read(cx)
                .group_header_layout(PANEL_GRID, 800.0, cx)
                .expect("grid group layout");
        assert_eq!(grid_hdr.mode, HeaderMode::Tab);
        assert_eq!(grid_hdr.body_y, DOCK_HEADER_HEIGHT);
        assert_eq!(grid_hdr.tabs.len(), 1);
        assert!(grid_hdr.tabs[0].selected);
        assert!(grid_hdr.toolbar_visible);
        assert_eq!(grid_hdr.toolbar_id.as_deref(), Some("gridToolbar"));

        let dock = f.ws.read(cx).dock_area().clone();
        let editor_id = PanelId::from(f.editor.entity_id());
        let audio_id = PanelId::from(f.audio.entity_id());
        let editor_node = dock
            .read(cx)
            .layout(DockPlacement::Bottom)
            .and_then(|tree| tree.find_panel_node(editor_id))
            .expect("editor node");
        dock.update(cx, |area, cx| {
            area.move_panel(
                audio_id,
                InsertTarget::Tabs {
                    node: editor_node,
                    ix: None,
                    activate: true,
                },
                window,
                cx,
            );
        });

        let group_hdr =
            f.ws.read(cx)
                .group_header_layout(PANEL_AUDIO, 600.0, cx)
                .expect("tabbed group layout");
        assert_eq!(group_hdr.mode, HeaderMode::Tab);
        assert_eq!(group_hdr.tabs.len(), 2);
        let selected = &group_hdr.tabs[group_hdr.selected_index];
        assert!(selected.selected);
        assert!(group_hdr.menu_button_x >= selected.x);
        assert_eq!(
            (selected.x + selected.width) - (group_hdr.menu_button_x + group_hdr.menu_button_width),
            DOCK_MENU_INSET
        );

        dock.update(cx, |area, cx| area.select_panel(editor_id, window, cx));
        let switched =
            f.ws.read(cx)
                .group_header_layout(PANEL_EDITOR, 600.0, cx)
                .expect("switched group layout");
        let new_selected = &switched.tabs[switched.selected_index];
        assert_eq!(new_selected.panel_name, PANEL_EDITOR);
        assert!(switched.menu_button_x >= new_selected.x);
        assert_eq!(
            (new_selected.x + new_selected.width)
                - (switched.menu_button_x + switched.menu_button_width),
            DOCK_MENU_INSET
        );
    });
}

// parity: DockingQualification::headerFollowsThePanelsDescription
#[gpui::test]
async fn header_follows_the_panels_description(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|_, cx| {
        let initial_video =
            f.ws.read(cx)
                .group_header_layout(PANEL_VIDEO, 500.0, cx)
                .unwrap();
        assert_eq!(initial_video.mode, HeaderMode::Title);
        assert!(!initial_video.toolbar_visible);
        assert_eq!(initial_video.toolbar_id, None);

        f.ws.update(cx, |w, cx| {
            w.set_panel_header(
                PANEL_VIDEO,
                PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("videoToolbar", 40.0)),
                cx,
            );
        });
        let video_with_tb =
            f.ws.read(cx)
                .group_header_layout(PANEL_VIDEO, 500.0, cx)
                .unwrap();
        assert_eq!(video_with_tb.mode, HeaderMode::Tab);
        assert!(video_with_tb.toolbar_visible);
        assert_eq!(video_with_tb.toolbar_id.as_deref(), Some("videoToolbar"));

        f.ws.update(cx, |w, cx| {
            w.set_panel_header(PANEL_VIDEO, PanelHeaderDescriptor::title_only(), cx);
        });
        let video_restored =
            f.ws.read(cx)
                .group_header_layout(PANEL_VIDEO, 500.0, cx)
                .unwrap();
        assert_eq!(video_restored.mode, HeaderMode::Title);
        assert!(!video_restored.toolbar_visible);
        assert_eq!(video_restored.toolbar_id, None);

        f.ws.update(cx, |w, cx| {
            w.set_panel_header(
                PANEL_GRID,
                PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("gridToolbar", 64.0)),
                cx,
            );
        });
        assert_eq!(
            f.ws.read(cx)
                .group_header_layout(PANEL_GRID, 600.0, cx)
                .unwrap()
                .toolbar_id
                .as_deref(),
            Some("gridToolbar")
        );

        f.ws.update(cx, |w, cx| {
            w.set_panel_header(
                PANEL_GRID,
                PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("otherGridToolbar", 40.0)),
                cx,
            );
        });
        let swapped =
            f.ws.read(cx)
                .group_header_layout(PANEL_GRID, 600.0, cx)
                .unwrap();
        assert_eq!(swapped.mode, HeaderMode::Tab);
        assert_eq!(swapped.toolbar_id.as_deref(), Some("otherGridToolbar"));
    });
}

// parity: DockingQualification::theMenuIsReachedByPointerAndKeyboard
#[gpui::test]
async fn header_menu_is_reached_by_pointer_and_keyboard(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let events: Rc<RefCell<Vec<(String, MenuTrigger)>>> = Rc::new(RefCell::new(Vec::new()));
    let events_sink = events.clone();

    let _sub = vcx.update(|_, cx| {
        cx.subscribe(&f.ws, move |_, event, _| {
            if let DockWorkspaceEvent::MenuRequested {
                panel_name,
                trigger,
                ..
            } = event
            {
                events_sink
                    .borrow_mut()
                    .push((panel_name.clone(), *trigger));
            }
        })
    });

    vcx.update(|_, cx| {
        for (panel, trigger) in [
            (PANEL_VIDEO, MenuTrigger::MenuButtonClick),
            (PANEL_VIDEO, MenuTrigger::HeaderRightClick),
            (PANEL_EDITOR, MenuTrigger::MenuButtonKey),
            (PANEL_EDITOR, MenuTrigger::ContextMenuKey),
            (PANEL_EDITOR, MenuTrigger::KeyboardContextMenu),
        ] {
            f.ws.update(cx, |w, cx| w.request_panel_menu(panel, trigger, cx));
            assert_eq!(f.ws.read(cx).open_menu_panel().as_deref(), Some(panel));
        }
        f.ws.update(cx, |w, cx| w.close_panel_menu(cx));
        assert_eq!(f.ws.read(cx).open_menu_panel(), None);
    });

    let recorded = events.borrow();
    assert_eq!(recorded.len(), 5);
    assert_eq!(
        recorded[0],
        (PANEL_VIDEO.into(), MenuTrigger::MenuButtonClick)
    );
    assert_eq!(
        recorded[1],
        (PANEL_VIDEO.into(), MenuTrigger::HeaderRightClick)
    );
    assert_eq!(
        recorded[2],
        (PANEL_EDITOR.into(), MenuTrigger::MenuButtonKey)
    );
    assert_eq!(
        recorded[3],
        (PANEL_EDITOR.into(), MenuTrigger::ContextMenuKey)
    );
    assert_eq!(
        recorded[4],
        (PANEL_EDITOR.into(), MenuTrigger::KeyboardContextMenu)
    );

    let step1 = step_header_focus(
        HeaderMode::Tab,
        2,
        0,
        HeaderFocusTarget::Tab(0),
        HeaderFocusDirection::Right,
    );
    assert_eq!(step1.focus, HeaderFocusTarget::MenuButton);
    assert_eq!(step1.active_tab, 0);

    let step2 = step_header_focus(
        HeaderMode::Tab,
        2,
        0,
        step1.focus,
        HeaderFocusDirection::Left,
    );
    assert_eq!(step2.focus, HeaderFocusTarget::Tab(0));
    assert_eq!(step2.active_tab, 0);

    let step3 = step_header_focus(
        HeaderMode::Tab,
        2,
        0,
        HeaderFocusTarget::MenuButton,
        HeaderFocusDirection::Right,
    );
    assert_eq!(step3.focus, HeaderFocusTarget::Tab(1));
    assert_eq!(step3.active_tab, 1);
}

// parity: DockingQualification::crowdedTabsKeepTheSelectedOneWhole
#[test]
fn crowded_tabs_keep_selected_tab_whole() {
    let tabs = [
        TabMeasurement::new(PANEL_VIDEO, "Video", 50.0),
        TabMeasurement::new(PANEL_AUDIO, "Audio", 50.0),
        TabMeasurement::new(PANEL_EDITOR, "Line editor", 82.0),
    ];
    let desc = PanelHeaderDescriptor::default();

    let roomy = compute_group_header_layout(&tabs, 2, &desc, 400.0);
    for tab in &roomy.tabs {
        assert_eq!(tab.width, tab.natural_width);
        assert!(!tab.cut_off);
        assert_eq!(tab.fade_width, 0.0);
    }
    let natural_total: f32 = roomy.tabs.iter().map(|t| t.natural_width).sum();

    let crowded_width = (natural_total * 0.75).floor();
    let crowded = compute_group_header_layout(&tabs, 2, &desc, crowded_width);
    let used: f32 = crowded.tabs.iter().map(|t| t.width).sum();
    assert!(used <= crowded_width + 0.5);

    for (ix, tab) in crowded.tabs.iter().enumerate() {
        if ix == crowded.selected_index {
            assert_eq!(tab.width, tab.natural_width);
            assert!(!tab.cut_off);
            assert_eq!(tab.fade_width, 0.0);
        } else {
            assert!(tab.cut_off);
            assert!(tab.width < tab.natural_width);
            assert!(tab.width >= tab.least_width);
            assert_eq!(tab.fade_width, 20.0f32.min(tab.width - 1.0));
        }
    }
}

// parity: DockingQualification::toolbarShowsWholeOrNotAtAll
#[test]
fn toolbar_shows_whole_or_not_at_all() {
    let tabs = [TabMeasurement::new(PANEL_GRID, "Grid", 32.0)];

    let fits = compute_group_header_layout(
        &tabs,
        0,
        &PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("gridToolbar", 120.0)),
        320.0,
    );
    assert!(fits.toolbar_visible);
    assert_eq!(fits.toolbar_width, 120.0);

    let too_wide = compute_group_header_layout(
        &tabs,
        0,
        &PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("gridToolbar", 600.0)),
        320.0,
    );
    assert!(!too_wide.toolbar_visible);
    assert_eq!(too_wide.toolbar_width, 0.0);
    assert_eq!(too_wide.tabs[0].width, too_wide.tabs[0].natural_width);
}

// parity: DockingQualification::aToolbarWithACompactFormShrinksToItsRoomInsteadOfHiding
#[test]
fn compact_toolbar_shrinks_to_room_instead_of_hiding() {
    let tabs = [TabMeasurement::new(PANEL_GRID, "Grid", 32.0)];

    let compact = compute_group_header_layout(
        &tabs,
        0,
        &PanelHeaderDescriptor::with_toolbar(
            ToolbarSpec::new("gridToolbar", 600.0).with_folded_width(24.0),
        ),
        320.0,
    );
    assert!(compact.toolbar_room < 600.0);
    assert!(compact.toolbar_visible);
    assert_eq!(compact.toolbar_width, compact.toolbar_room);

    let folded_too_wide = compute_group_header_layout(
        &tabs,
        0,
        &PanelHeaderDescriptor::with_toolbar(
            ToolbarSpec::new("gridToolbar", 600.0).with_folded_width(compact.toolbar_room + 1.0),
        ),
        320.0,
    );
    assert!(!folded_too_wide.toolbar_visible);
    assert_eq!(folded_too_wide.toolbar_width, 0.0);
}

// parity: DockingQualification::doubleClickFloatsAndDocks
#[gpui::test]
async fn double_click_floats_and_docks(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let float_video = vcx.update(|window, cx| {
        DockWorkspace::handle_header_double_click(&f.ws, PANEL_VIDEO, window, cx)
    });
    vcx.run_until_parked();
    assert!(float_video.await.unwrap());
    vcx.update(|_, cx| {
        assert!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_VIDEO)
        );
    });

    let dock_video = vcx.update(|window, cx| {
        DockWorkspace::handle_header_double_click(&f.ws, PANEL_VIDEO, window, cx)
    });
    vcx.run_until_parked();
    assert!(!dock_video.await.unwrap());
    vcx.update(|_, cx| {
        assert!(
            !f.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_VIDEO)
        );
        assert_eq!(
            find_panel_placement(
                f.ws.read(cx).dock_area().read(cx),
                PanelId::from(f.video.entity_id())
            ),
            Some(DockPlacement::Center)
        );
    });

    let float_grid = vcx.update(|window, cx| {
        DockWorkspace::handle_header_double_click(&f.ws, PANEL_GRID, window, cx)
    });
    vcx.run_until_parked();
    assert!(float_grid.await.unwrap());
    let dock_grid =
        vcx.update(|window, cx| DockWorkspace::toggle_floating(&f.ws, PANEL_GRID, window, cx));
    vcx.run_until_parked();
    assert!(!dock_grid.await.unwrap());
    vcx.update(|_, cx| {
        assert!(
            !f.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_GRID)
        );
    });
}

// parity: DockingQualification::aLockedLayoutRefusesDragsAndDoubleClicksButResizes
#[gpui::test]
async fn locked_layout_refuses_drags_and_double_clicks_but_resizes(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let refused_count = Rc::new(RefCell::new(0usize));
    let refused_sink = refused_count.clone();

    let _sub = vcx.update(|_, cx| {
        cx.subscribe(&f.ws, move |_, event, _| {
            if matches!(event, DockWorkspaceEvent::LayoutChangeRefused { .. }) {
                *refused_sink.borrow_mut() += 1;
            }
        })
    });

    vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.set_locked(true, window, cx))
            .unwrap();
        let before = DockWorkspace::save_layout_json(&f.ws, cx).unwrap();

        let drag_err =
            f.ws.update(cx, |w, cx| w.refuse_drag_if_locked(Some(PANEL_AUDIO), cx))
                .unwrap_err();
        assert!(matches!(drag_err, DockError::LayoutLocked));
        assert_eq!(DockWorkspace::save_layout_json(&f.ws, cx).unwrap(), before);
    });

    let dclick = vcx.update(|window, cx| {
        DockWorkspace::handle_header_double_click(&f.ws, PANEL_VIDEO, window, cx)
    });
    assert!(matches!(dclick.await, Err(DockError::LayoutLocked)));

    let toggle =
        vcx.update(|window, cx| DockWorkspace::toggle_floating(&f.ws, PANEL_VIDEO, window, cx));
    assert!(matches!(toggle.await, Err(DockError::LayoutLocked)));
    assert!(*refused_count.borrow() >= 3);

    vcx.update(|window, cx| {
        assert!(
            !f.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_VIDEO)
        );
        let before_width = f.ws.read(cx).dock_extent(DockPlacement::Left, cx).unwrap();
        let target = before_width - px(40.0);
        let resized = f.ws.update(cx, |w, cx| {
            w.resize_dock_clamped(DockPlacement::Left, target, window, cx)
        });
        assert_eq!(resized, target);
        assert_eq!(
            f.ws.read(cx).dock_extent(DockPlacement::Left, cx),
            Some(target)
        );

        f.ws.update(cx, |w, cx| w.set_locked(false, window, cx))
            .unwrap();
        assert!(
            f.ws.update(cx, |w, cx| w.refuse_drag_if_locked(Some(PANEL_AUDIO), cx))
                .is_ok()
        );
    });
}

// parity: DockingQualification::minimumSizesHoldTheLayout
#[gpui::test]
async fn minimum_sizes_hold_the_layout(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let initial_json = vcx.update(|_, cx| DockWorkspace::save_layout_json(&f.ws, cx).unwrap());

    vcx.update(|window, cx| {
        let min = size(px(300.0), px(260.0));
        f.ws.update(cx, |w, cx| {
            w.set_panel_min_size(PANEL_EDITOR, Some(min), window, cx)
        });
        assert_eq!(f.ws.read(cx).panel_min_size(PANEL_EDITOR), Some(min));
        let min_bottom = px(260.0 + DOCK_HEADER_HEIGHT);
        assert!(
            f.ws.read(cx)
                .dock_extent(DockPlacement::Bottom, cx)
                .unwrap()
                >= min_bottom
        );

        let clamped = f.ws.update(cx, |w, cx| {
            w.resize_dock_clamped(DockPlacement::Bottom, px(100.0), window, cx)
        });
        assert_eq!(clamped, min_bottom);
        assert!(
            f.ws.read(cx)
                .dock_extent(DockPlacement::Bottom, cx)
                .unwrap()
                >= min_bottom
        );
    });

    let restore = vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.restore_layout_json(&initial_json, false, None, window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(matches!(
        restore.await.unwrap(),
        RestoreOutcome::Restored(_)
    ));

    vcx.update(|window, cx| {
        let min_bottom = px(260.0 + DOCK_HEADER_HEIGHT);
        assert!(
            f.ws.read(cx)
                .dock_extent(DockPlacement::Bottom, cx)
                .unwrap()
                >= min_bottom
        );

        f.ws.update(cx, |w, cx| {
            w.set_panel_min_size(PANEL_EDITOR, None, window, cx)
        });
        assert_eq!(f.ws.read(cx).panel_min_size(PANEL_EDITOR), None);
        let relaxed = f.ws.update(cx, |w, cx| {
            w.resize_dock_clamped(DockPlacement::Bottom, px(140.0), window, cx)
        });
        assert_eq!(relaxed, px(140.0));
    });
}

// parity: SideBarsShellTests::showingASideBarPanelShowsItInItsSideBar
#[gpui::test]
async fn showing_a_sidebar_panel_shows_it_in_its_sidebar(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.sidebars_mut().right.panels = vec![PANEL_EXPLORER.into(), PANEL_TIMING.into()];
            w.sidebars_mut().right.active = Some(PANEL_EXPLORER.into());
            w.sidebars_mut().right.open = false;
            cx.notify();
        });
        assert!(!f.ws.read(cx).sidebars().right.open);

        f.ws.update(cx, |w, cx| w.show_panel(PANEL_TIMING, window, cx))
            .unwrap();
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));

    vcx.update(|window, cx| {
        assert!(f.ws.read(cx).sidebars().right.open);
        assert_eq!(
            f.ws.read(cx).sidebars().right.active.as_deref(),
            Some(PANEL_TIMING)
        );
        assert!(f.timing.focus_handle(cx).is_focused(window));
        assert_eq!(
            find_panel_placement(
                f.ws.read(cx).dock_area().read(cx),
                PanelId::from(f.timing.entity_id())
            ),
            None
        );
    });
}

// parity: SideBarsShellTests::closeTakesTheIconOffTheStrip
#[gpui::test]
async fn close_takes_the_icon_off_the_strip(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    vcx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.move_panel_to_sidebar(PANEL_QC_NOTES, SideBarEdge::Right, window, cx)
        })
        .unwrap();
        assert_eq!(
            f.ws.read(cx).sidebars().contains_panel(PANEL_QC_NOTES),
            Some(SideBarEdge::Right)
        );

        f.ws.update(cx, |w, cx| w.close_panel(PANEL_QC_NOTES, window, cx))
            .unwrap();
        assert_eq!(
            f.ws.read(cx).sidebars().contains_panel(PANEL_QC_NOTES),
            None
        );
        let serialized = serde_json::to_string(f.ws.read(cx).sidebars()).unwrap();
        assert!(!serialized.contains(PANEL_QC_NOTES));
        assert_eq!(
            find_panel_placement(
                f.ws.read(cx).dock_area().read(cx),
                PanelId::from(f.qc.entity_id())
            ),
            None
        );
    });
}

// parity: SideBarsShellTests::shiftF10OnASideBarIconOpensItsPanelMenu
#[gpui::test]
async fn shift_f10_on_a_sidebar_icon_opens_its_panel_menu(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let menu_events: Rc<RefCell<Vec<DockWorkspaceEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let menu_sink = menu_events.clone();

    let _sub = vcx.update(|_, cx| {
        cx.subscribe(&f.ws, move |_, event, _| {
            if matches!(event, DockWorkspaceEvent::MenuRequested { .. }) {
                menu_sink.borrow_mut().push(event.clone());
            }
        })
    });

    vcx.update(|_, cx| {
        f.ws.update(cx, |w, cx| {
            w.sidebars_mut().right.panels = vec![
                PANEL_EXPLORER.into(),
                PANEL_TIMING.into(),
                PANEL_STYLES.into(),
            ];
            w.sidebars_mut().right.active = Some(PANEL_TIMING.into());
            w.sidebars_mut().right.open = true;
            w.request_panel_menu(PANEL_TIMING, MenuTrigger::SideBarIconContextMenu, cx);
        });
        assert_eq!(
            f.ws.read(cx).open_menu_panel().as_deref(),
            Some(PANEL_TIMING)
        );
        f.ws.update(cx, |w, cx| w.close_panel_menu(cx));
        assert_eq!(f.ws.read(cx).open_menu_panel(), None);
    });

    let recorded = menu_events.borrow();
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0],
        DockWorkspaceEvent::MenuRequested {
            panel_name: PANEL_TIMING.into(),
            trigger: MenuTrigger::SideBarIconContextMenu,
            in_sidebar: true,
            can_move_left: true,
            can_move_right: true,
        }
    );
}

// parity: SideBarsShellTests::f6GoesFromTheLeftSideBarThroughTheMiddleToTheRight
#[gpui::test]
async fn f6_goes_from_left_sidebar_through_middle_to_right(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(2200.0), px(900.0)));

    vcx.update(|window, cx| {
        assert!(f.ws.read(cx).sidebars().left.open);
        assert!(f.ws.read(cx).sidebars().right.open);

        let cycle = f.ws.read(cx).f6_panel_cycle(cx);
        assert!(cycle.len() > 2);
        assert_eq!(cycle.first().map(String::as_str), Some(PANEL_AGENT));
        assert_eq!(cycle.last().map(String::as_str), Some(PANEL_EXPLORER));
        assert!(cycle.iter().any(|name| name == PANEL_GRID));

        let first = f.ws.update(cx, |w, cx| w.cycle_focus_f6(false, window, cx));
        assert_eq!(first.as_deref(), Some(PANEL_AGENT));
        let second = f.ws.update(cx, |w, cx| w.cycle_focus_f6(false, window, cx));
        assert_eq!(second.as_deref(), Some(cycle[1].as_str()));
    });
}

// parity: SideBarsShellTests::draggingTheInnerEdgeResizesTheSideBar
#[test]
fn dragging_the_inner_edge_resizes_the_sidebar() {
    let middle_least = 600.0;
    let window_width = 1600.0;

    for edge in [SideBarEdge::Left, SideBarEdge::Right] {
        let mut sb = SideBarFrameState::with_defaults(&[PANEL_AGENT], &[PANEL_EXPLORER], 2200.0);
        assert!(sb.left.open && sb.right.open);

        for outward in [80.0f32, -40.0] {
            let room = sb.side_bar_room(window_width, middle_least);
            let before = sb.effective_width(edge, window_width, middle_least);
            let expected = (before + outward).min(room).round();
            let after = sb.resize_edge_by(edge, outward, window_width, middle_least);
            assert_eq!(after, expected);
            assert_eq!(sb.slot(edge).width, expected);
            let (_, middle_w, _) = sb.resolved_widths(window_width, middle_least);
            assert!(middle_w >= middle_least);
        }
    }
}

// parity: SideBarsShellTests::aNarrowWindowShrinksTheSideBarsBeforeTheMiddle
#[test]
fn narrow_window_shrinks_sidebars_before_the_middle() {
    let sb = SideBarFrameState::with_defaults(&[PANEL_AGENT], &[PANEL_EXPLORER], 2200.0);
    assert!(sb.left.open && sb.right.open);
    assert_eq!(sb.left.width, SIDEBAR_DEFAULT_WIDTH);
    assert_eq!(sb.right.width, SIDEBAR_DEFAULT_WIDTH);

    let window_width = 1280.0;
    let middle_least = 700.0;
    let (left_w, middle_w, right_w) = sb.resolved_widths(window_width, middle_least);
    assert!(middle_w >= middle_least);
    assert!(left_w + middle_w + right_w <= window_width);
    assert!(left_w < SIDEBAR_DEFAULT_WIDTH);
    assert!(left_w >= SIDEBAR_MIN_WIDTH);
    assert!(right_w < SIDEBAR_DEFAULT_WIDTH);
    assert!(right_w >= SIDEBAR_MIN_WIDTH);
}

// parity: DockingQualification::dragShowsTheDropHighlight
#[gpui::test]
async fn drag_shows_the_drop_highlight(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let main_id = vcx.update(|window, _| window.window_handle().window_id());
    let grid_rect = ScreenRect::new(220, 260, 800, 480);

    let drag_start =
        vcx.update(|window, cx| DockWorkspace::begin_drag(&f.ws, PANEL_AUDIO, window, cx));
    vcx.run_until_parked();
    drag_start.await.unwrap();

    vcx.update(|window, cx| {
        assert!(
            f.ws.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_AUDIO)
        );

        let left_pt = (
            grid_rect.left() + grid_rect.width / 8,
            grid_rect.top() + grid_rect.height / 2,
        );
        let h_left =
            f.ws.update(cx, |w, cx| {
                w.update_drag(main_id, PANEL_GRID, grid_rect, left_pt, cx)
            })
            .expect("left drop highlight");
        assert_eq!(h_left.zone, DropZone::InnerLeft);
        assert_eq!(h_left.rect.left(), grid_rect.left());
        assert_eq!(h_left.rect.width, grid_rect.width / 2);
        assert_eq!(h_left.rect.height, grid_rect.height);
        assert_eq!(h_left.border_width, 1.0);
        assert_eq!((h_left.fill.a * 10.0).round() as i32, 3);
        assert_eq!(h_left.fill.h, h_left.border.h);
        assert_eq!(h_left.fill.s, h_left.border.s);
        assert_eq!(h_left.fill.l, h_left.border.l);

        let tab_pt = (grid_rect.left() + grid_rect.width / 2, grid_rect.top() + 10);
        let h_tab =
            f.ws.update(cx, |w, cx| {
                w.update_drag(main_id, PANEL_GRID, grid_rect, tab_pt, cx)
            })
            .expect("tab drop highlight");
        assert_eq!(h_tab.zone, DropZone::InnerCenter);
        assert_eq!(h_tab.rect, grid_rect);

        let _ = f.ws.update(cx, |w, cx| {
            w.update_drag(main_id, PANEL_GRID, grid_rect, left_pt, cx)
        });
        assert!(DockWorkspace::commit_drag(&f.ws, window, cx).unwrap());
        assert!(f.ws.read(cx).active_drag().is_none());
        assert!(
            !f.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_AUDIO)
        );
        let center = f.ws.read(cx).dock_area().read(cx).dump(cx).center;
        assert!(
            has_horizontal_pair(&center, PANEL_AUDIO, PANEL_GRID),
            "expected Audio docked left of Grid"
        );
    });
}

// parity: DockingQualification::everyDropLandsWhereItsHighlightShows
#[gpui::test]
async fn every_drop_lands_where_its_highlight_shows(cx: &mut TestAppContext) {
    let grid_rect = ScreenRect::new(220, 260, 800, 480);
    let cases = [
        (
            "left",
            (
                grid_rect.left() + grid_rect.width / 6,
                grid_rect.top() + grid_rect.height / 2,
            ),
            DropZone::InnerLeft,
        ),
        (
            "right",
            (
                grid_rect.right_exclusive() - grid_rect.width / 6,
                grid_rect.top() + grid_rect.height / 2,
            ),
            DropZone::InnerRight,
        ),
        (
            "top",
            (
                grid_rect.left() + grid_rect.width / 2,
                grid_rect.top() + (DOCK_HEADER_HEIGHT as i32 + 4).max(grid_rect.height / 6),
            ),
            DropZone::InnerTop,
        ),
        (
            "bottom",
            (
                grid_rect.left() + grid_rect.width / 2,
                grid_rect.bottom_exclusive() - grid_rect.height / 6,
            ),
            DropZone::InnerBottom,
        ),
        (
            "tab",
            (
                grid_rect.left() + grid_rect.width / 2,
                grid_rect.top() + grid_rect.height / 2,
            ),
            DropZone::InnerCenter,
        ),
    ];

    for from_floating in [false, true] {
        for (side, pt, expected_zone) in cases {
            let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
            let main_id = vcx.update(|window, _| window.window_handle().window_id());

            if from_floating {
                let tear = vcx.update(|window, cx| {
                    DockWorkspace::tear_out_panel(&f.ws, PANEL_AUDIO, window, cx)
                });
                vcx.run_until_parked();
                let _ = tear.await.unwrap();
            }

            let drag =
                vcx.update(|window, cx| DockWorkspace::begin_drag(&f.ws, PANEL_AUDIO, window, cx));
            vcx.run_until_parked();
            drag.await.unwrap();

            vcx.update(|window, cx| {
                let hl =
                    f.ws.update(cx, |w, cx| {
                        w.update_drag(main_id, PANEL_GRID, grid_rect, pt, cx)
                    })
                    .expect("highlight present");
                assert_eq!(
                    hl.zone, expected_zone,
                    "side={side} floating={from_floating}"
                );

                match expected_zone {
                    DropZone::InnerLeft => assert_eq!(hl.rect.left(), grid_rect.left()),
                    DropZone::InnerRight => {
                        assert_eq!(hl.rect.right_exclusive(), grid_rect.right_exclusive())
                    }
                    DropZone::InnerTop => assert_eq!(hl.rect.top(), grid_rect.top()),
                    DropZone::InnerBottom => {
                        assert_eq!(hl.rect.bottom_exclusive(), grid_rect.bottom_exclusive())
                    }
                    DropZone::InnerCenter => assert_eq!(hl.rect, grid_rect),
                    _ => unreachable!(),
                }

                assert!(DockWorkspace::commit_drag(&f.ws, window, cx).unwrap());
                assert!(
                    !f.ws
                        .read(cx)
                        .floating_host()
                        .read(cx)
                        .is_floating(PANEL_AUDIO)
                );
                let center = f.ws.read(cx).dock_area().read(cx).dump(cx).center;
                match expected_zone {
                    DropZone::InnerLeft => {
                        assert!(has_horizontal_pair(&center, PANEL_AUDIO, PANEL_GRID))
                    }
                    DropZone::InnerRight => {
                        assert!(has_horizontal_pair(&center, PANEL_GRID, PANEL_AUDIO))
                    }
                    DropZone::InnerTop => {
                        assert!(has_vertical_pair(&center, PANEL_AUDIO, PANEL_GRID))
                    }
                    DropZone::InnerBottom => {
                        assert!(has_vertical_pair(&center, PANEL_GRID, PANEL_AUDIO))
                    }
                    DropZone::InnerCenter => {
                        assert!(find_tabs_group(&center, PANEL_GRID, PANEL_AUDIO).is_some())
                    }
                    _ => unreachable!(),
                }
            });
        }
    }
}

// parity: DockingQualification::wholeFloatingHeaderDocks
#[gpui::test]
async fn whole_floating_header_docks(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let main_id = vcx.update(|window, _| window.window_handle().window_id());
    let grid_rect = ScreenRect::new(220, 260, 800, 480);
    let left_pt = (
        grid_rect.left() + grid_rect.width / 8,
        grid_rect.top() + grid_rect.height / 2,
    );

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_AUDIO, window, cx));
    vcx.run_until_parked();
    let _ = tear.await.unwrap();

    let title_layout = compute_group_header_layout(
        &[TabMeasurement::new(PANEL_AUDIO, "Audio", 42.0)],
        0,
        &PanelHeaderDescriptor::title_only(),
        360.0,
    );
    assert_eq!(title_layout.mode, HeaderMode::Title);
    let free_hit = hit_test_floating_header(
        &title_layout,
        360.0,
        42.0,
        (title_layout.menu_button_x - 16.0, DOCK_HEADER_HEIGHT / 2.0),
    );
    assert_eq!(free_hit, FloatingHeaderHit::FreeHeaderSpace);
    assert!(free_hit.starts_dock_drag());

    let drag = vcx.update(|window, cx| DockWorkspace::begin_drag(&f.ws, PANEL_AUDIO, window, cx));
    vcx.run_until_parked();
    drag.await.unwrap();
    vcx.update(|window, cx| {
        assert!(
            f.ws.update(cx, |w, cx| w
                .update_drag(main_id, PANEL_GRID, grid_rect, left_pt, cx))
                .is_some()
        );
        assert!(DockWorkspace::commit_drag(&f.ws, window, cx).unwrap());
        assert!(
            !f.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_AUDIO)
        );
    });

    let tab_layout = compute_group_header_layout(
        &[TabMeasurement::new(PANEL_GRID, "Grid", 34.0)],
        0,
        &PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("gridToolbar", 80.0)),
        400.0,
    );
    assert_eq!(tab_layout.mode, HeaderMode::Tab);
    let gap_x =
        (tab_layout.tabs[0].width + (400.0 - DOCK_MENU_INSET - tab_layout.toolbar_width)) / 2.0;
    let gap_hit =
        hit_test_floating_header(&tab_layout, 400.0, 34.0, (gap_x, DOCK_HEADER_HEIGHT / 2.0));
    assert_eq!(gap_hit, FloatingHeaderHit::TabStripGap);
    assert!(gap_hit.starts_dock_drag());

    let tear_v =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_VIDEO, window, cx));
    vcx.run_until_parked();
    let _ = tear_v.await.unwrap();
    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.pair_floating_panels(PANEL_VIDEO, PANEL_AUDIO, window, cx)
        })
        .unwrap();
    });
    let drag_pair =
        vcx.update(|window, cx| DockWorkspace::begin_drag(&f.ws, PANEL_VIDEO, window, cx));
    vcx.run_until_parked();
    drag_pair.await.unwrap();
    vcx.update(|window, cx| {
        assert!(
            f.ws.update(cx, |w, cx| w
                .update_drag(main_id, PANEL_GRID, grid_rect, left_pt, cx))
                .is_some()
        );
        assert!(DockWorkspace::commit_drag(&f.ws, window, cx).unwrap());
        let host = f.ws.read(cx).floating_host().read(cx);
        assert!(!host.is_floating(PANEL_VIDEO));
        assert!(!host.is_floating(PANEL_AUDIO));
    });
}

// parity: DockingQualification::floatingHeaderDocksByItsTitle
#[gpui::test]
async fn floating_header_docks_by_its_title(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let main_id = vcx.update(|window, _| window.window_handle().window_id());
    let grid_rect = ScreenRect::new(220, 260, 800, 480);

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_AUDIO, window, cx));
    vcx.run_until_parked();
    let _ = tear.await.unwrap();

    let title_layout = compute_group_header_layout(
        &[TabMeasurement::new(PANEL_AUDIO, "Audio", 42.0)],
        0,
        &PanelHeaderDescriptor::title_only(),
        360.0,
    );
    let title_hit =
        hit_test_floating_header(&title_layout, 360.0, 42.0, (18.0, DOCK_HEADER_HEIGHT / 2.0));
    assert_eq!(title_hit, FloatingHeaderHit::TitleText);
    assert!(title_hit.starts_dock_drag());

    let drag = vcx.update(|window, cx| DockWorkspace::begin_drag(&f.ws, PANEL_AUDIO, window, cx));
    vcx.run_until_parked();
    drag.await.unwrap();

    vcx.update(|window, cx| {
        let left_pt = (
            grid_rect.left() + grid_rect.width / 8,
            grid_rect.top() + grid_rect.height / 2,
        );
        assert!(
            f.ws.update(cx, |w, cx| w
                .update_drag(main_id, PANEL_GRID, grid_rect, left_pt, cx))
                .is_some()
        );
        assert!(DockWorkspace::commit_drag(&f.ws, window, cx).unwrap());
        assert!(
            !f.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_AUDIO)
        );
        let center = f.ws.read(cx).dock_area().read(cx).dump(cx).center;
        assert!(has_horizontal_pair(&center, PANEL_AUDIO, PANEL_GRID));
    });
}

// parity: DockingQualification::floatingWindowOfGroupsHasItsOwnMenu
#[gpui::test]
async fn floating_window_of_groups_has_its_own_menu(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear_v =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_VIDEO, window, cx));
    vcx.run_until_parked();
    let float_win = tear_v.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        assert!(
            host.read(cx)
                .floating_window_menu_items(PANEL_VIDEO)
                .is_empty()
        );

        let paired_win = host
            .update(cx, |host, cx| {
                host.pair_floating_panels(PANEL_VIDEO, PANEL_AUDIO, window, cx)
            })
            .unwrap();
        assert_eq!(paired_win.window_id(), float_win.window_id());
        assert_eq!(
            host.read(cx).floating_window_menu_items(PANEL_VIDEO),
            vec![
                Some(FloatingWindowMenuAction::Dock),
                None,
                Some(FloatingWindowMenuAction::Close),
            ]
        );

        DockWorkspace::invoke_floating_window_menu(
            &f.ws,
            PANEL_VIDEO,
            FloatingWindowMenuAction::Dock,
            window,
            cx,
        )
        .unwrap();
        assert!(!host.read(cx).is_floating(PANEL_VIDEO));
        assert!(!host.read(cx).is_floating(PANEL_AUDIO));
        let area = f.ws.read(cx).dock_area().read(cx);
        assert!(find_panel_placement(area, PanelId::from(f.video.entity_id())).is_some());
        assert!(find_panel_placement(area, PanelId::from(f.audio.entity_id())).is_some());
    });
    vcx.run_until_parked();

    let tear_v2 =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_VIDEO, window, cx));
    vcx.run_until_parked();
    let _ = tear_v2.await.unwrap();
    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.pair_floating_panels(PANEL_VIDEO, PANEL_AUDIO, window, cx)
        })
        .unwrap();
        DockWorkspace::invoke_floating_window_menu(
            &f.ws,
            PANEL_VIDEO,
            FloatingWindowMenuAction::Close,
            window,
            cx,
        )
        .unwrap();
        assert!(!host.read(cx).is_floating(PANEL_VIDEO));
        assert!(!host.read(cx).is_floating(PANEL_AUDIO));
        let area = f.ws.read(cx).dock_area().read(cx);
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.video.entity_id())),
            None
        );
        assert_eq!(
            find_panel_placement(area, PanelId::from(f.audio.entity_id())),
            None
        );
    });
}

// parity: DockingQualification::floatingPanelsResizeFromEveryEdgeAndCorner
#[gpui::test]
async fn floating_panels_resize_from_every_edge_and_corner(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_AUDIO, window, cx));
    vcx.run_until_parked();
    let _ = tear.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        let start = ScreenRect::new(200, 150, 420, 320);
        host.update(cx, |host, cx| {
            host.set_floating_bounds(PANEL_AUDIO, start, cx)
        })
        .unwrap();

        let cases = [
            (
                "resizeLeft",
                (-30, 0),
                CursorStyle::ResizeLeftRight,
                (30, 0, 0, 0),
            ),
            (
                "resizeRight",
                (30, 0),
                CursorStyle::ResizeLeftRight,
                (0, 0, 30, 0),
            ),
            (
                "resizeTop",
                (0, -20),
                CursorStyle::ResizeUpDown,
                (0, 20, 0, 0),
            ),
            (
                "resizeBottom",
                (0, 20),
                CursorStyle::ResizeUpDown,
                (0, 0, 0, 20),
            ),
            (
                "resizeTopLeft",
                (-30, -20),
                CursorStyle::ResizeUpRightDownLeft,
                (30, 20, 0, 0),
            ),
            (
                "resizeTopRight",
                (30, -20),
                CursorStyle::ResizeUpLeftDownRight,
                (0, 20, 30, 0),
            ),
            (
                "resizeBottomLeft",
                (-30, 20),
                CursorStyle::ResizeUpLeftDownRight,
                (30, 0, 0, 20),
            ),
            (
                "resizeBottomRight",
                (30, 20),
                CursorStyle::ResizeUpRightDownLeft,
                (0, 0, 30, 20),
            ),
        ];

        assert_eq!(FLOATING_RESIZE_GRIPS.len(), cases.len());
        for (grip, (name, (dx, dy), expected_cursor, (gl, gt, gr, gb))) in
            FLOATING_RESIZE_GRIPS.iter().zip(cases)
        {
            assert_eq!(grip.name, name);
            assert_eq!(grip.cursor, expected_cursor);
            let before = host.read(cx).floating_bounds(PANEL_AUDIO).unwrap();
            let after = host
                .update(cx, |host, cx| {
                    host.resize_floating_panel(PANEL_AUDIO, grip.edges, dx, dy, cx)
                })
                .unwrap();
            assert_eq!(
                after,
                ScreenRect::new(
                    before.x - gl,
                    before.y - gt,
                    before.width + gl + gr,
                    before.height + gt + gb
                ),
                "grip {name}"
            );
        }

        let before_shrink = host.read(cx).floating_bounds(PANEL_AUDIO).unwrap();
        let shrunk = host
            .update(cx, |host, cx| {
                host.resize_floating_panel(PANEL_AUDIO, ResizeEdges::BOTTOM_RIGHT, -5000, -5000, cx)
            })
            .unwrap();
        assert!(shrunk.width < before_shrink.width);
        let min_size =
            f.ws.read(cx)
                .catalog()
                .get(PANEL_AUDIO)
                .unwrap()
                .meta()
                .min_size;
        assert!(shrunk.width >= f32::from(min_size.width).round() as i32);
        assert!(shrunk.height >= f32::from(min_size.height).round() as i32);

        DockWorkspace::dock_back_panel(&f.ws, PANEL_AUDIO, window, cx).unwrap();
        assert!(!host.read(cx).is_floating(PANEL_AUDIO));
    });
}

// parity: ShellWindowsTest::aPanelDoesNotDockIntoTheOtherWindow
#[gpui::test]
async fn panel_does_not_dock_into_the_other_window(cx: &mut TestAppContext) {
    let (f1, mut vcx1) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let (f2, mut vcx2) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let win1_id = vcx1.update(|window, _| window.window_handle().window_id());
    let win2_id = vcx2.update(|window, _| window.window_handle().window_id());
    assert_ne!(win1_id, win2_id);

    let tear2 =
        vcx2.update(|window, cx| DockWorkspace::tear_out_panel(&f2.ws, PANEL_AUDIO, window, cx));
    vcx2.run_until_parked();
    let float2 = tear2.await.unwrap();

    let drag2 =
        vcx2.update(|window, cx| DockWorkspace::begin_drag(&f2.ws, PANEL_AUDIO, window, cx));
    vcx2.run_until_parked();
    drag2.await.unwrap();

    let grid_rect = ScreenRect::new(220, 260, 800, 480);
    let left_pt = (
        grid_rect.left() + grid_rect.width / 8,
        grid_rect.top() + grid_rect.height / 2,
    );

    vcx2.update(|_, cx| {
        assert!(
            f2.ws
                .update(cx, |w, cx| w
                    .update_drag(win1_id, PANEL_GRID, grid_rect, left_pt, cx))
                .is_none(),
            "dragging window 2's panel over window 1 must not show a drop highlight"
        );
    });
    vcx1.update(|window1, cx| {
        assert!(!DockWorkspace::commit_drag(&f2.ws, window1, cx).unwrap());
        assert_eq!(
            find_panel_placement(
                f1.ws.read(cx).dock_area().read(cx),
                PanelId::from(f2.audio.entity_id())
            ),
            None
        );
    });
    vcx2.update(|_, cx| {
        let host2 = f2.ws.read(cx).floating_host().read(cx);
        assert!(host2.is_floating(PANEL_AUDIO));
        assert_eq!(
            host2.floating_window(PANEL_AUDIO).map(|w| w.window_id()),
            Some(float2.window_id())
        );
    });

    let drag2_own =
        vcx2.update(|window, cx| DockWorkspace::begin_drag(&f2.ws, PANEL_AUDIO, window, cx));
    vcx2.run_until_parked();
    drag2_own.await.unwrap();
    vcx2.update(|window2, cx| {
        assert!(
            f2.ws
                .update(cx, |w, cx| w
                    .update_drag(win2_id, PANEL_GRID, grid_rect, left_pt, cx))
                .is_some()
        );
        assert!(DockWorkspace::commit_drag(&f2.ws, window2, cx).unwrap());
        assert!(
            !f2.ws
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_AUDIO)
        );
        assert!(
            find_panel_placement(
                f2.ws.read(cx).dock_area().read(cx),
                PanelId::from(f2.audio.entity_id())
            )
            .is_some()
        );
    });
}

// parity: DockingQualification::separatorsAreOnePixel
#[gpui::test]
fn separators_are_one_pixel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        hikari_theme::init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
        let palette = DockPalette::from_app(cx);
        assert_eq!(palette.separator_thickness, px(1.0));
    });
    assert_eq!(DOCK_SEPARATOR_THICKNESS, 1.0);
    assert_eq!(DOCK_SEPARATOR_HANDLE_EXTENT, 11.0);

    let seg = SeparatorSegment {
        id: 0,
        orientation: SeparatorOrientation::Vertical,
        position: 400.0,
        start: 0.0,
        end: 260.0,
        min_pos: 200.0,
        max_pos: 700.0,
    };
    assert_eq!(seg.thickness(), 1.0);
    assert_eq!(seg.handle_extent(), 11.0);
}

// parity: DockingQualification::aSeparatorJunctionShowsTheMoveCursor
#[test]
fn separator_junction_shows_the_move_cursor() {
    let segments = [
        SeparatorSegment {
            id: 0,
            orientation: SeparatorOrientation::Vertical,
            position: 400.0,
            start: 0.0,
            end: 260.0,
            min_pos: 180.0,
            max_pos: 700.0,
        },
        SeparatorSegment {
            id: 1,
            orientation: SeparatorOrientation::Horizontal,
            position: 260.0,
            start: 0.0,
            end: 1000.0,
            min_pos: 120.0,
            max_pos: 600.0,
        },
    ];

    let on_junction = hit_test_separators(&segments, (400.0, 260.0));
    assert_eq!(on_junction.cursor(), SeparatorCursor::MoveJunction);

    let on_vertical = hit_test_separators(&segments, (400.0, 130.0));
    assert_eq!(on_vertical.cursor(), SeparatorCursor::HorizontalResize);

    let on_horizontal = hit_test_separators(&segments, (200.0, 260.0));
    assert_eq!(on_horizontal.cursor(), SeparatorCursor::VerticalResize);

    let off_all = hit_test_separators(&segments, (200.0, 130.0));
    assert_eq!(off_all, SeparatorHit::None);
    assert_eq!(off_all.cursor(), SeparatorCursor::None);
}

// parity: DockingQualification::aTJunctionMovesBothSeparators
#[test]
fn t_junction_moves_both_separators() {
    let total_w = 1000.0;
    let total_h = 700.0;
    let mut segments = [
        SeparatorSegment {
            id: 0,
            orientation: SeparatorOrientation::Vertical,
            position: 400.0,
            start: 0.0,
            end: 260.0,
            min_pos: 160.0,
            max_pos: total_w - 160.0,
        },
        SeparatorSegment {
            id: 1,
            orientation: SeparatorOrientation::Horizontal,
            position: 260.0,
            start: 0.0,
            end: total_w,
            min_pos: 120.0,
            max_pos: total_h - 120.0,
        },
    ];

    let hit = hit_test_separators(&segments, (400.0, 260.0));
    assert_eq!(hit.cursor(), SeparatorCursor::MoveJunction);
    let (dx, dy) = drag_separator_hit(&mut segments, &hit, 40.0, 30.0);
    assert_eq!((dx, dy), (40.0, 30.0));
    assert_eq!(segments[0].position, 440.0);
    assert_eq!(segments[1].position, 290.0);
    assert_eq!(total_h - segments[1].position, 410.0);

    let audio_min_w = 300.0;
    segments[0].max_pos = total_w - audio_min_w;
    segments[0].end = segments[1].position;
    let hit2 = hit_test_separators(&segments, (segments[0].position, segments[1].position));
    let (dx2, dy2) = drag_separator_hit(&mut segments, &hit2, total_w - 440.0, -20.0);
    assert_eq!(dy2, -20.0);
    assert_eq!(segments[1].position, 270.0);
    assert!(total_w - segments[0].position >= audio_min_w);
    assert!(segments[0].position > 440.0 && dx2 > 0.0);
}

// parity: DockingQualification::aPlusJunctionMovesAllThreeSeparators
#[test]
fn plus_junction_moves_all_three_separators() {
    let mut segments = [
        SeparatorSegment {
            id: 0,
            orientation: SeparatorOrientation::Vertical,
            position: 400.0,
            start: 0.0,
            end: 260.0,
            min_pos: 150.0,
            max_pos: 850.0,
        },
        SeparatorSegment {
            id: 1,
            orientation: SeparatorOrientation::Vertical,
            position: 400.0,
            start: 260.0,
            end: 700.0,
            min_pos: 150.0,
            max_pos: 850.0,
        },
        SeparatorSegment {
            id: 2,
            orientation: SeparatorOrientation::Horizontal,
            position: 260.0,
            start: 0.0,
            end: 1000.0,
            min_pos: 120.0,
            max_pos: 580.0,
        },
    ];

    let hit = hit_test_separators(&segments, (400.0, 263.0));
    assert_eq!(hit.cursor(), SeparatorCursor::MoveJunction);
    assert_eq!(
        hit,
        SeparatorHit::Junction {
            vertical_ids: vec![0, 1],
            horizontal_ids: vec![2],
        }
    );

    let (dx, dy) = drag_separator_hit(&mut segments, &hit, -50.0, 25.0);
    assert_eq!((dx, dy), (-50.0, 25.0));
    assert_eq!(segments[0].position, 350.0);
    assert_eq!(segments[1].position, 350.0);
    assert_eq!(segments[2].position, 285.0);
}

// parity: DockingQualification::floatingPanelKeepsItsSizeAcrossAScaleChange
#[gpui::test]
async fn floating_panel_keeps_its_size_across_a_scale_change(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let _ = tear.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        let min_size = (360, 140 + DOCK_HEADER_HEIGHT as i32);
        host.update(cx, |host, cx| {
            host.set_floating_bounds(
                PANEL_EDITOR,
                ScreenRect::new(120, 100, min_size.0, min_size.1),
                cx,
            )
            .unwrap();

            let guard = host.scale_guard_mut(PANEL_EDITOR, 1.0, min_size).unwrap();
            assert_eq!(guard.logical_size(), min_size);
            assert_eq!(guard.on_scale_changed(1.25), min_size);
            assert_eq!(guard.scale(), 1.25);

            let large = (
                (min_size.0 as f64 * 1.6).round() as i32,
                (min_size.1 as f64 * 1.6).round() as i32,
            );
            guard.on_resize(large, 1.25);
            assert_eq!(guard.logical_size(), large);

            let early_win_resize = (
                (large.0 as f64 / 1.25).round() as i32,
                (large.1 as f64 / 1.25).round() as i32,
            );
            guard.on_resize(early_win_resize, 1.0);
            assert_eq!(guard.on_scale_changed(1.0), large);
            assert_eq!(guard.scale(), 1.0);
        });

        DockWorkspace::dock_back_panel(&f.ws, PANEL_EDITOR, window, cx).unwrap();
        assert!(!host.read(cx).is_floating(PANEL_EDITOR));
    });
}

// parity: SideBarsShellTests::stylesInTheToolsSideBarKeepsItsToolbar
#[gpui::test]
fn styles_in_tools_sidebar_keeps_its_toolbar(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1600.0), px(900.0)));

    vcx.update(|window, cx| {
        let search = TestPanel::new("hikari.search", "Search", window, cx);
        let postprocessor = TestPanel::new("hikari.postprocessor", "Postprocessor", window, cx);
        let history = TestPanel::new("hikari.history", "History", window, cx);
        for (name, title, entity) in [
            ("hikari.search", "Search", search),
            ("hikari.postprocessor", "Postprocessor", postprocessor),
            ("hikari.history", "History", history),
        ] {
            f.ws.read(cx)
                .catalog()
                .insert(DockPanelEntry::new(DockPanelMeta::new(name, title), entity));
        }

        let tools = [
            "hikari.search",
            PANEL_TIMING,
            "hikari.postprocessor",
            "hikari.history",
            PANEL_STYLES,
            PANEL_QC_NOTES,
        ];
        f.ws.update(cx, |ws, cx| {
            ws.set_panel_header(
                PANEL_STYLES,
                PanelHeaderDescriptor::with_toolbar(
                    ToolbarSpec::new("stylesTools", 112.0).with_folded_width(28.0),
                ),
                cx,
            );
            ws.load_sidebars(
                SideBarFrameState::with_defaults(&[PANEL_AGENT, PANEL_REVIEW], &tools, 1600.0),
                window,
                cx,
            );
            ws.sidebars_mut()
                .click_icon(SideBarEdge::Right, PANEL_STYLES, 1600.0);
        });

        let start_layout =
            f.ws.read(cx)
                .sidebar_strip_layout(SideBarEdge::Right, SIDEBAR_DEFAULT_WIDTH);
        assert!(start_layout.toolbar_visible);
        assert_eq!(start_layout.toolbar_id.as_deref(), Some("stylesTools"));
        assert!(start_layout.toolbar_x >= 0.0);
        assert!(start_layout.toolbar_x + start_layout.toolbar_width <= start_layout.strip_width);
        assert!(start_layout.menu_button_visible);
        assert!(
            start_layout.menu_button_x + start_layout.menu_button_width <= start_layout.strip_width
        );

        let resized = f.ws.update(cx, |ws, cx| {
            ws.set_middle_min_width(900.0);
            ws.resize_sidebar_by(
                SideBarEdge::Right,
                SIDEBAR_MIN_WIDTH - SIDEBAR_DEFAULT_WIDTH,
                window,
                cx,
            )
        });
        assert_eq!(resized, SIDEBAR_MIN_WIDTH);

        let min_layout =
            f.ws.read(cx)
                .sidebar_strip_layout(SideBarEdge::Right, SIDEBAR_MIN_WIDTH);
        assert!(min_layout.toolbar_visible);
        assert!(min_layout.toolbar_folded);
        assert_eq!(min_layout.toolbar_id.as_deref(), Some("stylesTools"));
        assert!(min_layout.toolbar_width > 0.0);
        assert!(min_layout.toolbar_x >= 0.0);
        assert!(min_layout.toolbar_x + min_layout.toolbar_width <= min_layout.strip_width);
        assert!(min_layout.menu_button_visible);
        assert!(min_layout.menu_button_x + min_layout.menu_button_width <= min_layout.strip_width);
        assert!(min_layout.toolbar_x + min_layout.toolbar_width <= min_layout.menu_button_x);
        for icon in &min_layout.icons {
            assert!(icon.x >= 0.0);
            assert!(icon.x + icon.width <= min_layout.toolbar_x);
        }
    });
}

// parity: SideBarsShellTests::originalTextMovedIntoASideBarKeepsItsTools
#[gpui::test]
fn original_text_moved_into_sidebar_keeps_its_tools(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1600.0), px(900.0)));

    vcx.update(|window, cx| {
        let original = TestPanel::new("hikari.original", "Original", window, cx);
        let original_entry = DockPanelEntry::new(
            DockPanelMeta::new("hikari.original", "Original"),
            original.clone(),
        );
        let original_id = original_entry.panel_id(cx);
        let original_view = original_entry.panel_view();
        f.ws.read(cx).catalog().insert(original_entry);

        f.ws.update(cx, |ws, cx| {
            ws.set_panel_header(
                "hikari.original",
                PanelHeaderDescriptor::with_toolbar(
                    ToolbarSpec::new("originalTextButtons", 92.0).with_folded_width(28.0),
                ),
                cx,
            );
            ws.dock_area().update(cx, |area, cx| {
                area.add_panel_view(original_view, DockPlacement::Right, None, window, cx);
            });
            ws.move_panel_to_sidebar("hikari.original", SideBarEdge::Right, window, cx)
                .unwrap();
        });

        let ws_ref = f.ws.read(cx);
        assert!(ws_ref.sidebars().right.open);
        assert_eq!(
            ws_ref.sidebars().right.active.as_deref(),
            Some("hikari.original")
        );
        assert!(ws_ref.is_panel_shown("hikari.original", cx));
        let strip = ws_ref.sidebar_strip_layout(SideBarEdge::Right, SIDEBAR_DEFAULT_WIDTH);
        assert!(strip.toolbar_visible);
        assert_eq!(strip.toolbar_id.as_deref(), Some("originalTextButtons"));

        f.ws.update(cx, |ws, cx| {
            ws.sidebars_mut().toggle(SideBarEdge::Right, 1600.0);
            cx.notify();
        });
        assert!(!f.ws.read(cx).is_panel_shown("hikari.original", cx));

        f.ws.update(cx, |ws, cx| {
            ws.sidebars_mut().toggle(SideBarEdge::Right, 1600.0);
            cx.notify();
        });
        assert!(f.ws.read(cx).is_panel_shown("hikari.original", cx));
        let reopened_strip =
            f.ws.read(cx)
                .sidebar_strip_layout(SideBarEdge::Right, SIDEBAR_DEFAULT_WIDTH);
        assert!(reopened_strip.toolbar_visible);
        assert_eq!(
            reopened_strip.toolbar_id.as_deref(),
            Some("originalTextButtons")
        );

        f.ws.update(cx, |ws, cx| {
            ws.move_panel_to_dock("hikari.original", DockPlacement::Right, window, cx)
                .unwrap();
        });

        let ws_after = f.ws.read(cx);
        assert!(find_panel_placement(ws_after.dock_area().read(cx), original_id).is_some());
        let strip_after = ws_after.sidebar_strip_layout(SideBarEdge::Right, SIDEBAR_DEFAULT_WIDTH);
        assert_ne!(
            strip_after.toolbar_id.as_deref(),
            Some("originalTextButtons")
        );
        let dock_header = ws_after
            .group_header_layout("hikari.original", 420.0, cx)
            .expect("original panel header in dock area");
        assert!(dock_header.toolbar_visible);
        assert_eq!(
            dock_header.toolbar_id.as_deref(),
            Some("originalTextButtons")
        );
    });
}

// parity: SideBarsShellTests::aPanelShownBeforeTheSideBarsLoadStillOpensInItsSideBar
#[gpui::test]
fn panel_shown_before_sidebars_load_still_opens_in_its_sidebar(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1600.0), px(900.0)));

    vcx.update(|window, cx| {
        let timing_id =
            f.ws.read(cx)
                .catalog()
                .get(PANEL_TIMING)
                .unwrap()
                .panel_id(cx);
        assert!(find_panel_placement(f.ws.read(cx).dock_area().read(cx), timing_id).is_none());

        f.ws.update(cx, |ws, cx| {
            ws.defer_sidebars_load(cx);
            assert!(!ws.is_sidebars_loaded());
            ws.show_panel(PANEL_TIMING, window, cx).unwrap();
        });
        assert!(find_panel_placement(f.ws.read(cx).dock_area().read(cx), timing_id).is_none());

        let loaded_state = SideBarFrameState::with_defaults(
            &[PANEL_AGENT, PANEL_REVIEW],
            &[PANEL_EXPLORER, PANEL_TIMING, PANEL_STYLES, PANEL_QC_NOTES],
            1600.0,
        );
        f.ws.update(cx, |ws, cx| {
            ws.load_sidebars(loaded_state, window, cx);
        });

        let ws_ref = f.ws.read(cx);
        assert!(ws_ref.is_sidebars_loaded());
        assert!(ws_ref.sidebars().right.open);
        assert_eq!(
            ws_ref.sidebars().right.active.as_deref(),
            Some(PANEL_TIMING)
        );
        assert!(!ws_ref.sidebars().left.open);
        assert!(find_panel_placement(ws_ref.dock_area().read(cx), timing_id).is_none());

        let persisted =
            SideBarFrameState::from_json(&ws_ref.save_sidebars_json().unwrap()).unwrap();
        assert_eq!(persisted.right.active.as_deref(), Some(PANEL_TIMING));
        assert!(!persisted.left.open);
    });
}

// parity: SideBarsShellTests::theSideBarsComeBackAfterARestart
#[gpui::test]
fn sidebars_come_back_after_restart(cx: &mut TestAppContext) {
    let (first, mut vcx1) = setup_workspace(cx, size(px(1600.0), px(900.0)));
    let saved_json = vcx1.update(|window, cx| {
        first.ws.update(cx, |ws, cx| {
            ws.load_sidebars(
                SideBarFrameState::with_defaults(
                    &[PANEL_AGENT, PANEL_REVIEW],
                    &[PANEL_EXPLORER, PANEL_TIMING, PANEL_STYLES, PANEL_QC_NOTES],
                    1600.0,
                ),
                window,
                cx,
            );
            ws.sidebars_mut()
                .click_icon(SideBarEdge::Right, PANEL_STYLES, 1600.0);
            cx.notify();
        });
        assert_eq!(
            first.ws.read(cx).sidebars().right.active.as_deref(),
            Some(PANEL_STYLES)
        );
        first.ws.read(cx).save_sidebars_json().unwrap()
    });
    vcx1.update(|window, _| window.remove_window());
    vcx1.run_until_parked();

    let (second, mut vcx2) = setup_workspace(cx, size(px(1600.0), px(900.0)));
    vcx2.update(|window, cx| {
        second.ws.update(cx, |ws, cx| {
            ws.restore_sidebars_json(&saved_json, window, cx).unwrap();
        });
        let ws_ref = second.ws.read(cx);
        assert!(ws_ref.sidebars().right.open);
        assert_eq!(
            ws_ref.sidebars().right.active.as_deref(),
            Some(PANEL_STYLES)
        );
        let round_trip =
            SideBarFrameState::from_json(&ws_ref.save_sidebars_json().unwrap()).unwrap();
        assert_eq!(round_trip.right.active.as_deref(), Some(PANEL_STYLES));
    });
}

#[gpui::test]
async fn pair_floating_panels_prunes_old_group_without_closing_occupied_window(
    cx: &mut TestAppContext,
) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear_styles =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_STYLES, window, cx));
    vcx.run_until_parked();
    let win_a = tear_styles.await.unwrap();

    let tear_editor =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let win_b = tear_editor.await.unwrap();
    assert_ne!(win_a.window_id(), win_b.window_id());

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.pair_floating_panels(PANEL_STYLES, PANEL_QC_NOTES, window, cx)
                .unwrap();
            assert_eq!(
                host.floating_group_panels(PANEL_STYLES),
                vec![PANEL_STYLES.to_string(), PANEL_QC_NOTES.to_string()]
            );

            host.pair_floating_panels(PANEL_EDITOR, PANEL_QC_NOTES, window, cx)
                .unwrap();
            assert_eq!(
                host.floating_group_panels(PANEL_STYLES),
                vec![PANEL_STYLES.to_string()]
            );
            assert_eq!(
                host.floating_group_panels(PANEL_EDITOR),
                vec![PANEL_EDITOR.to_string(), PANEL_QC_NOTES.to_string()]
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(
            win_a.update(cx, |_, _, _| ()).is_ok(),
            "old group window must remain open while primary panel still occupies it"
        );
        assert!(win_b.update(cx, |_, _, _| ()).is_ok());
    });
}

// parity: DockingQualification::floatingPanelsAreBorderlessToolWindows
#[gpui::test]
async fn floating_panels_are_borderless_tool_windows(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let main_id = vcx.update(|window, _| window.window_handle().window_id());

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let floating_win = tear.await.unwrap();
    assert_ne!(floating_win.window_id(), main_id);

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.set_compositing(true, cx);
            assert_eq!(host.main_window().window_id(), main_id);
            let chrome = host.window_chrome_state(floating_win.window_id());
            assert!(chrome.tool_window);
            assert!(chrome.frameless);
            assert!(chrome.transparent_surface);
            assert!(chrome.title_mode);
            assert_eq!(chrome.shadow_px, hikari_dock::FLOATING_SHADOW_PX);
            assert_eq!(chrome.shadow_px, 8);
            assert_eq!(chrome.content_inset_px, 9);
            assert_eq!(host.window_shadow(floating_win.window_id()), 8);
        });
        DockWorkspace::dock_back_panel(&f.ws, PANEL_EDITOR, window, cx).unwrap();
        assert!(!host.read(cx).is_floating(PANEL_EDITOR));
    });
}

// parity: DockingQualification::floatingPanelsWithoutCompositingHaveNoShadow
#[gpui::test]
async fn floating_panels_without_compositing_have_no_shadow(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let floating_win = tear.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.set_compositing(false, cx);
            let chrome = host.window_chrome_state(floating_win.window_id());
            assert!(chrome.tool_window);
            assert!(chrome.frameless);
            assert!(!chrome.transparent_surface);
            assert_eq!(chrome.shadow_px, 0);
            assert_eq!(chrome.content_inset_px, 1);
            assert_eq!(host.window_shadow(floating_win.window_id()), 0);
            assert!(chrome.outer_title_visible);
        });
        DockWorkspace::dock_back_panel(&f.ws, PANEL_EDITOR, window, cx).unwrap();
    });
}

// parity: DockingQualification::aWindowSystemTitleBarTakesTheWindowsName
#[gpui::test]
async fn a_window_system_title_bar_takes_the_windows_name(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));
    let main_id = vcx.update(|window, _| window.window_handle().window_id());

    let tear_editor =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let floating_win = tear_editor.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            let before = host.system_frame_change_count();
            host.set_window_system_frame(
                floating_win.window_id(),
                Some(hikari_dock::SystemFrame::TitleBar),
                cx,
            );
            assert_eq!(host.system_frame_change_count(), before + 1);
            assert!(host.window_system_title(floating_win.window_id()));
            assert!(!host.window_system_title(main_id));

            let chrome = host.window_chrome_state(floating_win.window_id());
            assert!(!chrome.outer_title_visible);
            assert!(chrome.menu_button_visible);
            assert!(chrome.title_mode);
            assert_eq!(chrome.shadow_px, 0);

            host.set_window_system_frame(
                floating_win.window_id(),
                Some(hikari_dock::SystemFrame::None),
                cx,
            );
            assert!(
                host.window_chrome_state(floating_win.window_id())
                    .outer_title_visible
            );

            host.pair_floating_panels(PANEL_EDITOR, PANEL_STYLES, window, cx)
                .unwrap();
            host.set_window_system_frame(
                floating_win.window_id(),
                Some(hikari_dock::SystemFrame::TitleBar),
                cx,
            );
            let paired = host.window_chrome_state(floating_win.window_id());
            assert!(paired.multi_group);
            assert!(!paired.outer_title_visible);
            assert!(paired.inner_group_titles_visible);
            assert!(paired.menu_button_visible);

            host.set_window_system_frame(floating_win.window_id(), None, cx);
            assert!(
                host.window_chrome_state(floating_win.window_id())
                    .outer_title_visible
            );
        });
    });
}

// parity: DockingQualification::serverSideFramesOfABorderOnlyCompositorHaveNoTitleBar
#[test]
fn server_side_frames_of_a_border_only_compositor_have_no_title_bar() {
    use hikari_dock::{SystemFrame, server_side_frame};

    let common = ["wl_compositor", "xdg_wm_base", "zxdg_decoration_manager_v1"];
    let mut hyprland = common.to_vec();
    hyprland.extend([
        "hyprland_focus_grab_manager_v1",
        "hyprland_surface_manager_v1",
    ]);
    assert_eq!(server_side_frame(&hyprland), SystemFrame::Border);

    let mut layer = common.to_vec();
    layer.push("zwlr_layer_shell_v1");
    assert_eq!(server_side_frame(&layer), SystemFrame::TitleBar);

    let mut kde = common.to_vec();
    kde.push("org_kde_kwin_server_decoration_manager");
    assert_eq!(server_side_frame(&kde), SystemFrame::TitleBar);

    assert_eq!(server_side_frame(&[]), SystemFrame::TitleBar);
}

// parity: DockingQualification::aWindowSystemBorderKeepsTheNameAndDropsTheShadow
#[gpui::test]
async fn a_window_system_border_keeps_the_name_and_drops_the_shadow(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let floating_win = tear.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.set_compositing(true, cx);
            assert_eq!(host.window_shadow(floating_win.window_id()), 8);
            assert_eq!(
                host.window_chrome_state(floating_win.window_id())
                    .content_inset_px,
                9
            );

            let before = host.system_frame_change_count();
            host.set_window_system_frame(
                floating_win.window_id(),
                Some(hikari_dock::SystemFrame::Border),
                cx,
            );
            assert_eq!(host.system_frame_change_count(), before + 1);
            assert!(host.window_system_frame(floating_win.window_id()));
            assert!(!host.window_system_title(floating_win.window_id()));
            assert_eq!(host.window_shadow(floating_win.window_id()), 0);

            let chrome = host.window_chrome_state(floating_win.window_id());
            assert!(chrome.title_mode);
            assert!(!chrome.system_title);
            assert!(chrome.outer_title_visible);
            assert!(chrome.menu_button_visible);
            assert_eq!(chrome.content_inset_px, 1);
        });
        DockWorkspace::dock_back_panel(&f.ws, PANEL_EDITOR, window, cx).unwrap();
    });
}

// parity: DockingQualification::floatingHeaderHasNoSystemMoveArea
#[gpui::test]
async fn floating_header_has_no_system_move_area(cx: &mut TestAppContext) {
    let (f, mut vcx) = setup_workspace(cx, size(px(1400.0), px(900.0)));

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&f.ws, PANEL_EDITOR, window, cx));
    vcx.run_until_parked();
    let floating_win = tear.await.unwrap();

    vcx.update(|window, cx| {
        let host = f.ws.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            let single = host.window_chrome_state(floating_win.window_id());
            assert!(single.title_mode);
            assert!(!single.has_system_move_area);
            assert_eq!(single.title_right_edge(280), 276);

            host.pair_floating_panels(PANEL_EDITOR, PANEL_STYLES, window, cx)
                .unwrap();
            let paired = host.window_chrome_state(floating_win.window_id());
            assert!(paired.multi_group);
            assert!(paired.title_mode);
            assert!(!paired.has_system_move_area);
            assert_eq!(paired.title_right_edge(360), 356);
        });
    });
}

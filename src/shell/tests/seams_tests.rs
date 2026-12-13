use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext, Bounds, Context, CursorStyle, Entity,
    EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement, Modifiers,
    MouseButton, ParentElement as _, Point, Render, SharedString, Styled as _, TestAppContext,
    VisualTestContext, Window, WindowId as GpuiWindowId, div, point, px, size,
};
use hikari_dock::{
    BasePanel, DockLayout, DockPlacement, DockWorkspace, FloatingWindowConfig, Panel, PanelEvent,
    PanelInfo, PanelState, SideBarFrameState, WorkspaceEnvelope, register_catalog_panels,
};
use hikari_document::{DocumentTime, DraftChange, LineId, PlaybackCursor, Selection};
use hikari_seams::{
    EditorField, Point2D, ProblemMarker, ProblemSeverity, RowMark, RowMarkKind, TextOffsetSpace,
    Timecodes, VideoMetadata, VideoPreviewOverride, VideoViewport,
};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    ActiveDocumentChanged, CommandRegistry, ContextMenuHost, ContextMenuSpec, DialogHost,
    DialogSpec, DockPanelEntry, DockPanelMeta, EditorFocusEntity, EmptyStateView, HotkeyWindow,
    I18nEntity, InlineAnchorTarget, InlineOverlayHost, InlineOverlayPlacement, InlineOverlaySpec,
    Keymap, MediaSessionEntity, MenuBarHost, MenuItem, OcclusionRegion, OverlayOcclusion,
    OverlayOcclusionEvent, OverlayOcclusionHandle, PANEL_CONTENT_PADDING, PanelCatalog,
    PanelDescriptor, PanelRegistration, PanelRegistrationStore, PrepareOutcome, PrepareToken,
    ProblemsEntity, SettingsEntity, SettingsPageId, SettingsPageMeta, SettingsPageRegistration,
    SettingsPageRegistry, SettingsPageState, SettingsSectionMeta, SharedSessionEntity, SheetHost,
    SheetSide, SheetSpec, VideoOverlay, VideoOverlayOutcome, VideoOverlayRegistry,
    VideoPointerEvent, VideoPointerKind, VisualTool, WorkspaceEntity,
    compute_inline_overlay_bounds, default_menu_bar, ensure_theme_initialized,
    floating_panel_key_handler, install_shell_globals, panel_padding_px,
};

struct StubView;

impl Render for StubView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl gpui::IntoElement {
        div()
    }
}

struct StubSettingsPage {
    id: &'static str,
    order: u16,
}

impl SettingsPageRegistration for StubSettingsPage {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(self.id),
            title_ftl: Cow::Borrowed("settings-title"),
            icon: Some(Cow::Borrowed("settings")),
            order: self.order,
            supports_project_tab: true,
            sections: vec![SettingsSectionMeta {
                id: Cow::Borrowed("general"),
                title_ftl: Cow::Borrowed("settings-general"),
                keywords_ftl: None,
                project: true,
                setting_ids: vec![Cow::Borrowed("program.language")],
            }],
        }
    }

    fn build(
        &self,
        _state: Entity<SettingsPageState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        cx.new(|_| StubView).into()
    }
}

struct TestOverlay {
    id: &'static str,
    z: i32,
    wheel: bool,
    calls: Arc<AtomicUsize>,
}

impl VideoOverlay for TestOverlay {
    fn id(&self) -> &str {
        self.id
    }

    fn z_order(&self) -> i32 {
        self.z
    }

    fn takes_wheel(&self, _viewport: &VideoViewport, _pos: Point2D, _mods: Modifiers) -> bool {
        self.wheel
    }

    fn paint(&mut self, _viewport: &VideoViewport, _window: &mut Window, _cx: &mut App) {
        self.calls.fetch_add(1, Ordering::Relaxed);
    }
}

struct TestTool {
    id: &'static str,
    active: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl VideoOverlay for TestOverlayToolAdapter {
    fn id(&self) -> &str {
        self.0.id
    }

    fn paint(&mut self, _viewport: &VideoViewport, _window: &mut Window, _cx: &mut App) {}
}

struct TestOverlayToolAdapter(TestTool);

impl VisualTool for TestOverlayToolAdapter {
    fn tool_id(&self) -> &str {
        self.0.id
    }

    fn cursor(&self, _pos: Point2D, _viewport: &VideoViewport) -> CursorStyle {
        CursorStyle::PointingHand
    }

    fn activate(&mut self, _cx: &mut App) {
        self.0.active.store(true, Ordering::Relaxed);
    }

    fn deactivate(&mut self, _cx: &mut App) {
        self.0.active.store(false, Ordering::Relaxed);
    }

    fn cancel(&mut self, _cx: &mut App) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }
}

#[test]
fn inline_overlay_bounds_clamps_and_auto_flips_above() {
    let viewport = size(px(800.0), px(600.0));
    let overlay_size = size(px(300.0), px(120.0));

    let top_anchor = Bounds {
        origin: point(px(100.0), px(80.0)),
        size: size(px(200.0), px(24.0)),
    };
    let placed = compute_inline_overlay_bounds(
        top_anchor,
        overlay_size,
        InlineOverlayPlacement::Auto,
        viewport,
    );
    assert_eq!(placed.origin.x, px(100.0));
    assert_eq!(placed.origin.y, px(108.0));

    let bottom_anchor = Bounds {
        origin: point(px(650.0), px(540.0)),
        size: size(px(120.0), px(24.0)),
    };
    let flipped = compute_inline_overlay_bounds(
        bottom_anchor,
        overlay_size,
        InlineOverlayPlacement::Auto,
        viewport,
    );
    assert_eq!(flipped.origin.x, px(496.0));
    assert_eq!(flipped.origin.y, px(416.0));
}

#[test]
fn panel_chrome_uses_theme_spacing_and_empty_state_builders() {
    assert_eq!(PANEL_CONTENT_PADDING, 12.0);
    assert_eq!(panel_padding_px(), px(12.0));
    let view = EmptyStateView::new("Nothing here").with_detail("Open a file");
    assert_eq!(view.title().as_ref(), "Nothing here");
    assert_eq!(view.detail().map(SharedString::as_ref), Some("Open a file"));
}

#[test]
fn headless_s0_workspace_seams_occlusion_and_registries() {
    let finished = Arc::new(AtomicBool::new(false));
    let finished_inner = Arc::clone(&finished);

    gpui_platform::headless().run(move |cx| {
        install_shell_globals(cx);

        assert!(cx.has_global::<SettingsPageRegistry>());
        assert!(cx.has_global::<VideoOverlayRegistry>());
        assert!(cx.has_global::<OverlayOcclusionHandle>());

        cx.update_global::<SettingsPageRegistry, _>(|reg, _| {
            reg.register(StubSettingsPage {
                id: "ai",
                order: 1300,
            });
            reg.register(StubSettingsPage {
                id: "general",
                order: 100,
            });
            reg.register(StubSettingsPage {
                id: "editor",
                order: 100,
            });
            let ids: Vec<String> = reg
                .list()
                .into_iter()
                .map(|m| m.id.as_str().to_owned())
                .collect();
            assert_eq!(ids, vec!["general", "editor", "ai"]);
            assert!(reg.unregister(&SettingsPageId::new("editor")));
            assert_eq!(reg.len(), 2);
        });

        struct ViewPanel;
        impl PanelRegistration for ViewPanel {
            fn descriptor(&self) -> PanelDescriptor {
                let mut desc = PanelDescriptor::new("problems", "main-window-problems");
                desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_PROBLEMS"));
                desc
            }

            fn build_entry(
                &self,
                _i18n: &Entity<I18nEntity>,
                _window: &mut Window,
                _cx: &mut App,
            ) -> DockPanelEntry {
                unreachable!("not built in metadata test")
            }
        }
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(ViewPanel);
            let items = store.view_menu_items();
            assert_eq!(
                items,
                vec![MenuItem::command(
                    "GLOBAL_SHOW_PROBLEMS",
                    "main-window-problems"
                )]
            );
            let catalog = PanelCatalog::new();
            assert!(store.remove_from_catalog(&catalog, "problems").is_none());
            let _ = DockPanelMeta::new("problems", "Problems");
        });

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let settings_events = Arc::new(AtomicUsize::new(0));
        let settings_events_cb = Arc::clone(&settings_events);
        let _sub_settings =
            cx.subscribe(&settings, move |_, _: &hikari_shell::SettingsChanged, _| {
                settings_events_cb.fetch_add(1, Ordering::Relaxed);
            });
        settings.update(cx, |s, cx| {
            s.open_window(WindowId(1), None, false, cx);
            s.apply_batch(
                [
                    (
                        ids::PROGRAM_LANGUAGE,
                        hikari_settings::SettingValue::Text("ja".to_owned()),
                    ),
                    (
                        ids::GRID_CHANGE_ACTIVE_ON_SELECTION,
                        hikari_settings::SettingValue::Bool(true),
                    ),
                ],
                cx,
            )
            .expect("apply batch");
        });
        assert_eq!(settings_events.load(Ordering::Relaxed), 1);
        assert!(
            settings
                .read(cx)
                .modified_setting_ids(WindowId(1))
                .contains(&ids::PROGRAM_LANGUAGE)
        );
        let partial_err = settings.update(cx, |s, cx| {
            s.apply_batch(
                [
                    (
                        ids::PROGRAM_LANGUAGE,
                        hikari_settings::SettingValue::Text("en".to_owned()),
                    ),
                    (
                        "nonexistent.setting.id",
                        hikari_settings::SettingValue::Bool(true),
                    ),
                ],
                cx,
            )
        });
        assert!(partial_err.is_err());
        assert_eq!(settings_events.load(Ordering::Relaxed), 2);
        assert_eq!(
            settings.read(cx).text(ids::PROGRAM_LANGUAGE, WindowId(1)),
            "en"
        );

        let workspace = cx.new(|_| WorkspaceEntity::new());
        let shared = cx.new(|cx| {
            let mut entity = SharedSessionEntity::new();
            entity.bind_workspace(&workspace, cx);
            entity
        });

        let active_switches = Arc::new(AtomicUsize::new(0));
        let active_switches_cb = Arc::clone(&active_switches);
        let _sub_ws = cx.subscribe(&workspace, move |_, ev: &ActiveDocumentChanged, _| {
            if ev.current.is_some() {
                active_switches_cb.fetch_add(1, Ordering::Relaxed);
            }
        });

        let (doc_a, doc_b) = workspace.update(cx, |ws, cx| {
            let a = ws.create_new(cx);
            let b = ws.create_new(cx);
            (a, b)
        });
        assert_eq!(active_switches.load(Ordering::Relaxed), 2);
        assert_eq!(shared.read(cx).active_document(), Some(doc_b));

        let session_b = workspace
            .read(cx)
            .session_entity(doc_b)
            .expect("session b entity");
        let line_b = session_b.read(cx).parts().lines().next().expect("line").id;

        let flush_ran = Arc::new(AtomicBool::new(false));
        let flush_ran_cb = Arc::clone(&flush_ran);
        session_b.update(cx, |doc, cx| {
            let hook_id = doc.add_before_history_move_hook(Arc::new(move |session, _cx| {
                flush_ran_cb.store(true, Ordering::Relaxed);
                session.commit_draft();
            }));
            assert!(doc.edit_draft(
                line_b,
                &DraftChange {
                    text: Some(b"Flushed".to_vec()),
                    ..DraftChange::default()
                },
                cx,
            ));
            assert!(doc.draft_record().is_some());
            assert!(doc.undo(cx));
            assert!(doc.remove_before_history_move_hook(hook_id));
        });
        assert!(flush_ran.load(Ordering::Relaxed));

        session_b.update(cx, |doc, cx| {
            doc.set_playback(
                PlaybackCursor {
                    position: DocumentTime::from_microseconds(420_000),
                    frame: Some(12),
                    playing: true,
                },
                cx,
            );
            doc.set_selection(Selection::single(line_b), cx);
        });
        assert_eq!(shared.read(cx).playback().frame, Some(12));
        assert_eq!(shared.read(cx).active_line(), Some(line_b));

        workspace.update(cx, |ws, cx| {
            assert!(ws.set_active(doc_a, cx));
        });
        assert_eq!(shared.read(cx).active_document(), Some(doc_a));
        assert_eq!(shared.read(cx).playback().frame, None);

        let media = cx.new(|_| MediaSessionEntity::new());
        let now = Instant::now();
        media.update(cx, |m, cx| {
            assert!(m.play_ms(1_000, now, cx));
            assert!(m.set_video(
                None,
                VideoMetadata {
                    width: 1920,
                    height: 1080,
                    ..Default::default()
                },
                Timecodes::cfr(24_000, 1001, 1000),
                vec![0, 24, 48],
                cx,
            ));
            assert!(m.set_current_frame(Some(24), cx));
            assert!(m.set_preview_override(
                VideoPreviewOverride::active(Arc::from(&b"[Script Info]"[..]), 2),
                cx,
            ));
        });
        assert!(media.read(cx).is_playing());
        assert_eq!(media.read(cx).current_frame(), Some(24));
        assert!(media.read(cx).preview_override().active);

        let focus = cx.new(|_| EditorFocusEntity::new());
        let focus_seen = Arc::new(AtomicUsize::new(0));
        let focus_seen_cb = Arc::clone(&focus_seen);
        let _sub_focus = cx.subscribe(&focus, move |_, _: &hikari_seams::EditorFocusRequest, _| {
            focus_seen_cb.fetch_add(1, Ordering::Relaxed);
        });
        let seq = focus.update(cx, |f, cx| {
            f.request(
                Some(LineId(7)),
                EditorField::Text,
                Some(2..6),
                TextOffsetSpace::RawUtf8,
                false,
                true,
                cx,
            )
        });
        assert_eq!(seq, 1);
        assert_eq!(focus_seen.load(Ordering::Relaxed), 1);
        let mut last_seq = 0;
        let taken = focus
            .read(cx)
            .take_if_newer(&mut last_seq)
            .expect("focus request");
        assert_eq!(taken.line, Some(LineId(7)));
        assert!(focus.read(cx).take_if_newer(&mut last_seq).is_none());

        let problems = cx.new(|_| ProblemsEntity::new());
        problems.update(cx, |p, cx| {
            p.replace_source(
                "qc",
                vec![ProblemMarker {
                    line: LineId(3),
                    field: EditorField::Text,
                    byte_range: None,
                    severity: ProblemSeverity::Error,
                    code: Cow::Borrowed("cps"),
                    message_ftl: Cow::Borrowed("problems-cps"),
                    fallback_text: "CPS too high".to_owned(),
                    fixes: Vec::new(),
                }],
                1,
                cx,
            );
            p.replace_row_marks(
                "git",
                vec![RowMark {
                    line: LineId(3),
                    kind: RowMarkKind::Changed,
                    command_id: None,
                }],
                cx,
            );
        });
        assert_eq!(
            problems.read(cx).worst_severity(LineId(3)),
            Some(ProblemSeverity::Error)
        );
        assert_eq!(problems.read(cx).for_line(LineId(3)).len(), 1);
        assert!(problems.read(cx).has_marks(LineId(3)));

        let active_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let picked = Arc::new(AtomicBool::new(false));
        let picked_cb = Arc::clone(&picked);
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            reg.register_overlay(Box::new(TestOverlay {
                id: "top",
                z: 20,
                wheel: true,
                calls: Arc::new(AtomicUsize::new(0)),
            }));
            reg.register_overlay(Box::new(TestOverlay {
                id: "bottom",
                z: 5,
                wheel: false,
                calls: Arc::new(AtomicUsize::new(0)),
            }));
            assert_eq!(reg.overlay_ids(), vec!["bottom", "top"]);
            assert!(reg.takes_wheel(
                &VideoViewport::default(),
                Point2D::new(10.0, 10.0),
                Modifiers::default()
            ));

            reg.register_tool(Box::new(TestOverlayToolAdapter(TestTool {
                id: "vector_clip",
                active: Arc::clone(&active_flag),
                cancelled: Arc::clone(&cancel_flag),
            })));
            assert!(reg.set_active_tool(Some("vector_clip"), cx));
            assert!(active_flag.load(Ordering::Relaxed));
            assert_eq!(
                reg.cursor(Point2D::new(0.0, 0.0), &VideoViewport::default()),
                CursorStyle::PointingHand
            );

            assert!(reg.cancel_active_tool(cx));
            let _ = VideoPointerEvent {
                kind: VideoPointerKind::Down,
                position: Point2D::new(0.0, 0.0),
                button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            };
            assert!(!VideoOverlayOutcome::Ignored.is_consumed());
        });

        let chained_cancel = Arc::new(AtomicBool::new(false));
        let chained_cancel_cb = Arc::clone(&chained_cancel);
        let pick_id = VideoOverlayRegistry::begin_point_pick_global(
            Some(Cow::Borrowed("node-pick-point")),
            Box::new(move |pt, cx| {
                assert!(!cx.global::<VideoOverlayRegistry>().is_point_pick_active());
                if pt == Some(Point2D::new(640.0, 360.0)) {
                    picked_cb.store(true, Ordering::Relaxed);
                    let cancel_flag = Arc::clone(&chained_cancel_cb);
                    VideoOverlayRegistry::begin_point_pick_global(
                        None,
                        Box::new(move |second, _| {
                            if second.is_none() {
                                cancel_flag.store(true, Ordering::Relaxed);
                            }
                        }),
                        cx,
                    );
                }
            }),
            cx,
        )
        .expect("pick started");
        assert!(cx.global::<VideoOverlayRegistry>().is_point_pick_active());
        assert_eq!(
            cx.global::<VideoOverlayRegistry>().active_point_pick_id(),
            Some(pick_id)
        );
        assert_eq!(
            cx.global::<VideoOverlayRegistry>()
                .cursor(Point2D::new(0.0, 0.0), &VideoViewport::default()),
            CursorStyle::Crosshair
        );
        assert!(VideoOverlayRegistry::complete_point_pick_global(
            Point2D::new(640.0, 360.0),
            cx
        ));
        assert!(picked.load(Ordering::Relaxed));
        assert!(cx.global::<VideoOverlayRegistry>().is_point_pick_active());
        assert!(VideoOverlayRegistry::cancel_point_pick_global(cx));
        assert!(chained_cancel.load(Ordering::Relaxed));
        assert!(!cx.global::<VideoOverlayRegistry>().is_point_pick_active());
        assert!(cancel_flag.load(Ordering::Relaxed));

        let occ = cx.global::<OverlayOcclusionHandle>().0.clone();
        let win_a = GpuiWindowId::from(10);
        let win_b = GpuiWindowId::from(20);
        let webview_rect = Bounds {
            origin: point(px(10.0), px(40.0)),
            size: size(px(300.0), px(200.0)),
        };

        let occ_events = Arc::new(AtomicUsize::new(0));
        let occ_events_cb = Arc::clone(&occ_events);
        let _sub_occ = cx.subscribe(&occ, move |_, ev: &OverlayOcclusionEvent, _| {
            let OverlayOcclusionEvent::Changed { window_id } = *ev;
            if window_id == win_a {
                occ_events_cb.fetch_add(1, Ordering::Relaxed);
            }
        });

        let sync_ran = Arc::new(AtomicBool::new(false));
        let sync_ran_cb = Arc::clone(&sync_ran);
        OverlayOcclusion::prepare_and_run(
            &occ,
            win_a,
            OcclusionRegion::Rect(webview_rect),
            Duration::from_millis(60),
            cx,
            move |_| {
                sync_ran_cb.store(true, Ordering::Relaxed);
            },
        );
        assert!(sync_ran.load(Ordering::Relaxed));

        let captured_token = Arc::new(std::sync::Mutex::new(None::<PrepareToken>));
        let captured_token_cb = Arc::clone(&captured_token);
        occ.update(cx, |o, _| {
            o.register_prepare_hook(
                "webview-a",
                Arc::new(move |win, _region, token, _| {
                    if win == win_a {
                        *captured_token_cb.lock().unwrap() = Some(token);
                        PrepareOutcome::Pending
                    } else {
                        PrepareOutcome::Ready
                    }
                }),
            );
        });
        let pending_ran = Arc::new(AtomicBool::new(false));
        let pending_ran_cb = Arc::clone(&pending_ran);
        OverlayOcclusion::prepare_and_run(
            &occ,
            win_a,
            OcclusionRegion::Window,
            Duration::from_millis(60),
            cx,
            move |_| {
                pending_ran_cb.store(true, Ordering::Relaxed);
            },
        );
        assert!(!pending_ran.load(Ordering::Relaxed));
        let token = captured_token.lock().unwrap().expect("captured token");
        assert!(OverlayOcclusion::complete_prepare_now(&occ, token, cx));
        assert!(pending_ran.load(Ordering::Relaxed));
        occ.update(cx, |o, _| {
            assert!(o.unregister_prepare_hook("webview-a"));
        });

        let occ_for_early = occ.clone();
        occ.update(cx, |o, _| {
            o.register_prepare_hook(
                "early-complete",
                Arc::new(move |_, _, tok, cx| {
                    assert!(OverlayOcclusion::complete_prepare_now(
                        &occ_for_early,
                        tok,
                        cx
                    ));
                    PrepareOutcome::Pending
                }),
            );
        });
        let early_ran = Arc::new(AtomicBool::new(false));
        let early_ran_cb = Arc::clone(&early_ran);
        OverlayOcclusion::prepare_and_run(
            &occ,
            win_a,
            OcclusionRegion::Window,
            Duration::from_secs(5),
            cx,
            move |_| {
                early_ran_cb.store(true, Ordering::Relaxed);
            },
        );
        assert!(early_ran.load(Ordering::Relaxed));
        occ.update(cx, |o, _| {
            assert!(o.unregister_prepare_hook("early-complete"));
        });

        occ.update(cx, |o, cx| {
            o.acquire(win_a, OcclusionRegion::Window, cx);
            o.acquire(win_b, OcclusionRegion::Window, cx);
            assert_eq!(o.clear_window(win_a, cx), 1);
            assert_eq!(o.active_count(win_a), 0);
            assert_eq!(o.active_count(win_b), 1);
            assert_eq!(o.clear_window(win_b, cx), 1);
        });

        let i18n = cx.new(|_| I18nEntity::bundled());
        let menu_bar = cx.new(|_| {
            let mut host =
                MenuBarHost::new(default_menu_bar(), i18n.clone(), Keymap::with_defaults());
            host.bind_window(win_a);
            host
        });
        menu_bar.update(cx, |m, cx| m.open_menu(0, cx));
        assert!(occ.read(cx).is_occluded(win_a, webview_rect));
        assert!(!occ.read(cx).is_occluded(win_b, webview_rect));
        menu_bar.update(cx, |m, cx| m.close(cx));
        assert!(!occ.read(cx).is_occluded(win_a, webview_rect));

        let dialogs = cx.new(|_| {
            let mut host = DialogHost::new(i18n.clone());
            host.bind_window(win_a);
            host
        });
        dialogs.update(cx, |d, cx| {
            d.open(DialogSpec::confirm("d1", "main-window-close", "msg"), cx);
        });
        assert!(occ.read(cx).is_occluded(win_a, webview_rect));
        dialogs.update(cx, |d, cx| {
            assert!(d.choose(Some("ok"), cx));
        });
        assert!(!occ.read(cx).is_occluded(win_a, webview_rect));

        let body_view: AnyView = cx.new(|_| StubView).into();
        let sheets = cx.new(|_| {
            let mut host = SheetHost::new(i18n.clone());
            host.bind_window(win_a);
            host
        });
        sheets.update(cx, |s, cx| {
            s.open(
                SheetSpec {
                    id: "s1".to_owned(),
                    title_ftl: Cow::Borrowed("main-window-close"),
                    side: SheetSide::Right,
                    extent: px(320.0),
                    body: body_view.clone(),
                },
                cx,
            );
        });
        assert!(occ.read(cx).is_occluded(win_a, webview_rect));
        sheets.update(cx, |s, cx| {
            assert!(s.close(cx));
        });
        assert!(!occ.read(cx).is_occluded(win_a, webview_rect));

        let ctx_menu = cx.new(|_| {
            let mut host = ContextMenuHost::new(i18n.clone(), Keymap::with_defaults());
            host.bind_window(win_a);
            host
        });
        ctx_menu.update(cx, |cm, cx| {
            cm.open(
                ContextMenuSpec {
                    anchor: Point {
                        x: px(20.0),
                        y: px(50.0),
                    },
                    items: vec![MenuItem::command("GLOBAL_OPEN_SUBS", "main-window-file")],
                },
                cx,
            );
        });
        assert!(occ.read(cx).is_occluded(win_a, webview_rect));
        ctx_menu.update(cx, |cm, cx| {
            assert!(cm.close(cx));
        });
        assert!(!occ.read(cx).is_occluded(win_a, webview_rect));

        let inline = cx.new(|_| {
            let mut host = InlineOverlayHost::new();
            host.bind_window(win_a);
            host
        });
        inline.update(cx, |h, cx| {
            h.open(
                InlineOverlaySpec {
                    id: "inline-ai".to_owned(),
                    anchor: InlineAnchorTarget::EditBox {
                        line: LineId(1),
                        byte_offset: 0,
                        rect: Bounds {
                            origin: point(px(20.0), px(50.0)),
                            size: size(px(100.0), px(24.0)),
                        },
                    },
                    placement: InlineOverlayPlacement::Auto,
                    preferred_size: size(px(240.0), px(80.0)),
                    dismissible_with_escape: true,
                    body: body_view,
                },
                cx,
            );
        });
        assert!(occ.read(cx).is_occluded(win_a, webview_rect));
        inline.update(cx, |h, cx| {
            assert!(h.dismiss_escape(cx));
        });
        assert!(!occ.read(cx).is_occluded(win_a, webview_rect));
        assert!(occ_events.load(Ordering::Relaxed) >= 10);

        finished_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(finished.load(Ordering::Relaxed));
}

#[test]
fn overlay_occlusion_prepare_fallback_timer_fires_once() {
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_inner = Arc::clone(&fired);

    gpui_platform::headless().run(move |cx| {
        install_shell_globals(cx);
        let occ = cx.global::<OverlayOcclusionHandle>().0.clone();
        let win = GpuiWindowId::from(99);
        occ.update(cx, |o, _| {
            o.register_prepare_hook(
                "stalled-webview",
                Arc::new(|_, _, _, _| PrepareOutcome::Pending),
            );
        });
        let fired_cb = Arc::clone(&fired_inner);
        OverlayOcclusion::prepare_and_run(
            &occ,
            win,
            OcclusionRegion::Window,
            Duration::from_millis(15),
            cx,
            move |cx| {
                fired_cb.fetch_add(1, Ordering::Relaxed);
                cx.quit();
            },
        );
        assert_eq!(fired_inner.load(Ordering::Relaxed), 0);
    });

    assert_eq!(fired.load(Ordering::Relaxed), 1);
}

struct FocusableDockPanel {
    name: &'static str,
    title: SharedString,
    focus_handle: FocusHandle,
}

impl FocusableDockPanel {
    fn new(name: &'static str, title: &'static str, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            name,
            title: title.into(),
            focus_handle: cx.focus_handle(),
        })
    }
}

impl EventEmitter<PanelEvent> for FocusableDockPanel {}

impl Focusable for FocusableDockPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for FocusableDockPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(self.name);
        state.info = PanelInfo::panel(serde_json::Value::Null);
        state
    }
}

impl Panel for FocusableDockPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }
}

impl Render for FocusableDockPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .child(self.title.clone())
    }
}

// parity: ShellTest::f6AndShortcutsReachAFloatingPanel
#[gpui::test]
async fn f6_and_shortcuts_reach_a_floating_panel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        ensure_theme_initialized(cx);
        cx.set_global(CommandRegistry::with_builtin_actions());
    });

    let mut handles: Option<(
        Entity<DockWorkspace>,
        Entity<FocusableDockPanel>,
        Entity<FocusableDockPanel>,
    )> = None;

    let main_win = cx.open_window(size(px(1400.0), px(900.0)), |window, cx| {
        let catalog = PanelCatalog::new();
        let grid = FocusableDockPanel::new("hikari.grid", "Grid", cx);
        let editor = FocusableDockPanel::new("hikari.editor", "Line editor", cx);
        let history = FocusableDockPanel::new("hikari.history", "History", cx);

        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel("hikari.grid", "Grid"),
            grid.clone(),
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel("hikari.editor", "Line editor"),
            editor.clone(),
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::new("hikari.history", "History"),
            history,
        ));
        register_catalog_panels(&catalog, |_, _, _, _| None, cx);

        let mut sidebars = SideBarFrameState::with_defaults(&[], &["hikari.history"], 1400.0);
        sidebars.right.open = false;

        let catalog_init = catalog.clone();
        let ws = cx.new(|cx| {
            let mut ws = DockWorkspace::new(
                "hikari-shell-f6-test",
                catalog,
                1,
                move |dock_area, window, cx| {
                    let g = catalog_init.get("hikari.grid").unwrap().panel_view();
                    let e = catalog_init.get("hikari.editor").unwrap().panel_view();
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
                        center: PanelState::new("hikari.grid"),
                        left_dock: None,
                        right_dock: None,
                        bottom_dock: None,
                    },
                ),
                sidebars,
                FloatingWindowConfig::default(),
                window,
                cx,
            );
            ws.set_floating_key_handler(
                Some(floating_panel_key_handler(
                    Keymap::with_defaults(),
                    |panel| match panel {
                        "hikari.editor" => HotkeyWindow::Editor,
                        _ => HotkeyWindow::Global,
                    },
                )),
                cx,
            );
            ws
        });

        let ws_for_history = ws.clone();
        cx.global_mut::<CommandRegistry>().register_handler(
            "GLOBAL_HISTORY",
            move |_, window, cx| {
                if let Some(window) = window {
                    let _ = ws_for_history
                        .update(cx, |w, cx| w.show_panel("hikari.history", window, cx));
                }
                Ok(serde_json::Value::Null)
            },
        );

        struct WorkspaceRoot(Entity<DockWorkspace>);
        impl Render for WorkspaceRoot {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.0.clone())
            }
        }

        handles = Some((ws.clone(), grid, editor));
        WorkspaceRoot(ws)
    });

    let (ws, grid, editor) = handles.expect("workspace initialized");
    let mut main_vcx = VisualTestContext::from_window(main_win.into(), cx);
    main_vcx.run_until_parked();
    main_vcx.update(|window, cx| window.draw(cx).clear(cx));

    let tear = main_vcx
        .update(|window, cx| DockWorkspace::tear_out_panel(&ws, "hikari.editor", window, cx));
    main_vcx.run_until_parked();
    let float_handle = tear.await.unwrap();
    assert_ne!(
        float_handle.window_id(),
        main_vcx.update(|window, _| window.window_handle().window_id())
    );

    let mut float_vcx = VisualTestContext::from_window(float_handle, cx);
    float_vcx.run_until_parked();
    float_vcx.update(|window, cx| window.draw(cx).clear(cx));

    main_vcx.update(|window, cx| {
        window.activate_window();
        let grid_focus = grid.focus_handle(cx);
        window.focus(&grid_focus, cx);
        assert!(grid_focus.is_focused(window));
        assert!(!ws.read(cx).sidebars().right.open);

        let focused_panel = ws.update(cx, |w, cx| w.cycle_focus_f6(true, window, cx));
        assert_eq!(focused_panel.as_deref(), Some("hikari.editor"));
        assert!(ws.read(cx).is_floating_panel_active(cx));
    });
    float_vcx.run_until_parked();

    float_vcx.update(|window, cx| {
        assert!(
            editor.focus_handle(cx).is_focused(window),
            "Shift+F6 must move focus into the floating panel window"
        );
    });

    float_vcx.simulate_keystrokes("ctrl-shift-h");
    main_vcx.run_until_parked();

    main_vcx.update(|_, cx| {
        assert!(
            ws.read(cx).sidebars().right.open,
            "Ctrl+Shift+H in the floating panel must open the History side bar"
        );
        assert_eq!(
            ws.read(cx).sidebars().right.active.as_deref(),
            Some("hikari.history")
        );
    });
}

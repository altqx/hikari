#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, CursorStyle, Entity, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement as _, Render,
    Styled as _, TestAppContext, Window, div, point, px,
};
use hikari_dock::{
    DockLabels, DockLayout, DockPlacement, DockWorkspace, FloatingWindowConfig, PanelCatalog,
    SideBarFrameState, WorkspaceEnvelope,
};
use hikari_seams::{Point2D, VideoViewport};
use hikari_shell::{
    CommandRegistry, HotkeyCaptureHandle, HotkeyWindow, I18nEntity, I18nHandle, Keymap,
    KeymapHandle, PanelRegistration, PanelRegistrationStore, VideoOverlay, VideoOverlayOutcome,
    VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, VisualTool, hotkey_id_of,
    install_shell_globals, keymap_data::HotkeyAnswer,
};
use hikari_video_panel_fit::{Bounds as FitBounds, Size as FitSize, SnapAxis, has_no_bars};
use hikari_visual_tools::{ScrollAction, ZoomModel};
use serde_json::json;

use hikari_panel_video::{
    AspectChoice, CHROME_BOTTOM_HEIGHT, CHROME_TOP_HEIGHT, DockVideoResizeSink,
    DummyVideoFrameSource, PANEL_VIDEO, ResizeContext, VideoMatrixChoice, VideoPanelRegistration,
    VideoPanelView, VideoResizeSink, VideoScrollSettings, VideoSourceMeta, ZoomPreset,
    active_video_panel, install_video_resize_sink, register_video_commands, register_video_panel,
};

fn setup_env(cx: &mut App) {
    install_shell_globals(cx);
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
}

#[derive(Default)]
struct ToolRecorder {
    paints: Vec<VideoViewport>,
    pointers: Vec<(VideoPointerKind, Point2D)>,
    keys_down: Vec<String>,
    keys_up: Vec<String>,
    take_wheel_no_ctrl: bool,
    hide_cursor: bool,
    consume_keys: bool,
}

struct RecordingTool {
    rec: Arc<Mutex<ToolRecorder>>,
}

impl VideoOverlay for RecordingTool {
    fn id(&self) -> &str {
        "test.recording"
    }

    fn takes_wheel(&self, _viewport: &VideoViewport, _pos: Point2D, mods: Modifiers) -> bool {
        let r = self.rec.lock().unwrap();
        r.take_wheel_no_ctrl && !mods.control
    }

    fn handle_pointer(
        &mut self,
        event: &VideoPointerEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        self.rec
            .lock()
            .unwrap()
            .pointers
            .push((event.kind, event.position));
        VideoOverlayOutcome::ConsumedAndNeedsRepaint
    }

    fn paint(&mut self, viewport: &VideoViewport, _window: &mut Window, _cx: &mut App) {
        self.rec.lock().unwrap().paints.push(*viewport);
    }
}

impl VisualTool for RecordingTool {
    fn tool_id(&self) -> &str {
        "test.recording"
    }

    fn cursor(&self, _pos: Point2D, _viewport: &VideoViewport) -> CursorStyle {
        CursorStyle::PointingHand
    }

    fn hides_cursor(&self, _pos: Point2D, _viewport: &VideoViewport) -> bool {
        self.rec.lock().unwrap().hide_cursor
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        let mut r = self.rec.lock().unwrap();
        r.keys_down.push(event.keystroke.key.clone());
        if r.consume_keys {
            VideoOverlayOutcome::ConsumedAndNeedsRepaint
        } else {
            VideoOverlayOutcome::Ignored
        }
    }

    fn handle_key_up(
        &mut self,
        event: &KeyUpEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        let mut r = self.rec.lock().unwrap();
        r.keys_up.push(event.keystroke.key.clone());
        if r.consume_keys {
            VideoOverlayOutcome::Consumed
        } else {
            VideoOverlayOutcome::Ignored
        }
    }
}

struct FakeResizeSink {
    ctx: Mutex<ResizeContext>,
    applied: Mutex<Vec<(String, FitSize)>>,
}

impl FakeResizeSink {
    fn new(ctx: ResizeContext) -> Self {
        Self {
            ctx: Mutex::new(ctx),
            applied: Mutex::new(Vec::new()),
        }
    }

    fn set_context(&self, ctx: ResizeContext) {
        *self.ctx.lock().unwrap() = ctx;
    }

    fn applied(&self) -> Vec<(String, FitSize)> {
        self.applied.lock().unwrap().clone()
    }

    fn clear_applied(&self) {
        self.applied.lock().unwrap().clear();
    }
}

impl VideoResizeSink for FakeResizeSink {
    fn resize_context(&self, _panel_name: &str, _cx: &App) -> Option<ResizeContext> {
        Some(*self.ctx.lock().unwrap())
    }

    fn apply_panel_size(
        &self,
        panel_name: &str,
        panel_size: FitSize,
        _window: &mut Window,
        _cx: &mut App,
    ) -> bool {
        self.applied
            .lock()
            .unwrap()
            .push((panel_name.to_owned(), panel_size));
        true
    }
}

#[gpui::test]
fn stage_paints_yuv_then_subtitle_with_dirty_rect_and_skips_empty_subtitle(
    cx: &mut TestAppContext,
) {
    cx.update(setup_env);
    let source = Arc::new(DummyVideoFrameSource::with_solid_frame(1920, 1080));

    let (view, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_frame_source(Some(Arc::clone(&source) as _), cx);
        v
    });
    let _ = vcx.refresh();

    let (stats1, vp1) = vcx.read(|cx| {
        let v = view.read(cx);
        (v.paint_stats(), v.viewport())
    });
    assert!(vp1.is_valid());
    assert_eq!((vp1.video_width, vp1.video_height), (1920, 1080));
    assert!(stats1.video_paints >= 1);
    assert_eq!(stats1.last_video_generation, Some(1));
    assert_eq!(stats1.subtitle_paints, 0);
    assert!(stats1.subtitle_skipped >= 1);
    assert_eq!(source.last_viewport(), Some(vp1));

    source.set_subtitle_overlay(64, 32, Some([4, 8, 40, 16]));
    vcx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    let _ = vcx.refresh();
    let stats2 = vcx.read(|cx| view.read(cx).paint_stats());
    assert!(stats2.subtitle_paints >= 1);
    assert_eq!(stats2.last_subtitle_generation, Some(1));
    assert_eq!(stats2.last_subtitle_dirty_rect, Some([4, 8, 40, 16]));

    let prev_sub_paints = stats2.subtitle_paints;
    let prev_sub_skipped = stats2.subtitle_skipped;
    source.clear_subtitle_overlay();
    vcx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    let _ = vcx.refresh();
    let stats3 = vcx.read(|cx| view.read(cx).paint_stats());
    assert_eq!(stats3.subtitle_paints, prev_sub_paints);
    assert!(stats3.subtitle_skipped > prev_sub_skipped);

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_zoom(2.0, cx);
            v.set_pan(Point2D::new(25.0, -15.0), cx);
        });
    });
    let _ = vcx.refresh();
    let vp2 = vcx.read(|cx| view.read(cx).viewport());
    assert!(vp2.generation > vp1.generation);
    assert!((vp2.zoom - 2.0).abs() < 1e-6);
    assert_eq!(vp2.pan, Point2D::new(25.0, -15.0));
}

#[gpui::test]
fn overlay_registry_hosts_paint_pointer_double_click_leave_cursor_keys_and_wheel_yield(
    cx: &mut TestAppContext,
) {
    let rec = Arc::new(Mutex::new(ToolRecorder {
        take_wheel_no_ctrl: true,
        hide_cursor: true,
        consume_keys: true,
        ..Default::default()
    }));

    cx.update(|cx| {
        setup_env(cx);
        let rec_clone = Arc::clone(&rec);
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            reg.register_tool(Box::new(RecordingTool { rec: rec_clone }));
            reg.set_active_tool(Some("test.recording"), cx);
        });
    });

    let (view, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_dummy_video(1280, 720, cx);
        v
    });
    let _ = vcx.refresh();

    let (stats, vp) = vcx.read(|cx| (view.read(cx).paint_stats(), view.read(cx).viewport()));
    assert!(stats.overlay_paints >= 1);
    assert_eq!(stats.last_cursor, Some(CursorStyle::PointingHand));
    assert!(stats.cursor_hidden);
    assert!(!rec.lock().unwrap().paints.is_empty());

    let center = Point2D::new(
        vp.image_rect.x + vp.image_rect.width * 0.5,
        vp.image_rect.y + vp.image_rect.height * 0.5,
    );
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            for kind in [
                VideoPointerKind::Down,
                VideoPointerKind::Move,
                VideoPointerKind::Up,
                VideoPointerKind::DoubleClick,
                VideoPointerKind::Leave,
            ] {
                let outcome = v.inject_pointer(
                    VideoPointerEvent {
                        kind,
                        position: center,
                        button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    },
                    window,
                    cx,
                );
                assert!(outcome.is_consumed());
            }
        });
    });
    let kinds: Vec<_> = rec
        .lock()
        .unwrap()
        .pointers
        .iter()
        .map(|(k, _)| *k)
        .collect();
    assert_eq!(
        kinds,
        vec![
            VideoPointerKind::Down,
            VideoPointerKind::Move,
            VideoPointerKind::Up,
            VideoPointerKind::DoubleClick,
            VideoPointerKind::Leave,
        ]
    );

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_scroll_settings(
                VideoScrollSettings {
                    model: ZoomModel::Aegisub35,
                    wheel: ScrollAction::Zoom,
                    ctrl_wheel: ScrollAction::Zoom,
                    shift_wheel: ScrollAction::Pan,
                    always_fit: false,
                },
                cx,
            );
            let handled_bare =
                v.handle_wheel_notches(center, Modifiers::default(), 0.0, 1.0, window, cx);
            assert!(!handled_bare);
            assert!((v.zoom() - 1.0).abs() < 1e-6);

            let handled_ctrl =
                v.handle_wheel_notches(center, Modifiers::control(), 0.0, 1.0, window, cx);
            assert!(handled_ctrl);
            assert!(v.zoom() > 1.0);
        });
    });

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let down = KeyDownEvent {
                keystroke: Keystroke::parse("right").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            let up = KeyUpEvent {
                keystroke: Keystroke::parse("right").unwrap(),
            };
            v.handle_key_down(&down, window, cx);
            v.handle_key_up(&up, window, cx);
            assert_eq!(v.current_frame(), 0);

            rec.lock().unwrap().consume_keys = false;
            v.handle_key_down(&down, window, cx);
            assert_eq!(v.current_frame(), 1);
        });
    });
    assert_eq!(rec.lock().unwrap().keys_down, vec!["right", "right"]);
    assert_eq!(rec.lock().unwrap().keys_up, vec!["right"]);
}

#[gpui::test]
fn wheel_resize_and_barless_snap_cover_16_9_4_3_anamorphic_override_min_clamp_and_floating(
    cx: &mut TestAppContext,
) {
    assert_eq!(ScrollAction::from_setting(0), ScrollAction::Zoom);
    assert_eq!(ScrollAction::from_setting(1), ScrollAction::ZoomReversed);
    assert_eq!(ScrollAction::from_setting(2), ScrollAction::Pan);
    assert_eq!(ScrollAction::from_setting(3), ScrollAction::PanSwapped);
    assert_eq!(ScrollAction::from_setting(4), ScrollAction::Nothing);
    assert_eq!(ScrollAction::from_setting(5), ScrollAction::ResizeBox);
    assert_eq!(
        ScrollAction::from_setting(6),
        ScrollAction::ResizeBoxReversed
    );

    cx.update(setup_env);
    let chrome_h = CHROME_TOP_HEIGHT + CHROME_BOTTOM_HEIGHT;
    let sink = Arc::new(FakeResizeSink::new(ResizeContext {
        axis: SnapAxis::Both,
        panel_bounds: FitBounds {
            min_width: 240,
            min_height: 180,
            max_width: 1800,
            max_height: 1200,
        },
        chrome_width: 0,
        chrome_height: chrome_h,
        floating: false,
    }));

    let source = Arc::new(DummyVideoFrameSource::empty());
    let (view, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_frame_source(Some(Arc::clone(&source) as _), cx);
        v.set_resize_sink(Some(Arc::clone(&sink) as _), cx);
        v
    });
    let _ = vcx.refresh();

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_scroll_settings(
                VideoScrollSettings {
                    always_fit: true,
                    ..Default::default()
                },
                cx,
            );
            assert!(!v.apply_snap_if_enabled(
                FitSize {
                    width: 800,
                    height: 300
                },
                window,
                cx
            ));
        });
    });
    assert!(sink.applied().is_empty());

    let cases = [
        ("16:9", VideoSourceMeta::dummy(1920, 1080)),
        ("4:3", VideoSourceMeta::dummy(640, 480)),
        (
            "anamorphic",
            VideoSourceMeta {
                width: 720,
                height: 480,
                sar_num: 32,
                sar_den: 27,
                ..VideoSourceMeta::dummy(720, 480)
            },
        ),
    ];

    for (label, meta) in cases {
        let aspect = meta.fit_aspect_height_over_width(None).unwrap();
        source.set_solid_video(meta, 80, 128, 128);
        sink.clear_applied();

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.set_aspect_choice(AspectChoice::Auto, cx);
                v.set_scroll_settings(
                    VideoScrollSettings {
                        model: ZoomModel::Aegisub35,
                        wheel: ScrollAction::ResizeBox,
                        ctrl_wheel: ScrollAction::ResizeBoxReversed,
                        shift_wheel: ScrollAction::Pan,
                        always_fit: false,
                    },
                    cx,
                );
                assert!(v.apply_snap_if_enabled(
                    FitSize {
                        width: 640,
                        height: 600,
                    },
                    window,
                    cx
                ));
            });
        });
        let snapped_panel = sink.applied().last().expect(label).1;
        let snapped_stage = FitSize {
            width: snapped_panel.width,
            height: snapped_panel.height - chrome_h,
        };
        assert!(
            has_no_bars(snapped_stage, aspect),
            "{label} snap had bars: {snapped_stage:?}"
        );

        sink.clear_applied();
        let _ = vcx.refresh();
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert!(v.handle_wheel_notches(
                    Point2D::new(100.0, 100.0),
                    Modifiers::default(),
                    0.0,
                    1.0,
                    window,
                    cx
                ));
                assert!(v.handle_wheel_notches(
                    Point2D::new(100.0, 100.0),
                    Modifiers::control(),
                    0.0,
                    1.0,
                    window,
                    cx
                ));
            });
        });
        let applied = sink.applied();
        assert_eq!(applied.len(), 2, "{label} wheel up + reversed");
        let grown = FitSize {
            width: applied[0].1.width,
            height: applied[0].1.height - chrome_h,
        };
        let shrunk = FitSize {
            width: applied[1].1.width,
            height: applied[1].1.height - chrome_h,
        };
        assert!(
            grown.width > shrunk.width,
            "{label}: {grown:?} vs {shrunk:?}"
        );
        assert!(
            has_no_bars(grown, aspect),
            "{label} grown had bars: {grown:?}"
        );
        assert!(
            has_no_bars(shrunk, aspect),
            "{label} shrunk had bars: {shrunk:?}"
        );
    }

    source.set_solid_video(VideoSourceMeta::dummy(1920, 1080), 80, 128, 128);
    sink.clear_applied();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_aspect_choice(AspectChoice::Standard4x3, cx);
            assert!(v.apply_snap_if_enabled(
                FitSize {
                    width: 800,
                    height: 360,
                },
                window,
                cx
            ));
        });
    });
    let overridden_panel = sink.applied().last().unwrap().1;
    let overridden_stage = FitSize {
        width: overridden_panel.width,
        height: overridden_panel.height - chrome_h,
    };
    assert!(has_no_bars(overridden_stage, 3.0 / 4.0));

    sink.set_context(ResizeContext {
        axis: SnapAxis::Both,
        panel_bounds: FitBounds {
            min_width: 500,
            min_height: 500,
            max_width: 520,
            max_height: 520,
        },
        chrome_width: 0,
        chrome_height: chrome_h,
        floating: false,
    });
    sink.clear_applied();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_aspect_choice(AspectChoice::Auto, cx);
            assert!(v.apply_snap_if_enabled(
                FitSize {
                    width: 500,
                    height: 436,
                },
                window,
                cx
            ));
        });
    });
    let clamped = sink.applied().last().unwrap().1;
    assert!(clamped.width >= 500 && clamped.height >= 500);

    sink.set_context(ResizeContext {
        axis: SnapAxis::Both,
        panel_bounds: FitBounds {
            min_width: 240,
            min_height: 180,
            max_width: 1600,
            max_height: 1000,
        },
        chrome_width: 0,
        chrome_height: chrome_h,
        floating: true,
    });
    sink.clear_applied();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_scroll_settings(
                VideoScrollSettings {
                    model: ZoomModel::Aegisub35,
                    wheel: ScrollAction::Nothing,
                    ctrl_wheel: ScrollAction::Zoom,
                    shift_wheel: ScrollAction::Pan,
                    always_fit: true,
                },
                cx,
            );
            assert!(v.apply_snap_if_enabled(
                FitSize {
                    width: 640,
                    height: 500,
                },
                window,
                cx
            ));

            v.set_scroll_settings(VideoScrollSettings::default(), cx);
            assert!(!v.apply_snap_if_enabled(
                FitSize {
                    width: 640,
                    height: 500,
                },
                window,
                cx
            ));
        });
    });
    assert_eq!(sink.applied().len(), 1);
    let floating_stage = FitSize {
        width: sink.applied()[0].1.width,
        height: sink.applied()[0].1.height - chrome_h,
    };
    assert!(has_no_bars(floating_stage, 9.0 / 16.0));
}

struct SwapHost {
    child: Option<Entity<VideoPanelView>>,
}

impl Render for SwapHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full();
        if let Some(child) = &self.child {
            root = root.child(child.clone());
        }
        root
    }
}

#[gpui::test]
fn transport_chrome_vsync_poll_panel_registration_and_release_teardown(cx: &mut TestAppContext) {
    cx.update(|cx| {
        setup_env(cx);
        register_video_panel(cx);
        assert!(
            cx.global::<PanelRegistrationStore>()
                .get(PANEL_VIDEO)
                .is_some()
        );
    });

    let source = Arc::new(DummyVideoFrameSource::with_solid_frame(1280, 720));
    source.set_vsync_ready(true);

    let (host, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let reg = cx
            .global::<PanelRegistrationStore>()
            .get(PANEL_VIDEO)
            .cloned()
            .expect("PANEL_VIDEO registered");
        let entry = reg.build_entry(&i18n, window, cx);
        assert_eq!(entry.meta().name, PANEL_VIDEO);

        let child = cx.new(|cx| {
            let mut v = VideoPanelView::new(i18n, cx);
            v.set_frame_source(Some(Arc::clone(&source) as _), cx);
            v
        });
        SwapHost { child: Some(child) }
    });
    let _ = vcx.refresh();

    vcx.update(|window, cx| {
        let child = host.read(cx).child.clone().unwrap();
        child.update(cx, |v, cx| {
            v.toggle_play_pause(window, cx);
            assert!(v.is_playing());
            assert!(v.is_vsync_scheduled());
            assert!(v.poll_vsync_now(cx));
            v.step_frame(5, cx);
            assert_eq!(v.current_frame(), 5);
            v.seek_to_frame(42, cx);
            assert_eq!(v.current_frame(), 42);
            v.set_volume(0.5, cx);
            assert!((v.volume() - 0.5).abs() < 1e-6);
            v.set_zoom_preset(ZoomPreset::Percent200, cx);
            assert!((v.zoom() - 2.0).abs() < 1e-6);
            v.set_matrix_choice(VideoMatrixChoice::Tv709, cx);
            assert_eq!(v.matrix_choice(), VideoMatrixChoice::Tv709);
            v.toggle_fullscreen(cx);
            assert!(v.is_fullscreen());
            v.handle_key_down(
                &KeyDownEvent {
                    keystroke: Keystroke::parse("escape").unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                },
                window,
                cx,
            );
            assert!(!v.is_fullscreen());
        });
    });
    let _ = vcx.refresh();
    vcx.run_until_parked();
    assert!(source.vsync_polls() >= 1);
    assert_eq!(source.play_pause_clicks(), 1);
    assert_eq!(source.steps(), vec![5]);
    assert_eq!(source.seeks(), vec![42]);
    assert_eq!(source.last_volume(), Some(0.5));
    assert_eq!(source.last_matrix(), Some(VideoMatrixChoice::Tv709));

    vcx.update(|_, cx| {
        let child = host.read(cx).child.clone().unwrap();
        child.update(cx, |v, cx| v.stop_playback(cx));
    });
    assert_eq!(source.stop_clicks(), 1);

    vcx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.child = None;
            cx.notify();
        });
    });
    let _ = vcx.refresh();
    vcx.run_until_parked();
    assert_eq!(Arc::strong_count(&source), 1);
}

#[gpui::test]
async fn dock_resize_sink_resizes_docked_and_floating_video_panel_and_commands_dispatch(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        setup_env(cx);
        register_video_panel(cx);
        register_video_commands(cx);
    });

    let (dock, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let catalog = PanelCatalog::new();
        let entry = VideoPanelRegistration.build_entry(&i18n, window, cx);
        catalog.insert(entry);
        let catalog_for_init = catalog.clone();
        let labels = DockLabels::from_i18n(i18n.read(cx).runtime());
        let sidebars = SideBarFrameState::with_defaults(&[], &[], 1280.0);
        let preset = WorkspaceEnvelope::new("alt", Default::default());
        DockWorkspace::new(
            "video-resize-test-dock",
            catalog,
            1,
            move |dock_area, window, cx| {
                let video_view = catalog_for_init.get(PANEL_VIDEO).unwrap().panel_view();
                dock_area.update(cx, |area, cx| {
                    area.set_dock(
                        DockPlacement::Left,
                        DockLayout::tabs().panel_view(video_view, cx),
                        window,
                        cx,
                    );
                    area.set_dock_size(DockPlacement::Left, px(420.0), window, cx);
                });
                WorkspaceEnvelope::new("default", dock_area.read(cx).dump(cx))
            },
            preset,
            sidebars,
            FloatingWindowConfig {
                labels,
                decorations: None,
                rtl: false,
            },
            window,
            cx,
        )
    });
    let _ = vcx.refresh();

    let source = Arc::new(DummyVideoFrameSource::with_solid_frame(1920, 1080));
    vcx.update(|window, cx| {
        install_video_resize_sink(Arc::new(DockVideoResizeSink::new(&dock)), cx);
        let view = active_video_panel(cx).expect("active video panel mounted");
        view.update(cx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as _), cx);
        });

        let sink = DockVideoResizeSink::new(&dock);
        let ctx = sink
            .resize_context(PANEL_VIDEO, cx)
            .expect("docked context");
        assert_eq!(ctx.axis, SnapAxis::Width);
        assert!(!ctx.floating);

        assert!(sink.apply_panel_size(
            PANEL_VIDEO,
            FitSize {
                width: 520,
                height: 360,
            },
            window,
            cx,
        ));
        assert_eq!(
            dock.read(cx).dock_extent(DockPlacement::Left, cx),
            Some(px(520.0))
        );

        let r_play =
            CommandRegistry::dispatch_global("VIDEO_PLAY_PAUSE", &json!({}), Some(window), cx)
                .expect("VIDEO_PLAY_PAUSE");
        assert_eq!(r_play, json!({ "playing": true }));
        let r_stop = CommandRegistry::dispatch_global("VIDEO_STOP", &json!({}), Some(window), cx)
            .expect("VIDEO_STOP");
        assert_eq!(r_stop, json!({ "playing": false }));

        let r_next =
            CommandRegistry::dispatch_global("GLOBAL_NEXT_FRAME", &json!({}), Some(window), cx)
                .expect("GLOBAL_NEXT_FRAME");
        assert_eq!(r_next, json!({ "frame": 1 }));
        let r_prev =
            CommandRegistry::dispatch_global("GLOBAL_PREVIOUS_FRAME", &json!({}), Some(window), cx)
                .expect("GLOBAL_PREVIOUS_FRAME");
        assert_eq!(r_prev, json!({ "frame": 0 }));
        let r_5s = CommandRegistry::dispatch_global(
            "VIDEO_5_SECONDS_FORWARD",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("VIDEO_5_SECONDS_FORWARD");
        assert!(r_5s["frame"].as_i64().unwrap() > 100);
        let r_5s_back = CommandRegistry::dispatch_global(
            "VIDEO_5_SECONDS_BACKWARD",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("VIDEO_5_SECONDS_BACKWARD");
        assert_eq!(r_5s_back, json!({ "frame": 0 }));

        let r_zoom200 =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_200", &json!({}), Some(window), cx)
                .expect("GLOBAL_VIDEO_ZOOM_200");
        assert_eq!(r_zoom200, json!({ "zoom": 2.0 }));
        let r_zoom_in =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_IN", &json!({}), Some(window), cx)
                .expect("GLOBAL_VIDEO_ZOOM_IN");
        assert!(r_zoom_in["zoom"].as_f64().unwrap() > 2.0);
        let r_zoom_reset = CommandRegistry::dispatch_global(
            "GLOBAL_RESET_VIDEO_ZOOM",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("GLOBAL_RESET_VIDEO_ZOOM");
        assert_eq!(r_zoom_reset, json!({ "zoom": 1.0 }));

        let r_aspect = CommandRegistry::dispatch_global(
            "VIDEO_ASPECT_RATIO",
            &json!({ "aspect": "4:3" }),
            Some(window),
            cx,
        )
        .expect("VIDEO_ASPECT_RATIO");
        assert_eq!(r_aspect, json!({ "aspect": "4:3" }));

        let r_fs_on =
            CommandRegistry::dispatch_global("VIDEO_FULL_SCREEN", &json!({}), Some(window), cx)
                .expect("VIDEO_FULL_SCREEN on");
        assert_eq!(r_fs_on, json!({ "fullscreen": true }));
        assert!(
            cx.global::<CommandRegistry>()
                .is_checked("VIDEO_FULL_SCREEN", cx)
        );
        let r_fs_off =
            CommandRegistry::dispatch_global("VIDEO_FULL_SCREEN", &json!({}), Some(window), cx)
                .expect("VIDEO_FULL_SCREEN off");
        assert_eq!(r_fs_off, json!({ "fullscreen": false }));

        let mut custom = Keymap::with_defaults();
        custom.set_binding(HotkeyWindow::Global, "GLOBAL_NEXT_FRAME", "Alt-N");
        view.update(cx, |v, cx| {
            v.set_keymap(Some(custom), cx);
            let right = KeyDownEvent {
                keystroke: Keystroke::parse("right").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            v.handle_key_down(&right, window, cx);
            assert_eq!(v.current_frame(), 0);

            let alt_n = KeyDownEvent {
                keystroke: Keystroke::parse("alt-n").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            v.handle_key_down(&alt_n, window, cx);
            assert_eq!(v.current_frame(), 1);

            let left = KeyDownEvent {
                keystroke: Keystroke::parse("left").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            v.handle_key_down(&left, window, cx);
            assert_eq!(v.current_frame(), 0);
        });
    });

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&dock, PANEL_VIDEO, window, cx));
    assert!(tear.await.is_ok());

    vcx.update(|window, cx| {
        let sink = DockVideoResizeSink::new(&dock);
        let ctx = sink
            .resize_context(PANEL_VIDEO, cx)
            .expect("floating context");
        assert_eq!(ctx.axis, SnapAxis::Both);
        assert!(ctx.floating);

        assert!(sink.apply_panel_size(
            PANEL_VIDEO,
            FitSize {
                width: 640,
                height: 424,
            },
            window,
            cx,
        ));
        let bounds = dock
            .read(cx)
            .floating_host()
            .read(cx)
            .floating_bounds(PANEL_VIDEO)
            .expect("floating bounds");
        assert_eq!((bounds.width, bounds.height), (640, 424));
    });
}

// parity: ShellTest::hotkeyGestureOnVideoButtonsAndFrameKeys
#[gpui::test]
fn hotkey_gesture_on_video_buttons_and_frame_keys(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let source = Arc::new(DummyVideoFrameSource::with_solid_frame(1280, 720));
    let (view, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_frame_source(Some(Arc::clone(&source) as _), cx);
        v
    });
    let _ = vcx.refresh();

    vcx.update(|window, cx| {
        let initial_tip = view.read(cx).stop_button_tooltip(cx);
        assert_eq!(initial_tip, "Stop\nShift+click to set a shortcut");

        let opened = view.update(cx, |v, cx| {
            v.trigger_button_gesture(
                "VIDEO_STOP",
                Modifiers {
                    shift: true,
                    control: true,
                    ..Modifiers::default()
                },
                point(px(120.0), px(340.0)),
                window,
                cx,
            )
        });
        assert!(opened);
        assert_eq!(source.stop_clicks(), 0);

        let capture = cx.global::<HotkeyCaptureHandle>().0.clone();
        assert!(capture.read(cx).is_open());
        assert_eq!(capture.read(cx).title(cx), "Keys for “Stop”");
        assert!(capture.read(cx).offer_windows());
        assert_eq!(capture.read(cx).selected_window(), HotkeyWindow::Video);
        assert_eq!(capture.read(cx).selected_window().index(), 3);

        let key_u = Keystroke::parse("u").unwrap();
        let handled = capture.update(cx, |popup, cx| {
            popup.handle_key_down(&key_u, Some(window), cx)
        });
        assert!(handled);
        assert!(!capture.read(cx).is_open());

        let keymap = cx.global::<KeymapHandle>().0.clone();
        assert_eq!(
            keymap
                .read(cx)
                .shortcut_for("VIDEO_STOP", Some(HotkeyWindow::Video)),
            Some("U")
        );
        assert_eq!(
            view.read(cx).stop_button_tooltip(cx),
            "Stop (U)\nShift+click to set a shortcut"
        );

        let right = KeyDownEvent {
            keystroke: Keystroke::parse("right").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        let alt_n = KeyDownEvent {
            keystroke: Keystroke::parse("alt-n").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        let left = KeyDownEvent {
            keystroke: Keystroke::parse("left").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };

        let frame0 = view.read(cx).current_frame();
        view.update(cx, |v, cx| v.handle_key_down(&right, window, cx));
        assert_eq!(view.read(cx).current_frame(), frame0 + 1);

        let next_frame_id = hotkey_id_of("GLOBAL_NEXT_FRAME").unwrap();
        let res = keymap.update(cx, |km, cx| {
            km.map_gesture(
                next_frame_id,
                "Alt-N",
                HotkeyWindow::Global,
                HotkeyAnswer::Cancel,
                cx,
            )
        });
        assert!(res.changed);

        view.update(cx, |v, cx| v.handle_key_down(&right, window, cx));
        assert_eq!(view.read(cx).current_frame(), frame0 + 1);

        view.update(cx, |v, cx| v.handle_key_down(&alt_n, window, cx));
        assert_eq!(view.read(cx).current_frame(), frame0 + 2);

        view.update(cx, |v, cx| v.handle_key_down(&left, window, cx));
        assert_eq!(view.read(cx).current_frame(), frame0 + 1);
    });
}

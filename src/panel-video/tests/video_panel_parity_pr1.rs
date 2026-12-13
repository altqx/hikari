#![forbid(unsafe_code)]

use std::sync::Arc;

use gpui::{App, AppContext as _, KeyDownEvent, Keystroke, Modifiers, TestAppContext, px};
use hikari_dock::{
    DockLabels, DockLayout, DockPlacement, DockWorkspace, FloatingWindowConfig, PanelCatalog,
    SideBarFrameState, WorkspaceEnvelope,
};
use hikari_seams::Point2D;
use hikari_shell::{
    CommandAvailability, CommandRegistry, I18nEntity, I18nHandle, PanelRegistration, active_theme,
    install_shell_globals, set_active_theme,
};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_video::sources::{
    DUMMY_VIDEO_DRAWN_LIMIT, dummy_video_drawn_size, dummy_video_frame_ms, parse_dummy_video,
};
use hikari_visual_tools::{ScrollAction, ZoomModel};
use serde_json::json;

use hikari_panel_video::{
    AspectChoice, DummyVideoDialogView, DummyVideoField, DummyVideoFrameSource,
    MemorySnapshotClipboard, PANEL_VIDEO, RenderCostSample, VideoDetailsModel, VideoFilterEntry,
    VideoFrameSource, VideoPanelRegistration, VideoPanelView, VideoScrollSettings,
    VideoSnapshotClipboard, VideoSourceMeta, ZoomPreset, active_video_panel,
    build_dummy_frame_source, install_video_snapshot_clipboard, register_video_commands,
    register_video_panel,
};

fn setup_env(cx: &mut App) {
    install_shell_globals(cx);
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    register_video_panel(cx);
    register_video_commands(cx);
}

fn open_panel_with_dummy(
    cx: &mut TestAppContext,
    w: i32,
    h: i32,
) -> (
    gpui::Entity<VideoPanelView>,
    Arc<DummyVideoFrameSource>,
    &mut gpui::VisualTestContext,
) {
    cx.update(setup_env);
    let source = Arc::new(DummyVideoFrameSource::with_solid_frame(w, h));
    let (view, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_frame_source(Some(Arc::clone(&source) as _), cx);
        v
    });
    let _ = vcx.refresh();
    (view, source, vcx)
}

// parity: ShellTest::videoTransportIconsFollowTheThemeLive
#[gpui::test]
fn video_transport_icons_follow_the_theme_live(cx: &mut TestAppContext) {
    let (view, _source, vcx) = open_panel_with_dummy(cx, 640, 360);

    vcx.update(|_, cx| {
        let dark = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
        set_active_theme("dark", dark, cx);
        let dark_icons = view.read(cx).transport_icons(cx);
        assert_eq!(dark_icons.len(), 5);
        assert_eq!(
            dark_icons.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![
                "playPause",
                "playActualLine",
                "stopVideo",
                "previousFrame",
                "nextFrame",
            ]
        );
        assert_eq!(
            dark_icons.iter().map(|i| i.role).collect::<Vec<_>>(),
            vec![
                "media-play",
                "play-line",
                "media-stop",
                "frame-previous",
                "frame-next",
            ]
        );
        assert_eq!(
            dark_icons
                .iter()
                .map(|i| i.accessible_name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Play",
                "Play the current line",
                "Stop",
                "Previous frame",
                "Next frame",
            ]
        );
        let dark_tint = active_theme(cx).roles.text();
        assert!(dark_icons.iter().all(|i| i.tint == dark_tint));

        let light = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
        set_active_theme("light", light, cx);
        let light_tint = active_theme(cx).roles.text();
        assert_ne!(dark_tint, light_tint);
        let light_icons = view.read(cx).transport_icons(cx);
        assert!(light_icons.iter().all(|i| i.tint == light_tint));
    });
}

// parity: ShellTest::videoPansAndZoomsAsAegisub35
#[gpui::test]
fn video_pans_and_zooms_as_aegisub35(cx: &mut TestAppContext) {
    let (view, _source, vcx) = open_panel_with_dummy(cx, 320, 240);

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_scroll_settings(
                VideoScrollSettings {
                    model: ZoomModel::Aegisub35,
                    wheel: ScrollAction::Nothing,
                    ctrl_wheel: ScrollAction::Zoom,
                    shift_wheel: ScrollAction::Pan,
                    always_fit: false,
                },
                cx,
            );
        });
        assert!(!view.read(cx).is_zoomed_or_panned());
        assert_eq!(
            cx.global::<CommandRegistry>()
                .availability("GLOBAL_RESET_VIDEO_ZOOM", cx),
            CommandAvailability::Disabled(None)
        );

        let center = Point2D::new(160.0, 120.0);
        view.update(cx, |v, cx| {
            assert!(!v.handle_wheel_notches(center, Modifiers::default(), 0.0, 3.0, window, cx));
            assert_eq!(v.zoom_readout_percent(), 100);

            assert!(v.handle_wheel_notches(center, Modifiers::control(), 0.0, 2.0, window, cx));
            assert_eq!(v.zoom_readout_percent(), 125);
            assert!(v.is_zoomed_or_panned());

            let pan_before = v.pan();
            assert!(v.handle_wheel_notches(center, Modifiers::shift(), 0.0, 1.0, window, cx));
            assert!((v.pan().y - (pan_before.y + 5.0)).abs() < 1e-6);
        });

        assert_eq!(
            cx.global::<CommandRegistry>()
                .availability("GLOBAL_RESET_VIDEO_ZOOM", cx),
            CommandAvailability::Enabled
        );
        let reset = CommandRegistry::dispatch_global(
            "GLOBAL_RESET_VIDEO_ZOOM",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("reset zoom");
        assert_eq!(reset, json!({ "zoom": 1.0 }));
        assert!(!view.read(cx).is_zoomed_or_panned());
        assert_eq!(view.read(cx).zoom_readout_percent(), 100);

        view.update(cx, |v, cx| {
            v.set_scroll_settings(
                VideoScrollSettings {
                    model: ZoomModel::Aegisub35,
                    wheel: ScrollAction::Zoom,
                    ctrl_wheel: ScrollAction::Nothing,
                    shift_wheel: ScrollAction::Pan,
                    always_fit: false,
                },
                cx,
            );
            assert!(!v.handle_wheel_notches(center, Modifiers::control(), 0.0, 2.0, window, cx));
            assert_eq!(v.zoom_readout_percent(), 100);
            assert!(v.handle_wheel_notches(center, Modifiers::default(), 0.0, 2.0, window, cx));
            assert_eq!(v.zoom_readout_percent(), 125);
            v.reset_zoom_and_pan(cx);

            v.set_scroll_settings(
                VideoScrollSettings {
                    model: ZoomModel::Legacy,
                    wheel: ScrollAction::Nothing,
                    ctrl_wheel: ScrollAction::Zoom,
                    shift_wheel: ScrollAction::Pan,
                    always_fit: false,
                },
                cx,
            );
            assert!(v.handle_wheel_notches(center, Modifiers::default(), 0.0, 5.0, window, cx));
            assert!(v.zoom_readout_percent() > 100);
        });
    });
}

// parity: ShellTest::videoTransportRowShowsTheTimeAndJumpsTo
#[gpui::test]
fn video_transport_row_shows_the_time_and_jumps_to(cx: &mut TestAppContext) {
    let (view, _source, vcx) = open_panel_with_dummy(cx, 320, 240);

    vcx.update(|window, cx| {
        assert_eq!(view.read(cx).timecode_text(), "0:00:00.00");
        assert_eq!(view.read(cx).frame_status_text(cx), "frame 0 / 1000");

        let opened =
            CommandRegistry::dispatch_global("GLOBAL_JUMP_TO", &json!({}), Some(window), cx)
                .expect("GLOBAL_JUMP_TO");
        assert_eq!(opened, json!({ "timecode": "0:00:00.00" }));
        assert!(view.read(cx).jump_to_state().is_visible());
        assert!(view.read(cx).jump_to_state().has_focus());
        assert_eq!(view.read(cx).jump_to_state().selected_text(), "0:00:00.00");

        view.update(cx, |v, cx| {
            v.type_jump_to("+3f", cx);
            assert_eq!(v.submit_jump_to(cx).unwrap(), 3);
        });
        assert_eq!(view.read(cx).current_frame(), 3);
        assert!(!view.read(cx).jump_to_state().is_visible());

        let _ = CommandRegistry::dispatch_global("GLOBAL_JUMP_TO", &json!({}), Some(window), cx)
            .expect("GLOBAL_JUMP_TO 2");
        view.update(cx, |v, cx| {
            v.type_jump_to("3:99", cx);
            let err = v.submit_jump_to(cx).unwrap_err();
            assert!(err.starts_with("Not a time or frame: 3:99. Try "), "{err}");
        });
        assert!(view.read(cx).jump_to_state().is_visible());
        assert!(view.read(cx).jump_to_state().error().is_some());
        assert_eq!(view.read(cx).current_frame(), 3);

        view.update(cx, |v, cx| v.cancel_jump_to(cx));
        assert!(!view.read(cx).jump_to_state().is_visible());
        assert!(view.read(cx).jump_to_state().error().is_none());
        assert_eq!(view.read(cx).current_frame(), 3);

        view.update(cx, |v, cx| {
            v.open_jump_to(cx);
            v.type_jump_to("0", cx);
            assert_eq!(v.submit_jump_to(cx).unwrap(), 0);
        });
        assert_eq!(view.read(cx).current_frame(), 0);
    });
}

// parity: ShellTest::videoZoomReadoutAndSeekBarKeys
#[gpui::test]
fn video_zoom_readout_and_seek_bar_keys(cx: &mut TestAppContext) {
    let (view, _source, vcx) = open_panel_with_dummy(cx, 320, 240);

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| v.set_keyframes(vec![0, 24, 96, 240], cx));
        assert_eq!(view.read(cx).zoom_readout_text(cx), "Fit");

        view.update(cx, |v, cx| v.toggle_zoom_menu(cx));
        assert!(view.read(cx).is_zoom_menu_open());
        let _ =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_200", &json!({}), Some(window), cx)
                .expect("zoom 200");
        assert_eq!(view.read(cx).zoom_readout_text(cx), "200 %");
        assert_eq!(view.read(cx).zoom_readout_percent(), 200);
        view.update(cx, |v, cx| v.close_zoom_menu(cx));
        assert!(!view.read(cx).is_zoom_menu_open());

        let _ = CommandRegistry::dispatch_global(
            "GLOBAL_RESET_VIDEO_ZOOM",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("reset zoom");
        assert_eq!(view.read(cx).zoom_readout_text(cx), "Fit");
        let _ =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_IN", &json!({}), Some(window), cx)
                .expect("zoom in");
        assert_ne!(view.read(cx).zoom_readout_text(cx), "Fit");
        let _ =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_FIT", &json!({}), Some(window), cx)
                .expect("zoom fit");
        assert_eq!(view.read(cx).zoom_readout_text(cx), "Fit");

        let key = |k: &'static str| KeyDownEvent {
            keystroke: Keystroke::parse(k).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        view.update(cx, |v, cx| {
            assert!(v.seek_bar_handle_key_down(&key("right"), cx));
            assert_eq!(v.current_frame(), 1);
            assert!(v.seek_bar_handle_key_down(&key("left"), cx));
            assert_eq!(v.current_frame(), 0);
            assert!(v.seek_bar_handle_key_down(&key("end"), cx));
            assert_eq!(v.current_frame(), 999);
            assert!(v.seek_bar_handle_key_down(&key("home"), cx));
            assert_eq!(v.current_frame(), 0);
            assert!(v.seek_bar_handle_key_down(&key("pagedown"), cx));
            assert_eq!(v.current_frame(), 24);
            assert!(v.seek_bar_handle_key_down(&key("pageup"), cx));
            assert_eq!(v.current_frame(), 0);
        });
    });
}

// parity: ShellTest::videoViewZoomAspectAndVolume
#[gpui::test]
fn video_view_zoom_aspect_and_volume(cx: &mut TestAppContext) {
    let (view, source, vcx) = open_panel_with_dummy(cx, 1280, 720);

    vcx.update(|window, cx| {
        let _ =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_50", &json!({}), Some(window), cx)
                .expect("50");
        assert_eq!(view.read(cx).zoom_preset(), ZoomPreset::Percent50);
        assert_eq!(view.read(cx).zoom_readout_text(cx), "50 %");

        let _ =
            CommandRegistry::dispatch_global("GLOBAL_VIDEO_ZOOM_100", &json!({}), Some(window), cx)
                .expect("100");
        assert_eq!(view.read(cx).zoom_preset(), ZoomPreset::Percent100);
        assert_eq!(view.read(cx).zoom_readout_text(cx), "100 %");

        let _ = CommandRegistry::dispatch_global(
            "VIDEO_ASPECT_RATIO",
            &json!({ "aspect": "2.35:1" }),
            Some(window),
            cx,
        )
        .expect("aspect 2.35:1");
        assert_eq!(view.read(cx).aspect_choice(), AspectChoice::Scope235);
        assert_eq!(source.last_aspect_override(), Some(Some(2.35)));

        view.update(cx, |v, cx| {
            assert!(v.step_volume_key(false, cx));
            assert_eq!(v.volume_steps(), -2);
            assert!(v.volume() < 1.0);
            assert!(v.step_volume_wheel(-5, cx));
            assert!(v.volume_steps() < -2);
            assert!(v.step_volume_wheel(10, cx));
            assert_eq!(v.volume_steps(), 0);
            assert!((v.volume() - 1.0).abs() < 1e-6);
        });
    });
}

// parity: ShellTest::videoRenderCostOverlayShowsTheFramesCost
#[gpui::test]
fn video_render_cost_overlay_shows_the_frames_cost(cx: &mut TestAppContext) {
    let (view, _source, vcx) = open_panel_with_dummy(cx, 640, 360);

    vcx.update(|window, cx| {
        assert!(!view.read(cx).render_cost_overlay().is_visible());
        assert!(
            !cx.global::<CommandRegistry>()
                .is_checked("GLOBAL_VIDEO_RENDER_COST", cx)
        );

        let toggled = CommandRegistry::dispatch_global(
            "GLOBAL_VIDEO_RENDER_COST",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("toggle render cost");
        assert_eq!(toggled, json!({ "visible": true }));
        assert!(
            cx.global::<CommandRegistry>()
                .is_checked("GLOBAL_VIDEO_RENDER_COST", cx)
        );

        view.update(cx, |v, cx| {
            v.record_render_cost(
                RenderCostSample {
                    frame: 42,
                    decode_ms: 1.25,
                    subtitle_ms: 0.45,
                    composite_ms: 0.30,
                    total_ms: 2.00,
                    dropped: false,
                },
                cx,
            );
        });
        let text = view.read(cx).render_cost_text(cx);
        assert!(text.contains("Render cost"), "{text}");
        assert!(text.contains("#42"), "{text}");
        assert!(text.contains("2.00 ms"), "{text}");
    });
    let _ = vcx.refresh();
}

// parity: ShellTest::videoFiltersSubmenuShowsWholeNames
#[gpui::test]
fn video_filters_submenu_shows_whole_names(cx: &mut TestAppContext) {
    let (view, _source, vcx) = open_panel_with_dummy(cx, 640, 360);

    vcx.update(|_, cx| {
        let names = [
            "LAV Splitter Source",
            "MPEG Video Decoder",
            "Enhanced Video Renderer (Custom Presenter)",
        ];
        view.update(cx, |v, cx| {
            v.set_filters(
                names
                    .iter()
                    .map(|&name| VideoFilterEntry {
                        name: name.to_owned(),
                        has_property_page: name == "MPEG Video Decoder",
                    })
                    .collect(),
                cx,
            );
            v.open_context_menu(cx);
        });
        let model = view.read(cx).context_menu_model(cx);
        assert!(model.opened);
        assert!(model.show_filters);
        assert_eq!(model.filters.len(), names.len());
        for (entry, expected) in model.filters.iter().zip(names.iter()) {
            assert_eq!(entry.name, *expected);
            assert_eq!(entry.has_property_page, *expected == "MPEG Video Decoder");
        }
        view.update(cx, |v, cx| {
            v.close_context_menu(cx);
            v.set_filters(Vec::new(), cx);
        });
        assert!(!view.read(cx).context_menu_model(cx).show_filters);
    });
}

// parity: ShellTest::videoContextMenuAndSnapshots
#[gpui::test]
fn video_context_menu_and_snapshots(cx: &mut TestAppContext) {
    let (view, source, vcx) = open_panel_with_dummy(cx, 32, 16);
    let dir = std::env::temp_dir().join(format!("hikari-vid-ctx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sub_ok = dir.join("clip.ass");
    let sub_missing = dir.join("missing.ass");
    let vid_a = dir.join("clip.mkv");
    let vid_b = dir.join("b.mkv");
    let vid_c = dir.join("c.mkv");
    for p in [&sub_ok, &vid_a, &vid_b, &vid_c] {
        std::fs::write(p, b"ok").unwrap();
    }

    vcx.update(|window, cx| {
        source.set_subtitle_overlay(32, 16, None);
        view.update(cx, |v, cx| {
            v.set_recent_files(
                vec![
                    sub_ok.to_string_lossy().into_owned(),
                    sub_missing.to_string_lossy().into_owned(),
                ],
                vec![
                    vid_a.to_string_lossy().into_owned(),
                    vid_b.to_string_lossy().into_owned(),
                    vid_c.to_string_lossy().into_owned(),
                ],
                cx,
            );
            v.open_context_menu(cx);
        });

        let model = view.read(cx).context_menu_model(cx);
        assert!(model.opened);
        assert_eq!(
            model
                .recent_subtitles
                .iter()
                .map(|r| r.label.as_str())
                .collect::<Vec<_>>(),
            vec!["clip.ass"]
        );
        assert_eq!(
            model
                .recent_videos
                .iter()
                .map(|r| r.label.as_str())
                .collect::<Vec<_>>(),
            vec!["clip.mkv", "b.mkv", "c.mkv"]
        );
        assert!(model.show_export_frame);
        assert!(!model.show_recent);
        assert!(!model.show_fullscreen_bar);
        assert!(!model.show_fullscreen_on);
        assert!(!model.item("videoMenuOpenEditor").unwrap().visible);
        assert!(model.item("videoMenuCopyCoords").unwrap().visible);
        assert!(model.item("videoMenuFullScreen").unwrap().checkable);
        assert!(!model.item("videoMenuFullScreen").unwrap().checked);
        assert_eq!(
            model.item("videoMenuResetZoom").unwrap().text,
            "Reset zoom and pan"
        );
        assert!(!model.item("videoMenuResetZoom").unwrap().enabled);
        assert!(model.item("videoMenuRenderCost").unwrap().checkable);
        assert_eq!(model.item("videoMenuPlayPause").unwrap().text, "Play");
        assert_eq!(model.item("videoMenuPlayPause").unwrap().keys_text, "Space");
        assert!(model.item("videoMenuPlayPause").unwrap().enabled);
        assert!(!model.item("videoMenuStop").unwrap().enabled);
        assert!(model.item("videoMenuAspectRatio").unwrap().enabled);
        for id in [
            "videoMenuSaveSubbedFrame",
            "videoMenuCopySubbedFrame",
            "videoMenuSaveSubtitles",
            "videoMenuCopySubtitles",
            "videoMenuSaveFrame",
            "videoMenuCopyFrame",
        ] {
            assert!(model.item(id).unwrap().enabled, "{id}");
        }

        let raw_png = dir.join("raw.png");
        let subbed_png = dir.join("subbed.png");
        let subs_png = dir.join("subs.png");
        for (cmd, path) in [
            ("VIDEO_SAVE_FRAME_TO_PNG", &raw_png),
            ("VIDEO_SAVE_SUBBED_FRAME_TO_PNG", &subbed_png),
            ("VIDEO_SAVE_SUBTITLES_TO_PNG", &subs_png),
        ] {
            let res = CommandRegistry::dispatch_global(
                cmd,
                &json!({ "path": path.to_string_lossy() }),
                Some(window),
                cx,
            )
            .expect(cmd);
            assert_eq!(res["width"], 32);
            assert_eq!(res["height"], 16);
            let bytes = std::fs::read(path).unwrap();
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        }
        assert_ne!(
            std::fs::read(&raw_png).unwrap(),
            std::fs::read(&subbed_png).unwrap()
        );
    });

    let _ = std::fs::remove_dir_all(&dir);
}

// parity: ShellTest::videoSnapshotsReachTheSystemClipboard
#[gpui::test]
fn video_snapshots_reach_the_system_clipboard(cx: &mut TestAppContext) {
    let (view, source, vcx) = open_panel_with_dummy(cx, 32, 16);
    let clipboard = Arc::new(MemorySnapshotClipboard::new());

    vcx.update(|window, cx| {
        install_video_snapshot_clipboard(Arc::clone(&clipboard) as _, cx);
        source.set_subtitle_overlay(32, 16, None);

        let _ = CommandRegistry::dispatch_global(
            "VIDEO_COPY_FRAME_TO_CLIPBOARD",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("copy raw frame");
        let plain = clipboard.read_snapshot().expect("plain snapshot");
        let plain_png = clipboard.last_png().expect("plain png");
        assert_eq!(&plain_png[..8], b"\x89PNG\r\n\x1a\n");

        let _ = CommandRegistry::dispatch_global(
            "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("copy subbed frame");
        let subbed = clipboard.read_snapshot().expect("subbed snapshot");
        assert_eq!((subbed.width, subbed.height), (32, 16));
        assert_ne!(plain.rgba, subbed.rgba);

        let _ = CommandRegistry::dispatch_global(
            "VIDEO_COPY_SUBTITLES_TO_CLIPBOARD",
            &json!({}),
            Some(window),
            cx,
        )
        .expect("copy subtitles");
        let subs = clipboard.read_snapshot().expect("subtitles snapshot");
        assert_eq!(subs.rgba[3], 255);
        assert_eq!(subs.rgba[7], 0);
        let _ = view;
    });
}

// parity: ShellTest::dummyVideoBoxesTakeTypingAfterAClick
#[gpui::test]
fn dummy_video_boxes_take_typing_after_a_click(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let (dialog, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        DummyVideoDialogView::new(i18n, cx)
    });

    vcx.update(|window, cx| {
        dialog.update(cx, |d, cx| {
            d.open(Some(window), cx);
            assert!(d.is_open());

            d.click_fps_arrow(Some(window), cx);
            assert_eq!(d.focused_field(), Some(DummyVideoField::Fps));
            assert!(d.type_into_focused_field("25", true, cx));
            assert_eq!(d.fps_text(), "25");

            d.click_width_step(1, Some(window), cx);
            assert_eq!(d.focused_field(), Some(DummyVideoField::Width));
            assert!(d.type_into_focused_field("640", true, cx));
            assert_eq!(d.width(), 640);
        });
    });
}

// parity: ShellTest::dummyVideoFromItsDialog
#[gpui::test]
fn dummy_video_from_its_dialog(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let (dialog, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        DummyVideoDialogView::new(i18n, cx)
    });

    vcx.update(|window, cx| {
        dialog.update(cx, |d, cx| {
            d.open(Some(window), cx);
            assert_eq!(d.rgb(), (47, 163, 254));
            d.open_colour_popover(cx);
            assert!(d.is_colour_popover_open());
            d.set_rgb(255, 0, 0, cx);
            assert_eq!(d.colour_text(), "&H0000FF&");

            let esc = KeyDownEvent {
                keystroke: Keystroke::parse("escape").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            d.handle_key_down(&esc, window, cx);
            assert!(!d.is_colour_popover_open());
            assert!(d.is_open());

            d.set_width(640, cx);
            d.set_height(480, cx);
            d.set_duration_text("0:00:10.00", cx);
            d.set_checkerboard(true, cx);
            let (path, spec) = d.accept(cx).expect("accept dummy video");
            assert!(!d.is_open());
            assert!(path.starts_with("?dummy:"));
            assert!(path.ends_with(":c"));
            assert_eq!((spec.width, spec.height), (640, 480));
            assert_eq!((spec.red, spec.green, spec.blue), (255, 0, 0));
            assert!(spec.pattern);
        });
    });
}

// parity: ShellTest::dummyVideoTakesAnExactFractionalRate
#[gpui::test]
fn dummy_video_takes_an_exact_fractional_rate(cx: &mut TestAppContext) {
    cx.update(setup_env);
    let (dialog, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        DummyVideoDialogView::new(i18n, cx)
    });

    vcx.update(|window, cx| {
        let (path, spec) = dialog.update(cx, |d, cx| {
            d.open(Some(window), cx);
            assert!(d.fps_presets().contains(&"24000/1001"));
            d.focus_field(DummyVideoField::Fps, Some(window), cx);
            d.type_into_focused_field("24000/1001", true, cx);
            assert_eq!(d.fps_text(), "24000/1001");
            d.set_duration_text("0:01:00.00", cx);
            assert_eq!(d.frames_summary(cx), "This gives 1438 frames");
            d.set_width(320, cx);
            d.set_height(240, cx);
            d.accept(cx).expect("accept exact rate dummy")
        });

        assert_eq!(path, "?dummy:24000/1001:1438:320:240:47:163:254:");
        assert_eq!(spec.frames, 1438);
        assert_eq!(dummy_video_frame_ms(&spec, 1437), 1437 * 1001 / 24);

        let i18n = cx.global::<I18nHandle>().0.clone();
        let details = VideoDetailsModel::from_dummy(&spec, i18n.read(cx).runtime());
        assert_eq!(details.title, "Video details");
        assert_eq!(details.file, "Dummy video");
        assert_eq!(details.resolution, "320 × 240 (4:3)");
        assert_eq!(details.frame_rate, "23.976 fps (24000/1001)");
        assert_eq!(details.length, "1438 frames (0:00:59.93)");
        assert_eq!(details.colour_space, "RGB, 8-bit");
        assert_eq!(
            details.matrix,
            "BT.601, TV range (not tagged; guessed from the size)"
        );
    });
}

// parity: ShellTest::aDummyOver8192IsDrawnSmallerButReportedAsAsked
#[gpui::test]
fn dummy_over_8192_is_drawn_smaller_but_reported_as_asked(cx: &mut TestAppContext) {
    let raw = "?dummy:24000/1001:120:16384:4096:32:64:128:";
    let spec = parse_dummy_video(raw).expect("parse >8192 dummy");
    let (drawn_w, drawn_h) = dummy_video_drawn_size(&spec);
    assert_eq!(drawn_w, DUMMY_VIDEO_DRAWN_LIMIT);
    assert_eq!(drawn_h, 2048);

    let source = build_dummy_frame_source(&spec, raw.to_owned()).expect("build dummy source");
    let meta = source.metadata().expect("metadata");
    assert_eq!((meta.width, meta.height), (16384, 4096));
    let frame = source.current_video_frame().expect("drawn frame");
    assert_eq!((frame.width, frame.height), (8192, 2048));

    cx.update(setup_env);
    let (view, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut v = VideoPanelView::new(i18n, cx);
        v.set_frame_source(Some(Arc::new(source)), cx);
        v
    });
    let _ = vcx.refresh();
    let vp = vcx.update(|_, cx| view.read(cx).viewport());
    assert_eq!((vp.video_width, vp.video_height), (16384, 4096));
}

// parity: ShellTest::theVideoPanelMovesClosesAndFloatsWhileFramesArrive
#[gpui::test]
async fn video_panel_moves_closes_and_floats_while_frames_arrive(cx: &mut TestAppContext) {
    cx.update(|cx| {
        hikari_dock::init(cx);
        setup_env(cx);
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
            "video-move-float-dock",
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

    let source = Arc::new(DummyVideoFrameSource::with_solid_frame(640, 360));
    vcx.update(|_, cx| {
        let view = active_video_panel(cx).expect("mounted video panel");
        view.update(cx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as _), cx);
            v.seek_to_frame(5, cx);
        });
        assert_eq!(view.read(cx).current_frame(), 5);
    });

    let tear =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&dock, PANEL_VIDEO, window, cx));
    assert!(tear.await.is_ok());

    vcx.update(|window, cx| {
        assert!(
            dock.read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_VIDEO)
        );
        let view = active_video_panel(cx).expect("active while floating");
        view.update(cx, |v, cx| {
            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 120, 128, 128);
            v.seek_to_frame(10, cx);
            let _ = v.poll_vsync_now(cx);
        });
        assert_eq!(view.read(cx).current_frame(), 10);

        DockWorkspace::dock_back_panel(&dock, PANEL_VIDEO, window, cx).expect("dock back");
        assert!(
            !dock
                .read(cx)
                .floating_host()
                .read(cx)
                .is_floating(PANEL_VIDEO)
        );
        view.update(cx, |v, cx| v.seek_to_frame(20, cx));
        assert_eq!(view.read(cx).current_frame(), 20);
    });
    let _ = vcx.refresh();
    vcx.update(|_, cx| {
        let view = active_video_panel(cx).expect("active after dock back");
        assert!(view.read(cx).paint_stats().video_paints >= 1);
    });
}

// parity: video_workflow
#[gpui::test]
fn video_workflow_end_to_end(cx: &mut TestAppContext) {
    let (view, source, vcx) = open_panel_with_dummy(cx, 320, 240);

    vcx.update(|window, cx| {
        assert_eq!(view.read(cx).frame_status_text(cx), "frame 0 / 1000");

        source.set_subtitle_overlay(320, 240, Some([0, 0, 320, 40]));
        view.update(cx, |v, cx| v.seek_to_frame(24, cx));
        assert_eq!(view.read(cx).current_frame(), 24);
        assert_eq!(view.read(cx).frame_status_text(cx), "frame 24 / 1000");

        let next =
            CommandRegistry::dispatch_global("GLOBAL_NEXT_FRAME", &json!({}), Some(window), cx)
                .expect("next frame");
        assert_eq!(next, json!({ "frame": 25 }));
        assert_eq!(view.read(cx).frame_status_text(cx), "frame 25 / 1000");
    });
    let _ = vcx.refresh();
    vcx.update(|_, cx| {
        let stats = view.read(cx).paint_stats();
        assert!(stats.video_paints >= 1);
        assert!(stats.subtitle_paints >= 1);
        assert_eq!(stats.last_subtitle_dirty_rect, Some([0, 0, 320, 40]));
    });
}

// parity: playback_workflow
#[gpui::test]
fn playback_workflow_end_to_end(cx: &mut TestAppContext) {
    let (view, source, vcx) = open_panel_with_dummy(cx, 320, 240);

    vcx.update(|window, cx| {
        assert!(!view.read(cx).is_playing());
        assert_eq!(view.read(cx).transport_icons(cx)[0].accessible_name, "Play");

        let play =
            CommandRegistry::dispatch_global("VIDEO_PLAY_PAUSE", &json!({}), Some(window), cx)
                .expect("play");
        assert_eq!(play, json!({ "playing": true }));
        assert_eq!(
            view.read(cx).transport_icons(cx)[0].accessible_name,
            "Pause"
        );
        assert!(view.read(cx).is_vsync_scheduled());

        let mut presented = Vec::new();
        for frame in 1..=6 {
            source.set_vsync_ready(true);
            view.update(cx, |v, cx| {
                assert!(v.poll_vsync_now(cx));
                v.seek_to_frame(frame, cx);
                presented.push(v.current_frame());
            });
        }
        assert_eq!(presented, vec![1, 2, 3, 4, 5, 6]);
        assert!(source.vsync_polls() >= 6);

        let pause =
            CommandRegistry::dispatch_global("VIDEO_PLAY_PAUSE", &json!({}), Some(window), cx)
                .expect("pause");
        assert_eq!(pause, json!({ "playing": false }));
        assert_eq!(view.read(cx).transport_icons(cx)[0].accessible_name, "Play");

        let stop = CommandRegistry::dispatch_global("VIDEO_STOP", &json!({}), Some(window), cx)
            .expect("stop");
        assert_eq!(stop, json!({ "playing": false }));
        assert_eq!(source.stop_clicks(), 1);
    });
}

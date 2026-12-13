use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, ClipboardItem, Context, CursorStyle, Keystroke,
    Modifiers, MouseButton, Render, Window, div, prelude::*, px, size,
};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_seams::{
    Point2D, Rect2D, TextExtents, TextMeasurePort, TextMeasureStyle, Timecodes, VideoMetadata,
    VideoViewport,
};
use hikari_shell::{
    CommandRegistry, I18nEntity, I18nHandle, Keymap, MediaSessionEntity, MediaSessionHandle,
    ServiceRegistryGlobal, SharedSessionEntity, SharedSessionHandle, UserGuideRouter,
    VideoOverlayOutcome, VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind,
    WorkspaceEntity, WorkspaceHandle, install_shell_globals, parse_accel,
};
use hikari_subtitle::{LineId, SubtitleFormat};
use hikari_visual_overlay::{
    FullscreenVisualHost, FullscreenVisualMode, PerspectiveTrackingDialogState,
    VisualInspectorLayout, VisualInspectorState, VisualKeyContext, VisualKeyOutcome, VisualSubBar,
    VisualToolGuideState, VisualToolRail, VisualToolRailLayout, VisualToolsHandle, activate_family,
    batch_pick_tooltip, batch_target_text, dispatch_visual_key_press, group_label_text,
    notice_text, option_tooltip_text, register, warning_text,
};
use hikari_visual_tools::{
    Family, Key, LineWarning, PointF, SegmentEdit, Tier, ToolOptionKind, ValueEdit,
    cross_coefficients, cross_script_point, keys, rail_order,
};
use serde_json::json;

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let size = style.font_size.max(8.0);
        let chars = text.chars().count().max(1) as f64;
        Some(TextExtents {
            width: chars * size * 0.55 * (style.scale_x / 100.0).max(0.1)
                + (chars - 1.0).max(0.0) * style.spacing,
            height: size * (style.scale_y / 100.0).max(0.1),
            descent: size * 0.2,
            ext_lead: 0.0,
        })
    }
}

struct OverlayHarnessRoot {
    rail: gpui::Entity<VisualToolRail>,
    bar: gpui::Entity<VisualSubBar>,
}

impl Render for OverlayHarnessRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(self.rail.clone())
            .child(self.bar.clone())
    }
}

const DEFAULT_SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,second\r\n";

fn setup_shell(cx: &mut App, script: &str) {
    install_shell_globals(cx);
    cx.update_global::<ServiceRegistryGlobal, _>(|reg, _| {
        reg.set_text_measure(Arc::new(FixedMeasure));
    });
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut entity = SharedSessionEntity::new();
        entity.bind_workspace(&workspace, cx);
        entity
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));

    let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
    let first = doc.lines().next().expect("fixture line").id;
    let doc_id = workspace.update(cx, |ws, wcx| ws.create_unsaved(doc, wcx));
    if let Some(session_ent) = workspace.read(cx).session_entity(doc_id) {
        session_ent.update(cx, |ent, scx| {
            ent.set_selection(
                Selection {
                    active: Some(first),
                    selected: BTreeSet::from([first]),
                    anchor: Some(first),
                    extent: None,
                },
                scx,
            );
        });
    }
    register(cx);
}

fn open_cfr_video(
    cx: &mut App,
    w: i32,
    h: i32,
    fps_num: i64,
    fps_den: i64,
    frame_count: i64,
    at_ms: i64,
) {
    let media = cx.global::<MediaSessionHandle>().0.clone();
    media.update(cx, |m, mcx| {
        let tc = Timecodes::cfr(fps_num, fps_den, frame_count);
        let duration_ms = tc.ms_at_frame(frame_count - 1).unwrap_or(5000);
        m.update_timeline(
            |tl| {
                tl.set_video(
                    None,
                    VideoMetadata {
                        width: w,
                        height: h,
                        sar_num: 1,
                        sar_den: 1,
                        frame_count,
                        duration_ms,
                        ..VideoMetadata::default()
                    },
                    tc,
                    Vec::new(),
                );
                tl.set_current_frame(tl.frame_at_ms(at_ms));
            },
            mcx,
        );
        m.seek_ms(at_ms, Instant::now(), mcx);
    });
}

fn seek_video_ms(cx: &mut App, at_ms: i64) {
    let media = cx.global::<MediaSessionHandle>().0.clone();
    media.update(cx, |m, mcx| {
        m.seek_ms(at_ms, Instant::now(), mcx);
        m.update_timeline(
            |tl| {
                tl.set_current_frame(tl.frame_at_ms(at_ms));
            },
            mcx,
        );
    });
}

fn viewport_of(w: i32, h: i32) -> VideoViewport {
    VideoViewport {
        script_width: f64::from(w),
        script_height: f64::from(h),
        video_width: w,
        video_height: h,
        sar_num: 1,
        sar_den: 1,
        stage_rect: Rect2D::new(0.0, 0.0, f64::from(w), f64::from(h)),
        image_rect: Rect2D::new(0.0, 0.0, f64::from(w), f64::from(h)),
        zoom: 1.0,
        pan: Point2D::new(0.0, 0.0),
        scale_factor: 1.0,
        frame: Some(24),
        pts_ms: 1000,
        generation: 1,
    }
}

fn letterboxed_viewport(
    stage_w: f64,
    stage_h: f64,
    img_x: f64,
    img_y: f64,
    img_w: f64,
    img_h: f64,
) -> VideoViewport {
    VideoViewport {
        script_width: 640.0,
        script_height: 480.0,
        video_width: 640,
        video_height: 480,
        sar_num: 1,
        sar_den: 1,
        stage_rect: Rect2D::new(0.0, 0.0, stage_w, stage_h),
        image_rect: Rect2D::new(img_x, img_y, img_w, img_h),
        zoom: (img_w / 640.0).min(img_h / 480.0),
        pan: Point2D::new(0.0, 0.0),
        scale_factor: 1.0,
        frame: Some(24),
        pts_ms: 1000,
        generation: 2,
    }
}

fn active_session(cx: &App) -> gpui::Entity<hikari_shell::DocumentSessionEntity> {
    cx.global::<WorkspaceHandle>()
        .0
        .read(cx)
        .active_session_entity()
        .expect("active session")
}

fn line_ids(cx: &App) -> Vec<LineId> {
    active_session(cx)
        .read(cx)
        .document()
        .lines()
        .map(|l| l.id)
        .collect()
}

fn line_text(cx: &App, idx: usize) -> String {
    let session = active_session(cx);
    let line = session
        .read(cx)
        .document()
        .lines()
        .nth(idx)
        .expect("dialogue line");
    String::from_utf8_lossy(&line.text).into_owned()
}

fn select_line_idx(cx: &mut App, idx: usize) -> LineId {
    let id = line_ids(cx)[idx];
    let session = active_session(cx);
    session.update(cx, |ent, scx| {
        ent.set_selection(
            Selection {
                active: Some(id),
                selected: BTreeSet::from([id]),
                anchor: Some(id),
                extent: None,
            },
            scx,
        );
    });
    id
}

fn history_names(cx: &App) -> Vec<String> {
    active_session(cx)
        .read(cx)
        .history_steps()
        .into_iter()
        .map(|s| String::from_utf8_lossy(&s.name).into_owned())
        .collect()
}

fn send_ptr(
    cx: &mut App,
    win: &mut Window,
    vp: &VideoViewport,
    kind: VideoPointerKind,
    pos: Point2D,
    button: Option<MouseButton>,
    modifiers: Modifiers,
) -> VideoOverlayOutcome {
    cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
        reg.dispatch_pointer(
            &VideoPointerEvent {
                kind,
                position: pos,
                button,
                modifiers,
            },
            vp,
            win,
            cx,
        )
    })
}

fn click_at(
    cx: &mut App,
    win: &mut Window,
    vp: &VideoViewport,
    pos: Point2D,
    button: MouseButton,
    modifiers: Modifiers,
) {
    send_ptr(cx, win, vp, VideoPointerKind::Move, pos, None, modifiers);
    send_ptr(
        cx,
        win,
        vp,
        VideoPointerKind::Down,
        pos,
        Some(button),
        modifiers,
    );
    send_ptr(
        cx,
        win,
        vp,
        VideoPointerKind::Up,
        pos,
        Some(button),
        modifiers,
    );
}

fn drag_line(
    cx: &mut App,
    win: &mut Window,
    vp: &VideoViewport,
    from: Point2D,
    to: Point2D,
    button: MouseButton,
    steps: usize,
) {
    let modifiers = Modifiers::none();
    send_ptr(cx, win, vp, VideoPointerKind::Move, from, None, modifiers);
    send_ptr(
        cx,
        win,
        vp,
        VideoPointerKind::Down,
        from,
        Some(button),
        modifiers,
    );
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let p = Point2D::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        send_ptr(cx, win, vp, VideoPointerKind::Move, p, None, modifiers);
    }
    send_ptr(
        cx,
        win,
        vp,
        VideoPointerKind::Up,
        to,
        Some(button),
        modifiers,
    );
}

async fn open_harness_window(
    session: &hikari_test_support::HeadlessSession,
) -> gpui::WindowHandle<OverlayHarnessRoot> {
    session
        .open_window(size(px(800.0), px(600.0)), |_w, cx| {
            let rail = cx.new(|_| VisualToolRail::new());
            let bar = cx.new(|_| VisualSubBar::new());
            cx.new(|_| OverlayHarnessRoot { rail, bar })
        })
        .await
        .expect("open harness window")
}

// parity: ShellTest::perspectiveTrackingAppliesPowerPinData
#[test]
fn perspective_tracking_applies_power_pin_data() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 360\r\n\
\r\n\
[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:01.20,Default,,0,0,0,,{\\pos(320,180)}Sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);

            let err = PerspectiveTrackingDialogState::availability(cx)
                .expect_err("disabled without video");
            assert_eq!(err, "Open a video first");

            open_cfr_video(cx, 640, 360, 25, 1, 100, 1000);
            let frames = PerspectiveTrackingDialogState::availability(cx)
                .expect("enabled with video");
            assert!(frames > 1, "expected >1 frames, got {frames}");

            let mut data = "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t25\n\tSource Width\t640\n\tSource Height\t360\n\n".to_owned();
            let corners = [(2, 100, 100), (3, 300, 100), (4, 100, 200), (5, 300, 200)];
            for (pin, x, y) in corners {
                data.push_str(&format!(
                    "Effects\tCC Power Pin #1\tCC Power Pin-000{pin}\n\tFrame\tX pixels\tY pixels\n"
                ));
                for i in 0..frames {
                    data.push_str(&format!("\t{i}\t{}\t{y}\n", x + 4 * i));
                }
                data.push('\n');
            }
            data.push_str("End of Keyframe Data\n");

            cx.write_to_clipboard(ClipboardItem::new_string(data.clone()));
            let mut dlg = PerspectiveTrackingDialogState::default();
            let clip_text = cx
                .read_from_clipboard()
                .and_then(|c| c.text())
                .unwrap_or_else(|| data.clone());
            assert!(dlg.open_with_clipboard_text(Some(&clip_text), cx));
            assert!(dlg.visible);
            assert_eq!(dlg.data, data);
            assert!(dlg.apply_enabled);
            assert!(dlg.fit_flat);

            dlg.set_data("not tracking data", cx);
            assert!(!dlg.apply_enabled);
            assert!(
                dlg.status_text.contains("Power-Pin"),
                "unexpected status: {}",
                dlg.status_text
            );

            dlg.set_data(data, cx);
            assert!(dlg.apply_enabled);

            let before = history_names(cx).len();
            assert!(dlg.apply(cx));
            assert!(!dlg.visible);
            let hist = history_names(cx);
            assert_eq!(hist.len(), before + 1);
            assert_eq!(hist.last().map(String::as_str), Some("Perspective tracking"));

            let sess = active_session(cx);
            assert_eq!(sess.read(cx).document().lines().count(), frames as usize);
            assert_eq!(sess.read(cx).selection().selected.len(), frames as usize);
        });
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualToolRailCrosshairAndCopyCoordinates
#[test]
fn visual_tool_rail_crosshair_and_copy_coordinates() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                assert_eq!(handle.read(cx).active_family(), Family::Crosshair);

                let p = Point2D::new(320.0, 240.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    p,
                    None,
                    Modifiers::none(),
                );
                assert!(handle.read(cx).hide_cursor());
                let ov = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                assert!(!ov.is_empty());

                let copy = CommandRegistry::dispatch_global(
                    "VIDEO_COPY_COORDS",
                    &json!({}),
                    Some(window),
                    cx,
                )
                .expect("copy coords");
                assert_eq!(copy["coords"], json!("320,240"));
                assert_eq!(handle.read(cx).last_copied_coords(), Some("320,240"));

                let steps = history_names(cx).len();
                let mut ctrl_mod = Modifiers::none();
                ctrl_mod.control = true;
                click_at(cx, window, &vp, p, MouseButton::Left, ctrl_mod);
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Visual positioning tool")
                );
                assert!(line_text(cx, 0).starts_with("{\\pos("));
                assert_eq!(line_text(cx, 1), "second");

                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Leave,
                    Point2D::new(799.0, 599.0),
                    None,
                    Modifiers::none(),
                );
                let ov_after = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                assert!(ov_after.is_empty());
                assert!(!handle.read(cx).hide_cursor());
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::videoPointerIsTheToolsOnlyOverThePicture
#[test]
fn video_pointer_is_the_tools_only_over_the_picture() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = letterboxed_viewport(900.0, 600.0, 130.0, 60.0, 640.0, 480.0);

        session
            .update_window(win, |_, window, cx| {
                let handle = cx.global::<VisualToolsHandle>().0.clone();

                let bar_pts = [
                    Point2D::new(50.0, 200.0),
                    Point2D::new(820.0, 200.0),
                    Point2D::new(400.0, 20.0),
                    Point2D::new(400.0, 570.0),
                ];
                let inside_pts = [
                    Point2D::new(450.0, 300.0),
                    Point2D::new(134.0, 64.0),
                    Point2D::new(766.0, 536.0),
                ];

                for pt in inside_pts {
                    let out = send_ptr(
                        cx,
                        window,
                        &vp,
                        VideoPointerKind::Move,
                        pt,
                        None,
                        Modifiers::none(),
                    );
                    assert!(out.is_consumed());
                    assert!(handle.read(cx).pointer_in_picture());
                    assert!(handle.read(cx).hide_cursor());
                }

                for pt in bar_pts {
                    let out = send_ptr(
                        cx,
                        window,
                        &vp,
                        VideoPointerKind::Move,
                        pt,
                        None,
                        Modifiers::none(),
                    );
                    assert_eq!(out, VideoOverlayOutcome::Ignored);
                    assert!(!handle.read(cx).pointer_in_picture());
                    assert!(!handle.read(cx).hide_cursor());
                    assert_eq!(
                        cx.global::<VideoOverlayRegistry>().cursor(pt, &vp),
                        CursorStyle::Arrow
                    );
                }

                let steps = history_names(cx).len();
                let mut ctrl_mod = Modifiers::none();
                ctrl_mod.control = true;
                click_at(cx, window, &vp, bar_pts[0], MouseButton::Left, ctrl_mod);
                assert_eq!(history_names(cx).len(), steps);
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualGesturesCommitOnReleaseAndEscCancels
#[test]
fn visual_gestures_commit_on_release_and_esc_cancels() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Position, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                assert_eq!(handle.read(cx).active_family(), Family::Position);

                let first_id = line_ids(cx)[0];
                let sess = cx
                    .global::<SharedSessionHandle>()
                    .0
                    .read(cx)
                    .active_session()
                    .unwrap();
                sess.update(cx, |ent, scx| {
                    assert!(ent.edit_draft_text(first_id, b"typed".to_vec(), scx));
                });

                let steps = history_names(cx).len();
                let p = Point2D::new(320.0, 240.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    p,
                    None,
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Down,
                    p,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    Point2D::new(330.0, 246.0),
                    None,
                    Modifiers::none(),
                );
                assert!(handle.read(cx).gesture_active());
                assert_eq!(line_text(cx, 0), "first");

                let km = Keymap::with_defaults();
                let esc = Keystroke::parse("escape").unwrap();
                assert_eq!(
                    dispatch_visual_key_press(
                        &km,
                        &esc,
                        VisualKeyContext {
                            video_focused: true,
                            ..VisualKeyContext::default()
                        },
                        &vp,
                        Some(window),
                        cx,
                    ),
                    VisualKeyOutcome::Consumed
                );
                assert!(!handle.read(cx).gesture_active());
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    Point2D::new(330.0, 246.0),
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                assert_eq!(history_names(cx).len(), steps);
                assert_eq!(
                    sess.read(cx).session().draft_text(),
                    Some(b"typed".as_slice())
                );

                drag_line(
                    cx,
                    window,
                    &vp,
                    p,
                    Point2D::new(330.0, 245.0),
                    MouseButton::Left,
                    5,
                );
                let hist = history_names(cx);
                assert_eq!(hist.len(), steps + 2);
                assert_eq!(hist[hist.len() - 2], "Edit Line");
                assert_eq!(hist[hist.len() - 1], "Visual positioning tool");
                assert!(line_text(cx, 0).ends_with(")}typed"));
                assert_eq!(line_text(cx, 1), "second");

                let ids = line_ids(cx);
                sess.update(cx, |ent, scx| {
                    ent.set_selection(
                        Selection {
                            active: Some(ids[0]),
                            selected: ids.iter().copied().collect(),
                            anchor: Some(ids[0]),
                            extent: Some(ids[1]),
                        },
                        scx,
                    );
                });
                let picked = handle.update(cx, |c, ccx| c.pick_selected(ccx));
                assert_eq!(picked, 2);
                assert_eq!(batch_target_text(2, cx), "2 lines");
                assert!(batch_pick_tooltip(2, cx).contains("2 line"));

                select_line_idx(cx, 1);
                let before = history_names(cx).len();
                drag_line(
                    cx,
                    window,
                    &vp,
                    p,
                    Point2D::new(324.0, 244.0),
                    MouseButton::Left,
                    2,
                );
                assert_eq!(history_names(cx).len(), before + 1);
                assert!(line_text(cx, 0).starts_with("{\\pos("));
                assert!(line_text(cx, 1).starts_with("{\\pos("));

                handle.update(cx, |c, ccx| c.clear_picked_lines(ccx));
                assert_eq!(handle.read(cx).batch_count(), 0);
                assert_eq!(batch_target_text(0, cx), "Changes the active line");
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualPositionAndMoveTools
#[test]
fn visual_position_and_move_tools() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Position, cx);
                let p = Point2D::new(200.0, 180.0);
                click_at(cx, window, &vp, p, MouseButton::Right, Modifiers::none());
                assert!(
                    line_text(cx, 0).starts_with("{\\pos(200,180)}"),
                    "unexpected: {}",
                    line_text(cx, 0)
                );

                activate_family(Family::Move, cx);
                let start = Point2D::new(150.0, 120.0);
                let end = Point2D::new(400.0, 300.0);
                drag_line(cx, window, &vp, start, end, MouseButton::Right, 4);
                assert!(
                    line_text(cx, 0).contains("\\move("),
                    "expected \\move in {}",
                    line_text(cx, 0)
                );
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Visual movement tool")
                );
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::pickOnTheVideoSetsAPointAndTheToolSeesNoClick
#[test]
fn pick_on_the_video_sets_a_point_and_the_tool_sees_no_click() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,80)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        let (picked, expected) = session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Position, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let sign_before = line_text(cx, 0);
                let steps = history_names(cx).len();

                let picked: Arc<Mutex<Option<Option<Point2D>>>> = Arc::new(Mutex::new(None));
                let picked_cb = Arc::clone(&picked);
                VideoOverlayRegistry::begin_point_pick_global(
                    None,
                    Box::new(move |pt, _| {
                        *picked_cb.lock().unwrap() = Some(pt);
                    }),
                    cx,
                );

                let at = Point2D::new(357.0, 261.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    at,
                    None,
                    Modifiers::none(),
                );
                assert_eq!(
                    cx.global::<VideoOverlayRegistry>().cursor(at, &vp),
                    CursorStyle::Crosshair
                );

                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Down,
                    at,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                assert!(!handle.read(cx).gesture_active());
                assert!(!cx.global::<VideoOverlayRegistry>().is_point_pick_active());

                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    Point2D::new(369.0, 261.0),
                    None,
                    Modifiers::none(),
                );
                assert!(!handle.read(cx).gesture_active());
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    Point2D::new(369.0, 261.0),
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                assert!(!handle.read(cx).gesture_active());

                assert_eq!(line_text(cx, 0), sign_before);
                assert_eq!(history_names(cx).len(), steps);
                assert_ne!(
                    cx.global::<VideoOverlayRegistry>().cursor(at, &vp),
                    CursorStyle::Crosshair
                );

                handle.update(cx, |c, _| c.sync_viewport(&vp));
                let view = handle.read(cx).video_view().clone();
                let coeff = cross_coefficients(&view);
                let expected = cross_script_point(
                    &view,
                    coeff.x,
                    coeff.y,
                    view.to_device(at.x),
                    view.to_device(at.y),
                );
                (picked, expected)
            })
            .unwrap();

        session.update(|_| {});
        let got = picked
            .lock()
            .unwrap()
            .flatten()
            .expect("picked point delivered");
        assert!((got.x - f64::from(expected.x)).abs() < 1.0);
        assert!((got.y - f64::from(expected.y)).abs() < 1.0);
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::aDoubleClickThatBeginsWithAPickNeverReachesTheTool
#[test]
fn a_double_click_that_begins_with_a_pick_never_reaches_the_tool() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,80)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        let picked: Arc<Mutex<Option<Option<Point2D>>>> = Arc::new(Mutex::new(None));
        let picked_cb = Arc::clone(&picked);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Position, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let sign_before = line_text(cx, 0);
                assert!(sign_before.contains("\\pos(100,80)"));

                VideoOverlayRegistry::begin_point_pick_global(
                    None,
                    Box::new(move |pt, _| {
                        *picked_cb.lock().unwrap() = Some(pt);
                    }),
                    cx,
                );

                let at = Point2D::new(357.0, 261.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Down,
                    at,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    at,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::DoubleClick,
                    at,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    at,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );

                assert!(!cx.global::<VideoOverlayRegistry>().is_point_pick_active());
                assert!(!handle.read(cx).gesture_active());
                assert_eq!(line_text(cx, 0), sign_before);
            })
            .unwrap();

        session.update(|_| {});
        let got = *picked.lock().unwrap();
        assert!(
            matches!(got, Some(Some(p)) if (p.x - 357.0).abs() < 1.0 && (p.y - 261.0).abs() < 1.0)
        );
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::vectorClipCommandsChooseTheRowsButtons
#[test]
fn vector_clip_commands_choose_the_rows_buttons() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 320\r\n\
PlayResY: 240\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\clip(m 10 10 l 100 10 100 100)}clipped\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 320, 240, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;

        session
            .update_window(win, |_, window, cx| {
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                assert_ne!(handle.read(cx).active_family(), Family::VectorClip);

                let modes = [
                    ("VIDEO_VECTOR_CLIP_BEZIER", "mode2"),
                    ("VIDEO_VECTOR_CLIP_DRAG", "mode0"),
                    ("VIDEO_VECTOR_CLIP_LINE", "mode1"),
                    ("VIDEO_VECTOR_CLIP_BSPLINE", "mode3"),
                    ("VIDEO_VECTOR_CLIP_POINT", "mode4"),
                    ("VIDEO_VECTOR_CLIP_DELETE", "mode5"),
                    ("VIDEO_VECTOR_CLIP_FREEHAND", "freehand"),
                ];
                for (symbol, opt_name) in modes {
                    let res =
                        CommandRegistry::dispatch_global(symbol, &json!({}), Some(window), cx)
                            .expect(symbol);
                    assert_eq!(res["applied"], json!(true), "{symbol}");
                    assert_eq!(
                        handle.read(cx).active_family(),
                        Family::VectorClip,
                        "{symbol}"
                    );
                    let opts = handle.update(cx, |c, ccx| c.options(ccx));
                    let opt = opts.iter().find(|o| o.name == opt_name).expect(opt_name);
                    assert!(opt.checked, "{symbol} -> {opt_name} not checked");
                }

                let steps = history_names(cx).len();
                let inv1 = CommandRegistry::dispatch_global(
                    "VIDEO_VECTOR_CLIP_INVERT",
                    &json!({}),
                    Some(window),
                    cx,
                )
                .expect("invert 1");
                assert_eq!(inv1["applied"], json!(true));
                assert_eq!(history_names(cx).len(), steps + 1);
                assert!(
                    line_text(cx, 0).starts_with("{\\iclip(m 10 10 l 100 10 100 100)}"),
                    "got {}",
                    line_text(cx, 0)
                );

                let inv2 = CommandRegistry::dispatch_global(
                    "VIDEO_VECTOR_CLIP_INVERT",
                    &json!({}),
                    Some(window),
                    cx,
                )
                .expect("invert 2");
                assert_eq!(inv2["applied"], json!(true));
                assert_eq!(history_names(cx).len(), steps + 2);
                assert!(line_text(cx, 0).starts_with("{\\clip(m "));
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualToolOptionIconsFollowTheModel
#[test]
fn visual_tool_option_icons_follow_the_model() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);

            let handle = cx.global::<VisualToolsHandle>().0.clone();
            let mut toggles = 0usize;
            for &family in rail_order() {
                if family == Family::Crosshair {
                    continue;
                }
                activate_family(family, cx);
                assert_eq!(handle.read(cx).active_family(), family);
                let opts = handle.update(cx, |c, ccx| c.options(ccx));
                for opt in opts {
                    if opt.kind == ToolOptionKind::Toggle {
                        assert!(
                            !opt.icon_role.is_empty(),
                            "toggle {} in {:?} has empty icon_role",
                            opt.name,
                            family
                        );
                        toggles += 1;
                    }
                }
            }
            assert!(toggles >= 15, "expected >=15 toggle options, got {toggles}");
        });
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualPositionHelperDragEndsWhenBlocked
#[test]
fn visual_position_helper_drag_ends_when_blocked() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,{\\an5\\pos(100,80)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Position, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();

                let helper_centre = |cx: &mut App| -> Option<PointF> {
                    let ov = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                    for poly in &ov.polygons {
                        if poly.points.len() == 4 {
                            let dx = (poly.points[2].x - poly.points[0].x).abs();
                            if (dx - 8.0).abs() < 0.5 {
                                return Some(PointF::new(
                                    (poly.points[0].x + poly.points[2].x) * 0.5,
                                    (poly.points[0].y + poly.points[2].y) * 0.5,
                                ));
                            }
                        }
                    }
                    None
                };

                let at = Point2D::new(280.0, 210.0);
                click_at(cx, window, &vp, at, MouseButton::Middle, Modifiers::none());
                let h0 = helper_centre(cx).expect("helper square placed");
                assert!(
                    (f64::from(h0.x) - at.x).abs() <= 1.5 && (f64::from(h0.y) - at.y).abs() <= 1.5
                );

                let dragged = Point2D::new(300.0, 220.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Down,
                    at,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    dragged,
                    None,
                    Modifiers::none(),
                );
                let h1 = helper_centre(cx).expect("helper dragged");
                assert!(
                    (f64::from(h1.x) - dragged.x).abs() <= 1.5
                        && (f64::from(h1.y) - dragged.y).abs() <= 1.5
                );

                seek_video_ms(cx, 1700);
                let w = handle.update(cx, |c, ccx| c.warning(ccx));
                assert_eq!(w, LineWarning::NotVisible);
                assert!(warning_text(w, cx).is_some());

                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    dragged,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                seek_video_ms(cx, 1000);
                assert_eq!(
                    handle.update(cx, |c, ccx| c.warning(ccx)),
                    LineWarning::None
                );

                let h2 = helper_centre(cx).expect("helper visible again");
                assert!(
                    (f64::from(h2.x) - dragged.x).abs() <= 1.5
                        && (f64::from(h2.y) - dragged.y).abs() <= 1.5
                );

                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    Point2D::new(330.0, 245.0),
                    None,
                    Modifiers::none(),
                );
                let h3 = helper_centre(cx).expect("helper stayed at dragged pos");
                assert!(
                    (f64::from(h3.x) - dragged.x).abs() <= 1.5
                        && (f64::from(h3.y) - dragged.y).abs() <= 1.5
                );
                assert_eq!(line_text(cx, 0), "{\\an5\\pos(100,80)}sign");
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualMoveTwoPointsOnVfrVideo
#[test]
fn visual_move_two_points_on_vfr_video() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 320\r\n\
PlayResY: 240\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:00.60,0:00:01.00,Default,,0,0,0,,{\\an5\\pos(160,120)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            let pts: Vec<i64> = (0..30).map(|i| i * 50).collect();
            let tc = Timecodes::vfr(pts, 50.0);
            let media = cx.global::<MediaSessionHandle>().0.clone();
            media.update(cx, |m, mcx| {
                m.update_timeline(
                    |tl| {
                        tl.set_video(
                            None,
                            VideoMetadata {
                                width: 320,
                                height: 240,
                                sar_num: 1,
                                sar_den: 1,
                                frame_count: 30,
                                duration_ms: 1500,
                                ..VideoMetadata::default()
                            },
                            tc,
                            Vec::new(),
                        );
                        tl.set_current_frame(Some(12));
                    },
                    mcx,
                );
                m.seek_ms(600, Instant::now(), mcx);
            });
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(320, 240);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Move, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                assert!(handle.update(cx, |c, ccx| c.set_option("twoPoints", 1, ccx)));

                let steps = history_names(cx).len();
                let p1 = Point2D::new(130.0, 130.0);
                let p2 = Point2D::new(170.0, 142.0);
                click_at(cx, window, &vp, p1, MouseButton::Left, Modifiers::none());
                click_at(cx, window, &vp, p2, MouseButton::Left, Modifiers::none());

                let notices = handle.update(cx, |c, _| c.take_notices());
                assert!(!notices.is_empty());
                assert_eq!(
                    notice_text(notices.last().unwrap(), cx),
                    "Video must be set at least one frame after the line\u{2019}s start time"
                );
                assert_eq!(history_names(cx).len(), steps);
                assert_eq!(line_text(cx, 0), "{\\an5\\pos(160,120)}sign");

                seek_video_ms(cx, 750);
                assert_eq!(handle.update(cx, |c, ccx| c.video_time_ms(ccx)), 750);

                click_at(cx, window, &vp, p2, MouseButton::Left, Modifiers::none());
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Visual movement tool")
                );
                assert!(
                    line_text(cx, 0).starts_with("{\\an5\\move("),
                    "got {}",
                    line_text(cx, 0)
                );
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualScaleAndRotationsThroughThePanel
#[test]
fn visual_scale_and_rotations_through_the_panel() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(160,120)}third\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Scale, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();

                let expected_names = [
                    ("byRectangle", "frame-to-scale"),
                    ("scaleX", "scale-x"),
                    ("keepAspect", "scale-aspect-ratio"),
                    ("scaleY", "scale-y"),
                    ("customRectangle", "custom-frame-to-scale"),
                    ("changeAll", "tool-scale-rotation"),
                    ("preserveProportions", "resample"),
                ];
                let opts = handle.update(cx, |c, ccx| c.options(ccx));
                for (name, role) in expected_names {
                    let o = opts.iter().find(|o| o.name == name).expect(name);
                    assert_eq!(o.icon_role, role, "{name}");
                    assert!(
                        !option_tooltip_text(&o.tooltip_key, cx).is_empty(),
                        "{name}"
                    );
                }
                let scale_x = opts.iter().find(|o| o.name == "scaleX").unwrap();
                assert_eq!(option_tooltip_text(&scale_x.tooltip_key, cx), "Scale width");

                assert!(handle.update(cx, |c, ccx| c.set_option("byRectangle", 1, ccx)));
                let opts2 = handle.update(cx, |c, ccx| c.options(ccx));
                assert!(
                    opts2
                        .iter()
                        .find(|o| o.name == "byRectangle")
                        .unwrap()
                        .checked
                );
                assert!(
                    opts2
                        .iter()
                        .find(|o| o.name == "keepAspect")
                        .unwrap()
                        .enabled
                );

                assert!(handle.update(cx, |c, ccx| c.set_option("byRectangle", 0, ccx)));
                let steps = history_names(cx).len();
                drag_line(
                    cx,
                    window,
                    &vp,
                    Point2D::new(260.0, 200.0),
                    Point2D::new(340.0, 200.0),
                    MouseButton::Left,
                    4,
                );
                assert_eq!(history_names(cx).len(), steps + 1);
                assert!(
                    line_text(cx, 0).contains("\\fscx"),
                    "got {}",
                    line_text(cx, 0)
                );

                activate_family(Family::RotationZ, cx);
                let r_steps = history_names(cx).len();
                drag_line(
                    cx,
                    window,
                    &vp,
                    Point2D::new(260.0, 120.0),
                    Point2D::new(260.0, 180.0),
                    MouseButton::Left,
                    4,
                );
                assert_eq!(history_names(cx).len(), r_steps + 1);
                assert!(
                    line_text(cx, 0).contains("\\frz"),
                    "got {}",
                    line_text(cx, 0)
                );

                activate_family(Family::RotationXY, cx);
                let xy_steps = history_names(cx).len();
                drag_line(
                    cx,
                    window,
                    &vp,
                    Point2D::new(200.0, 200.0),
                    Point2D::new(260.0, 200.0),
                    MouseButton::Left,
                    4,
                );
                assert_eq!(history_names(cx).len(), xy_steps + 1);
                assert!(
                    line_text(cx, 0).contains("\\fry"),
                    "got {}",
                    line_text(cx, 0)
                );
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualInspectorBarValues
#[test]
fn visual_inspector_bar_values() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(160,120)}third\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);

            activate_family(Family::Scale, cx);
            let handle = cx.global::<VisualToolsHandle>().0.clone();
            let opts = handle.update(cx, |c, ccx| c.options(ccx));
            let vals = handle.update(cx, |c, ccx| c.values(ccx));

            let rect_opt = opts.iter().find(|o| o.name == "byRectangle").unwrap();
            let tags_opt = opts.iter().find(|o| o.name == "changeAll").unwrap();
            assert_eq!(group_label_text(&rect_opt.group, cx), "Rectangle");
            assert_eq!(group_label_text(&tags_opt.group, cx), "Tags");

            let fscx = vals.iter().find(|v| v.name == "fscx").unwrap();
            let fscy = vals.iter().find(|v| v.name == "fscy").unwrap();
            assert_eq!(fscx.group, fscy.group);
            assert_eq!(fscx.label, "X");
            assert_eq!(fscx.text, "100");
            assert_eq!(fscx.unit, "%");

            let mut inspector = VisualInspectorState::new();
            let steps = history_names(cx).len();
            inspector.begin_value_edit("fscx", &fscx.text);
            inspector.set_value_draft("150");
            assert!(inspector.commit_value_edit(cx));
            assert_eq!(history_names(cx).len(), steps + 1);
            assert_eq!(
                history_names(cx).last().map(String::as_str),
                Some("Visual scaling tool")
            );
            assert!(line_text(cx, 0).contains("\\fscx150"));

            let steps_after = history_names(cx).len();
            inspector.begin_value_edit("fscx", "150");
            inspector.set_value_draft("90");
            assert_eq!(inspector.cancel_value_edit().as_deref(), Some("150"));
            assert_eq!(history_names(cx).len(), steps_after);
            assert!(!handle.read(cx).gesture_active());

            assert_eq!(
                VisualInspectorState::scrub_cursor(),
                CursorStyle::ResizeLeftRight
            );
            let fscy_now = handle
                .update(cx, |c, ccx| c.values(ccx))
                .into_iter()
                .find(|v| v.name == "fscy")
                .unwrap();
            assert!(inspector.begin_scrub(&fscy_now, 100.0));
            assert!(inspector.scrub_move(120.0, false, cx));
            assert!(inspector.end_scrub(120.0, false, cx));
            assert!(line_text(cx, 0).contains("\\fscy"));
        });
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualRailIsDisabledForOtherFormats
#[test]
fn visual_rail_is_disabled_for_other_formats() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            let handle = cx.global::<VisualToolsHandle>().0.clone();
            assert!(handle.read(cx).rail_enabled(cx));

            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let mut srt_doc = SubtitleDocument::new(load_ass(DEFAULT_SCRIPT.as_bytes()).document);
            srt_doc.set_format(SubtitleFormat::Srt);
            let srt_id = ws.update(cx, |w, wcx| w.create_unsaved(srt_doc, wcx));
            ws.update(cx, |w, wcx| w.set_active(srt_id, wcx));

            assert!(!handle.read(cx).rail_enabled(cx));
            activate_family(Family::Scale, cx);
            assert_eq!(handle.read(cx).active_family(), Family::Crosshair);
        });
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualCrosshairFollowsTheDocumentFormat
#[test]
fn visual_crosshair_follows_the_document_format() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let ws = cx.global::<WorkspaceHandle>().0.clone();
                let ass_id = ws.read(cx).active_document().unwrap();

                let mut srt_doc =
                    SubtitleDocument::new(load_ass(DEFAULT_SCRIPT.as_bytes()).document);
                srt_doc.set_format(SubtitleFormat::Srt);
                let srt_id = ws.update(cx, |w, wcx| w.create_unsaved(srt_doc, wcx));
                ws.update(cx, |w, wcx| w.set_active(srt_id, wcx));

                assert!(!handle.read(cx).rail_enabled(cx));
                let p = Point2D::new(200.0, 150.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    p,
                    None,
                    Modifiers::none(),
                );
                let ov = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                assert!(!ov.is_empty());

                let steps = history_names(cx).len();
                let mut ctrl_mod = Modifiers::none();
                ctrl_mod.control = true;
                click_at(cx, window, &vp, p, MouseButton::Left, ctrl_mod);
                assert_eq!(history_names(cx).len(), steps);
                assert_eq!(line_text(cx, 0), "first");

                ws.update(cx, |w, wcx| w.set_active(ass_id, wcx));
                assert!(handle.read(cx).rail_enabled(cx));
                let ass_steps = history_names(cx).len();
                click_at(cx, window, &vp, p, MouseButton::Left, ctrl_mod);
                assert_eq!(history_names(cx).len(), ass_steps + 1);
                assert!(line_text(cx, 0).starts_with("{\\pos("));
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualToolsNeverWriteTheReference
#[test]
fn visual_tools_never_write_the_reference() {
    const REF_SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ref\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, REF_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let ref_session = cx
                    .global::<SharedSessionHandle>()
                    .0
                    .read(cx)
                    .active_session()
                    .unwrap();
                ref_session.update(cx, |ent, scx| {
                    ent.update_session(scx, |s| s.set_protected(true));
                });

                let rev_before = ref_session.read(cx).session().revision();
                let steps_before = ref_session.read(cx).history_steps().len();
                assert!(!handle.read(cx).rail_enabled(cx));
                assert!(!handle.read(cx).has_editable_session(cx));

                let p = Point2D::new(320.0, 240.0);
                let mut ctrl_mod = Modifiers::none();
                ctrl_mod.control = true;
                click_at(cx, window, &vp, p, MouseButton::Left, ctrl_mod);
                click_at(cx, window, &vp, p, MouseButton::Middle, Modifiers::none());

                assert!(!handle.read(cx).gesture_active());
                assert_eq!(ref_session.read(cx).session().revision(), rev_before);
                assert_eq!(ref_session.read(cx).history_steps().len(), steps_before);
                assert_eq!(line_text(cx, 0), "ref");

                let ws = cx.global::<WorkspaceHandle>().0.clone();
                let target_doc =
                    SubtitleDocument::new(load_ass(DEFAULT_SCRIPT.as_bytes()).document);
                let first_target = target_doc.lines().next().unwrap().id;
                let target_id = ws.update(cx, |w, wcx| w.create_unsaved(target_doc, wcx));
                ws.update(cx, |w, wcx| w.set_active(target_id, wcx));
                if let Some(ent) = ws.read(cx).session_entity(target_id) {
                    ent.update(cx, |e, scx| {
                        e.set_selection(
                            Selection {
                                active: Some(first_target),
                                selected: BTreeSet::from([first_target]),
                                anchor: Some(first_target),
                                extent: None,
                            },
                            scx,
                        );
                    });
                }

                assert!(handle.read(cx).rail_enabled(cx));
                let target_steps = history_names(cx).len();
                click_at(cx, window, &vp, p, MouseButton::Left, ctrl_mod);
                assert_eq!(history_names(cx).len(), target_steps + 1);
                assert!(line_text(cx, 0).starts_with("{\\pos("));
                assert_eq!(ref_session.read(cx).session().revision(), rev_before);
                assert_eq!(ref_session.read(cx).history_steps().len(), steps_before);
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualClipsDrawEditAndInvert
#[test]
fn visual_clips_draw_edit_and_invert() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::RectangleClip, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let inv_opt = handle
                    .update(cx, |c, ccx| c.options(ccx))
                    .into_iter()
                    .find(|o| o.name == "invert")
                    .expect("invert option");
                assert_eq!(inv_opt.icon_role, "clip-invert");
                assert_eq!(option_tooltip_text(&inv_opt.tooltip_key, cx), "Invert clip");

                let steps = history_names(cx).len();
                let a = Point2D::new(160.0, 120.0);
                let b = Point2D::new(480.0, 360.0);
                drag_line(cx, window, &vp, a, b, MouseButton::Left, 4);
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Visual rectangular clipping tool")
                );
                assert!(line_text(cx, 0).starts_with("{\\clip("));

                assert!(handle.update(cx, |c, ccx| c.set_option("invert", 1, ccx)));
                assert!(line_text(cx, 0).starts_with("{\\iclip("));
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualClipFreehandAndTheSegmentMenu
#[test]
fn visual_clip_freehand_and_the_segment_menu() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                handle.update(cx, |c, _| c.set_freehand_smoothing(Family::VectorClip, 45));
                activate_family(Family::VectorClip, cx);

                let fh = handle
                    .update(cx, |c, ccx| c.options(ccx))
                    .into_iter()
                    .find(|o| o.name == "freehand")
                    .expect("freehand option");
                assert_eq!(fh.icon_role, "vector-freehand");
                assert_eq!(option_tooltip_text(&fh.tooltip_key, cx), "Freehand");

                assert!(handle.update(cx, |c, ccx| c.set_option("freehand", 1, ccx)));
                let val_of = |cx: &mut App, name: &str| {
                    handle
                        .update(cx, |c, ccx| c.values(ccx))
                        .into_iter()
                        .find(|v| v.name == name)
                        .map(|v| v.text)
                        .unwrap_or_default()
                };
                assert_eq!(val_of(cx, "smoothing"), "45");
                assert!(val_of(cx, "strokeCurves").is_empty());

                let steps = history_names(cx).len();
                let start = Point2D::new(128.0, 240.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    start,
                    None,
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Down,
                    start,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                for i in 1..=60 {
                    let fx = 0.2 + 0.01 * f64::from(i);
                    let fy = 0.5 + 0.2 * (f64::from(i) * std::f64::consts::PI / 15.0).sin();
                    send_ptr(
                        cx,
                        window,
                        &vp,
                        VideoPointerKind::Move,
                        Point2D::new(640.0 * fx, 480.0 * fy),
                        None,
                        Modifiers::none(),
                    );
                }
                assert_eq!(history_names(cx).len(), steps);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    Point2D::new(512.0, 240.0),
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                assert_eq!(history_names(cx).len(), steps + 1);
                let txt = line_text(cx, 0);
                assert!(
                    txt.starts_with("{\\clip(m ") && txt.contains(" b "),
                    "got {txt}"
                );
                let curves: i32 = val_of(cx, "strokeCurves").parse().unwrap();
                assert!(curves > 0);
                assert_eq!(
                    val_of(cx, "strokePoints").parse::<i32>().unwrap(),
                    curves + 1
                );

                assert!(handle.update(cx, |c, ccx| c.set_value(
                    "smoothing",
                    "0",
                    ValueEdit::Commit,
                    ccx
                )));
                assert_eq!(history_names(cx).len(), steps + 1);
                assert!(val_of(cx, "strokeCurves").parse::<i32>().unwrap() > curves);
                assert_eq!(
                    handle.read(cx).freehand_smoothing(Family::VectorClip),
                    Some(0)
                );

                assert!(handle.update(cx, |c, ccx| c.set_option("mode1", 1, ccx)));
                let sess = cx
                    .global::<SharedSessionHandle>()
                    .0
                    .read(cx)
                    .active_session()
                    .unwrap();
                sess.update(cx, |ent, scx| {
                    assert!(ent.undo(scx));
                });
                assert_eq!(line_text(cx, 0), "first");

                let a = Point2D::new(160.0, 144.0);
                let b = Point2D::new(480.0, 144.0);
                click_at(cx, window, &vp, a, MouseButton::Left, Modifiers::none());
                click_at(cx, window, &vp, b, MouseButton::Left, Modifiers::none());
                assert!(line_text(cx, 0).contains(" l "), "got {}", line_text(cx, 0));

                let mid = Point2D::new(320.0, 144.0);
                let seg = handle
                    .update(cx, |c, ccx| c.segment_at(mid, &vp, ccx))
                    .expect("hit straight segment");
                assert!(!seg.curve);
                assert!(handle.update(cx, |c, ccx| {
                    c.edit_segment(seg, SegmentEdit::MakeCurve, mid, &vp, ccx)
                }));
                assert!(line_text(cx, 0).contains(" b "), "got {}", line_text(cx, 0));
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualClipPreviewReachesTheVideo
#[test]
fn visual_clip_preview_reaches_the_video() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 320\r\n\
PlayResY: 240\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\clip(m 0 0 l 160 0 160 120 0 120)\\p1}m 0 0 l 320 0 320 240 0 240\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 320, 240, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(320, 240);

        session
            .update_window(win, |_, window, cx| {
                select_line_idx(cx, 1);
                activate_family(Family::VectorClip, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                assert!(handle.update(cx, |c, ccx| c.set_option("mode0", 1, ccx)));

                let original = line_text(cx, 1);
                let steps = history_names(cx).len();

                let corner = Point2D::new(160.0, 120.0);
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Move,
                    corner,
                    None,
                    Modifiers::none(),
                );
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Down,
                    corner,
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                for i in 1..=4 {
                    send_ptr(
                        cx,
                        window,
                        &vp,
                        VideoPointerKind::Move,
                        Point2D::new(160.0 + 35.0 * f64::from(i), 120.0 + 25.0 * f64::from(i)),
                        None,
                        Modifiers::none(),
                    );
                }
                assert!(handle.read(cx).gesture_active());
                let preview = handle
                    .read(cx)
                    .preview_ass_bytes(cx)
                    .expect("active preview override during drag");
                let preview_str = String::from_utf8_lossy(&preview);
                assert!(
                    preview_str.contains("300 220"),
                    "preview missing dragged point: {preview_str}"
                );
                assert_eq!(line_text(cx, 1), original);
                assert_eq!(history_names(cx).len(), steps);

                select_line_idx(cx, 0);
                handle.update(cx, |c, ccx| c.sync_session(ccx));
                assert!(!handle.read(cx).gesture_active());
                send_ptr(
                    cx,
                    window,
                    &vp,
                    VideoPointerKind::Up,
                    Point2D::new(300.0, 220.0),
                    Some(MouseButton::Left),
                    Modifiers::none(),
                );
                assert_eq!(history_names(cx).len(), steps);
                assert_eq!(line_text(cx, 1), original);

                select_line_idx(cx, 1);
                drag_line(
                    cx,
                    window,
                    &vp,
                    corner,
                    Point2D::new(300.0, 220.0),
                    MouseButton::Left,
                    4,
                );
                assert_eq!(history_names(cx).len(), steps + 1);
                assert!(
                    line_text(cx, 1).contains("\\clip(m 0 0 l 160 0 300 220 0 120)"),
                    "got {}",
                    line_text(cx, 1)
                );
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualDrawingShapesAndTheirEditor
#[test]
fn visual_drawing_shapes_and_their_editor() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(40,40)}\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Drawing, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let opts = handle.update(cx, |c, ccx| c.options(ccx));

                let roles = [
                    "vector-drag",
                    "vector-line",
                    "vector-bezier",
                    "vector-bspline",
                    "vector-point",
                    "vector-delete",
                ];
                for (i, role) in roles.iter().enumerate() {
                    let o = opts.iter().find(|o| o.name == format!("mode{i}")).unwrap();
                    assert_eq!(o.icon_role, *role);
                    assert_eq!(o.checked, i == 1);
                    assert!(o.enabled);
                }
                assert!(opts.iter().all(|o| o.name != "invert"));

                let shape = opts
                    .iter()
                    .find(|o| o.name == "shape")
                    .expect("shape choice");
                assert_eq!(
                    shape.choices,
                    vec![
                        "Choose",
                        "rectangle",
                        "circle",
                        "rounded square 1",
                        "rounded square 2",
                        "rounded square 3",
                        "Edit",
                    ]
                );
                assert_eq!(shape.index, 0);

                assert!(handle.update(cx, |c, ccx| c.set_option("shape", 1, ccx)));
                let steps = history_names(cx).len();
                drag_line(
                    cx,
                    window,
                    &vp,
                    Point2D::new(100.0, 100.0),
                    Point2D::new(260.0, 200.0),
                    MouseButton::Left,
                    4,
                );
                assert_eq!(history_names(cx).len(), steps + 1);
                assert!(
                    line_text(cx, 0).contains("\\p1"),
                    "got {}",
                    line_text(cx, 0)
                );

                let mut editor = hikari_visual_overlay::ShapesEditorState::open(cx);
                let before_count = editor.edition().presets().len();
                editor.add_shape(&line_text(cx, 0), Tier::Mine, cx);
                assert_eq!(editor.edition().presets().len(), before_count + 1);
                assert!(editor.can_undo());
                let updated_choices = handle
                    .update(cx, |c, ccx| c.options(ccx))
                    .into_iter()
                    .find(|o| o.name == "shape")
                    .unwrap()
                    .choices;
                assert_eq!(updated_choices.len(), shape.choices.len() + 1);
                assert!(editor.undo(cx));
                assert!(!editor.can_undo());
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualPositionShifterThroughThePanel
#[test]
fn visual_position_shifter_through_the_panel() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(160,120)\\org(100,100)}third\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(40,40)\\org(10,10)}fourth\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(60,60)}filtered\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                let ids = line_ids(cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                handle.update(cx, |c, ccx| {
                    c.set_hidden_lines(BTreeSet::from([ids[2]]), ccx);
                    c.set_ignore_filtered(true, ccx);
                    c.pick_lines(ids.clone(), ccx);
                });
                activate_family(Family::PositionShifter, cx);

                let expected = [
                    ("positions", "shift-position", "Move position points"),
                    (
                        "moveStarts",
                        "shift-move-start",
                        "Change \\move starting points",
                    ),
                    ("moveEnds", "shift-move-end", "Change \\move ending points"),
                    ("clips", "shift-clips", "Move clips"),
                    ("drawings", "shift-drawings", "Move drawings;"),
                    ("origins", "shift-origins", "Move \\org points"),
                ];
                let opts = handle.update(cx, |c, ccx| c.options(ccx));
                for (i, (name, role, tip_prefix)) in expected.iter().enumerate() {
                    let o = opts.iter().find(|o| o.name == *name).expect(name);
                    assert_eq!(o.icon_role, *role);
                    assert_eq!(o.checked, i == 0);
                    assert!(o.enabled);
                    let tip = option_tooltip_text(&o.tooltip_key, cx);
                    assert!(tip.starts_with(tip_prefix), "{name}: {tip}");
                }

                assert!(handle.update(cx, |c, ccx| c.set_option("origins", 1, ccx)));

                let steps = history_names(cx).len();
                let from = Point2D::new(160.0, 120.0);
                let to = Point2D::new(170.0, 120.0);
                drag_line(cx, window, &vp, from, to, MouseButton::Left, 2);
                assert_eq!(history_names(cx).len(), steps + 1);
                assert!(
                    line_text(cx, 0).contains("\\pos(170,120)"),
                    "got {}",
                    line_text(cx, 0)
                );
                assert!(
                    line_text(cx, 0).contains("\\org(110,100)"),
                    "got {}",
                    line_text(cx, 0)
                );
                assert!(
                    line_text(cx, 1).contains("\\pos(50,40)"),
                    "got {}",
                    line_text(cx, 1)
                );
                assert_eq!(line_text(cx, 2), "{\\pos(60,60)}filtered");
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualPerspectiveThroughThePanel
#[test]
fn visual_perspective_through_the_panel() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,5,10,10,10,1\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(320,240)}Sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Perspective, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let opts = handle.update(cx, |c, ccx| c.options(ccx));
                assert!(opts.iter().any(|o| o.name == "plane"));
                assert!(opts.iter().any(|o| o.name == "grid"));

                let ov = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                assert!(!ov.polygons.is_empty(), "perspective quad overlay expected");

                let corner = ov.polygons[0].points[0];
                let from = Point2D::new(f64::from(corner.x), f64::from(corner.y));
                let to = Point2D::new(from.x - 15.0, from.y - 10.0);
                let steps = history_names(cx).len();
                drag_line(cx, window, &vp, from, to, MouseButton::Left, 4);
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Visual perspective tool")
                );
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualGradientThroughThePanel
#[test]
fn visual_gradient_through_the_panel() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,5,10,10,10,1\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(320,240)\\c&H0000FF&}Sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Gradient, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let opts = handle.update(cx, |c, ccx| c.options(ccx));
                assert!(opts.iter().any(|o| o.name == "apply"));

                drag_line(
                    cx,
                    window,
                    &vp,
                    Point2D::new(260.0, 240.0),
                    Point2D::new(380.0, 240.0),
                    MouseButton::Left,
                    4,
                );
                let ov = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                assert!(!ov.is_empty());

                let steps = history_names(cx).len();
                let enter = Key {
                    key: keys::RETURN,
                    ..Key::default()
                };
                assert!(handle.update(cx, |c, ccx| c.handle_key(&enter, ccx)));
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Gradient")
                );
                assert!(line_ids(cx).len() > 1);
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualTextOnPathThroughThePanel
#[test]
fn visual_text_on_path_through_the_panel() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,5,10,10,10,1\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\clip(m 100 240 l 500 240)}PATH\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, _window, cx| {
                activate_family(Family::TextOnPath, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let ov = handle.update(cx, |c, ccx| c.active_overlay(&vp, ccx).clone());
                assert!(!ov.is_empty());

                let steps = history_names(cx).len();
                let enter = Key {
                    key: keys::RETURN,
                    ..Key::default()
                };
                assert!(handle.update(cx, |c, ccx| c.handle_key(&enter, ccx)));
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_eq!(
                    history_names(cx).last().map(String::as_str),
                    Some("Text on path")
                );
                assert_eq!(line_ids(cx).len(), 5);
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualAllTagsThroughThePanel
#[test]
fn visual_all_tags_through_the_panel() {
    const SCRIPT: &str = "[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 640\r\n\
PlayResY: 480\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\blur2}third\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;
        let vp = viewport_of(640, 480);

        session
            .update_window(win, |_, window, cx| {
                activate_family(Family::Hydra, cx);
                let handle = cx.global::<VisualToolsHandle>().0.clone();
                let opts = handle.update(cx, |c, ccx| c.options(ccx));

                let tag_opt = opts.iter().find(|o| o.name == "tag").expect("tag option");
                assert_eq!(
                    option_tooltip_text(&tag_opt.tooltip_key, cx),
                    "List of tags the visual tool can edit"
                );
                assert_eq!(tag_opt.choices[tag_opt.index as usize], "blur");
                assert!(tag_opt.searchable);
                assert!(!tag_opt.sections.is_empty());

                let mut inspector = VisualInspectorState::new();
                inspector.set_open_choice_menu(Some("tag".to_owned()));
                inspector.set_choice_filter("sha");
                let filtered = inspector.filtered_choice_indices(tag_opt);
                assert!(!filtered.is_empty());
                assert!(
                    filtered
                        .iter()
                        .all(|&i| { tag_opt.choices[i].to_ascii_lowercase().contains("sha") })
                );

                let steps = history_names(cx).len();
                drag_line(
                    cx,
                    window,
                    &vp,
                    Point2D::new(200.0, 200.0),
                    Point2D::new(260.0, 200.0),
                    MouseButton::Left,
                    4,
                );
                assert_eq!(history_names(cx).len(), steps + 1);
                assert_ne!(line_text(cx, 0), "{\\blur2}third");

                let mut editor = hikari_visual_overlay::AllTagsEditorState::open(cx);
                let before_len = editor.edition().tags().len();
                editor.add_tag(Tier::Mine, cx);
                assert_eq!(editor.edition().tags().len(), before_len + 1);
                assert!(editor.undo(cx));
                assert_eq!(editor.edition().tags().len(), before_len);
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualToolRailFoldsUnderMoreTools
#[test]
fn visual_tool_rail_folds_under_more_tools() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            let order = rail_order();

            let short = VisualToolRailLayout::compute(260.0, Family::Crosshair);
            assert!(short.overflows);
            assert!(short.more_visible);
            assert!(short.all_buttons_fit());
            assert!(short.rail_width <= 34.0);
            assert!(short.visible_families.len() < order.len());
            assert_eq!(
                short.visible_families.as_slice(),
                &order[..short.visible_families.len()]
            );
            assert!(short.visible_families.contains(&Family::Crosshair));
            let last = *order.last().unwrap();
            assert!(!short.visible_families.contains(&last));

            let with_last = VisualToolRailLayout::compute(260.0, last);
            assert!(with_last.visible_families.contains(&last));
            assert_eq!(
                with_last.visible_families.len(),
                short.visible_families.len()
            );
            assert_eq!(*with_last.visible_families.last().unwrap(), last);
            assert!(with_last.all_buttons_fit());
            assert_eq!(
                with_last.visible_families.len() + with_last.folded_families.len(),
                order.len()
            );
            for f in &with_last.folded_families {
                assert!(!with_last.visible_families.contains(f));
            }

            let tall = VisualToolRailLayout::compute(800.0, Family::Crosshair);
            assert!(!tall.overflows);
            assert!(!tall.more_visible);
            assert_eq!(tall.visible_families.as_slice(), order);
            assert!(tall.folded_families.is_empty());
            assert!(tall.all_buttons_fit());
        });
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::visualInspectorBarFitsOneLine
#[test]
fn visual_inspector_bar_fits_one_line() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
            let handle = cx.global::<VisualToolsHandle>().0.clone();

            for width in [360.0f32, 540.0, 900.0] {
                for &family in rail_order() {
                    activate_family(family, cx);
                    let opts = handle.update(cx, |c, ccx| c.options(ccx));
                    let vals = handle.update(cx, |c, ccx| c.values(ccx));
                    let layout = VisualInspectorLayout::compute(family, &opts, &vals, width, cx);

                    assert!(layout.line_height > 20.0 && layout.line_height < 40.0);
                    if family == Family::Crosshair {
                        assert!(!layout.bar_visible);
                        assert!(layout.pointer_readout_visible);
                        continue;
                    }
                    assert!(layout.bar_visible);
                    assert!(!layout.pointer_readout_visible);
                    assert!(
                        layout.fits_one_line(),
                        "family {family:?} overflowed at width {width}"
                    );
                    if !layout.folded_segments.is_empty() {
                        assert!(layout.more_visible);
                        assert!(!layout.guide_in_row);
                    }
                }
            }
        });
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::videoFullscreenDialogsMenuKeyToolsAndMapping
#[test]
fn video_fullscreen_dialogs_menu_key_tools_and_mapping() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
        });
        let win = open_harness_window(&session).await;

        session
            .update_window(win, |_, window, cx| {
                let mut fs = FullscreenVisualHost::new(1280.0, 800.0);
                assert!(fs.toggle(FullscreenVisualMode::Playback));
                assert!(fs.active());
                assert!(!fs.rail_visible());

                let km = Keymap::with_defaults();
                let vp_pb = fs.viewport(640.0, 480.0, 640, 480, 1);
                let menu_ks = Keystroke::parse("menu").unwrap();
                assert_eq!(
                    fs.handle_key_press(&km, &menu_ks, &vp_pb, Some(window), cx),
                    VisualKeyOutcome::Consumed
                );
                assert!(fs.menu_open());

                let esc = Keystroke::parse("escape").unwrap();
                assert_eq!(
                    fs.handle_key_press(&km, &esc, &vp_pb, Some(window), cx),
                    VisualKeyOutcome::Consumed
                );
                assert!(!fs.menu_open());
                assert!(fs.active());

                fs.set_mode(FullscreenVisualMode::Typesetting);
                assert!(fs.rail_visible());
                assert_eq!(fs.rail_width(), 160.0);
                assert_eq!(fs.inspector_width(), 288.0);
                assert_eq!(fs.top_bar_height(), 40.0);
                assert_eq!(fs.status_row_height(), 28.0);

                fs.set_window_size(1600.0, 900.0);
                assert_eq!(fs.rail_width(), 188.0);
                assert_eq!(fs.inspector_width(), 320.0);
                assert_eq!(
                    FullscreenVisualHost::rail_row_label(Family::Scale, cx),
                    "Scale"
                );
                assert_eq!(
                    FullscreenVisualHost::rail_row_label(Family::RotationXY, cx),
                    "Tilt X / Y"
                );

                let vp_ts = fs.viewport(640.0, 480.0, 640, 480, 2);
                let centre = Point2D::new(
                    vp_ts.image_rect.x + vp_ts.image_rect.width * 0.5,
                    vp_ts.image_rect.y + vp_ts.image_rect.height * 0.5,
                );
                let mapped = vp_ts.screen_to_script(centre).expect("mapped centre");
                assert!((mapped.x - 320.0).abs() < 1.0 && (mapped.y - 240.0).abs() < 1.0);

                let scale_ks = parse_accel("S").unwrap();
                assert_eq!(
                    fs.handle_key_press(&km, &scale_ks, &vp_ts, Some(window), cx),
                    VisualKeyOutcome::Consumed
                );
                assert_eq!(
                    cx.global::<VisualToolsHandle>().0.read(cx).active_family(),
                    Family::Scale
                );

                assert!(fs.leave());
                assert!(!fs.active());
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

// parity: ShellTest::videoFullscreenInspectorHostsToolDialogsAndTheGuide
#[test]
fn video_fullscreen_inspector_hosts_tool_dialogs_and_the_guide() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        let opened_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let opened_clone = Arc::clone(&opened_urls);

        session.update(|cx| {
            setup_shell(cx, DEFAULT_SCRIPT);
            open_cfr_video(cx, 640, 480, 24, 1, 100, 1000);
            cx.update_global::<UserGuideRouter, _>(|router, _| {
                router.set_opener(Arc::new(move |url| {
                    opened_clone.lock().unwrap().push(url.to_owned());
                }));
            });
        });
        let win = open_harness_window(&session).await;

        session
            .update_window(win, |_, window, cx| {
                let mut fs = FullscreenVisualHost::new(1440.0, 900.0);
                fs.enter(FullscreenVisualMode::Typesetting);
                let km = Keymap::with_defaults();
                let vp = fs.viewport(640.0, 480.0, 640, 480, 1);

                activate_family(Family::Move, cx);
                fs.open_guide();
                let guide = fs.active_guide(cx).expect("guide open");
                assert_eq!(guide.writes_tags, Some("\\move"));
                assert_eq!(
                    guide.guide_url,
                    "https://hikarisub.org/en/docs/typesetting/visual-tools#using-each-tool"
                );

                let space = Keystroke::parse("space").unwrap();
                assert_eq!(
                    fs.handle_key_press(&km, &space, &vp, Some(window), cx),
                    VisualKeyOutcome::Consumed
                );
                assert!(!fs.guide_open());
                assert_eq!(
                    *opened_urls.lock().unwrap(),
                    vec!["https://hikarisub.org/en/docs/typesetting/visual-tools#using-each-tool"]
                );

                activate_family(Family::Gradient, cx);
                fs.open_guide();
                let grad_guide = fs.active_guide(cx).expect("gradient guide");
                assert!(grad_guide.writes_note.is_some());
                assert!(grad_guide.writes_tags.is_none());
                assert_eq!(
                    grad_guide.guide_url,
                    "https://hikarisub.org/en/docs/typesetting/visual-tools#gradients"
                );
                let esc = Keystroke::parse("escape").unwrap();
                fs.handle_key_press(&km, &esc, &vp, Some(window), cx);
                assert!(!fs.guide_open());
                assert!(fs.active());

                activate_family(Family::Drawing, cx);
                fs.open_shapes_editor(cx);
                assert!(fs.tool_dialog_visible());
                assert!(!fs.inspector_visible());
                assert_eq!(fs.tool_dialog_title(cx).as_deref(), Some("Edit shapes"));
                fs.shapes_editor_mut()
                    .unwrap()
                    .add_shape("", Tier::Mine, cx);
                assert!(fs.shapes_editor().unwrap().can_undo());

                let ctrl_z = Keystroke::parse("ctrl-z").unwrap();
                fs.handle_key_press(&km, &ctrl_z, &vp, Some(window), cx);
                assert!(!fs.shapes_editor().unwrap().can_undo());
                let sess = cx
                    .global::<SharedSessionHandle>()
                    .0
                    .read(cx)
                    .active_session()
                    .unwrap();
                assert!(sess.read(cx).session().draft_line().is_none());

                fs.handle_key_press(&km, &esc, &vp, Some(window), cx);
                assert!(fs.shapes_editor().is_none());
                assert!(fs.inspector_visible());
                assert!(!fs.tool_dialog_visible());
                assert!(fs.active());

                activate_family(Family::Hydra, cx);
                fs.open_all_tags_editor(cx);
                assert!(fs.tool_dialog_visible());
                assert_eq!(fs.tool_dialog_title(cx).as_deref(), Some("Edit tags"));
                fs.close_all_tags_editor();
                assert!(fs.inspector_visible());

                activate_family(Family::Move, cx);
                let move_guide = VisualToolGuideState::for_family(Family::Move, cx);
                assert_eq!(
                    move_guide.hint,
                    "Drag the start or end point; right-drag sets the end. The line travels between them."
                );
                assert!(fs.leave());
            })
            .unwrap();
        Ok(())
    })
    .unwrap();
}

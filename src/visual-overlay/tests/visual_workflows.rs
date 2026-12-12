use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, CursorStyle, Keystroke, Modifiers,
    MouseButton, Render, Window, div, prelude::*, px, size,
};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_seams::{Point2D, Rect2D, Timecodes, VideoMetadata, VideoViewport};
use hikari_shell::{
    CommandRegistry, HotkeyWindow, I18nEntity, I18nHandle, Keymap, MediaSessionEntity,
    MediaSessionHandle, SharedSessionEntity, SharedSessionHandle, VideoOverlayRegistry,
    VideoPointerEvent, VideoPointerKind, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
    parse_accel,
};
use hikari_visual_overlay::{
    VisualKeyContext, VisualKeyOutcome, VisualSubBar, VisualToolRail, VisualToolsHandle,
    dispatch_visual_key_press, dispatch_visual_key_release, family_tool_id, family_tooltip,
    register,
};
use hikari_visual_tools::{Family, Key, ValueEdit, families, keys};
use serde_json::json;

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

fn setup_shell_with_script(cx: &mut App, script: &str) {
    install_shell_globals(cx);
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

fn first_line_text(cx: &App) -> String {
    let shared = cx.global::<SharedSessionHandle>().0.read(cx);
    let session = shared.active_session().expect("active session");
    let line = session
        .read(cx)
        .document()
        .lines()
        .next()
        .expect("dialogue line");
    String::from_utf8_lossy(&line.text).into_owned()
}

fn history_names(cx: &App) -> Vec<String> {
    let shared = cx.global::<SharedSessionHandle>().0.read(cx);
    let session = shared.active_session().expect("active session");
    session
        .read(cx)
        .history_steps()
        .into_iter()
        .map(|s| String::from_utf8_lossy(&s.name).into_owned())
        .collect()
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
        frame: Some(0),
        pts_ms: 0,
        generation: 1,
    }
}

fn dispatch_click(
    cx: &mut App,
    window: &mut Window,
    viewport: &VideoViewport,
    pos: Point2D,
    modifiers: Modifiers,
) {
    cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
        reg.dispatch_pointer(
            &VideoPointerEvent {
                kind: VideoPointerKind::Move,
                position: pos,
                button: None,
                modifiers,
            },
            viewport,
            window,
            cx,
        );
        reg.dispatch_pointer(
            &VideoPointerEvent {
                kind: VideoPointerKind::Down,
                position: pos,
                button: Some(MouseButton::Left),
                modifiers,
            },
            viewport,
            window,
            cx,
        );
        reg.dispatch_pointer(
            &VideoPointerEvent {
                kind: VideoPointerKind::Up,
                position: pos,
                button: Some(MouseButton::Left),
                modifiers,
            },
            viewport,
            window,
            cx,
        );
    });
}

// parity: visual_tools_workflow
#[test]
fn visual_tools_workflow() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 640\r\n\
        PlayResY: 480\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| setup_shell_with_script(cx, SUBTITLES));
        let window = session
            .open_window(size(px(800.0), px(600.0)), |_window, cx| {
                let rail = cx.new(|_| VisualToolRail::new());
                let bar = cx.new(|_| VisualSubBar::new());
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;

        let vp = viewport_of(640, 480);
        session.update_window(window, |_, win, cx| {
            assert_eq!(
                cx.global::<VideoOverlayRegistry>().active_tool_id(),
                Some(family_tool_id(Family::Crosshair))
            );

            let centre = Point2D::new(320.0, 240.0);
            dispatch_click(cx, win, &vp, centre, Modifiers::none());

            let handle = cx.global::<VisualToolsHandle>().0.clone();
            let vals = handle.update(cx, |ctrl, ccx| ctrl.values(ccx));
            let x = vals.iter().find(|v| v.name == "x").unwrap().text.clone();
            let y = vals.iter().find(|v| v.name == "y").unwrap().text.clone();
            assert!(!x.is_empty() && !y.is_empty());

            let copy_res =
                CommandRegistry::dispatch_global("VIDEO_COPY_COORDS", &json!({}), Some(win), cx)
                    .expect("copy coords");
            let expected = format!("{x},{y}");
            assert_eq!(copy_res["coords"], json!(expected));
            assert_eq!(
                handle.read(cx).last_copied_coords(),
                Some(expected.as_str())
            );

            let mut ctrl_mod = Modifiers::none();
            ctrl_mod.control = true;
            dispatch_click(cx, win, &vp, centre, ctrl_mod);

            let line = first_line_text(cx);
            assert!(
                line.starts_with("{\\pos(") && line.ends_with("\\an7}sign"),
                "unexpected line: {line}"
            );
            assert_eq!(
                history_names(cx).last().map(String::as_str),
                Some("Visual positioning tool")
            );

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_TOOL_SCALE",
                &json!({ "toggle": true }),
                Some(win),
                cx,
            )
            .expect("select scale");
            assert_eq!(handle.read(cx).active_family(), Family::Scale);
            assert_eq!(
                cx.global::<VideoOverlayRegistry>().active_tool_id(),
                Some(family_tool_id(Family::Scale))
            );

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_TOOL_SCALE",
                &json!({ "toggle": true }),
                Some(win),
                cx,
            )
            .expect("toggle back to crosshair");
            assert_eq!(handle.read(cx).active_family(), Family::Crosshair);
            assert_eq!(
                cx.global::<VideoOverlayRegistry>().active_tool_id(),
                Some(family_tool_id(Family::Crosshair))
            );
        })?;
        session.draw_window(window)?;
        Ok(())
    })
    .expect("visual_tools_workflow passes");
}

// parity: visual_position_workflow
#[test]
fn visual_position_workflow() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 320\r\n\
        PlayResY: 240\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an5\\pos(100,80)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            setup_shell_with_script(cx, SUBTITLES);
            let media = cx.global::<MediaSessionHandle>().0.clone();
            media.update(cx, |m, mcx| {
                m.set_video(
                    None,
                    VideoMetadata {
                        width: 320,
                        height: 240,
                        sar_num: 1,
                        sar_den: 1,
                        frame_count: 100,
                        duration_ms: 4000,
                        ..VideoMetadata::default()
                    },
                    Timecodes::cfr(24, 1, 100),
                    Vec::new(),
                    mcx,
                );
            });
        });
        let window = session
            .open_window(size(px(640.0), px(480.0)), |_window, cx| {
                let rail = cx.new(|_| VisualToolRail::new());
                let bar = cx.new(|_| VisualSubBar::new());
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;

        let vp = viewport_of(320, 240);
        session.update_window(window, |_, win, cx| {
            let handle = cx.global::<VisualToolsHandle>().0.clone();
            handle.update(cx, |ctrl, _| ctrl.sync_viewport(&vp));

            let _ =
                CommandRegistry::dispatch_global("VIDEO_TOOL_POSITION", &json!({}), Some(win), cx)
                    .expect("select position");
            assert_eq!(handle.read(cx).active_family(), Family::Position);

            let opts = handle.update(cx, |ctrl, ccx| ctrl.options(ccx));
            let rect_opt = opts.iter().find(|o| o.name == "byRectangle").unwrap();
            assert_eq!(rect_opt.icon_role, "frame-to-scale");

            let vals = handle.update(cx, |ctrl, ccx| ctrl.values(ccx));
            assert_eq!(vals.iter().find(|v| v.name == "x").unwrap().text, "100");

            assert!(handle.update(cx, |ctrl, ccx| ctrl.set_value(
                "x",
                "150",
                ValueEdit::Commit,
                ccx
            )));
            assert_eq!(first_line_text(cx), "{\\an5\\pos(150,80)}sign");

            let right = Key {
                key: keys::RIGHT,
                ..Key::default()
            };
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(&right, ccx)));
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(
                &Key {
                    release: true,
                    ..right
                },
                ccx
            )));
            assert_eq!(first_line_text(cx), "{\\an5\\pos(151,80)}sign");

            let shift_down = Key {
                key: keys::DOWN,
                shift: true,
                ..Key::default()
            };
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(&shift_down, ccx)));
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(
                &Key {
                    release: true,
                    ..shift_down
                },
                ccx
            )));
            assert_eq!(first_line_text(cx), "{\\an5\\pos(151,80.1)}sign");

            let _ = CommandRegistry::dispatch_global("VIDEO_TOOL_MOVE", &json!({}), Some(win), cx)
                .expect("select move");
            assert_eq!(handle.read(cx).active_family(), Family::Move);

            assert!(handle.update(cx, |ctrl, ccx| ctrl.set_value(
                "x2",
                "200",
                ValueEdit::Commit,
                ccx
            )));
            let moved = first_line_text(cx);
            assert!(
                moved.starts_with("{\\an5\\move(151,80.1,200,80.1,"),
                "unexpected move line: {moved}"
            );

            let alt_down = Key {
                key: keys::DOWN,
                alt: true,
                ..Key::default()
            };
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(&alt_down, ccx)));
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(
                &Key {
                    release: true,
                    ..alt_down
                },
                ccx
            )));
            let nudged = first_line_text(cx);
            assert!(
                nudged.starts_with("{\\an5\\move(151,80.1,200,81.1,"),
                "unexpected nudged move line: {nudged}"
            );

            assert!(handle.update(cx, |ctrl, ccx| ctrl.set_option("twoPoints", 1, ccx)));
            let move_opts = handle.update(cx, |ctrl, ccx| ctrl.options(ccx));
            assert!(
                move_opts
                    .iter()
                    .find(|o| o.name == "twoPoints")
                    .unwrap()
                    .checked
            );
        })?;
        session.draw_window(window)?;
        Ok(())
    })
    .expect("visual_position_workflow passes");
}

// parity: visual_clips_workflow
#[test]
fn visual_clips_workflow() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 640\r\n\
        PlayResY: 480\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| setup_shell_with_script(cx, SUBTITLES));
        let window = session
            .open_window(size(px(800.0), px(600.0)), |_window, cx| {
                let rail = cx.new(|_| VisualToolRail::new());
                let bar = cx.new(|_| VisualSubBar::new());
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;

        let vp = viewport_of(640, 480);
        session.update_window(window, |_, win, cx| {
            let handle = cx.global::<VisualToolsHandle>().0.clone();
            handle.update(cx, |ctrl, _| ctrl.sync_viewport(&vp));

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_TOOL_VECTOR_CLIP",
                &json!({}),
                Some(win),
                cx,
            )
            .expect("select vector clip");
            assert_eq!(handle.read(cx).active_family(), Family::VectorClip);

            let opts = handle.update(cx, |ctrl, ccx| ctrl.options(ccx));
            let mode1 = opts.iter().find(|o| o.name == "mode1").unwrap();
            assert!(mode1.checked);
            assert_eq!(mode1.icon_role, "vector-line");

            dispatch_click(cx, win, &vp, Point2D::new(160.0, 120.0), Modifiers::none());
            dispatch_click(cx, win, &vp, Point2D::new(480.0, 120.0), Modifiers::none());
            dispatch_click(cx, win, &vp, Point2D::new(480.0, 360.0), Modifiers::none());

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_VECTOR_CLIP_DRAG",
                &json!({}),
                Some(win),
                cx,
            )
            .expect("select drag mode");
            let opts = handle.update(cx, |ctrl, ccx| ctrl.options(ccx));
            assert!(opts.iter().find(|o| o.name == "mode0").unwrap().checked);

            dispatch_click(cx, win, &vp, Point2D::new(480.0, 360.0), Modifiers::none());

            let right = Key {
                key: keys::RIGHT,
                ..Key::default()
            };
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(&right, ccx)));
            assert!(handle.update(cx, |ctrl, ccx| ctrl.handle_key(
                &Key {
                    release: true,
                    ..right
                },
                ccx
            )));

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_VECTOR_CLIP_INVERT",
                &json!({}),
                Some(win),
                cx,
            )
            .expect("invert clip");

            assert_eq!(
                first_line_text(cx),
                "{\\iclip(m 160 120 l 480 120 481 360)\\an7}sign"
            );
            let clip_steps = history_names(cx)
                .into_iter()
                .filter(|name| name == "Visual vector clipping tool")
                .count();
            assert_eq!(clip_steps, 5);

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_TOOL_RECTANGLE_CLIP",
                &json!({}),
                Some(win),
                cx,
            )
            .expect("select rectangle clip");
            assert_eq!(handle.read(cx).active_family(), Family::RectangleClip);
            let rect_opts = handle.update(cx, |ctrl, ccx| ctrl.options(ccx));
            assert_eq!(
                rect_opts
                    .iter()
                    .find(|o| o.name == "invert")
                    .unwrap()
                    .icon_role,
                "clip-invert"
            );
        })?;
        session.draw_window(window)?;
        Ok(())
    })
    .expect("visual_clips_workflow passes");
}

#[test]
fn visual_overlay_takes_wheel_and_yields_to_point_pick() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 640\r\n\
        PlayResY: 480\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| setup_shell_with_script(cx, SUBTITLES));
        let window = session
            .open_window(size(px(640.0), px(480.0)), |_window, cx| {
                let rail = cx.new(|_| VisualToolRail::new());
                let bar = cx.new(|_| VisualSubBar::new());
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;

        let vp = viewport_of(640, 480);
        let picked = Arc::new(AtomicBool::new(false));
        let picked_cb = Arc::clone(&picked);

        session.update_window(window, |_, win, cx| {
            let pos = Point2D::new(200.0, 150.0);
            assert!(
                !cx.global::<VideoOverlayRegistry>()
                    .takes_wheel(&vp, pos, Modifiers::none())
            );

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_TOOL_VECTOR_CLIP",
                &json!({}),
                Some(win),
                cx,
            )
            .expect("vector clip");
            assert!(
                cx.global::<VideoOverlayRegistry>()
                    .takes_wheel(&vp, pos, Modifiers::none())
            );
            let mut ctrl = Modifiers::none();
            ctrl.control = true;
            assert!(
                !cx.global::<VideoOverlayRegistry>()
                    .takes_wheel(&vp, pos, ctrl)
            );

            let _pick_id = VideoOverlayRegistry::begin_point_pick_global(
                Some(Cow::Borrowed("visual-tools-position")),
                Box::new(move |pt, _| {
                    if pt.is_some() {
                        picked_cb.store(true, Ordering::Relaxed);
                    }
                }),
                cx,
            )
            .expect("start point pick");
            assert_eq!(
                cx.global::<VideoOverlayRegistry>().cursor(pos, &vp),
                CursorStyle::Crosshair
            );
            dispatch_click(cx, win, &vp, pos, Modifiers::none());
            assert_eq!(first_line_text(cx), "{\\an7}sign");
        })?;
        session.draw_window(window)?;
        assert!(picked.load(Ordering::Relaxed));
        Ok(())
    })
    .expect("wheel and point-pick tests pass");
}

fn line_text_by_index(cx: &App, index: usize) -> String {
    let shared = cx.global::<SharedSessionHandle>().0.read(cx);
    let session = shared.active_session().expect("active session");
    let line = session
        .read(cx)
        .document()
        .lines()
        .nth(index)
        .expect("dialogue line");
    String::from_utf8_lossy(&line.text).into_owned()
}

fn parse_pos_tag(text: &str) -> Option<(f64, f64)> {
    let after = text.split("\\pos(").nth(1)?;
    let inside = after.split(')').next()?;
    let (x, y) = inside.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn parse_move_tag(text: &str) -> Option<Vec<f64>> {
    let after = text.split("\\move(").nth(1)?;
    let inside = after.split(')').next()?;
    inside.split(',').map(|s| s.trim().parse().ok()).collect()
}

fn keystroke(key: &str, shift: bool, alt: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            shift,
            alt,
            ..Modifiers::none()
        },
        key: key.to_owned(),
        key_char: None,
    }
}

// parity: ShellTest::visualToolHotkeysAndArrowNudge
#[test]
fn visual_tool_hotkeys_and_arrow_nudge() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 640\r\n\
        PlayResY: 480\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,80)}sign\r\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\move(100,80,200,160,0,1000)}moving\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| setup_shell_with_script(cx, SUBTITLES));
        let window = session
            .open_window(size(px(800.0), px(600.0)), |_window, cx| {
                let rail = cx.new(|_| VisualToolRail::new());
                let bar = cx.new(|_| VisualSubBar::new());
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;

        session.update_window(window, |_root, win, cx| {
            let keymap = Keymap::with_defaults();
            let mut vp = viewport_of(640, 480);
            vp.frame = Some(24);
            let mut video_frame: i32 = 24;
            let handle = cx.global::<VisualToolsHandle>().0.clone();

            let video_focused_ctx = VisualKeyContext {
                video_focused: true,
                video_hovered: true,
                in_text_field: false,
                allow_numpad_hotkeys: false,
            };

            let mut bound_keys = Vec::new();
            let mut keyless = Vec::new();
            for info in families() {
                let family = info.family;
                let symbol = info.hotkey;
                let tooltip = family_tooltip(family, &keymap, cx);
                let Some(accel) = keymap.shortcut_for(symbol, Some(HotkeyWindow::Video)) else {
                    keyless.push(symbol);
                    assert!(!tooltip.contains('('), "keyless tooltip: {tooltip}");
                    continue;
                };
                assert_eq!(accel.len(), 1);
                bound_keys.push(accel.to_owned());
                let ks = parse_accel(accel).expect("parse default visual hotkey");
                assert_eq!(
                    keymap.resolve_keystroke(HotkeyWindow::Video, &ks, false, false),
                    Some(symbol)
                );
                assert!(
                    tooltip.ends_with(&format!(" ({accel})")),
                    "tooltip {tooltip:?} missing ({accel})"
                );

                assert_eq!(
                    dispatch_visual_key_press(&keymap, &ks, video_focused_ctx, &vp, Some(win), cx),
                    VisualKeyOutcome::Consumed
                );
                assert_eq!(handle.read(cx).active_family(), family);
                assert_eq!(
                    dispatch_visual_key_press(&keymap, &ks, video_focused_ctx, &vp, Some(win), cx),
                    VisualKeyOutcome::Consumed
                );
                assert_eq!(handle.read(cx).active_family(), Family::Crosshair);
            }
            assert_eq!(
                bound_keys,
                vec![
                    "X", "P", "G", "S", "R", "T", "C", "V", "D", "A", "H", "Q", "W"
                ]
            );
            assert_eq!(keyless, vec!["VIDEO_TOOL_TEXT_ON_PATH"]);
            assert_eq!(
                family_tooltip(Family::Crosshair, &keymap, cx),
                "Position pointer (X)"
            );

            let hover_video_grid_focused = VisualKeyContext {
                video_focused: false,
                video_hovered: true,
                in_text_field: false,
                allow_numpad_hotkeys: false,
            };
            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("p", false, false),
                    hover_video_grid_focused,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::ConsumedAndFocusVideo
            );
            assert_eq!(handle.read(cx).active_family(), Family::Position);

            let text_field_focused = VisualKeyContext {
                video_focused: false,
                video_hovered: true,
                in_text_field: true,
                allow_numpad_hotkeys: false,
            };
            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("g", false, false),
                    text_field_focused,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::Ignored
            );
            assert_eq!(handle.read(cx).active_family(), Family::Position);

            let start = parse_pos_tag(&line_text_by_index(cx, 0)).expect("start pos");
            let steps = history_names(cx).len();
            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("right", false, false),
                    hover_video_grid_focused,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::Consumed
            );
            assert!(handle.read(cx).gesture_active());
            assert_eq!(video_frame, 24);
            assert!(dispatch_visual_key_release(
                &keystroke("right", false, false),
                &vp,
                cx,
            ));
            assert_eq!(history_names(cx).len(), steps + 1);
            assert!(!handle.read(cx).gesture_active());
            let right = parse_pos_tag(&line_text_by_index(cx, 0)).expect("right pos");
            assert!(right.0 > start.0 && (right.1 - start.1).abs() < 1e-6);
            let step = right.0 - start.0;

            let click_nudge =
                |ks: Keystroke, ctx: VisualKeyContext, win: &mut Window, cx: &mut App| {
                    let outcome = dispatch_visual_key_press(&keymap, &ks, ctx, &vp, Some(win), cx);
                    if outcome != VisualKeyOutcome::Ignored {
                        assert!(dispatch_visual_key_release(&ks, &vp, cx));
                    }
                    outcome
                };

            assert_eq!(
                click_nudge(
                    keystroke("down", false, false),
                    hover_video_grid_focused,
                    win,
                    cx
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(history_names(cx).len(), steps + 2);
            assert_eq!(video_frame, 24);
            let pos = parse_pos_tag(&line_text_by_index(cx, 0)).expect("down pos");
            assert!((pos.1 - start.1 - step).abs() < 0.01);

            assert_eq!(
                click_nudge(
                    keystroke("up", true, false),
                    hover_video_grid_focused,
                    win,
                    cx
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(history_names(cx).len(), steps + 3);
            let pos = parse_pos_tag(&line_text_by_index(cx, 0)).expect("shift-up pos");
            assert!((pos.1 - start.1 - step * 0.9).abs() < 0.01);

            assert_eq!(
                click_nudge(
                    keystroke("left", true, false),
                    hover_video_grid_focused,
                    win,
                    cx
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(history_names(cx).len(), steps + 4);
            let pos = parse_pos_tag(&line_text_by_index(cx, 0)).expect("shift-left pos");
            assert!((pos.0 - start.0 - step * 0.9).abs() < 0.01);

            let steps_before_switch = history_names(cx).len();
            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("d", false, false),
                    video_focused_ctx,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(handle.read(cx).active_family(), Family::Drawing);
            assert_eq!(history_names(cx).len(), steps_before_switch);

            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("p", false, false),
                    video_focused_ctx,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(handle.read(cx).active_family(), Family::Position);
            let hover_grid = VisualKeyContext {
                video_focused: false,
                video_hovered: false,
                in_text_field: false,
                allow_numpad_hotkeys: false,
            };
            if click_nudge(keystroke("right", false, false), hover_grid, win, cx)
                == VisualKeyOutcome::Ignored
            {
                video_frame += 1;
            }
            assert_eq!(video_frame, 25);
            assert_eq!(history_names(cx).len(), steps_before_switch);
            if click_nudge(keystroke("left", false, false), hover_grid, win, cx)
                == VisualKeyOutcome::Ignored
            {
                video_frame -= 1;
            }
            assert_eq!(video_frame, 24);

            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("x", false, false),
                    hover_video_grid_focused,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::ConsumedAndFocusVideo
            );
            assert_eq!(handle.read(cx).active_family(), Family::Crosshair);
            if click_nudge(
                keystroke("right", false, false),
                hover_video_grid_focused,
                win,
                cx,
            ) == VisualKeyOutcome::Ignored
            {
                video_frame += 1;
            }
            assert_eq!(video_frame, 25);
            if click_nudge(
                keystroke("left", false, false),
                hover_video_grid_focused,
                win,
                cx,
            ) == VisualKeyOutcome::Ignored
            {
                video_frame -= 1;
            }
            assert_eq!(video_frame, 24);

            let moving_id = {
                let shared = cx.global::<SharedSessionHandle>().0.read(cx);
                let session = shared.active_session().expect("active session");
                session
                    .read(cx)
                    .document()
                    .lines()
                    .nth(1)
                    .expect("moving line")
                    .id
            };
            let active_session = cx
                .global::<SharedSessionHandle>()
                .0
                .read(cx)
                .active_session()
                .expect("active session");
            active_session.update(cx, |ent, scx| {
                ent.set_selection(
                    Selection {
                        active: Some(moving_id),
                        selected: BTreeSet::from([moving_id]),
                        anchor: Some(moving_id),
                        extent: None,
                    },
                    scx,
                );
            });
            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("g", false, false),
                    video_focused_ctx,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(handle.read(cx).active_family(), Family::Move);
            let move_steps = history_names(cx).len();
            let before = parse_move_tag(&line_text_by_index(cx, 1)).expect("before move");
            assert_eq!(
                click_nudge(keystroke("right", false, true), video_focused_ctx, win, cx),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(history_names(cx).len(), move_steps + 1);
            let after = parse_move_tag(&line_text_by_index(cx, 1)).expect("after move");
            assert_eq!(after[0..2], before[0..2]);
            assert!(after[2] > before[2]);
            assert_eq!(after[3], before[3]);

            assert_eq!(
                click_nudge(keystroke("down", false, false), video_focused_ctx, win, cx),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(history_names(cx).len(), move_steps + 2);
            let last = parse_move_tag(&line_text_by_index(cx, 1)).expect("last move");
            assert_eq!(last[0], after[0]);
            assert!(last[1] > after[1]);
            assert_eq!(last[2..4], after[2..4]);
            assert_eq!(video_frame, 24);

            assert_eq!(
                dispatch_visual_key_press(
                    &keymap,
                    &keystroke("g", false, false),
                    video_focused_ctx,
                    &vp,
                    Some(win),
                    cx,
                ),
                VisualKeyOutcome::Consumed
            );
            assert_eq!(handle.read(cx).active_family(), Family::Crosshair);
        })?;
        session.draw_window(window)?;
        Ok(())
    })
    .expect("visual tool hotkeys and arrow nudge pass");
}

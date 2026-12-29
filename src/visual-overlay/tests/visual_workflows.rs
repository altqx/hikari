use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, CursorStyle, Modifiers, MouseButton,
    Render, Window, div, prelude::*, px, size,
};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_seams::{Point2D, Rect2D, VideoViewport};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandRegistry, I18nEntity, I18nHandle, MediaSessionEntity, MediaSessionHandle,
    SharedSessionEntity, SharedSessionHandle, VideoOverlayRegistry, VideoPointerEvent,
    VideoPointerKind, VideoWheelEvent, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
    register_shell_window,
};
use hikari_visual_overlay::{VisualSubBar, VisualToolRail, register, visual_tools};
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

#[test]
fn the_wheel_changes_the_tool_and_a_point_pick_comes_first() {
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
            .open_window(size(px(640.0), px(480.0)), |window, cx| {
                let tools = visual_tools(register_shell_window(window, cx), cx);
                let rail = cx.new(|_| VisualToolRail::new(tools.clone()));
                let bar = cx.new(|_| VisualSubBar::new(tools));
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;

        let vp = viewport_of(640, 480);
        let picked = Arc::new(AtomicBool::new(false));
        let picked_cb = Arc::clone(&picked);

        session.update_window(window, |_, win, cx| {
            let pos = Point2D::new(200.0, 150.0);
            assert!(!cx.global::<VideoOverlayRegistry>().takes_wheel(
                &vp,
                pos,
                Modifiers::none(),
                win,
                cx
            ));

            let _ = CommandRegistry::dispatch_global(
                "VIDEO_TOOL_VECTOR_CLIP",
                &json!({}),
                Some(win),
                cx,
            )
            .expect("vector clip");
            assert!(cx.global::<VideoOverlayRegistry>().takes_wheel(
                &vp,
                pos,
                Modifiers::none(),
                win,
                cx
            ));
            let tools = visual_tools(WindowId(0), cx);
            let chosen = |cx: &mut App| {
                tools.update(cx, |tools, cx| {
                    let options = tools.options(cx);
                    options.iter().position(|option| option.checked)
                })
            };
            let before = chosen(cx);
            let turn = VideoWheelEvent {
                position: pos,
                modifiers: Modifiers::none(),
                steps: -1,
            };
            cx.update_global::<VideoOverlayRegistry, _>(|registry, cx| {
                registry.dispatch_wheel(&turn, &vp, win, cx)
            });
            assert_eq!(chosen(cx), before.map(|mode| mode + 1));

            let mut ctrl = Modifiers::none();
            ctrl.control = true;
            assert!(
                !cx.global::<VideoOverlayRegistry>()
                    .takes_wheel(&vp, pos, ctrl, win, cx)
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
                cx.global::<VideoOverlayRegistry>()
                    .cursor(pos, &vp, win, cx),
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

#[test]
fn a_handle_beside_the_picture_can_be_dragged_and_keeps_its_clicks() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 640\r\n\
        PlayResY: 480\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\pos(-40,240)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| setup_shell_with_script(cx, SUBTITLES));
        let window = session
            .open_window(size(px(840.0), px(480.0)), |window, cx| {
                let tools = visual_tools(register_shell_window(window, cx), cx);
                let rail = cx.new(|_| VisualToolRail::new(tools.clone()));
                let bar = cx.new(|_| VisualSubBar::new(tools));
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;
        let vp = VideoViewport {
            stage_rect: Rect2D::new(0.0, 0.0, 840.0, 480.0),
            image_rect: Rect2D::new(100.0, 0.0, 640.0, 480.0),
            ..viewport_of(640, 480)
        };
        session.update_window(window, |_, win, cx| {
            CommandRegistry::dispatch_global("VIDEO_TOOL_POSITION", &json!({}), Some(win), cx)
                .expect("position tool");
            let mut send = |kind, button, x: f64| {
                let event = VideoPointerEvent {
                    kind,
                    position: Point2D::new(x, 240.0),
                    button,
                    modifiers: Modifiers::none(),
                };
                cx.update_global::<VideoOverlayRegistry, _>(|registry, cx| {
                    registry.dispatch_pointer(&event, &vp, win, cx)
                })
            };
            let left = Some(MouseButton::Left);
            send(VideoPointerKind::Move, None, 60.0);
            assert!(send(VideoPointerKind::DoubleClick, left, 60.0).is_consumed());
            send(VideoPointerKind::Up, left, 60.0);
            assert!(send(VideoPointerKind::Down, left, 60.0).is_consumed());
            send(VideoPointerKind::Move, left, 80.0);
            send(VideoPointerKind::Up, left, 80.0);
            assert_eq!(first_line_text(cx), "{\\pos(-20,240)}sign");
        })?;
        Ok(())
    })
    .expect("a handle beside the picture");
}

#[test]
fn a_problem_drawn_on_the_video_follows_the_program_language() {
    const SUBTITLES: &str = "[Script Info]\r\n\
        ScriptType: v4.00+\r\n\
        PlayResX: 640\r\n\
        PlayResY: 480\r\n\
        \r\n\
        [Events]\r\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\clip(m 100 300 l 500 300)}sign\r\n";

    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| setup_shell_with_script(cx, SUBTITLES));
        let window = session
            .open_window(size(px(640.0), px(480.0)), |window, cx| {
                let tools = visual_tools(register_shell_window(window, cx), cx);
                let rail = cx.new(|_| VisualToolRail::new(tools.clone()));
                let bar = cx.new(|_| VisualSubBar::new(tools));
                cx.new(|_| OverlayHarnessRoot { rail, bar })
            })
            .await?;
        let vp = viewport_of(640, 480);
        session.update_window(window, |_, win, cx| {
            CommandRegistry::dispatch_global("VIDEO_TOOL_TEXT_ON_PATH", &json!({}), Some(win), cx)
                .expect("text on path tool");
            let tools = visual_tools(WindowId(0), cx);
            for (language, problem) in [
                ("en", "Text can\u{2019}t be measured here"),
                ("ja", "ここではテキストを計測できません"),
            ] {
                let i18n = cx.global::<I18nHandle>().0.clone();
                i18n.update(cx, |i18n, cx| i18n.set_language(language, cx));
                let texts =
                    tools.update(cx, |tools, cx| tools.active_overlay(&vp, cx).texts.clone());
                assert_eq!(texts.len(), 1, "{language}");
                assert_eq!(texts[0].text, problem, "{language}");
            }
        })?;
        Ok(())
    })
    .expect("a translated problem on the video");
}

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{AppContext as _, Bounds, TestAppContext, WindowId as GpuiWindowId, point, px, size};
use hikari_document::Selection;
use hikari_seams::{AudioMetadata, Timecodes, VideoMetadata};
use hikari_shell::{
    CommandRegistry, InlineOverlayPlacement, MediaSessionEntity, MediaSessionHandle, MenuItem,
    Need, OcclusionRegion, OverlayOcclusion, OverlayOcclusionHandle, PrepareOutcome,
    WorkspaceEntity, WorkspaceHandle, compute_inline_overlay_bounds, install_shell_globals,
    row_state,
};
use serde_json::Value;

#[gpui::test]
fn a_command_is_refused_until_everything_it_needs_is_there(cx: &mut TestAppContext) {
    const COMMANDS: [(&str, &[Need]); 7] = [
        ("needs.document", &[Need::Document, Need::AssDocument]),
        ("needs.editable_document", &[Need::EditableDocument]),
        ("needs.line", &[Need::ActiveLine, Need::Selection]),
        ("needs.editable_line", &[Need::EditableLine]),
        ("needs.video", &[Need::Video]),
        ("needs.video_and_document", &[Need::Document, Need::Video]),
        ("needs.audio", &[Need::Audio]),
    ];
    cx.update(|cx| {
        install_shell_globals(cx);
        let ws = cx.new(|_| WorkspaceEntity::new());
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.set_global(WorkspaceHandle(ws.clone()));
        cx.set_global(MediaSessionHandle(media.clone()));
        let mut reg = CommandRegistry::new();
        for (id, needs) in COMMANDS {
            reg.register_handler(id, |_, _, _| Ok(Value::Null));
            reg.set_needs(id, needs);
        }
        cx.set_global(reg);
        let runs = |cx: &mut gpui::App| {
            COMMANDS.map(|(id, needs)| {
                let ran = CommandRegistry::dispatch_global(id, &Value::Null, None, cx).is_ok();
                let submenu = MenuItem::submenu(id, "", vec![MenuItem::command(id, "")]);
                let opens = row_state(&submenu.submenu_needs(needs), cx).enabled;
                assert_eq!(
                    ran, opens,
                    "{id}: the command and a submenu with the same needs"
                );
                ran
            })
        };

        assert_eq!(runs(cx), [false; 7]);

        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    timeline.set_video(None, VideoMetadata::default(), Timecodes::None, vec![]);
                },
                cx,
            )
        });
        assert_eq!(runs(cx), [false, false, false, false, true, false, false]);

        let id = ws.update(cx, |ws, cx| ws.create_new(cx));
        assert_eq!(runs(cx), [true, true, true, true, true, true, false]);

        let session = ws.read(cx).session_entity(id).expect("open document");
        session.update(cx, |s, cx| {
            s.update_session(cx, |s| s.set_protected(true));
        });
        assert_eq!(runs(cx), [true, false, true, false, true, true, false]);

        session.update(cx, |s, cx| {
            s.update_session(cx, |s| s.set_protected(false));
            s.set_selection(Selection::default(), cx);
        });
        media.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    timeline.clear_video();
                    timeline.set_audio(None, AudioMetadata::default());
                },
                cx,
            )
        });
        assert_eq!(runs(cx), [true, true, false, false, false, false, true]);
    });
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

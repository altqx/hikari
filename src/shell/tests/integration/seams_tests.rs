use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext as _, Bounds, TestAppContext, point, px, size};
use hikari_document::Selection;
use hikari_seams::{AudioMetadata, Timecodes, VideoMetadata};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, InlineOverlayPlacement, LogNoticeRequest,
    LogPost, LogSeverity, MediaSessionEntity, MediaSessionHandle, MenuItem, Need, WorkspaceEntity,
    WorkspaceHandle, compute_inline_overlay_bounds, install_shell_globals, register_shell_window,
    row_state, set_app_log_sink,
};
use serde_json::Value;

#[gpui::test]
fn only_a_failed_command_shows_a_notice_once_and_in_its_own_window(cx: &mut TestAppContext) {
    let posts: Rc<RefCell<Vec<LogPost>>> = Rc::default();
    let sink = Rc::clone(&posts);
    let notice = LogNoticeRequest::new(LogSeverity::Error, "Align to video", "Select a line.");
    let failure = CommandError::Failed(notice.clone());
    cx.update(|cx| {
        install_shell_globals(cx);
        set_app_log_sink(cx, move |post, _| sink.borrow_mut().push(post));
        let mut reg = CommandRegistry::new();
        for id in ["fails", "cannot_run_now"] {
            let failure = failure.clone();
            reg.register_handler(id, move |_, _, _| Err(failure.clone()));
        }
        reg.set_availability("cannot_run_now", |_| CommandAvailability::Disabled(None));
        reg.register_handler("internal", |_, _, _| {
            Err(CommandError::Execution("no panel".into()))
        });
        cx.set_global(reg);
    });
    let [_, second] = [WindowId(0), WindowId(1)].map(|expected| {
        let window = cx.add_window(|_, _| gpui::Empty);
        let shell = window.update(cx, |_, window, cx| register_shell_window(window, cx));
        assert_eq!(shell.expect("open"), expected);
        window
    });
    for id in ["fails", "cannot_run_now", "internal"] {
        let ran = second.update(cx, |_, window, cx| {
            CommandRegistry::dispatch_global(id, &Value::Null, Some(window), cx)
        });
        assert!(ran.expect("open").is_err(), "{id}");
    }
    assert_eq!(
        *posts.borrow(),
        [LogPost::Notice(notice.window(WindowId(1)))]
    );
}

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

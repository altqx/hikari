mod aspect;
mod details;
mod dummy;
mod kit;
mod new_fps;

use gpui::{App, BorrowAppContext as _};
use hikari_panel_video::video_panel_in;
use hikari_shell::{CommandRegistry, Need, command_window};
use serde_json::json;

pub(crate) fn install(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_VIDEO_DETAILS", |_args, window, cx| {
            let opened = window.is_some_and(|w| details::open_video_details(w, cx));
            Ok(json!({ "opened": opened }))
        });
        reg.set_needs("GLOBAL_VIDEO_DETAILS", &[Need::Video]);
        reg.register_handler("GRID_SET_NEW_FPS", |_args, window, cx| {
            let opened = window.is_some_and(|w| new_fps::open_set_new_fps(w, cx));
            Ok(json!({ "opened": opened }))
        });
        reg.register_handler("GLOBAL_OPEN_DUMMY_VIDEO", |_args, window, cx| {
            let opened = window.is_some_and(|w| dummy::open_dummy_video(w, cx));
            Ok(json!({ "opened": opened }))
        });
        reg.register_handler("video.aspect_ratio_dialog", |_args, window, cx| {
            let full_screen = command_window(window.as_deref(), cx)
                .and_then(|shell| video_panel_in(shell, cx))
                .and_then(|panel| panel.read(cx).fullscreen_window())
                .filter(|full| window.as_ref().is_none_or(|w| w.window_handle() != *full));
            let opened = match (full_screen, window) {
                (Some(full), _) => full
                    .update(cx, |_, w, cx| aspect::open_aspect_ratio(w, cx))
                    .unwrap_or(false),
                (None, window) => window.is_some_and(|w| aspect::open_aspect_ratio(w, cx)),
            };
            Ok(json!({ "opened": opened }))
        });
        reg.register_handler("video.aspect_ratio_popover", |args, window, cx| {
            let given = args
                .get("x")
                .and_then(serde_json::Value::as_f64)
                .zip(args.get("y").and_then(serde_json::Value::as_f64))
                .map(|(x, y)| gpui::point(gpui::px(x as f32), gpui::px(y as f32)));
            let Some(at) = given.or_else(|| window.as_ref().map(|w| w.mouse_position())) else {
                return Ok(json!({ "opened": false }));
            };
            Ok(json!({ "opened": aspect::open_aspect_ratio_popover(at, window, cx) }))
        });
    });
}

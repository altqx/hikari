mod aspect;
mod details;
mod dummy;
mod kit;

use gpui::{App, BorrowAppContext as _};
use hikari_shell::{CommandRegistry, Need};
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
        reg.register_handler("GLOBAL_OPEN_DUMMY_VIDEO", |_args, window, cx| {
            if let Some(window) = window.as_deref() {
                dummy::open_dummy_video(window, cx);
            }
            Ok(json!({ "opened": window.is_some() }))
        });
        reg.register_handler("video.aspect_ratio_dialog", |_args, window, cx| {
            Ok(json!({ "opened": aspect::open_aspect_ratio(None, window, cx) }))
        });
        reg.register_handler("video.aspect_ratio_popover", |args, window, cx| {
            let given = args
                .get("x")
                .and_then(serde_json::Value::as_f64)
                .zip(args.get("y").and_then(serde_json::Value::as_f64))
                .map(|(x, y)| gpui::point(gpui::px(x as f32), gpui::px(y as f32)));
            let at = given.or_else(|| window.as_ref().map(|w| w.mouse_position()));
            Ok(json!({ "opened": aspect::open_aspect_ratio(at, window, cx) }))
        });
    });
}

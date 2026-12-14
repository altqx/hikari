mod aspect;
mod details;
mod dummy;
mod kit;
mod new_fps;
mod tap;

use gpui::{App, BorrowAppContext as _};
use hikari_shell::CommandRegistry;
use serde_json::json;

pub(crate) fn install(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_VIDEO_DETAILS", |_args, _window, cx| {
            Ok(json!({ "opened": details::open_video_details(cx) }))
        });
        reg.register_handler("GRID_SET_NEW_FPS", |_args, _window, cx| {
            Ok(json!({ "opened": new_fps::open_set_new_fps(cx) }))
        });
        reg.register_handler("GLOBAL_OPEN_DUMMY_VIDEO", |_args, window, cx| {
            let main = window
                .map(|w| w.window_handle())
                .or_else(|| cx.active_window());
            Ok(json!({ "opened": dummy::open_dummy_video(main, cx) }))
        });
        reg.register_handler("video.aspect_ratio_dialog", |_args, _window, cx| {
            Ok(json!({ "opened": aspect::open_aspect_ratio(cx) }))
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
        reg.register_handler("audio.tap_calibration", |_args, _window, cx| {
            Ok(json!({ "opened": tap::open_tap_calibration(cx) }))
        });
    });
}

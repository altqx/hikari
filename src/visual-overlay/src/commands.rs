use gpui::{App, BorrowAppContext as _};
use hikari_seams::Point2D;
use hikari_shell::{CommandError, CommandRegistry};
use hikari_visual_tools::{Family, family_info, rail_order};
use serde_json::{Value, json};

use crate::controller::{VisualToolsHandle, activate_family, family_tool_id, toggle_family};

const VECTOR_CLIP_MODES: &[(&str, &str)] = &[
    ("VIDEO_VECTOR_CLIP_DRAG", "mode0"),
    ("VIDEO_VECTOR_CLIP_LINE", "mode1"),
    ("VIDEO_VECTOR_CLIP_BEZIER", "mode2"),
    ("VIDEO_VECTOR_CLIP_BSPLINE", "mode3"),
    ("VIDEO_VECTOR_CLIP_POINT", "mode4"),
    ("VIDEO_VECTOR_CLIP_DELETE", "mode5"),
    ("VIDEO_VECTOR_CLIP_FREEHAND", "freehand"),
];

/// Binds all `VIDEO_TOOL_*`, `VIDEO_VECTOR_CLIP_*`, and `VIDEO_COPY_COORDS` commands in [`CommandRegistry`].
pub fn register_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for &family in rail_order() {
            let cmd_id = family_info(family).hotkey;
            reg.register_handler(cmd_id, move |args, _window, cx| {
                let toggle = args.get("toggle").and_then(Value::as_bool).unwrap_or(true);
                let active = if toggle {
                    toggle_family(family, cx)
                } else {
                    activate_family(family, cx);
                    cx.try_global::<VisualToolsHandle>()
                        .map(|h| h.0.read(cx).active_family())
                        .unwrap_or(family)
                };
                Ok(json!({ "tool": family_tool_id(active) }))
            });
        }

        for &(cmd_id, option_name) in VECTOR_CLIP_MODES {
            reg.register_handler(cmd_id, move |_args, _window, cx| {
                let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
                    return Err(CommandError::Execution(cmd_id.to_owned()));
                };
                let can_edit = handle.0.read(cx).rail_enabled(cx);
                if !can_edit {
                    return Ok(json!({ "applied": false }));
                }
                let active_family = handle.0.read(cx).active_family();
                if !matches!(
                    active_family,
                    Family::VectorClip | Family::Drawing | Family::TextOnPath
                ) {
                    activate_family(Family::VectorClip, cx);
                }
                let applied = handle
                    .0
                    .update(cx, |ctrl, ctrl_cx| ctrl.set_option(option_name, 1, ctrl_cx));
                Ok(json!({ "applied": applied }))
            });
        }

        reg.register_handler("VIDEO_VECTOR_CLIP_INVERT", |_args, _window, cx| {
            let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
                return Err(CommandError::Execution(
                    "VIDEO_VECTOR_CLIP_INVERT".to_owned(),
                ));
            };
            if !handle.0.read(cx).rail_enabled(cx) {
                return Ok(json!({ "applied": false }));
            }
            let active_family = handle.0.read(cx).active_family();
            if !matches!(active_family, Family::VectorClip | Family::RectangleClip) {
                activate_family(Family::VectorClip, cx);
            }
            let applied = handle.0.update(cx, |ctrl, ctrl_cx| {
                let currently_on = ctrl
                    .options(ctrl_cx)
                    .into_iter()
                    .find(|o| o.name == "invert")
                    .is_some_and(|o| o.checked);
                ctrl.set_option("invert", i32::from(!currently_on), ctrl_cx)
            });
            Ok(json!({ "applied": applied }))
        });

        reg.register_handler("GLOBAL_COPY_POWER_PIN_TRACK", |_args, _window, cx| {
            let copied = crate::dialogs::copy_power_pin_track(cx);
            let ok = copied.is_ok();
            crate::blur_glow_window::toast(ok, copied.unwrap_or_else(|e| e), cx);
            Ok(json!({ "copied": ok }))
        });

        reg.register_handler("GLOBAL_PERSPECTIVE_TRACKING", |_args, window, cx| {
            let opened =
                window.is_some_and(|w| crate::tracking_window::open_perspective_tracking(w, cx));
            Ok(json!({ "opened": opened }))
        });

        crate::shapes_window::register(reg);
        crate::all_tags_window::register(reg);
        crate::blur_glow_window::register(reg);
        crate::motion_window::register(reg);
        crate::fullscreen_typesetting::register(reg);
        crate::typeset_commands::register(reg);
        crate::interpolate_window::register(reg);

        reg.register_handler("VIDEO_COPY_COORDS", |args, window, cx| {
            let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
                return Err(CommandError::Execution("VIDEO_COPY_COORDS".to_owned()));
            };
            let at = args
                .get("x")
                .and_then(Value::as_f64)
                .zip(args.get("y").and_then(Value::as_f64))
                .map(|(x, y)| Point2D::new(x, y));
            let cursor = window.map(|window| {
                let at = window.mouse_position();
                Point2D::new(at.x.into(), at.y.into())
            });
            let copied = handle
                .0
                .update(cx, |ctrl, ctrl_cx| ctrl.copy_coords(at, cursor, ctrl_cx));
            Ok(json!({ "coords": copied }))
        });
    });
}

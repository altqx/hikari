use gpui::{App, BorrowAppContext as _, Entity, Window};
use hikari_seams::Point2D;
use hikari_settings::WindowId;
use hikari_shell::{CommandError, CommandRegistry, command_window};
use hikari_visual_tools::{Family, family_info, rail_order};
use serde_json::{Value, json};

use crate::controller::{VisualToolsController, family_tool_id};
use crate::window_tools::visual_tools;

const VECTOR_CLIP_MODES: &[(&str, &str)] = &[
    ("VIDEO_VECTOR_CLIP_DRAG", "mode0"),
    ("VIDEO_VECTOR_CLIP_LINE", "mode1"),
    ("VIDEO_VECTOR_CLIP_BEZIER", "mode2"),
    ("VIDEO_VECTOR_CLIP_BSPLINE", "mode3"),
    ("VIDEO_VECTOR_CLIP_POINT", "mode4"),
    ("VIDEO_VECTOR_CLIP_DELETE", "mode5"),
    ("VIDEO_VECTOR_CLIP_FREEHAND", "freehand"),
];

/// The shell window that the command `id` acts on.
pub(crate) fn shell_for(
    id: &str,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<WindowId, CommandError> {
    command_window(window, cx).ok_or_else(|| CommandError::Execution(id.to_owned()))
}

fn tools_for(
    id: &str,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Entity<VisualToolsController>, CommandError> {
    let shell = shell_for(id, window, cx)?;
    Ok(visual_tools(shell, cx))
}

/// Binds all `VIDEO_TOOL_*`, `VIDEO_VECTOR_CLIP_*`, and `VIDEO_COPY_COORDS` commands in [`CommandRegistry`].
pub fn register_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for &family in rail_order() {
            let cmd_id = family_info(family).hotkey;
            reg.register_handler(cmd_id, move |args, window, cx| {
                let toggle = args.get("toggle").and_then(Value::as_bool).unwrap_or(true);
                let active = tools_for(cmd_id, window.as_deref(), cx)?.update(cx, |tools, cx| {
                    if toggle {
                        tools.toggle_family(family, cx);
                    } else {
                        tools.select_family(family, cx);
                    }
                    tools.active_family()
                });
                Ok(json!({ "tool": family_tool_id(active) }))
            });
        }

        for &(cmd_id, option_name) in VECTOR_CLIP_MODES {
            reg.register_handler(cmd_id, move |_args, window, cx| {
                let tools = tools_for(cmd_id, window.as_deref(), cx)?;
                let applied = tools.update(cx, |tools, cx| {
                    if !tools.rail_enabled(cx) {
                        return false;
                    }
                    if !matches!(
                        tools.active_family(),
                        Family::VectorClip | Family::Drawing | Family::TextOnPath
                    ) {
                        tools.select_family(Family::VectorClip, cx);
                    }
                    tools.set_option(option_name, 1, cx)
                });
                Ok(json!({ "applied": applied }))
            });
        }

        reg.register_handler("VIDEO_VECTOR_CLIP_INVERT", |_args, window, cx| {
            let tools = tools_for("VIDEO_VECTOR_CLIP_INVERT", window.as_deref(), cx)?;
            let applied = tools.update(cx, |tools, cx| {
                if !tools.rail_enabled(cx) {
                    return false;
                }
                if !matches!(
                    tools.active_family(),
                    Family::VectorClip | Family::RectangleClip
                ) {
                    tools.select_family(Family::VectorClip, cx);
                }
                let inverted = tools
                    .options(cx)
                    .into_iter()
                    .any(|option| option.name == "invert" && option.checked);
                tools.set_option("invert", i32::from(!inverted), cx)
            });
            Ok(json!({ "applied": applied }))
        });

        reg.register_handler("GLOBAL_COPY_POWER_PIN_TRACK", |_args, window, cx| {
            let shell = shell_for("GLOBAL_COPY_POWER_PIN_TRACK", window.as_deref(), cx)?;
            let copied = crate::dialogs::copy_power_pin_track(shell, cx);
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
        crate::video_analysis::register(reg);
        crate::fullscreen_typesetting::register(reg);
        crate::typeset_commands::register(reg);
        crate::interpolate_window::register(reg);

        reg.register_handler("VIDEO_COPY_COORDS", |args, window, cx| {
            let tools = tools_for("VIDEO_COPY_COORDS", window.as_deref(), cx)?;
            let at = args
                .get("x")
                .and_then(Value::as_f64)
                .zip(args.get("y").and_then(Value::as_f64))
                .map(|(x, y)| Point2D::new(x, y));
            let cursor = window.map(|window| {
                let at = window.mouse_position();
                Point2D::new(at.x.into(), at.y.into())
            });
            let copied = tools.update(cx, |tools, cx| tools.copy_coords(at, cursor, cx));
            Ok(json!({ "coords": copied }))
        });
    });
}

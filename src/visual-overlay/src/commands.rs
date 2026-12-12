use gpui::{App, BorrowAppContext as _};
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
    ("VIDEO_VECTOR_CLIP_FREEHAND", "mode7"),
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
                let toggle = args.get("toggle").and_then(Value::as_bool).unwrap_or(false);
                let active = if toggle {
                    toggle_family(family, cx)
                } else {
                    activate_family(family, cx);
                    family
                };
                Ok(json!({ "tool": family_tool_id(active) }))
            });
        }

        for &(cmd_id, option_name) in VECTOR_CLIP_MODES {
            reg.register_handler(cmd_id, move |_args, _window, cx| {
                let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
                    return Err(CommandError::Execution(cmd_id.to_owned()));
                };
                let applied = handle.0.update(cx, |ctrl, ctrl_cx| {
                    if !matches!(
                        ctrl.active_family(),
                        Family::VectorClip | Family::Drawing | Family::TextOnPath
                    ) {
                        return false;
                    }
                    ctrl.set_option(option_name, 1, ctrl_cx)
                });
                Ok(json!({ "applied": applied }))
            });
        }

        reg.register_handler("VIDEO_VECTOR_CLIP_INVERT", |_args, _window, cx| {
            let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
                return Err(CommandError::Execution(
                    "VIDEO_VECTOR_CLIP_INVERT".to_owned(),
                ));
            };
            let applied = handle.0.update(cx, |ctrl, ctrl_cx| {
                if !matches!(
                    ctrl.active_family(),
                    Family::VectorClip | Family::RectangleClip
                ) {
                    return false;
                }
                let currently_on = ctrl
                    .options(ctrl_cx)
                    .into_iter()
                    .find(|o| o.name == "invert")
                    .is_some_and(|o| o.checked);
                ctrl.set_option("invert", i32::from(!currently_on), ctrl_cx)
            });
            Ok(json!({ "applied": applied }))
        });

        reg.register_handler("VIDEO_COPY_COORDS", |_args, _window, cx| {
            let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
                return Err(CommandError::Execution("VIDEO_COPY_COORDS".to_owned()));
            };
            let copied = handle
                .0
                .update(cx, |ctrl, ctrl_cx| ctrl.copy_coords(ctrl_cx));
            Ok(json!({ "coords": copied }))
        });
    });
}

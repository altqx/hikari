use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{App, Window};
use hikari_document::{CommandRefusal, DocumentSession};
use hikari_seams::TextMeasurePort;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandRegistry, ServiceRegistryGlobal, SettingsHandle, WorkspaceHandle,
    command_window,
};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::position_commands::{self, Axis, Edge, Geometry, RelativeTo, Size};
use hikari_visual_tools::script_resolution::script_resolution;
use hikari_visual_tools::transform::{Context, line_style, text_size};
use hikari_visual_tools::{ToolNotice, decode_styles};
use serde_json::json;

mod align_to_video;

pub use align_to_video::open_align_to_video;

use crate::host::editable_session_entity;
use crate::window_tools::tools_in;

const EDGES: [(&str, Edge); 6] = [
    ("GLOBAL_ALIGN_LEFT_EDGES", Edge::Left),
    ("GLOBAL_ALIGN_CENTRES", Edge::Centre),
    ("GLOBAL_ALIGN_RIGHT_EDGES", Edge::Right),
    ("GLOBAL_ALIGN_TOP_EDGES", Edge::Top),
    ("GLOBAL_ALIGN_MIDDLES", Edge::Middle),
    ("GLOBAL_ALIGN_BOTTOM_EDGES", Edge::Bottom),
];

const ALIGNMENTS: [&str; 9] = [
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN1",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN2",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN3",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN4",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN5",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN6",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN7",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN8",
    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN9",
];

type Visible<'a> = Option<&'a dyn Fn(LineId) -> bool>;

pub(crate) fn has_editing_target(cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .is_some_and(|h| h.0.read(cx).active_document().is_some())
}

pub(crate) fn when_editing(cx: &App) -> CommandAvailability {
    if has_editing_target(cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

pub(crate) fn hidden_lines(shell: WindowId, cx: &App) -> Option<BTreeSet<LineId>> {
    tools_in(shell, cx)?.read(cx).hidden_lines().cloned()
}

fn run_positioned(
    window: Option<&Window>,
    cx: &mut App,
    command: impl FnOnce(&mut DocumentSession, &Geometry<'_>, Visible<'_>) -> Result<(), CommandRefusal>,
) -> bool {
    let Some(shell) = command_window(window, cx) else {
        return false;
    };
    let Some(entity) = editable_session_entity(shell, cx) else {
        return false;
    };
    let measure: Option<Arc<dyn TextMeasurePort>> = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|reg| Arc::clone(reg.text_measure()))
        .filter(|tm| !tm.is_noop());
    let hidden = hidden_lines(shell, cx);
    let document = entity.read(cx).document().clone();
    let resolution = script_resolution(&document);
    let ctx = Context {
        document: Some(&document),
        styles: decode_styles(&document),
        width: resolution.width,
        height: resolution.height,
        time_ms: 0,
        timebase: Default::default(),
        measure: measure.as_deref(),
        ignore_filtered: false,
        active: None,
        editor_text: String::new(),
        editor_is_translation: false,
    };
    let style = |line: &Line| line_style(&ctx, &line.style);
    let size = |line: &Line| {
        let style = line_style(&ctx, &line.style);
        let measured = text_size(&ctx, line, Some(&style), false, &mut |_: ToolNotice| {}).size;
        (measured.x > 0.0 || measured.y > 0.0).then(|| Size {
            width: f64::from(measured.x),
            height: f64::from(measured.y),
        })
    };
    let geometry = Geometry {
        width: resolution.width,
        height: resolution.height,
        style: &style,
        size: &size,
    };
    let shown = |id: LineId| hidden.as_ref().is_none_or(|h| !h.contains(&id));
    entity
        .update(cx, |doc, dcx| {
            doc.update_session(dcx, |session| command(session, &geometry, Some(&shown)))
        })
        .is_ok()
}

fn align_to_video_frame(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|h| {
        h.0.read(cx)
            .boolean(ids::GRID_ALIGN_TO_VIDEO_FRAME, WindowId(0))
    })
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    for (an, id) in (1..).zip(ALIGNMENTS) {
        reg.register_handler(id, move |_args, window, cx| {
            let applied = run_positioned(window.as_deref(), cx, |s, g, shown| {
                position_commands::change_alignment(s, an, g, shown)
            });
            Ok(json!({ "applied": applied }))
        });
        reg.set_availability(id, when_editing);
    }
    for (id, edge) in EDGES {
        reg.register_handler(id, move |_args, window, cx| {
            let to = if align_to_video_frame(cx) {
                RelativeTo::VideoFrame
            } else {
                RelativeTo::ActiveLine
            };
            let applied = run_positioned(window.as_deref(), cx, |s, g, shown| {
                position_commands::align(s, edge, to, g, shown)
            });
            Ok(json!({ "applied": applied }))
        });
        reg.set_availability(id, when_editing);
    }
    for (id, axis) in [
        ("GLOBAL_DISTRIBUTE_HORIZONTALLY", Axis::Horizontal),
        ("GLOBAL_DISTRIBUTE_VERTICALLY", Axis::Vertical),
    ] {
        reg.register_handler(id, move |_args, window, cx| {
            let applied = run_positioned(window.as_deref(), cx, |s, g, shown| {
                position_commands::distribute(s, axis, g, shown)
            });
            Ok(json!({ "applied": applied }))
        });
        reg.set_availability(id, when_editing);
    }
    reg.register_handler("GLOBAL_POSITION_TO_MARGINS", |_args, window, cx| {
        let applied = run_positioned(
            window.as_deref(),
            cx,
            position_commands::position_to_margins,
        );
        Ok(json!({ "applied": applied }))
    });
    reg.set_availability("GLOBAL_POSITION_TO_MARGINS", when_editing);
    reg.register_handler("GLOBAL_MARGINS_TO_POSITION", |_args, window, cx| {
        let applied = run_positioned(
            window.as_deref(),
            cx,
            position_commands::margins_to_position,
        );
        Ok(json!({ "applied": applied }))
    });
    reg.set_availability("GLOBAL_MARGINS_TO_POSITION", when_editing);
}

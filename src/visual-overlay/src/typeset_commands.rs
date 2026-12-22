use std::sync::Arc;

use gpui::App;
use hikari_document::{CommandRefusal, DocumentSession};
use hikari_seams::TextMeasurePort;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandRegistry, ServiceRegistryGlobal, SettingsHandle, WorkspaceHandle,
};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::position_commands::{self, Axis, Edge, Geometry, Keep, RelativeTo, Size};
use hikari_visual_tools::script_resolution::script_resolution;
use hikari_visual_tools::transform::{Context, line_style, text_size};
use hikari_visual_tools::{ToolNotice, decode_styles};
use serde_json::json;

mod align_to_video;

pub use align_to_video::open_align_to_video;

use crate::grid_lines::ShownLines;
use crate::host::editable_session_entity;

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

fn run_positioned(
    cx: &mut App,
    command: impl FnOnce(&mut DocumentSession, &Geometry<'_>, Visible<'_>) -> Result<(), CommandRefusal>,
) -> bool {
    let Some(entity) = editable_session_entity(cx) else {
        return false;
    };
    let measure: Option<Arc<dyn TextMeasurePort>> = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|reg| Arc::clone(reg.text_measure()))
        .filter(|tm| !tm.is_noop());
    let filter = ShownLines::now(cx);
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
    let shown = |id| filter.contains(id);
    entity
        .update(cx, |doc, dcx| {
            doc.update_session(dcx, |session| command(session, &geometry, Some(&shown)))
        })
        .is_ok()
}

fn phantom(keep: Keep, cx: &mut App) -> bool {
    let Some(entity) = editable_session_entity(cx) else {
        return false;
    };
    entity.update(cx, |doc, dcx| {
        doc.commit_draft(dcx);
        doc.update_session(dcx, |session| {
            position_commands::phantom(session, keep, None).is_ok()
        })
    })
}

fn align_to_video_frame(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|h| {
        h.0.read(cx)
            .boolean(ids::GRID_ALIGN_TO_VIDEO_FRAME, WindowId(0))
    })
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    for (an, id) in (1..).zip(ALIGNMENTS) {
        reg.register_handler(id, move |_args, _window, cx| {
            let applied = run_positioned(cx, |s, g, shown| {
                position_commands::change_alignment(s, an, g, shown)
            });
            Ok(json!({ "applied": applied }))
        });
        reg.set_availability(id, when_editing);
    }
    for (id, edge) in EDGES {
        reg.register_handler(id, move |_args, _window, cx| {
            let to = if align_to_video_frame(cx) {
                RelativeTo::VideoFrame
            } else {
                RelativeTo::ActiveLine
            };
            let applied = run_positioned(cx, |s, g, shown| {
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
        reg.register_handler(id, move |_args, _window, cx| {
            let applied = run_positioned(cx, |s, g, shown| {
                position_commands::distribute(s, axis, g, shown)
            });
            Ok(json!({ "applied": applied }))
        });
        reg.set_availability(id, when_editing);
    }
    reg.register_handler("GLOBAL_POSITION_TO_MARGINS", |_args, _window, cx| {
        let applied = run_positioned(cx, position_commands::position_to_margins);
        Ok(json!({ "applied": applied }))
    });
    reg.set_availability("GLOBAL_POSITION_TO_MARGINS", when_editing);
    reg.register_handler("GLOBAL_MARGINS_TO_POSITION", |_args, _window, cx| {
        let applied = run_positioned(cx, position_commands::margins_to_position);
        Ok(json!({ "applied": applied }))
    });
    reg.set_availability("GLOBAL_MARGINS_TO_POSITION", when_editing);
    for (id, keep) in [
        ("GLOBAL_PHANTOM_KEEP_START", Keep::Start),
        ("GLOBAL_PHANTOM_KEEP_END", Keep::End),
    ] {
        reg.register_handler(id, move |_args, _window, cx| {
            Ok(json!({ "applied": phantom(keep, cx) }))
        });
        reg.set_availability(id, when_editing);
    }
}

#[cfg(test)]
mod tests {
    use gpui::AppContext as _;
    use hikari_ass::load_ass;
    use hikari_document::{Selection, SubtitleDocument};
    use hikari_shell::{WorkspaceEntity, install_shell_globals};

    use super::*;

    #[test]
    fn phantom_changes_the_typed_text_in_one_undo_step() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                crate::register(cx);
                let script =
                    "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
                    Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                    Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,old\n";
                let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
                let line = document.lines().next().expect("line").id;
                let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                let entity = workspace.read(cx).session_entity(id).expect("session");
                let text = |cx: &App| {
                    let session = entity.read(cx);
                    let line = session.document().line(line).expect("line");
                    String::from_utf8_lossy(&line.text).into_owned()
                };
                for (command, phantom) in [
                    (
                        "GLOBAL_PHANTOM_KEEP_START",
                        "{\\alpha&HFF&}b{\\alpha}ab{\\alpha&HFF&}c",
                    ),
                    (
                        "GLOBAL_PHANTOM_KEEP_END",
                        "{\\alpha&HFF&}a{\\alpha}bc{\\alpha&HFF&}b",
                    ),
                ] {
                    entity.update(cx, |doc, cx| {
                        doc.set_selection(Selection::single(line), cx);
                        doc.edit_draft_text(line, b"a{}b{}c".to_vec(), cx);
                    });
                    CommandRegistry::dispatch_global(command, &json!({}), None, cx)
                        .expect("handled");
                    assert_eq!(text(cx), phantom);
                    entity.update(cx, |doc, cx| doc.undo(cx));
                    assert_eq!(text(cx), "a{}b{}c");
                }
            });
            Ok(())
        })
        .expect("headless test");
    }
}

//! Copy effect and Paste effect for the lines of open `.hss` files.

use std::time::Duration;

use gpui::{App, BorrowAppContext as _, Global, SharedString};
use hikari_hss_generate::{CopiedEffect, Inputs, PastedEffect, copy_effect, paste_effect};
use hikari_hss_session::GeneratedEditError;
use hikari_panel_grid::context_menu::{COPY_EFFECT as COPY, PASTE_EFFECT as PASTE};
use hikari_shell::{
    CommandAvailability, CommandRegistry, LogNoticeRequest, LogSeverity, command_window,
    post_notice, show_status_message,
};
use hikari_subtitle::LineId;
use serde_json::json;

use super::dialog_window::{tr, tr_args, tr_count};
use super::generated_lines::{Open, change, editable, enabled_if, open_in, tell_with_undo};

const COPIED_MESSAGE_TIME: Duration = Duration::from_secs(4);

struct Copied(CopiedEffect);

impl Global for Copied {}

fn effect_of_active_line(open: &Open, cx: &App) -> Option<(LineId, CopiedEffect)> {
    let session = open.session.read(cx);
    let line = session.selection().active?;
    Some((line, copy_effect(session.document(), line)?))
}

fn copy(open: &Open, cx: &mut App) -> bool {
    let Some((line, effect)) = effect_of_active_line(open, cx) else {
        return false;
    };
    cx.set_global(Copied(effect));
    let row = open.session.read(cx).document().row(line);
    let row = row.map_or(0, |row| row + 1).to_string();
    let text = tr_args(cx, "hss-effect-copied", &[("line", row)]);
    show_status_message(text, COPIED_MESSAGE_TIME, cx);
    true
}

fn selected_lines(open: &Open, cx: &App) -> Vec<LineId> {
    let session = open.session.read(cx);
    let selected = &session.selection().selected;
    let lines = session.document().lines().map(|line| line.id);
    lines.filter(|line| selected.contains(line)).collect()
}

fn paste(open: &Open, inputs: &Inputs, cx: &mut App) -> Option<PastedEffect> {
    let copied = cx.try_global::<Copied>()?.0.clone();
    let lines = selected_lines(open, cx);
    let mut pasted = None;
    let changed = change(open, "hss-paste-effect", cx, |document| {
        let result = paste_effect(document, &lines, &copied, inputs);
        let result = result.ok_or(GeneratedEditError::ReadOnly)?;
        pasted = Some(result.clone());
        Ok(result)
    });
    changed.and(pasted)
}

fn tell(open: &Open, pasted: &PastedEffect, cx: &mut App) {
    let counted = |id: &str, count: usize| {
        let count = i64::try_from(count).unwrap_or(i64::MAX);
        tr_count(cx, id, count, &[])
    };
    let told = [
        ("hss-effect-replaced", pasted.replaced),
        ("hss-effect-outside-track", pasted.outside_track),
        ("hss-effect-unfit", pasted.unfit),
    ];
    let told = told.into_iter().filter(|(_, count)| *count > 0);
    let told: Vec<SharedString> = told.map(|(id, count)| counted(id, count)).collect();
    if pasted.lines > 0 {
        let title = counted("hss-effect-pasted", pasted.lines);
        tell_with_undo(open, title, told.join(" ").into(), cx);
        return;
    }
    let text = if told.is_empty() {
        tr(cx, "hss-effect-is-there").to_string()
    } else {
        told.join(" ")
    };
    let title = tr(cx, "hss-effect-not-pasted");
    let mut notice = LogNoticeRequest::new(LogSeverity::Warning, title, text);
    notice.window = crate::document_commands::window_of(open.id, cx);
    post_notice(cx, notice);
}

fn can_copy(cx: &App) -> CommandAvailability {
    match editable(cx) {
        Ok(open) => enabled_if(
            effect_of_active_line(&open, cx).is_some(),
            "hss-generated-none-selected",
        ),
        Err(unavailable) => unavailable,
    }
}

fn can_paste(cx: &App) -> CommandAvailability {
    match editable(cx) {
        Ok(open) if open.session.read(cx).selection().selected.is_empty() => {
            CommandAvailability::Disabled(None)
        }
        Ok(_) => enabled_if(cx.has_global::<Copied>(), "hss-no-effect-copied"),
        Err(unavailable) => unavailable,
    }
}

pub(super) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COPY, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            Ok(json!({ "copied": copy(&open, cx) }))
        });
        reg.register_handler(PASTE, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            let shell = command_window(window.as_deref(), cx);
            let inputs = Inputs {
                frame_times: shell.and_then(|shell| hikari_visual_overlay::motion_times(shell, cx)),
                ..Inputs::default()
            };
            let pasted = paste(&open, &inputs, cx);
            if let Some(pasted) = &pasted {
                tell(&open, pasted, cx);
            }
            Ok(json!({ "pasted": pasted.map_or(0, |pasted| pasted.lines) }))
        });
        reg.set_availability(COPY, can_copy);
        reg.set_availability(PASTE, can_paste);
    });
}
